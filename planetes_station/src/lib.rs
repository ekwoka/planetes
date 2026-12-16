//! # Planetes Station
//!
//! A landing pad floating in space, and the gray-box space station its button generates
//! from a [`planetes_station_gen`] layout.
//!
//! On [`Startup`] only the landing pad exists ([`pad`]): a platform the player spawns on, a
//! [`GenerateButton`] on a pedestal near its middle, and the station's entrance door frame
//! (sealed by an [`EntranceSeal`] panel) at its front edge, in front of the player. Railings
//! ([`pad_railings`]) run along the pad's other edges and either side of the door frame, so
//! the door is the only way off the pad (falling off anyway is handled by [`fall_reset`]).
//! Pressing the button ([`Interact`](planetes_character::Interact) while looking at it from
//! within [`BUTTON_REACH`]) triggers [`RegenerateStation`], which:
//!
//! 1. despawns the previous [`StationRoot`] (and with it all of its geometry and lights),
//!    every [`StationLoot`] prop, and the entrance seal;
//! 2. calls [`planetes_station_gen::generate`] with [`StationSettings`] and the
//!    [`StationCatalog`] (the `station/default.rooms.ron` asset, or the embedded default
//!    until it has loaded);
//! 3. builds gray-box geometry for the layout ([`station_geometry`]) under a new
//!    [`StationRoot`] ([`spawn_station`]), and spawns loot at its
//!    [`LootSpawn`](planetes_station_gen::LootSpawn)s ([`plan_loot`]): items rolled from the
//!    [`StationItems`] catalog's station loot table (the `items/default.items.ron` asset,
//!    or the embedded default until it has loaded), each a prop carrying its
//!    `WorldItem`;
//! 4. plans the station's environment ([`planetes_station_env::plan_env`] with
//!    [`StationEnvSettings`] and the layout's seed) into [`CurrentStationEnv`], tints the
//!    room lights by atmosphere, and spawns per-piece [`AtmosphereVolume`](planetes_vitals::AtmosphereVolume)
//!    sensors, welded [`SealedDoor`] panels and [`Hazard`] markers ([`environment`]).
//!
//! Both catalogs are read when the station is generated, so an edited (hot reloaded) RON
//! file takes effect on the next press of the button.
//!
//! For screenshots (and quick testing) the station can also be generated at startup, without
//! the button: [`StationSettings::generate_on_start`], switched on by a `planetes_capture`
//! run, a fixed `PLANETES_SEED` (which also becomes the generator seed) or
//! `PLANETES_GENERATE=1`. Capture shots are held until that station and its loot have
//! settled. See [`capture`], which also has the `PLANETES_NO_CEILINGS=1` debug switch.
//!
//! # Modules
//!
//! - [`geometry`]: the pure geometry of a layout and of the landing pad (grid, walls,
//!   doorways, railings, spawn point), with the tests that keep pieces from overlapping.
//! - [`render`]: spawning that geometry as colliders, meshes and lights.
//! - [`pad`]: the landing pad, its button and the entrance seal.
//! - [`loot`]: seeded item loot from the catalog's loot tables, and where it lands.
//! - [`environment`]: the planned environment made visible: atmosphere volumes and light
//!   tints, sealed doors and hazard markers, and the hooks a game uses to change them.
//! - [`fall_reset`]: catches the player and props falling into space.
//! - [`capture`]: capture seed, generating at startup, holding capture shots until the
//!   station has settled, and floating labels in posed capture shots.
//!
//! [`plugin`] adds all of it (and `planetes_items`' `ItemsPlugin`, if missing). It needs
//! `planetes_props`'s plugin (labels, props) and `planetes_character`'s (the `Interact`
//! action), and spawns no player: use [`spawn_player`] (a [`Startup`] system) for the
//! standard rig on the pad.
//!
//! # Held loot
//!
//! Loot props are ordinary dynamic bodies tagged [`StationLoot`], not children of the
//! station. Regenerating despawns them, including one the player is holding: avian_pickup's
//! `Holding`/`HeldBy` is a plain relationship (not `linked_spawn`), so despawning the held
//! prop just removes `Holding` from the camera, and every observer of that removal already
//! handles a despawned prop (no drop cooldown in `planetes_props::pickup_target`, no release
//! grace in `planetes_props::hold`, jumping re-enabled by `planetes_character`). The
//! player's hands are simply empty afterwards.

pub mod capture;
pub mod environment;
pub mod fall_reset;
pub mod geometry;
pub mod loot;
pub mod pad;
pub mod render;

use std::collections::HashSet;

