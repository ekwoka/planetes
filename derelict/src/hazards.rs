//! The station's hazards made live (milestone D5): what `planetes_station`'s [`Hazard`] and
//! [`SealedDoor`] markers do, and what the tools do to them.
//!
//! `planetes_station::environment` spawns the markers (solid colliders with their meshes)
//! with every station. This module reacts to them being added, and to the tools'
//! [`CutThrough`] and [`SealBreach`]:
//!
//! - **Labels.** Every hazard and sealed door is [`Lookable`] with a [`FloatingLabel`]
//!   naming it and the tool that deals with it ([`hazard_label`]), shown while aimed at
//!   (and while a scanner pulse has it [`Revealed`](planetes_props::Revealed)).
//! - **Live wires** hurt: their [`HazardArea`] sensor gets [`WIRE_DAMAGE`] (electrical
//!   damage and suit wear, `planetes_vitals`' [`DamageVolume`]), and the junction box
//!   sparks ([`WireSparks`]: a flickering light and two glowing bits; cheap). Cutting the
//!   junction ([`CUT_WIRE_SECS`] of cutter) removes the damage, the sparks and the
//!   stripes' yellow.
//! - **Locked lockers**: cutting the lock ([`CUT_LOCK_SECS`]) turns its light green and
//!   spawns 1–3 items in front of it, rolled from the catalog's `"locker"` table at the
//!   room's depth ([`locker_loot`]), deterministic from the run seed and the hazard's index
//!   in the plan ([`hazard_index`]); their uids also mix in the run's [`LootUidSalt`], like
//!   the station's own loot. They are [`StationLoot`], so the next station clears them.
//! - **Sealed doors**: cutting one ([`CUT_DOOR_SECS`]) triggers `planetes_station`'s
//!   [`OpenSealedDoor`]. Air does not re-propagate through it (the station's rule): opening
//!   a door between a vented and a pressurized piece leaves both as they were.
//! - **Breaches**: the plan already vented the piece. A patch kit on one ([`SealBreach`])
//!   covers the hole with a plate and, unless another open breach is left in the same
//!   piece, starts [`Repressurizing`] its volume: Vacuum → Thin after [`THIN_AFTER_SECS`],
//!   → Pressurized after [`REPRESSURIZE_SECS`] ([`repressurized_atmosphere`]).
//!
//! A dealt-with hazard keeps its entity (it is still a solid thing in the room) and gets
//! [`Neutralized`], which every tool checks.
//!
//! # Air after a breach is sealed
//!
//! The planner floods vacuum from a breached room through open doors: every hallway it
//! reaches turns Vacuum and passes it on; rooms it reaches turn Thin and stop it. When the
//! sealed room is Pressurized again, [`vented_hallways`] undoes the hallway part with one
//! simple rule: the vacuum hallways connected to the room (through open doors, hallway to
//! hallway) step to **Thin**, unless any of them (or a room next to them) still has an
//! open breach, which keeps them all venting. Thin rather than Pressurized: the station
//! has no pumps; the air only seeps back. Rooms the flood made Thin stay Thin (a room's
//! own leaks may have made it Thin anyway). It is simpler than re-running the planner on
//! the live state, and never makes air better than the plan would.
//!
//! # Not done: vent force
//!
//! The plan's optional vent force (a breach pulling loose props and the player toward the
//! hole) is left out. Pushing ahoy's kinematic controller from outside fights its own
//! movement every tick, and props pulled into a wall hole jitter against the static
//! collider; neither is worth the risk to the physics tuning (`planetes_props`' push limit
//! and hold code) for a slice whose breaches already threaten through oxygen.

use avian3d::prelude::*;
use bevy::prelude::*;
use planetes_items::{DEFAULT_LOOT_TABLE, ItemCatalog, ItemInstance, ItemUidSource};
use planetes_props::{Lookable, PropShapes};
use planetes_station::{
    CurrentStation, CurrentStationEnv, Hazard, HazardArea, LootUidSalt, OpenSealedDoor, SealedDoor,
    StationLoot, StationPiece, StationSettings, Surface,
};
use planetes_station_env::{DoorEnv, HazardSpawn, StationEnv};
use planetes_station_gen::{DoorState, RoomKind, RoomRef, StationLayout, cell_floor_center};
use planetes_ui::{FloatingLabel, LabelOffset, LabelShown};
use planetes_vitals::{Atmosphere, AtmosphereVolume, DamageKind, DamageVolume};
use rand::SeedableRng;
use rand::rngs::StdRng;