use avian3d::prelude::Collider;
use bevy::prelude::*;
use planetes_items::{ItemCatalog, ItemsPlugin};
use planetes_props::PropShapes;
use planetes_station_env::{Atmosphere, plan_env};
use planetes_station_gen::{
    Entrance, Facing, GenSettings, RoomCatalog, StationGenPlugin, StationLayout,
};

pub use environment::{
    CurrentStationEnv, Hazard, HazardArea, OpenSealedDoor, RoomLightBase, SealedDoor,
    StationEnvSettings, StationPiece, atmosphere_light, spawn_station_env, tint_room_lights,
    trigger_layers,
};
pub use geometry::{
    Block, DoorKind, FaceAxis, FaceKey, PadLayout, RoomLight, StationGeometry, Surface,
    dedupe_doors, door_frame_blocks, door_lookup, door_opening, door_panel_block, frame_rects,
    pad_layout, pad_railings, player_spawn, railing_parts, station_geometry, unsupported_reason,
    unsupported_room_defs, wall_rects, yaw_toward,
};
pub use loot::{
    DECOR_LOOT, Loot, LootPick, STATION_LOOT_TABLE, plan_loot, plan_loot_with_uid_salt,
};
pub use pad::{BUTTON_LABEL, BUTTON_REACH, ButtonTarget, EntranceSeal, GenerateButton};
pub use render::{BlockMeshes, StationMaterials, spawn_station};

/// Path (under `assets/`) of the room catalog the station is generated from.
pub const CATALOG_PATH: &str = "station/default.rooms.ron";

/// Path (under `assets/`) of the item catalog station loot is rolled from.
pub const ITEM_CATALOG_PATH: &str = "items/default.items.ron";

/// Color the sandbox and games clear the screen to: space, nearly black, so the station's
/// own lights do the work.
pub const SPACE_COLOR: Color = Color::srgb(0.004, 0.005, 0.012);

/// Adds the station: [`StationSettings`], [`StationCatalog`] and [`StationItems`] (and
/// `StationGenPlugin` and `ItemsPlugin`, if missing), the landing pad at [`Startup`], its
/// button, [`RegenerateStation`] and the fall reset. See the [crate docs](crate).
pub fn plugin(app: &mut App) {
    if !app.is_plugin_added::<StationGenPlugin>() {
        app.add_plugins(StationGenPlugin);
    }
    if !app.is_plugin_added::<ItemsPlugin>() {
        app.add_plugins(ItemsPlugin);
    }
    app.add_plugins(fall_reset::plugin);
    app.init_resource::<StationSettings>()
        .init_resource::<StationCatalog>()
        .init_resource::<StationItems>()
        .init_resource::<StationMaterials>()
        .init_resource::<BlockMeshes>()
        .init_resource::<CurrentStation>()
        .add_systems(Startup, pad::spawn_landing_pad)
        .add_observer(regenerate_station);
    app.add_plugins((pad::plugin, capture::plugin, environment::plugin));
}

/// System sets of the station module, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StationSystems {
    /// Updates [`ButtonTarget`]. Readers should run after this set.
    TargetButton,
}

/// Everything that shapes the station, in one place.
#[derive(Resource, Clone, Debug)]
pub struct StationSettings {
    /// Knobs for [`planetes_station_gen::generate`]. With `seed: None` every press builds a
    /// new random station; with `Some(seed)` every press rebuilds the same one.
    pub generator: GenSettings,
    /// Size (in m) of one grid cell: x and z across, y floor to floor.
    ///
    /// Bigger than a "human" 4 x 3.5 x 4 m because ahoy's player capsule is 2 m wide and
    /// 4 m tall. The interior height of a room is `cell_size.y - 2 * SLAB_THICKNESS`.
    pub cell_size: Vec3,
    /// Size (in m) of a door opening: width, height. Must fit inside a hallway
    /// ([`Self::hallway_size`]) with its frame, and clear the player's capsule.
    pub door_size: Vec2,
    /// Interior size (in m) of a hallway's corridor: width, height. Hallways are drawn this
    /// narrow and low inside their cells; at most a cell wide (minus walls) and a cell high.
    pub hallway_size: Vec2,
    /// The station's first doorway. Its cell is the front cell of the landing pad, and its
    /// face is where the pad's door frame stands.
    ///
    /// The player spawns facing it ([`player_spawn`]), whichever way it faces.
    pub entrance: Entrance,
    /// Generate a station at startup, without the button being pressed: once the room and
    /// item catalogs have loaded, [`RegenerateStation`] is triggered, and capture shots are
    /// held until its loot has settled. Default `false`; switched on for capture runs, a
    /// fixed `PLANETES_SEED` or `PLANETES_GENERATE=1` (see [`capture`]).
    pub generate_on_start: bool,
    /// Debug: draw no ceiling slabs (their colliders stay), so an overhead camera sees into
    /// the rooms. Default `false`; `PLANETES_NO_CEILINGS=1` switches it on (see [`capture`]).
    /// Read when a station is generated.
    pub hide_ceilings: bool,
}

impl Default for StationSettings {
    fn default() -> Self {
        Self {
            generator: GenSettings::default(),
            cell_size: Vec3::new(5.0, 5.5, 5.0),
            door_size: Vec2::new(2.6, 4.4),
            hallway_size: Vec2::new(3.2, 4.7),
            entrance: Entrance {
                cell: IVec3::ZERO,
                facing: Facing::NegZ,
            },
            generate_on_start: false,
            hide_ceilings: false,
        }
    }
}

/// The room catalog the station is generated from.
///
/// [`CATALOG_PATH`] is loaded through the asset server (so editing the RON file hot reloads
/// it in dev builds); until it has loaded, or if it fails to, the catalog embedded in
/// `planetes_station_gen` is used.
#[derive(Resource, Clone, Debug)]
pub struct StationCatalog {
    /// The catalog asset loaded from [`CATALOG_PATH`].
    pub handle: Handle<RoomCatalog>,
    /// [`RoomCatalog::default_catalog`], used while `handle` isn't loaded.
    pub fallback: RoomCatalog,
}

impl FromWorld for StationCatalog {
    fn from_world(world: &mut World) -> Self {
        Self {
            handle: world.resource::<AssetServer>().load(CATALOG_PATH),
            fallback: RoomCatalog::default_catalog(),
        }
    }
}

impl StationCatalog {
    /// The loaded catalog asset, or the embedded fallback.
    pub fn get<'a>(&'a self, assets: &'a Assets<RoomCatalog>) -> &'a RoomCatalog {
        assets.get(&self.handle).unwrap_or(&self.fallback)
    }
}

/// The item catalog station loot is rolled from ([`plan_loot`]).
///
/// Works like [`StationCatalog`]: [`ITEM_CATALOG_PATH`] is loaded through the asset server
/// (so editing the RON file hot reloads it in dev builds, taking effect at the next
/// [`RegenerateStation`]); until it has loaded, or if it fails to, the catalog embedded in
/// `planetes_items` is used.
#[derive(Resource, Clone, Debug)]
pub struct StationItems {
    /// The catalog asset loaded from [`ITEM_CATALOG_PATH`].
    pub handle: Handle<ItemCatalog>,
    /// [`ItemCatalog::default_catalog`], used while `handle` isn't loaded.
    pub fallback: ItemCatalog,
}

impl FromWorld for StationItems {
    fn from_world(world: &mut World) -> Self {
        Self {
            handle: world.resource::<AssetServer>().load(ITEM_CATALOG_PATH),
            fallback: ItemCatalog::default_catalog(),
        }
    }
}

impl StationItems {
    /// The loaded catalog asset, or the embedded fallback.
    pub fn get<'a>(&'a self, assets: &'a Assets<ItemCatalog>) -> &'a ItemCatalog {
        assets.get(&self.handle).unwrap_or(&self.fallback)
    }
}

/// Triggered to replace the current station (if any) with a freshly generated one.
#[derive(Event, Debug, Clone, Copy)]
pub struct RegenerateStation;

/// Root of the generated station: one static body whose children are its colliders and
/// meshes, plus its lights. Despawning it removes the whole station (but not its loot).
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct StationRoot;

/// Marker for props spawned as station loot. They are independent dynamic bodies,
/// despawned by this marker when the station is regenerated.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct StationLoot;

/// Mixed into the uid seed of the station's loot at every [`RegenerateStation`] (see
/// [`plan_loot_with_uid_salt`]); 0 (the default, or no resource) keeps the uids a pure
/// function of the layout seed.
///
/// A game that keeps items between runs and may replay a seed sets this to something that
/// differs per run (DERELICT draws it from its profile), so loot uids never repeat.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct LootUidSalt(pub u64);

/// The layout of the current station, or `None` until the first one is generated. Set by
/// [`RegenerateStation`] every time it builds a station, so readers can rebuild on change.
#[derive(Resource, Debug, Default, Clone)]
pub struct CurrentStation(pub Option<StationLayout>);

/// Spawns the player ([`planetes_props::player_rig`]) on the landing pad, facing the
/// station's entrance ([`player_spawn`]). Add it to [`Startup`].
pub fn spawn_player(settings: Res<StationSettings>, mut commands: Commands) {
    commands.spawn_scene(planetes_props::player_rig(player_spawn(&settings)));
}

/// A dim, shadowless directional light for the space around the station: starlight, so
/// the outside of the station and the pad aren't pitch black.
pub fn starlight() -> impl Scene {
    bsn! {
        DirectionalLight {
            color: Color::srgb(0.65, 0.75, 0.90),
            illuminance: 800.0,
            shadow_maps_enabled: false,
        }
        Transform::from_rotation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_3,))
    }
}