use crate::catalog::Catalog;
use crate::run::{CurrentRun, HudNotice, RunState};

/// A live wire's damage area: 15 health per second (a 100 HP player dies after ~7 s
/// standing in it, but walking through costs a fifth of their health) and 4 % suit
/// integrity per second, so brushing past one leaves a leak to think about.
pub const WIRE_DAMAGE: DamageVolume = DamageVolume {
    per_second: 15.0,
    kind: DamageKind::Electrical,
    suit_damage_per_second: 0.04,
};
/// Seconds of cutter on a live wire's junction to cut it.
pub const CUT_WIRE_SECS: f32 = 2.0;
/// Seconds of cutter on a locker to cut its lock.
pub const CUT_LOCK_SECS: f32 = 3.0;
/// Seconds of cutter on a sealed door to cut it open.
pub const CUT_DOOR_SECS: f32 = 4.0;
/// Seconds after a breach is sealed until its piece is Thin.
pub const THIN_AFTER_SECS: f32 = 4.0;
/// Seconds after a breach is sealed until its piece is Pressurized.
pub const REPRESSURIZE_SECS: f32 = 10.0;
/// The catalog loot table lockers roll.
pub const LOCKER_LOOT_TABLE: &str = "locker";
/// Mixed into the run seed for locker loot, so it never replays the station's loot rolls.
pub const LOCKER_LOOT_SALT: u64 = 0x10CC_E7ED_5EED_0D05;
/// Depth steps added when a catalog has no locker table and lockers fall back to the
/// station table: the "rarity bump".
pub const LOCKER_DEPTH_BUMP: u32 = 10;

/// How bright (in lumens) a live wire's spark light flashes.
const SPARK_INTENSITY: f32 = 60_000.0;
const SPARK_COLOR: Color = Color::srgb(0.6, 0.8, 1.0);
const SPARK_GLOW: LinearRgba = LinearRgba::rgb(4.0, 6.0, 12.0);
const DEAD_STRIPE_COLOR: Color = Color::srgb(0.18, 0.18, 0.17);
const PATCH_COLOR: Color = Color::srgb(0.45, 0.48, 0.52);
const UNLOCKED_GLOW: LinearRgba = LinearRgba::rgb(0.2, 4.0, 0.8);
/// Thickness (in m) of a breach's patch plate.
const PATCH_THICKNESS: f32 = 0.06;

pub fn plugin(app: &mut App) {
    app.add_observer(label_hazard)
        .add_observer(label_sealed_door)
        .add_observer(electrify_wire)
        .add_observer(cut_through)
        .add_observer(seal_breach)
        .add_systems(Startup, init_materials)
        .add_systems(
            Update,
            (
                flicker_sparks,
                repressurize.run_if(|state: Res<State<RunState>>| state.is_playing()),
            ),
        );
}

/// A hazard the player has dealt with: a wire cut, a locker opened, a breach patched.
/// Tools leave it alone.
#[derive(Component, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Neutralized;

/// What the cutter does to a target, and how long it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CutKind {
    /// A live wire's junction.
    Wire,
    /// A locked locker's lock.
    Lock,
    /// Sealed door `door` (an index into `layout.doors`).
    Door(usize),
}

impl CutKind {
    /// Seconds of cutting to get through.
    pub fn secs(self) -> f32 {
        match self {
            Self::Wire => CUT_WIRE_SECS,
            Self::Lock => CUT_LOCK_SECS,
            Self::Door(_) => CUT_DOOR_SECS,
        }
    }

    /// What is being cut, for the HUD.
    pub fn name(self) -> &'static str {
        match self {
            Self::Wire => "CUTTING WIRE",
            Self::Lock => "CUTTING LOCK",
            Self::Door(_) => "CUTTING DOOR",
        }
    }

    /// What the cutter can do to a hazard, if anything: wires and lockers, while not
    /// [`Neutralized`].
    pub fn of_hazard(hazard: &Hazard, neutralized: bool) -> Option<Self> {
        if neutralized {
            return None;
        }
        match hazard.kind {
            HazardSpawn::LiveWire { .. } => Some(Self::Wire),
            HazardSpawn::LockedLocker { .. } => Some(Self::Lock),
            HazardSpawn::Breach { .. } => None,
        }
    }
}