/// Despawns everything a previous [`RegenerateStation`] built (and the [`EntranceSeal`]),
/// generates a new layout, and spawns its geometry and loot. See the [crate docs](crate).
fn regenerate_station(
    _regenerate: On<RegenerateStation>,
    settings: Res<StationSettings>,
    catalog: Res<StationCatalog>,
    catalogs: Res<Assets<RoomCatalog>>,
    items: Res<StationItems>,
    item_catalogs: Res<Assets<ItemCatalog>>,
    shapes: Res<PropShapes>,
    env_settings: Res<StationEnvSettings>,
    uid_salt: Option<Res<LootUidSalt>>,
    materials: Res<StationMaterials>,
    mut block_meshes: ResMut<BlockMeshes>,
    mut meshes: ResMut<Assets<Mesh>>,
    old: Query<Entity, Or<(With<StationRoot>, With<StationLoot>, With<EntranceSeal>)>>,
    mut current: ResMut<CurrentStation>,
    mut current_env: ResMut<CurrentStationEnv>,
    // `(def name, reason)`s already warned about, so each is warned about once.
    mut warned: Local<HashSet<(String, &'static str)>>,
    mut commands: Commands,
) {
    // Held loot too: see "Held loot" in the crate docs.
    for entity in &old {
        commands.entity(entity).despawn();
    }

    let catalog = catalog.get(&catalogs);
    let layout = planetes_station_gen::generate(catalog, &settings.generator, settings.entrance);
    for (name, reason) in unsupported_room_defs(catalog, &layout) {
        if warned.insert((name.to_owned(), reason)) {
            warn!("Room def \"{name}\" isn't fully supported by the gray-box renderer: {reason}");
        }
    }
    info!(
        "Generated station: seed {}, {} rooms, {} doorways, {} loot spots",
        layout.seed,
        layout.rooms.len(),
        layout.doors.len(),
        layout.loot.len()
    );
    let pad = pad_layout(&settings);
    let overlapping = layout
        .rooms
        .iter()
        .filter(|room| pad.cells.iter().any(|&cell| room.contains(cell)))
        .count();
    if overlapping > 0 {
        warn!("{overlapping} station rooms overlap the landing pad");
    }

    let mut geometry = station_geometry(&layout, &settings);
    // Debug (`hide_ceilings`): the ceilings keep their colliders but get no mesh.
    let hidden_ceilings: Vec<Block> = if settings.hide_ceilings {
        let (ceilings, rest) = geometry
            .blocks
            .into_iter()
            .partition(|block| block.surface == Surface::Ceiling);
        geometry.blocks = rest;
        ceilings
    } else {
        Vec::new()
    };
    // The layout's seed ties the environment to the station; `plan_env` salts it.
    let env = plan_env(&layout, catalog, &env_settings.0, layout.seed);
    info!(
        "Station environment: {} pressurized / {} thin / {} vacuum pieces, {} hazards, {} sealed doors",
        env.atmosphere_count(Atmosphere::Pressurized),
        env.atmosphere_count(Atmosphere::Thin),
        env.atmosphere_count(Atmosphere::Vacuum),
        env.hazard_count(),
        env.sealed_count()
    );
    let root = spawn_station(
        &mut commands,
        &geometry,
        Some(&env),
        &materials,
        &mut block_meshes,
        &mut meshes,
    );
    spawn_station_env(
        &mut commands,
        root,
        &layout,
        &env,
        &settings,
        &materials,
        &mut block_meshes,
        &mut meshes,
    );
    commands.entity(root).with_children(|parent| {
        for ceiling in hidden_ceilings {
            let size = ceiling.size();
            parent.spawn((
                Name::new("Ceiling (hidden)"),
                Collider::cuboid(size.x, size.y, size.z),
                Transform::from_translation(ceiling.center()),
            ));
        }
    });

    let items = items.get(&item_catalogs);
    let uid_salt = uid_salt.map_or(0, |salt| salt.0);
    for pick in plan_loot_with_uid_salt(&layout, &settings, &shapes, items, uid_salt) {
        match pick.loot {
            Loot::Item(item) => {
                planetes_props::spawn_item(&mut commands, &shapes, items, item, pick.transform)
                    .insert(StationLoot);
            }
            Loot::Decor(key) => {
                if let Some(mut decor) =
                    planetes_props::spawn_prop(&mut commands, &shapes, &key, pick.transform)
                {
                    decor.insert(StationLoot);
                }
            }
        }
    }
    current.0 = Some(layout);
    current_env.0 = Some(env);
}