/// The cutter got through `entity` (a [`Hazard`] or a [`SealedDoor`]): cut the wire, open
/// the locker or the door. Triggered by the cutter ([`tools::cutter`](crate::tools::cutter)).
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CutThrough {
    pub entity: Entity,
}

/// A patch kit sealed breach `entity` (a [`Hazard`]). Triggered by the patch kit
/// ([`tools::patch`](crate::tools::patch)).
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct SealBreach {
    pub entity: Entity,
}

// ---------------------------------------------------------------------------------------
// Labels
// ---------------------------------------------------------------------------------------

/// A hazard's label: what it is, and what deals with it (or that it was dealt with).
pub fn hazard_label(kind: HazardSpawn, neutralized: bool) -> &'static str {
    match (kind, neutralized) {
        (HazardSpawn::Breach { .. }, false) => "HULL BREACH\nSeal it with a patch kit",
        (HazardSpawn::Breach { .. }, true) => "Hull breach (patched)",
        (HazardSpawn::LiveWire { .. }, false) => "LIVE WIRE\nCut the junction with a cutter",
        (HazardSpawn::LiveWire { .. }, true) => "Live wire (cut, safe)",
        (HazardSpawn::LockedLocker { .. }, false) => "LOCKED LOCKER\nCut the lock with a cutter",
        (HazardSpawn::LockedLocker { .. }, true) => "Locker (open)",
    }
}

/// A sealed door's label.
pub const SEALED_DOOR_LABEL: &str = "SEALED DOOR\nCut it open with a cutter";

/// Height (in m) of a hazard's label over its collider's center.
fn label_offset(kind: HazardSpawn) -> f32 {
    match kind {
        HazardSpawn::Breach { .. } => 0.6,
        HazardSpawn::LiveWire { .. } => 1.2,
        HazardSpawn::LockedLocker { .. } => 1.5,
    }
}

/// Labels a new hazard, and gives a live wire its sparks.
fn label_hazard(
    add: On<Add<Hazard>>,
    hazards: Query<&Hazard>,
    materials: Option<Res<HazardMaterials>>,
    mut commands: Commands,
) {
    let Ok(hazard) = hazards.get(add.entity) else {
        return;
    };
    commands.entity(add.entity).insert((
        Lookable,
        FloatingLabel(hazard_label(hazard.kind, false).to_owned()),
        LabelShown(false),
        LabelOffset(label_offset(hazard.kind)),
    ));
    if let (HazardSpawn::LiveWire { .. }, Some(materials)) = (hazard.kind, materials) {
        commands
            .spawn_scene(sparks(&materials))
            .insert(ChildOf(add.entity));
    }
}

fn label_sealed_door(add: On<Add<SealedDoor>>, mut commands: Commands) {
    commands.entity(add.entity).insert((
        Lookable,
        FloatingLabel(SEALED_DOOR_LABEL.to_owned()),
        LabelShown(false),
        LabelOffset(0.6),
    ));
}

/// Makes a live wire's area hurt.
fn electrify_wire(add: On<Add<HazardArea>>, mut commands: Commands) {
    commands.entity(add.entity).insert(WIRE_DAMAGE);
}

// ---------------------------------------------------------------------------------------
// Visuals
// ---------------------------------------------------------------------------------------

/// The materials and meshes of hazard visuals, made at [`Startup`] when the app has
/// assets (not in headless tests, where hazards simply get no visuals).
#[derive(Resource, Clone, Debug)]
pub struct HazardMaterials {
    spark: Handle<StandardMaterial>,
    spark_mesh: Handle<Mesh>,
    /// A 1 m cube, scaled to size (the breach patch).
    cube: Handle<Mesh>,
    dead_stripe: Handle<StandardMaterial>,
    patch: Handle<StandardMaterial>,
    unlocked: Handle<StandardMaterial>,
}

fn init_materials(
    materials: Option<ResMut<Assets<StandardMaterial>>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    mut commands: Commands,
) {
    let (Some(mut materials), Some(mut meshes)) = (materials, meshes) else {
        return;
    };
    commands.insert_resource(HazardMaterials {
        spark: materials.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: SPARK_GLOW,
            ..default()
        }),
        spark_mesh: meshes.add(Cuboid::from_size(Vec3::new(0.08, 0.04, 0.04))),
        cube: meshes.add(Cuboid::from_size(Vec3::ONE)),
        dead_stripe: materials.add(StandardMaterial {
            base_color: DEAD_STRIPE_COLOR,
            perceptual_roughness: 0.9,
            ..default()
        }),
        patch: materials.add(StandardMaterial {
            base_color: PATCH_COLOR,
            metallic: 0.6,
            perceptual_roughness: 0.5,
            ..default()
        }),
        unlocked: materials.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: UNLOCKED_GLOW,
            ..default()
        }),
    });
}

/// A live wire's sparks, a child of its [`Hazard`]: a light and two glowing bits on the
/// junction box, flickered by [`flicker_sparks`].
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct WireSparks;

fn sparks(materials: &HazardMaterials) -> impl Scene {
    let spark = |transform: Transform| {
        let mesh = materials.spark_mesh.clone();
        let material = materials.spark.clone();
        bsn! {
            Mesh3d(mesh)
            MeshMaterial3d::<StandardMaterial>(material)
            transform
        }
    };
    let first =
        spark(Transform::from_xyz(0.12, 0.0, 0.05).with_rotation(Quat::from_rotation_y(0.7)));
    let second =
        spark(Transform::from_xyz(-0.08, 0.03, -0.1).with_rotation(Quat::from_rotation_y(-0.4)));
    bsn! {
        Name("Wire Sparks")
        WireSparks
        PointLight {
            color: SPARK_COLOR,
            intensity: SPARK_INTENSITY,
            range: 5.0,
            shadow_maps_enabled: false,
        }
        // The junction box's top: the hazard's center is mid-height of plate and box.
        Transform { translation: {Vec3::new(0.0, 0.25, 0.0)} }
        Visibility::Inherited
        Children [
            @{first}
            --
            @{second}
        ]
    }
}

/// A cheap hash of `x` to `0..1`, for flicker.
fn noise(x: f32) -> f32 {
    ((x.sin() * 43_758.547).fract()).abs()
}

/// Sparks flash on and off at random, each wire on its own pattern.
fn flicker_sparks(
    time: Res<Time>,
    mut sparks: Query<(Entity, &mut PointLight, &mut Visibility), With<WireSparks>>,
) {
    // 30 Hz steps, so the flicker doesn't depend on the frame rate.
    let step = (time.elapsed_secs() * 30.0).floor();
    for (entity, mut light, mut visibility) in &mut sparks {
        let on = noise(step + entity.index_u32() as f32 * 7.31) > 0.62;
        light.intensity = if on { SPARK_INTENSITY } else { 0.0 };
        visibility.set_if_neq(if on {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

// ---------------------------------------------------------------------------------------
// Cutting through
// ---------------------------------------------------------------------------------------

/// Handles [`CutThrough`]: see the [module docs](self).
fn cut_through(
    cut: On<CutThrough>,
    hazards: Query<(&Hazard, &GlobalTransform, Option<&Children>), Without<Neutralized>>,
    doors: Query<&SealedDoor>,
    parts: Query<(Option<&Name>, Has<HazardArea>, Has<WireSparks>)>,
    run: Res<CurrentRun>,
    uid_salt: Option<Res<LootUidSalt>>,
    station: Res<CurrentStation>,
    env: Res<CurrentStationEnv>,
    settings: Option<Res<StationSettings>>,
    shapes: Option<Res<PropShapes>>,
    catalog: Catalog,
    materials: Option<Res<HazardMaterials>>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    if let Ok(door) = doors.get(cut.entity) {
        info!("Cut open sealed door {}", door.door);
        commands.trigger(OpenSealedDoor { door: door.door });
        notice.show("Door cut open");
        return;
    }
    let Ok((hazard, transform, children)) = hazards.get(cut.entity) else {
        return;
    };
    let children: Vec<Entity> = children.map(|c| c.iter().collect()).unwrap_or_default();
    match hazard.kind {
        HazardSpawn::LiveWire { .. } => {
            for &child in &children {
                let Ok((name, area, sparks)) = parts.get(child) else {
                    continue;
                };
                if area {
                    commands.entity(child).remove::<DamageVolume>();
                } else if sparks {
                    commands.entity(child).despawn();
                } else if name.is_some_and(|name| name.as_str() == Surface::WarningYellow.name())
                    && let Some(materials) = &materials
                {
                    commands
                        .entity(child)
                        .insert(MeshMaterial3d(materials.dead_stripe.clone()));
                }
            }
            notice.show("Wire cut: it's dead now");
        }
        HazardSpawn::LockedLocker { cell } => {
            for &child in &children {
                if let Ok((name, ..)) = parts.get(child)
                    && name.is_some_and(|name| name.as_str() == Surface::LockLight.name())
                    && let Some(materials) = &materials
                {
                    commands
                        .entity(child)
                        .insert(MeshMaterial3d(materials.unlocked.clone()));
                }
            }
            let (Some(layout), Some(plan)) = (station.0.as_ref(), env.0.as_ref()) else {
                return;
            };
            let index = hazard_index(plan, hazard.piece, hazard.kind).unwrap_or(0);
            let depth = layout.rooms.get(hazard.piece).map_or(0, |room| room.depth);
            let uid_salt = uid_salt.map_or(0, |salt| salt.0);
            let items = locker_loot(catalog.get(), run.seed, uid_salt, index, depth);
            let cell_size = settings.map_or(StationSettings::default().cell_size, |s| s.cell_size);
            let floor = cell_floor_center(cell, cell_size);
            let spots = locker_drop_spots(transform.translation(), floor, items.len());
            info!(
                "Opened locker {index} (depth {depth}): {} item stack(s)",
                items.len()
            );
            notice.show(format!("Locker opened: {} item(s) inside", items.len()));
            if let Some(shapes) = shapes {
                for (item, spot) in items.into_iter().zip(spots) {
                    planetes_props::spawn_item(
                        &mut commands,
                        &shapes,
                        catalog.get(),
                        item,
                        Transform::from_translation(spot),
                    )
                    .insert(StationLoot);
                }
            }
        }
        HazardSpawn::Breach { .. } => return,
    }
    commands.entity(cut.entity).insert((
        Neutralized,
        FloatingLabel(hazard_label(hazard.kind, true).to_owned()),
    ));
}

/// Where a locker's `count` items drop: in a row in front of it, half a meter up.
/// `center` is the locker's collider center and `floor` its cell's floor center: the
/// locker stands against a wall, so the cell's middle is "in front".
pub fn locker_drop_spots(center: Vec3, floor: Vec3, count: usize) -> Vec<Vec3> {
    let out = Vec3::new(floor.x - center.x, 0.0, floor.z - center.z);
    let out = out.try_normalize().unwrap_or(Vec3::Z);
    let side = Vec3::new(-out.z, 0.0, out.x);
    let base = Vec3::new(center.x, floor.y + 0.5, center.z) + out * 1.0;
    (0..count)
        .map(|i| base + side * ((i as f32 - (count as f32 - 1.0) * 0.5) * 0.6))
        .collect()
}

/// The index of hazard `kind` of piece `piece` in the plan: hazards counted room by room,
/// in `env.rooms` order. Stable for a station, so it seeds per-hazard rolls.
pub fn hazard_index(env: &StationEnv, piece: usize, kind: HazardSpawn) -> Option<usize> {
    let before: usize = env.rooms.iter().take(piece).map(|r| r.hazards.len()).sum();
    let within = env
        .rooms
        .get(piece)?
        .hazards
        .iter()
        .position(|&h| h == kind)?;
    Some(before + within)
}

/// The loot of locker number `index` (see [`hazard_index`]) of the run with `run_seed`, in
/// a room at `depth`: one roll of [`LOCKER_LOOT_TABLE`], or of the station table
/// [`LOCKER_DEPTH_BUMP`] steps deeper if the catalog has none. The same arguments always
/// give the same items (and uids).
///
/// `uid_salt` is the run's [`LootUidSalt`] (drawn from the profile at deploy, see "Uids" in
/// [`profile`](crate::profile)). It is mixed into the uid stream's seed only, not the loot
/// roll's: a repeated run seed opens the same locker into the same items, but with new
/// uids, so they can't collide with items banked from an earlier run of that seed.
pub fn locker_loot(
    catalog: &ItemCatalog,
    run_seed: u64,
    uid_salt: u64,
    index: usize,
    depth: u32,
) -> Vec<ItemInstance> {
    let seed = run_seed ^ LOCKER_LOOT_SALT ^ (index as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut rng = StdRng::seed_from_u64(seed);
    let mut uids = ItemUidSource::new(seed.rotate_left(23) ^ uid_salt);
    catalog
        .roll_loot(LOCKER_LOOT_TABLE, depth, &mut rng, &mut uids)
        .or_else(|| {
            catalog.roll_loot(
                DEFAULT_LOOT_TABLE,
                depth + LOCKER_DEPTH_BUMP,
                &mut rng,
                &mut uids,
            )
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------------------
// Breaches
// ---------------------------------------------------------------------------------------

/// On a piece's atmosphere volume while a sealed breach re-pressurizes it: seconds since.
#[derive(Component, Default, Clone, Copy, Debug, PartialEq)]
pub struct Repressurizing {
    pub elapsed: f32,
}

/// The air of a piece `elapsed` seconds after its last breach was sealed.
pub fn repressurized_atmosphere(elapsed: f32) -> Atmosphere {
    if elapsed >= REPRESSURIZE_SECS {
        Atmosphere::Pressurized
    } else if elapsed >= THIN_AFTER_SECS {
        Atmosphere::Thin
    } else {
        Atmosphere::Vacuum
    }
}

/// Handles [`SealBreach`]: plates the hole, and starts re-pressurizing its piece if it was
/// its last open breach.
fn seal_breach(
    seal: On<SealBreach>,
    hazards: Query<(Entity, &Hazard, Has<Neutralized>, Option<&ColliderAabb>)>,
    volumes: Query<(Entity, &StationPiece), With<AtmosphereVolume>>,
    materials: Option<Res<HazardMaterials>>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    let Ok((_, hazard, false, aabb)) = hazards.get(seal.entity) else {
        return;
    };
    let HazardSpawn::Breach { facing, .. } = hazard.kind else {
        return;
    };
    commands.entity(seal.entity).insert((
        Neutralized,
        FloatingLabel(hazard_label(hazard.kind, true).to_owned()),
    ));
    if let Some(materials) = materials {
        // A plate over the hole, on the room side of the breach's (thin) collider.
        let normal = facing.offset().as_vec3();
        let size = aabb.map_or(Vec3::new(2.6, 2.8, 2.6), |aabb| aabb.max - aabb.min);
        let size = size * (Vec3::ONE - normal.abs()) + normal.abs() * PATCH_THICKNESS;
        let size = size.max(Vec3::splat(PATCH_THICKNESS));
        let mesh = materials.cube.clone();
        let material = materials.patch.clone();
        let transform = Transform::from_translation(-normal * 0.06).with_scale(size);
        commands
            .spawn_scene(bsn! {
                Name("Breach Patch")
                Mesh3d(mesh)
                MeshMaterial3d::<StandardMaterial>(material)
                transform
            })
            .insert(ChildOf(seal.entity));
    }
    let others_open = hazards.iter().any(|(entity, other, neutralized, _)| {
        entity != seal.entity
            && other.piece == hazard.piece
            && !neutralized
            && matches!(other.kind, HazardSpawn::Breach { .. })
    });
    if others_open {
        notice.show("Breach patched, but another one still vents this room");
        return;
    }
    for (volume, piece) in &volumes {
        if piece.0 == hazard.piece {
            commands.entity(volume).insert(Repressurizing::default());
        }
    }
    info!(
        "Sealed the breach of piece {}: re-pressurizing",
        hazard.piece
    );
    notice.show("Breach sealed: the room is re-pressurizing");
}

/// Steps re-pressurizing volumes through Thin to Pressurized, then lets the hallways their
/// breach flooded seep back to Thin ([`vented_hallways`]).
fn repressurize(
    time: Res<Time>,
    mut volumes: Query<(
        Entity,
        &StationPiece,
        &mut AtmosphereVolume,
        Option<&mut Repressurizing>,
    )>,
    hazards: Query<&Hazard, Without<Neutralized>>,
    station: Res<CurrentStation>,
    env: Res<CurrentStationEnv>,
    mut commands: Commands,
) {
    let dt = time.delta_secs();
    let mut finished = Vec::new();
    for (entity, piece, mut volume, progress) in &mut volumes {
        let Some(mut progress) = progress else {
            continue;
        };
        progress.elapsed += dt;
        let air = repressurized_atmosphere(progress.elapsed).min(volume.0);
        if volume.0 != air {
            volume.0 = air;
        }
        if air == Atmosphere::Pressurized {
            commands.entity(entity).remove::<Repressurizing>();
            finished.push(piece.0);
        }
    }
    let (Some(layout), Some(env)) = (station.0.as_ref(), env.0.as_ref()) else {
        return;
    };
    if finished.is_empty() {
        return;
    }
    let mut atmospheres = vec![Atmosphere::Vacuum; layout.rooms.len()];
    for (_, piece, volume, _) in &volumes {
        if let Some(air) = atmospheres.get_mut(piece.0) {
            *air = volume.0;
        }
    }
    let mut breached = vec![false; layout.rooms.len()];
    for hazard in &hazards {
        if matches!(hazard.kind, HazardSpawn::Breach { .. })
            && let Some(open) = breached.get_mut(hazard.piece)
        {
            *open = true;
        }
    }
    for piece in finished {
        let thin = vented_hallways(layout, env, &atmospheres, &breached, piece);
        for (_, other, mut volume, _) in &mut volumes {
            if thin.contains(&other.0) && volume.0 == Atmosphere::Vacuum {
                volume.0 = Atmosphere::Thin;
            }
        }
    }
}

/// The hallways that seep back to Thin once breached piece `piece` is sealed and
/// pressurized: see "Air after a breach is sealed" in the [module docs](self).
///
/// `atmospheres[i]` is piece `i`'s current air and `breached[i]` whether it still has an
/// open breach; doors are open per `env.doors`. Returns the hallway pieces, sorted, or
/// nothing when an open breach still feeds them.
pub fn vented_hallways(
    layout: &StationLayout,
    env: &StationEnv,
    atmospheres: &[Atmosphere],
    breached: &[bool],
    piece: usize,
) -> Vec<usize> {
    let n = layout.rooms.len();
    let mut adjacency = vec![Vec::new(); n];
    for (d, door) in layout.doors.iter().enumerate() {
        if env.doors.get(d) != Some(&DoorEnv::Open) {
            continue;
        }
        if let DoorState::Open {
            a: RoomRef::Room(a),
            b: RoomRef::Room(b),
        } = door.state
            && a < n
            && b < n
        {
            adjacency[a].push(b);
            adjacency[b].push(a);
        }
    }
    let is_vacuum_hallway = |i: usize| {
        layout.rooms[i].kind == RoomKind::Hallway && atmospheres.get(i) == Some(&Atmosphere::Vacuum)
    };
    let mut seen = vec![false; n];
    let mut hallways = Vec::new();
    let mut stack: Vec<usize> = adjacency
        .get(piece)
        .into_iter()
        .flatten()
        .copied()
        .filter(|&i| is_vacuum_hallway(i))
        .collect();
    while let Some(i) = stack.pop() {
        if std::mem::replace(&mut seen[i], true) {
            continue;
        }
        hallways.push(i);
        stack.extend(
            adjacency[i]
                .iter()
                .copied()
                .filter(|&j| is_vacuum_hallway(j)),
        );
    }
    // Still fed by another breach: a breached hallway, or a breached room next to one.
    let fed = hallways.iter().any(|&h| {
        breached.get(h) == Some(&true)
            || adjacency[h]
                .iter()
                .any(|&j| j != piece && breached.get(j) == Some(&true))
    });
    if fed {
        return Vec::new();
    }
    hallways.sort_unstable();
    hallways
}
