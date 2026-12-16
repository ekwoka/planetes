//! The station's environment ([`planetes_station_env`]) made visible and physical: what is
//! wrong with each room, built alongside the gray-box geometry.
//!
//! On [`RegenerateStation`](crate::RegenerateStation), after the layout is generated,
//! [`plan_env`](planetes_station_env::plan_env) runs with [`StationEnvSettings`] and the
//! layout's seed (it salts it with its own `ENV_SEED_SALT`, so its rolls never replay the
//! layout's or the loot's), and the result is stored in [`CurrentStationEnv`]: games read
//! hazards, sealed doors and bonus rooms (`RoomEnv::sealed_off`) from there. Then
//! [`spawn_station_env`] adds, under the [`StationRoot`](crate::StationRoot):
//!
//! - **Atmosphere volumes**: one [`AtmosphereVolume`] sensor per placed piece (room or
//!   hallway), tagged [`StationPiece`] with the piece's index into `layout.rooms` (and
//!   `env.rooms`). See [`piece_volume`] for what they cover.
//! - **Sealed doors**: a welded panel in every [`DoorEnv::Sealed`] doorway, tagged
//!   [`SealedDoor`] with the door's index into `layout.doors` (and `env.doors`), with a
//!   solid collider. [`OpenSealedDoor`] opens one.
//! - **Hazard markers**: a placeholder for every [`HazardSpawn`], tagged [`Hazard`], with a
//!   solid collider (so tools can aim at it) and, for live wires, a [`HazardArea`] sensor.
//!   Markers only: they do no damage. See [Game hooks](#game-hooks).
//!
//! The rooms' lights and the lamp panels they hang under (spawned with the geometry, see
//! [`spawn_station`](crate::render::spawn_station)) are tagged [`StationPiece`] too and
//! tinted by their piece's atmosphere ([`atmosphere_light`]), so the air is never hidden
//! information: white is breathable, amber thin, dim red vacuum. The light colors the
//! room; the unlit lamp shows the color plainly even where the light's tint is subtle
//! (on the blue-gray hallway walls, or from far away). [`tint_room_lights`] re-tints both
//! whenever a volume's [`AtmosphereVolume`] changes.
//!
//! Doorways get no marker of their own: from a doorway, the lamp of the piece beyond is
//! in view, which is the same information.
//!
//! # Volumes and collision layers
//!
//! Every sensor here (atmosphere volumes, live wire areas) is on
//! `CollisionLayers::new(SENSOR_LAYER, PLAYER_LAYER)` ([`trigger_layers`]): it overlaps the
//! player's collider (on `PLAYER_LAYER`, colliding with every layer) and nothing else, so
//! loot tumbling through rooms makes no contact pairs. Sensors never block movement (avian's
//! move-and-slide and ahoy skip them), but avian's ray casts do hit them: anything aiming
//! into the station must leave `SENSOR_LAYER` out, as
//! `planetes_props::pickup::pickup_query_filter` (used by the pickup actor, the generate
//! button and `planetes_equipment`) does. The solid markers (sealed panels, hazards) stay
//! on the default layer, so those rays hit them.
//!
//! **The landing pad has no volume**: outside the station is vacuum, which is what
//! `planetes_vitals` assumes wherever no volume reaches. A ship docked at the pad brings
//! its own pressurized volume (the game's job, `derelict`'s ship).
//!
//! # Changing the environment at runtime
//!
//! The volumes are the hook: set a volume's `AtmosphereVolume` (find it by its
//! [`StationPiece`]) and `planetes_vitals` follows on its next step, and
//! [`tint_room_lights`] re-tints that piece's light. [`CurrentStationEnv`] is the plan and is
//! not kept in sync with atmosphere changes; only [`OpenSealedDoor`] updates it.
//!
//! # Game hooks
//!
//! These markers are data for the game (`derelict`, D5) to wire up:
//! - **Live wire**: add `planetes_vitals::DamageVolume` to its [`HazardArea`] child (already
//!   a sensor on the right layers, sized to the danger zone). Cutting its junction (the
//!   [`Hazard`] entity) despawns the hazard, area and all.
//! - **Breach**: vents its room (the plan already made it Vacuum). A patch kit aimed at the
//!   [`Hazard`] despawns it and steps the room's volume back to Pressurized (through Thin,
//!   on a timer, if it wants a gradual re-pressurization).
//! - **Locked locker**: the cutter opens it (despawn, or swap in an open locker) and spawns
//!   its loot.
//! - **Sealed door**: the cutter triggers [`OpenSealedDoor`].
//!
//! Every hazard collider is the [`Hazard`] entity itself, so a ray hit's entity is the
//! hazard (the decorative parts are child meshes without colliders).

use std::collections::HashMap;

use avian3d::prelude::*;
use bevy::prelude::*;
use planetes_character::{PLAYER_LAYER, SENSOR_LAYER};
use planetes_station_env::{Atmosphere, DoorEnv, EnvSettings, HazardSpawn, StationEnv};
use planetes_station_gen::{
    Facing, PlacedRoom, RoomKind, StationLayout, cell_floor_center, cell_min,
};
use planetes_vitals::AtmosphereVolume;

use crate::geometry::{
    Block, DoorKind, FACINGS, FaceKey, PANEL_THICKNESS, SLAB_THICKNESS, Surface, WALL_THICKNESS,
    dedupe_doors, door_lookup, face_block, half_along, hallway_height, normal, panel_block,
    tangent,
};
use crate::render::{BlockMeshes, StationMaterials};
use crate::{CurrentStation, StationSettings};

/// Registers [`StationEnvSettings`], [`CurrentStationEnv`], [`OpenSealedDoor`] and the
/// light tint. Added by the [crate plugin](crate::plugin).
pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<StationEnvSettings>()
        .init_resource::<CurrentStationEnv>()
        .add_observer(open_sealed_door)
        .add_systems(Update, tint_room_lights);
}

/// The knobs of [`plan_env`](planetes_station_env::plan_env) for the station's environment.
/// Read when a station is generated.
#[derive(Resource, Clone, Debug, Default)]
pub struct StationEnvSettings(pub EnvSettings);

/// The environment of the current station, parallel to [`CurrentStation`]'s layout
/// (`rooms[i]` is `layout.rooms[i]`, `doors[i]` is `layout.doors[i]`), or `None` until the
/// first one is generated. Set by every [`RegenerateStation`](crate::RegenerateStation).
///
/// It is the *plan*: hazards, sealed doors and bonus rooms as generated, with only
/// [`OpenSealedDoor`] keeping it up to date. The live atmosphere is on the volumes (see the
/// [module docs](self#changing-the-environment-at-runtime)).
#[derive(Resource, Debug, Default, Clone)]
pub struct CurrentStationEnv(pub Option<StationEnv>);

/// Which placed piece (index into `layout.rooms` and `env.rooms`) an entity belongs to: on
/// every piece's atmosphere volume, room light and lamp panel.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StationPiece(pub usize);

/// A room light's intensity before any atmosphere tint, so re-tinting never compounds.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub struct RoomLightBase {
    pub intensity: f32,
}

/// A room's lamp panel ([`RoomLight::lamp`](crate::geometry::RoomLight::lamp)), whose
/// material [`tint_room_lights`] swaps for its piece's atmosphere
/// ([`StationMaterials::lamp`]).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoomLamp;

/// A welded-shut doorway's panel: `door` indexes `layout.doors` and `env.doors`. The entity
/// is the panel's collider; its children are the panel's meshes. Despawned by
/// [`OpenSealedDoor`].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SealedDoor {
    pub door: usize,
}

/// A hazard marker: `kind` is the planned hazard in piece `piece` (an index into
/// `layout.rooms`). The entity is the hazard's solid collider; its children are its meshes
/// and, for live wires, its [`HazardArea`]. See the [module docs](self#game-hooks).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Hazard {
    pub piece: usize,
    pub kind: HazardSpawn,
}

/// The sensor around a hazard where it hurts (a live wire's), a child of its [`Hazard`].
/// Has no effect by itself: the game adds `planetes_vitals::DamageVolume` to it.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HazardArea;

/// Opens sealed door `door` (an index into `layout.doors`): despawns its [`SealedDoor`]
/// panel, sets `env.doors[door]` to [`DoorEnv::Open`] in [`CurrentStationEnv`], and clears
/// `sealed_off` on every room now reachable from the entrance.
///
/// Does nothing for a door that isn't sealed. Atmosphere does **not** re-propagate: the
/// rooms on either side keep their volumes' atmospheres. A game that wants a vented room
/// to drain its newly opened neighbour sets the volumes itself.
#[derive(Event, Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenSealedDoor {
    pub door: usize,
}

/// The collision layers of the station's trigger volumes: on `SENSOR_LAYER`, overlapping
/// only the player. See the [module docs](self#volumes-and-collision-layers).
pub fn trigger_layers() -> CollisionLayers {
    CollisionLayers::new(SENSOR_LAYER, PLAYER_LAYER)
}

// ---------------------------------------------------------------------------------------
// Light tint (pure)
// ---------------------------------------------------------------------------------------

/// The light of a room with `atmosphere`: its color, and a factor on its intensity.
///
/// - Pressurized: neutral white at full strength, the station's normal light.
/// - Thin: amber, a little dimmer: a warning.
/// - Vacuum: dim red emergency lighting.
pub fn atmosphere_light(atmosphere: Atmosphere) -> (Color, f32) {
    match atmosphere {
        Atmosphere::Pressurized => (Color::WHITE, 1.0),
        Atmosphere::Thin => (Color::srgb(1.0, 0.55, 0.1), 0.9),
        Atmosphere::Vacuum => (Color::srgb(1.0, 0.08, 0.04), 0.6),
    }
}

/// `light` as a room light of base intensity `base` in `atmosphere`.
pub fn tint_light(light: &mut PointLight, base: f32, atmosphere: Atmosphere) {
    let (color, scale) = atmosphere_light(atmosphere);
    light.color = color;
    light.intensity = base * scale;
}

// ---------------------------------------------------------------------------------------
// Volumes (pure)
// ---------------------------------------------------------------------------------------

/// The box (`min`, `max`) the atmosphere volume of `room` covers.
///
/// - A **room** covers its whole footprint out to its cell faces (walls included) and from
///   its floor to the underside of its ceiling.
/// - A **hallway** covers its corridor ([`StationSettings::hallway_size`], inset in its
///   cells) from floor to corridor ceiling, out to the cell face on every side the corridor
///   continues through (a doorway, or the next cell of a multi-cell hallway): the bounding
///   box of the corridor, which for a junction cell is most of the cell.
///
/// Neighbouring pieces' volumes meet on the shared face plane of every doorway, so a
/// player standing in a doorway (a 2 m wide capsule) overlaps both and breathes the better
/// one (`planetes_vitals`' rule).
///
/// `doors` is [`door_lookup`] of the layout's doorways.
pub fn piece_volume(
    room: &PlacedRoom,
    doors: &HashMap<FaceKey, DoorKind>,
    settings: &StationSettings,
) -> (Vec3, Vec3) {
    let cell_size = settings.cell_size;
    let min = cell_min(room.origin, cell_size);
    let max = cell_min(room.end(), cell_size);
    match room.kind {
        RoomKind::Room => (min, Vec3::new(max.x, max.y - 2.0 * SLAB_THICKNESS, max.z)),
        RoomKind::Hallway => {
            let inner = settings.hallway_size.x * 0.5;
            let height = hallway_height(room, settings);
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for cell in room.cells().filter(|cell| cell.y == room.origin.y) {
                let base = cell_floor_center(cell, cell_size);
                lo = lo.min(base - Vec3::new(inner, 0.0, inner));
                hi = hi.max(base + Vec3::new(inner, height, inner));
                for facing in FACINGS {
                    let connected = room.contains(cell + facing.offset())
                        || doors.contains_key(&FaceKey::new(cell, facing));
                    if connected {
                        let n = normal(facing);
                        let edge = base + n * half_along(n, cell_size);
                        lo = lo.min(edge);
                        hi = hi.max(edge);
                    }
                }
            }
            (lo, hi)
        }
    }
}

/// [`piece_volume`] of every piece of `layout`, in `layout.rooms` order.
pub fn piece_volumes(layout: &StationLayout, settings: &StationSettings) -> Vec<(Vec3, Vec3)> {
    let doors = door_lookup(&dedupe_doors(&layout.doors));
    layout
        .rooms
        .iter()
        .map(|room| piece_volume(room, &doors, settings))
        .collect()
}

// ---------------------------------------------------------------------------------------
// Sealed doors (pure)
// ---------------------------------------------------------------------------------------

/// Height (in m) of each weld seam across a sealed door.
const SEAM_HEIGHT: f32 = 0.16;
/// How far (in m) a weld seam stands out of the sealed panel on each side.
const SEAM_PROTRUSION: f32 = 0.03;
/// Where the weld seams cross a sealed door, as fractions of the door's height.
const SEAMS: [f32; 3] = [0.2, 0.5, 0.8];

/// The pieces of a sealed door's panel.
#[derive(Clone, Debug, PartialEq)]
pub struct SealedPanel {
    /// Index into `layout.doors` (and `env.doors`).
    pub door: usize,
    /// The whole doorway's panel: the collider, the same box as a capped door's panel.
    pub panel: Block,
    /// What is drawn: the panel cut into slices ([`Surface::SealedDoor`]) between glowing
    /// weld seams ([`Surface::WeldSeam`]) that stand out of it on both sides. No two
    /// overlap.
    pub parts: Vec<Block>,
}

/// The welded panel of every [`DoorEnv::Sealed`] doorway of `layout`, one per sealed face
/// (a face listed twice gets one panel, for the first door listing it).
///
/// The panel fills the door opening inside its frame like a capped door's panel. Sealed
/// doors are always between two station pieces past the safe zone, never on the landing
/// pad, so there is nothing to clip.
pub fn sealed_panels(
    layout: &StationLayout,
    env: &StationEnv,
    settings: &StationSettings,
) -> Vec<SealedPanel> {
    let mut seen = std::collections::HashSet::new();
    let mut panels = Vec::new();
    for (index, door) in layout.doors.iter().enumerate() {
        if env.doors.get(index) != Some(&DoorEnv::Sealed)
            || !seen.insert(FaceKey::new(door.cell, door.facing))
        {
            continue;
        }
        let half = PANEL_THICKNESS * 0.5;
        let mut panel = panel_block(door.cell, door.facing, settings, (-half, half));
        panel.surface = Surface::SealedDoor;
        panels.push(SealedPanel {
            door: index,
            panel,
            parts: sealed_panel_parts(panel, door.facing),
        });
    }
    panels
}

/// Cuts `panel` (in a doorway on face `facing`) into slices between [`SEAMS`].
fn sealed_panel_parts(panel: Block, facing: Facing) -> Vec<Block> {
    let n = normal(facing).abs();
    let height = panel.size().y;
    let mut parts = Vec::new();
    let mut bottom = panel.min.y;
    for fraction in SEAMS {
        let seam_bottom = panel.min.y + height * fraction - SEAM_HEIGHT * 0.5;
        let seam_top = seam_bottom + SEAM_HEIGHT;
        parts.push(Block {
            min: Vec3::new(panel.min.x, bottom, panel.min.z),
            max: Vec3::new(panel.max.x, seam_bottom, panel.max.z),
            surface: Surface::SealedDoor,
        });
        parts.push(Block {
            min: Vec3::new(panel.min.x, seam_bottom, panel.min.z) - n * SEAM_PROTRUSION,
            max: Vec3::new(panel.max.x, seam_top, panel.max.z) + n * SEAM_PROTRUSION,
            surface: Surface::WeldSeam,
        });
        bottom = seam_top;
    }
    parts.push(Block {
        min: Vec3::new(panel.min.x, bottom, panel.min.z),
        max: panel.max,
        surface: Surface::SealedDoor,
    });
    parts
}

// ---------------------------------------------------------------------------------------
// Hazard markers (pure)
// ---------------------------------------------------------------------------------------

/// Side (in m) of a live wire's square warning plate on the floor.
const WIRE_PLATE_SIZE: f32 = 1.4;
/// Thickness (in m) of a live wire's warning plate.
const WIRE_PLATE_THICKNESS: f32 = 0.06;
/// Stripes across a live wire's warning plate, alternating yellow and black.
const WIRE_STRIPES: usize = 7;
/// Size (in m) of a live wire's junction box, on its plate.
const WIRE_JUNCTION: Vec3 = Vec3::new(0.5, 0.35, 0.5);
/// Half the width (in m) of a live wire's damage area, and its height. Low enough that the
/// player must step into it, wide enough that the plate can't be walked around closely.
const WIRE_AREA_HALF_WIDTH: f32 = 1.2;
const WIRE_AREA_HEIGHT: f32 = 1.5;

/// Size (in m) of a locked locker: width along its wall, height, depth out of the wall.
const LOCKER_SIZE: Vec3 = Vec3::new(1.0, 2.2, 0.6);
/// Side (in m) of a locker's lock light, how far it stands out, and how high it sits.
const LOCK_LIGHT_SIZE: f32 = 0.2;
const LOCK_LIGHT_DEPTH: f32 = 0.04;
const LOCK_LIGHT_HEIGHT: f32 = 1.2;

/// A breach's glow layer and hole layer thickness (in m), against the wall.
const BREACH_LAYER: f32 = 0.03;
/// How far (in m) a breach's red glow shows around its hole.
const BREACH_RIM: f32 = 0.12;
/// Rows of a breach's jagged hole, bottom to top: (left, right) in m along the wall from
/// the face's middle. The rows touch, so the hole is one ragged shape.
const BREACH_ROWS: [(f32, f32); 6] = [
    (-0.55, 0.35),
    (-0.9, 0.7),
    (-1.05, 0.95),
    (-0.85, 1.05),
    (-0.7, 0.75),
    (-0.3, 0.45),
];
/// Bottom and height (in m) of each row of a breach's hole.
const BREACH_BOTTOM: f32 = 0.9;
const BREACH_ROW_HEIGHT: f32 = 0.38;

/// A hazard's placeholder: what [`spawn_station_env`] spawns for one [`HazardSpawn`].
#[derive(Clone, Debug, PartialEq)]
pub struct HazardMarker {
    /// Index into `layout.rooms`.
    pub piece: usize,
    pub hazard: HazardSpawn,
    /// The solid collider: the marker's bounding box.
    pub body: Block,
    /// What is drawn. No two overlap.
    pub parts: Vec<Block>,
    /// The sensor where it hurts ([`HazardArea`]): live wires only.
    pub area: Option<(Vec3, Vec3)>,
}

/// The placeholder of every hazard of `env`, in `env.rooms` order and each room's hazard
/// order.
///
/// - **Breach**: a jagged dark hole on the inside of its outer wall, ringed with red glow.
/// - **Live wire**: a yellow-and-black striped plate on the floor in the middle of its cell
///   with a black junction box on it, and a [`HazardArea`] over it.
/// - **Locked locker**: a tall box with a red lock light, its back against a wall of its
///   cell (one without a doorway or breach), or in the middle of the cell if it has none.
pub fn hazard_markers(
    layout: &StationLayout,
    env: &StationEnv,
    settings: &StationSettings,
) -> Vec<HazardMarker> {
    let doors = door_lookup(&dedupe_doors(&layout.doors));
    let mut markers = Vec::new();
    for (piece, (room, room_env)) in layout.rooms.iter().zip(&env.rooms).enumerate() {
        let breaches: Vec<(IVec3, Facing)> = room_env
            .hazards
            .iter()
            .filter_map(|hazard| match *hazard {
                HazardSpawn::Breach { cell, facing } => Some((cell, facing)),
                _ => None,
            })
            .collect();
        for &hazard in &room_env.hazards {
            let (parts, area) = match hazard {
                HazardSpawn::Breach { cell, facing } => {
                    (breach_parts(cell, facing, settings), None)
                }
                HazardSpawn::LiveWire { cell } => live_wire_parts(cell, settings),
                HazardSpawn::LockedLocker { cell } => {
                    let wall = FACINGS.into_iter().find(|&facing| {
                        !room.contains(cell + facing.offset())
                            && !doors.contains_key(&FaceKey::new(cell, facing))
                            && !breaches.contains(&(cell, facing))
                    });
                    (locker_parts(cell, wall, settings), None)
                }
            };
            let body = bounds(&parts);
            markers.push(HazardMarker {
                piece,
                hazard,
                body,
                parts,
                area,
            });
        }
    }
    markers
}

/// The bounding box of `parts` (not empty), as a [`Surface::WarningBlack`] block.
fn bounds(parts: &[Block]) -> Block {
    let (min, max) = parts.iter().fold(
        (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
        |(min, max), part| (min.min(part.min), max.max(part.max)),
    );
    Block {
        min,
        max,
        surface: Surface::WarningBlack,
    }
}

/// A breach on face `facing` of `cell`: red glow rows against the wall's inside face, and
/// the hole's rows in front of them, each glow row [`BREACH_RIM`] wider than its hole row
/// and one more rim above and below.
fn breach_parts(cell: IVec3, facing: Facing, settings: &StationSettings) -> Vec<Block> {
    let base = cell_floor_center(cell, settings.cell_size);
    let (n, t) = (normal(facing), tangent(facing));
    let inside = half_along(n, settings.cell_size) - WALL_THICKNESS;
    let glow_depth = (inside - BREACH_LAYER, inside);
    let hole_depth = (inside - 2.0 * BREACH_LAYER, inside - BREACH_LAYER);
    let rows = BREACH_ROWS.len();
    let mut parts = Vec::new();
    for (i, &(left, right)) in BREACH_ROWS.iter().enumerate() {
        let bottom = BREACH_BOTTOM + i as f32 * BREACH_ROW_HEIGHT;
        let top = bottom + BREACH_ROW_HEIGHT;
        let glow_bottom = if i == 0 { bottom - BREACH_RIM } else { bottom };
        let glow_top = if i + 1 == rows { top + BREACH_RIM } else { top };
        parts.push(face_block(
            base,
            t,
            n,
            Rect::new(left - BREACH_RIM, glow_bottom, right + BREACH_RIM, glow_top),
            glow_depth,
            Surface::BreachGlow,
        ));
        parts.push(face_block(
            base,
            t,
            n,
            Rect::new(left, bottom, right, top),
            hole_depth,
            Surface::BreachHole,
        ));
    }
    parts
}

/// A live wire in `cell`: the striped plate and junction box, and the damage area.
fn live_wire_parts(cell: IVec3, settings: &StationSettings) -> (Vec<Block>, Option<(Vec3, Vec3)>) {
    let base = cell_floor_center(cell, settings.cell_size);
    let half = WIRE_PLATE_SIZE * 0.5;
    let stripe = WIRE_PLATE_SIZE / WIRE_STRIPES as f32;
    let mut parts: Vec<Block> = (0..WIRE_STRIPES)
        .map(|i| {
            let x = -half + i as f32 * stripe;
            Block {
                min: base + Vec3::new(x, 0.0, -half),
                max: base + Vec3::new(x + stripe, WIRE_PLATE_THICKNESS, half),
                surface: if i % 2 == 0 {
                    Surface::WarningYellow
                } else {
                    Surface::WarningBlack
                },
            }
        })
        .collect();
    let junction = Vec3::new(WIRE_JUNCTION.x * 0.5, 0.0, WIRE_JUNCTION.z * 0.5);
    parts.push(Block {
        min: base + Vec3::Y * WIRE_PLATE_THICKNESS - junction,
        max: base + Vec3::Y * (WIRE_PLATE_THICKNESS + WIRE_JUNCTION.y) + junction,
        surface: Surface::WarningBlack,
    });
    let area = Vec3::new(WIRE_AREA_HALF_WIDTH, 0.0, WIRE_AREA_HALF_WIDTH);
    (
        parts,
        Some((base - area, base + area + Vec3::Y * WIRE_AREA_HEIGHT)),
    )
}

/// A locker in `cell`, its back against the inside of the wall on face `wall` (or standing
/// in the middle of the cell, facing -Z, without one), with its lock light on the front.
fn locker_parts(cell: IVec3, wall: Option<Facing>, settings: &StationSettings) -> Vec<Block> {
    let base = cell_floor_center(cell, settings.cell_size);
    let facing = wall.unwrap_or(Facing::PosZ);
    let (n, t) = (normal(facing), tangent(facing));
    let back = match wall {
        Some(_) => half_along(n, settings.cell_size) - WALL_THICKNESS,
        None => LOCKER_SIZE.z * 0.5,
    };
    let front = back - LOCKER_SIZE.z;
    let half = LOCKER_SIZE.x * 0.5;
    let light = LOCK_LIGHT_SIZE * 0.5;
    let light_u = half * 0.55;
    vec![
        face_block(
            base,
            t,
            n,
            Rect::new(-half, 0.0, half, LOCKER_SIZE.y),
            (front, back),
            Surface::Locker,
        ),
        face_block(
            base,
            t,
            n,
            Rect::new(
                light_u - light,
                LOCK_LIGHT_HEIGHT - light,
                light_u + light,
                LOCK_LIGHT_HEIGHT + light,
            ),
            (front - LOCK_LIGHT_DEPTH, front),
            Surface::LockLight,
        ),
    ]
}

// ---------------------------------------------------------------------------------------
// Spawning
// ---------------------------------------------------------------------------------------

/// Spawns the environment of `layout` under `root` (its [`StationRoot`](crate::StationRoot)): the atmosphere
/// volumes, sealed door panels and hazard markers. See the [module docs](self).
///
/// `env` must be planned for `layout` (`env.rooms` parallel to `layout.rooms`).
pub fn spawn_station_env(
    commands: &mut Commands,
    root: Entity,
    layout: &StationLayout,
    env: &StationEnv,
    settings: &StationSettings,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) {
    let volumes = piece_volumes(layout, settings);
    let panels = sealed_panels(layout, env, settings);
    let markers = hazard_markers(layout, env, settings);
    for (piece, ((min, max), room_env)) in volumes.into_iter().zip(&env.rooms).enumerate() {
        commands
            .spawn_scene(atmosphere_volume(piece, min, max, room_env.atmosphere))
            .insert(ChildOf(root));
    }
    for panel in panels {
        let parts: Vec<_> = panel
            .parts
            .iter()
            .map(|&part| part_scene(part, panel.panel.center(), materials, block_meshes, meshes))
            .collect();
        commands
            .spawn_scene(sealed_door(panel.door, panel.panel, parts))
            .insert(ChildOf(root));
    }
    for marker in markers {
        let center = marker.body.center();
        let parts: Vec<_> = marker
            .parts
            .iter()
            .map(|&part| part_scene(part, center, materials, block_meshes, meshes))
            .collect();
        commands
            .spawn_scene(hazard(marker, parts))
            .insert(ChildOf(root));
    }
}

/// The sensor of piece `piece`'s atmosphere, the box `min..max`.
fn atmosphere_volume(piece: usize, min: Vec3, max: Vec3, atmosphere: Atmosphere) -> impl Scene {
    let size = max - min;
    let name = Name::new(format!("Atmosphere {piece} ({atmosphere:?})"));
    let piece = StationPiece(piece);
    let volume = AtmosphereVolume(atmosphere);
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let layers = trigger_layers();
    let transform = Transform::from_translation((min + max) * 0.5);
    bsn! {
        name
        piece
        volume
        Sensor
        collider
        layers
        transform
    }
}

/// Sealed door `door`'s panel: the collider of `panel`, with its meshes `parts`.
fn sealed_door(door: usize, panel: Block, parts: Vec<impl Scene>) -> impl Scene {
    let size = panel.size();
    let name = Name::new(format!("Sealed Door {door}"));
    let sealed = SealedDoor { door };
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let transform = Transform::from_translation(panel.center());
    bsn! {
        name
        sealed
        collider
        transform
        Visibility
        Children [ {parts} ]
    }
}

/// A hazard's marker: its body's collider, with its meshes `parts` and, for a live wire,
/// its [`HazardArea`].
fn hazard(marker: HazardMarker, parts: Vec<impl Scene>) -> impl Scene {
    let size = marker.body.size();
    let center = marker.body.center();
    let name = Name::new(match marker.hazard {
        HazardSpawn::Breach { .. } => "Hazard: Breach",
        HazardSpawn::LiveWire { .. } => "Hazard: Live Wire",
        HazardSpawn::LockedLocker { .. } => "Hazard: Locked Locker",
    });
    let hazard = Hazard {
        piece: marker.piece,
        kind: marker.hazard,
    };
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let transform = Transform::from_translation(center);
    let mut children: Vec<Box<dyn Scene>> = parts
        .into_iter()
        .map(|part| -> Box<dyn Scene> { Box::new(part) })
        .collect();
    if let Some((min, max)) = marker.area {
        children.push(Box::new(hazard_area(min, max, center)));
    }
    bsn! {
        name
        hazard
        collider
        transform
        Visibility
        Children [ {children} ]
    }
}

/// The sensor `min..max` where a hazard at `origin` hurts.
fn hazard_area(min: Vec3, max: Vec3, origin: Vec3) -> impl Scene {
    let size = max - min;
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let layers = trigger_layers();
    let transform = Transform::from_translation((min + max) * 0.5 - origin);
    bsn! {
        Name("Hazard Area")
        HazardArea
        Sensor
        collider
        layers
        transform
    }
}

/// Mesh and material of `part`, positioned relative to its parent at `origin`. No collider.
fn part_scene(
    part: Block,
    origin: Vec3,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> impl Scene + use<> {
    let name = Name::new(part.surface.name());
    let mesh = block_meshes.get(part.size(), meshes);
    let material = materials.get(part.surface);
    let transform = Transform::from_translation(part.center() - origin);
    bsn! {
        name
        Mesh3d(mesh)
        MeshMaterial3d::<StandardMaterial>(material)
        transform
    }
}

/// Re-tints every room light ([`StationPiece`] + [`RoomLightBase`]) and lamp panel
/// ([`RoomLamp`]) whose piece's [`AtmosphereVolume`] changed (or was just spawned), by
/// [`atmosphere_light`]. In [`Update`]; a game changing volumes in `Update` sees the new
/// tint the same frame if it runs before this.
pub fn tint_room_lights(
    volumes: Query<(&StationPiece, &AtmosphereVolume), Changed<AtmosphereVolume>>,
    mut lights: Query<(&StationPiece, &RoomLightBase, &mut PointLight)>,
    mut lamps: Query<(&StationPiece, &mut MeshMaterial3d<StandardMaterial>), With<RoomLamp>>,
    materials: Res<StationMaterials>,
) {
    let changed: HashMap<usize, Atmosphere> = volumes
        .iter()
        .map(|(piece, volume)| (piece.0, volume.0))
        .collect();
    if changed.is_empty() {
        return;
    }
    for (piece, base, mut light) in &mut lights {
        if let Some(&atmosphere) = changed.get(&piece.0) {
            tint_light(&mut light, base.intensity, atmosphere);
        }
    }
    for (piece, mut material) in &mut lamps {
        if let Some(&atmosphere) = changed.get(&piece.0) {
            material.0 = materials.lamp(atmosphere);
        }
    }
}

/// Handles [`OpenSealedDoor`]. See there.
fn open_sealed_door(
    open: On<OpenSealedDoor>,
    panels: Query<(Entity, &SealedDoor)>,
    station: Res<CurrentStation>,
    mut current: ResMut<CurrentStationEnv>,
    mut commands: Commands,
) {
    let door = open.door;
    for (entity, panel) in &panels {
        if panel.door == door {
            commands.entity(entity).despawn();
        }
    }
    let (Some(layout), Some(env)) = (station.0.as_ref(), current.0.as_mut()) else {
        return;
    };
    if env.doors.get(door) != Some(&DoorEnv::Sealed) {
        return;
    }
    env.doors[door] = DoorEnv::Open;
    let reachable = env.reachable(layout);
    for (room, reached) in env.rooms.iter_mut().zip(reachable) {
        if reached {
            room.sealed_off = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::time::Duration;

    use bevy::asset::AssetPlugin;
    use bevy::mesh::MeshPlugin;
    use bevy::time::TimeUpdateStrategy;
    use planetes_items::ItemCatalog;
    use planetes_props::PropShapes;
    use planetes_props::pickup::pickup_query_filter;
    use planetes_station_env::plan_env;
    use planetes_station_gen::{DoorState, RoomCatalog};

    use super::*;
    use crate::{RegenerateStation, StationCatalog, StationItems};

    /// Env knobs with plenty of everything, so a handful of seeds covers every case.
    fn busy_env() -> EnvSettings {
        EnvSettings {
            hazard_chance: 0.6,
            hallway_hazard_scale: 1.0,
            seal_chance: 0.6,
            leak_chance: 0.3,
            ..default()
        }
    }

    /// A layout and its environment for `seed`, with `env_settings`.
    fn station(
        seed: u64,
        env_settings: &EnvSettings,
    ) -> (StationLayout, StationEnv, StationSettings) {
        let catalog = RoomCatalog::default_catalog();
        let mut settings = StationSettings::default();
        settings.generator.seed = Some(seed);
        let layout =
            planetes_station_gen::generate(&catalog, &settings.generator, settings.entrance);
        let env = plan_env(&layout, &catalog, env_settings, layout.seed);
        (layout, env, settings)
    }

    /// The world box of `room`'s cells.
    fn cell_box(room: &PlacedRoom, settings: &StationSettings) -> (Vec3, Vec3) {
        (
            cell_min(room.origin, settings.cell_size),
            cell_min(room.end(), settings.cell_size),
        )
    }

    fn inside(point: Vec3, (min, max): (Vec3, Vec3)) -> bool {
        const EPS: f32 = 1e-4;
        point.cmpge(min - EPS).all() && point.cmple(max + EPS).all()
    }

    #[test]
    fn one_volume_per_piece_covering_its_floor() {
        for seed in 0..30 {
            let (layout, _, settings) = station(seed, &EnvSettings::default());
            let volumes = piece_volumes(&layout, &settings);
            assert_eq!(volumes.len(), layout.rooms.len(), "seed {seed}");
            for (room, &(min, max)) in layout.rooms.iter().zip(&volumes) {
                assert!((max - min).min_element() > 1.0, "seed {seed}: {room:?}");
                let cells = cell_box(room, &settings);
                assert!(
                    inside(min, cells) && inside(max, cells),
                    "seed {seed}: {room:?}"
                );
                // Where the player stands: every bottom cell's middle, a capsule's height up.
                for cell in room.cells().filter(|cell| cell.y == room.origin.y) {
                    let standing = cell_floor_center(cell, settings.cell_size) + Vec3::Y * 2.0;
                    assert!(inside(standing, (min, max)), "seed {seed}: {room:?} {cell}");
                }
            }
        }
    }

    #[test]
    fn neighbouring_volumes_meet_in_every_doorway() {
        for seed in 0..30 {
            let (layout, _, settings) = station(seed, &EnvSettings::default());
            let volumes = piece_volumes(&layout, &settings);
            for door in &layout.doors {
                let DoorState::Open { a, b } = door.state else {
                    continue;
                };
                let threshold = door.floor_center(settings.cell_size) + Vec3::Y * 2.0;
                for side in [a, b] {
                    if let planetes_station_gen::RoomRef::Room(r) = side {
                        assert!(inside(threshold, volumes[r]), "seed {seed}: {door:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn sealed_panels_exactly_for_sealed_doors() {
        let mut total = 0;
        for seed in 0..20 {
            let (layout, env, settings) = station(seed, &busy_env());
            let panels = sealed_panels(&layout, &env, &settings);
            let sealed: Vec<usize> = (0..layout.doors.len())
                .filter(|&d| env.doors[d] == DoorEnv::Sealed)
                .collect();
            let doors: Vec<usize> = panels.iter().map(|panel| panel.door).collect();
            assert_eq!(doors, sealed, "seed {seed}");
            for panel in &panels {
                let door = &layout.doors[panel.door];
                // In the doorway: its threshold is the panel's bottom middle.
                let threshold = door.floor_center(settings.cell_size);
                let center = panel.panel.center();
                assert!(
                    (center.xz() - threshold.xz()).length() < 1e-3,
                    "seed {seed}"
                );
                assert!(
                    (panel.panel.min.y - threshold.y).abs() < 1e-3,
                    "seed {seed}"
                );
                assert_eq!(panel.parts.len(), 2 * SEAMS.len() + 1);
                assert!(
                    panel
                        .parts
                        .iter()
                        .all(|part| part.size().min_element() > 0.0)
                );
            }
            total += panels.len();
        }
        assert!(total > 10, "too few sealed doors to test: {total}");
    }

    #[test]
    fn hazard_markers_sit_in_their_cells() {
        let mut kinds = [0; 3];
        for seed in 0..20 {
            let (layout, env, settings) = station(seed, &busy_env());
            let markers = hazard_markers(&layout, &env, &settings);
            assert_eq!(markers.len(), env.hazard_count(), "seed {seed}");
            for marker in &markers {
                assert!(env.rooms[marker.piece].hazards.contains(&marker.hazard));
                let cell = marker.hazard.cell();
                assert!(layout.rooms[marker.piece].contains(cell), "seed {seed}");
                let cell_box = (
                    cell_min(cell, settings.cell_size),
                    cell_min(cell + IVec3::ONE, settings.cell_size),
                );
                assert!(
                    inside(marker.body.min, cell_box) && inside(marker.body.max, cell_box),
                    "seed {seed}: {marker:?}"
                );
                for part in &marker.parts {
                    assert!(inside(part.min, (marker.body.min, marker.body.max)));
                    assert!(inside(part.max, (marker.body.min, marker.body.max)));
                }
                let floor = cell_min(cell, settings.cell_size).y;
                match marker.hazard {
                    HazardSpawn::Breach { facing, .. } => {
                        kinds[0] += 1;
                        assert!(marker.area.is_none());
                        // On the inside face of the wall it breaches.
                        let n = normal(facing);
                        let wall = cell_floor_center(cell, settings.cell_size)
                            + n * (half_along(n, settings.cell_size) - WALL_THICKNESS);
                        let outer = if n.element_sum() > 0.0 {
                            marker.body.max
                        } else {
                            marker.body.min
                        };
                        assert!(((outer - wall) * n.abs()).length() < 1e-3, "seed {seed}");
                    }
                    HazardSpawn::LiveWire { .. } => {
                        kinds[1] += 1;
                        let (min, max) = marker.area.expect("live wires have an area");
                        assert!((marker.body.min.y - floor).abs() < 1e-4);
                        assert!(inside(marker.body.center(), (min, max)));
                        // The area stays inside the corridor of a hallway.
                        let room = &layout.rooms[marker.piece];
                        let volume = piece_volume(
                            room,
                            &door_lookup(&dedupe_doors(&layout.doors)),
                            &settings,
                        );
                        assert!(inside(min, volume) && inside(max, volume), "seed {seed}");
                    }
                    HazardSpawn::LockedLocker { .. } => {
                        kinds[2] += 1;
                        assert!(marker.area.is_none());
                        assert!((marker.body.min.y - floor).abs() < 1e-4);
                    }
                }
            }
        }
        assert!(kinds.iter().all(|&count| count > 3), "{kinds:?}");
    }

    #[test]
    fn light_tints_are_distinct_and_idempotent() {
        let atmospheres = [
            Atmosphere::Pressurized,
            Atmosphere::Thin,
            Atmosphere::Vacuum,
        ];
        let colors: Vec<Color> = atmospheres.iter().map(|&a| atmosphere_light(a).0).collect();
        assert_ne!(colors[0], colors[1]);
        assert_ne!(colors[1], colors[2]);
        assert_eq!(
            atmosphere_light(Atmosphere::Pressurized),
            (Color::WHITE, 1.0)
        );
        // Worse air, dimmer light.
        assert!(atmosphere_light(Atmosphere::Vacuum).1 < atmosphere_light(Atmosphere::Thin).1);
        let mut light = PointLight::default();
        tint_light(&mut light, 1000.0, Atmosphere::Vacuum);
        tint_light(&mut light, 1000.0, Atmosphere::Vacuum);
        assert_eq!(
            light.intensity,
            1000.0 * atmosphere_light(Atmosphere::Vacuum).1
        );
        tint_light(&mut light, 1000.0, Atmosphere::Pressurized);
        assert_eq!(light.intensity, 1000.0);
        assert_eq!(light.color, Color::WHITE);
    }

    // ------------------------------------------------------------------- ECS

    /// A headless app running the station's regenerate flow ([`RegenerateStation`]) and the
    /// environment plugin, for station `seed` with `env_settings`. No landing pad, physics
    /// or rendering.
    fn station_app(seed: u64, env_settings: EnvSettings) -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            MeshPlugin,
            bevy::scene::ScenePlugin,
        ))
        .init_asset::<StandardMaterial>()
        .init_asset::<RoomCatalog>()
        .init_asset::<ItemCatalog>();
        let mut settings = StationSettings::default();
        settings.generator.seed = Some(seed);
        app.insert_resource(settings)
            .insert_resource(StationCatalog {
                handle: Handle::default(),
                fallback: RoomCatalog::default_catalog(),
            })
            .insert_resource(StationItems {
                handle: Handle::default(),
                fallback: ItemCatalog::default_catalog(),
            })
            .insert_resource(PropShapes::default())
            .insert_resource(StationEnvSettings(env_settings))
            .init_resource::<StationMaterials>()
            .init_resource::<BlockMeshes>()
            .init_resource::<CurrentStation>()
            .add_plugins(plugin)
            .add_observer(crate::regenerate_station);
        app
    }

    fn regenerate(app: &mut App) {
        app.world_mut().trigger(RegenerateStation);
        app.update();
    }

    /// Every `(piece, atmosphere)` of the spawned volumes, sorted by piece.
    fn volumes(app: &mut App) -> Vec<(usize, Atmosphere)> {
        let mut query = app
            .world_mut()
            .query_filtered::<(&StationPiece, &AtmosphereVolume), With<Sensor>>();
        let mut volumes: Vec<_> = query
            .iter(app.world())
            .map(|(piece, volume)| (piece.0, volume.0))
            .collect();
        volumes.sort_by_key(|(piece, _)| *piece);
        volumes
    }

    fn current_env(app: &App) -> StationEnv {
        app.world()
            .resource::<CurrentStationEnv>()
            .0
            .clone()
            .expect("an environment")
    }

    #[test]
    fn regenerating_spawns_the_planned_environment() {
        let mut app = station_app(22, busy_env());
        regenerate(&mut app);
        let env = current_env(&app);
        let layout = app.world().resource::<CurrentStation>().0.clone().unwrap();
        assert_eq!(env.rooms.len(), layout.rooms.len());

        // One volume per piece, parallel to the plan.
        let expected: Vec<(usize, Atmosphere)> = env
            .rooms
            .iter()
            .map(|room| room.atmosphere)
            .enumerate()
            .collect();
        assert_eq!(volumes(&mut app), expected);
        // On the trigger layers, under the station root.
        let mut query = app
            .world_mut()
            .query_filtered::<(&CollisionLayers, &ChildOf), With<AtmosphereVolume>>();
        let mut roots = app
            .world_mut()
            .query_filtered::<Entity, With<crate::StationRoot>>();
        let root = roots.single(app.world()).unwrap();
        for (layers, parent) in query.iter(app.world()) {
            assert_eq!(*layers, trigger_layers());
            assert_eq!(parent.parent(), root);
        }

        // Every light tinted by its piece's atmosphere.
        let mut lights = app
            .world_mut()
            .query::<(&StationPiece, &RoomLightBase, &PointLight)>();
        let mut count = 0;
        for (piece, base, light) in lights.iter(app.world()) {
            let (color, scale) = atmosphere_light(env.rooms[piece.0].atmosphere);
            assert_eq!(light.color, color);
            assert_eq!(light.intensity, base.intensity * scale);
            count += 1;
        }
        assert_eq!(count, layout.rooms.len());
        // And every lamp.
        let materials = app.world().resource::<StationMaterials>();
        let expected_lamps: Vec<_> = env
            .rooms
            .iter()
            .map(|room| materials.lamp(room.atmosphere))
            .collect();
        let mut lamps = app
            .world_mut()
            .query_filtered::<(&StationPiece, &MeshMaterial3d<StandardMaterial>), With<RoomLamp>>();
        let mut lamps: Vec<_> = lamps
            .iter(app.world())
            .map(|(piece, material)| (piece.0, material.0.clone()))
            .collect();
        lamps.sort_by_key(|(piece, _)| *piece);
        let lamps: Vec<_> = lamps.into_iter().map(|(_, material)| material).collect();
        assert_eq!(lamps, expected_lamps);

        // A panel for each sealed door, and nothing else.
        let mut panels = app.world_mut().query::<&SealedDoor>();
        let mut doors: Vec<usize> = panels.iter(app.world()).map(|panel| panel.door).collect();
        doors.sort_unstable();
        let sealed: Vec<usize> = (0..env.doors.len())
            .filter(|&d| env.doors[d] == DoorEnv::Sealed)
            .collect();
        assert!(!sealed.is_empty());
        assert_eq!(doors, sealed);

        // A marker per hazard, and an area per live wire.
        let mut hazards = app.world_mut().query::<&Hazard>();
        let spawned: HashSet<Hazard> = hazards.iter(app.world()).copied().collect();
        let planned: HashSet<Hazard> = env
            .rooms
            .iter()
            .enumerate()
            .flat_map(|(piece, room)| room.hazards.iter().map(move |&kind| Hazard { piece, kind }))
            .collect();
        assert_eq!(spawned, planned);
        let wires = planned
            .iter()
            .filter(|hazard| matches!(hazard.kind, HazardSpawn::LiveWire { .. }))
            .count();
        let mut areas = app
            .world_mut()
            .query_filtered::<(&ChildOf, &CollisionLayers), (With<HazardArea>, With<Sensor>)>();
        let areas: Vec<_> = areas.iter(app.world()).collect();
        assert_eq!(areas.len(), wires);
        for (parent, layers) in areas {
            assert_eq!(*layers, trigger_layers());
            assert!(app.world().get::<Hazard>(parent.parent()).is_some());
        }
    }

    #[test]
    fn environment_is_deterministic_per_seed() {
        let mut app = station_app(7, EnvSettings::default());
        regenerate(&mut app);
        let first = current_env(&app);
        let first_volumes = volumes(&mut app);
        // Regenerating the same seed rebuilds the same environment, and replaces (not adds
        // to) the old entities.
        regenerate(&mut app);
        assert_eq!(current_env(&app), first);
        assert_eq!(volumes(&mut app), first_volumes);
        // So does a fresh app.
        let mut other = station_app(7, EnvSettings::default());
        regenerate(&mut other);
        assert_eq!(current_env(&other), first);
        // And another seed doesn't.
        let mut different = station_app(8, EnvSettings::default());
        regenerate(&mut different);
        assert_ne!(current_env(&different), first);
    }

    #[test]
    fn opening_a_sealed_door_removes_its_panel_and_updates_the_env() {
        // Find a seed with a bonus room (sealed off behind a sealed door).
        let (seed, door) = (0..50)
            .find_map(|seed| {
                let (layout, env, _) = station(seed, &busy_env());
                let bonus = env.rooms.iter().position(|room| room.sealed_off)?;
                let door = layout.doors.iter().enumerate().position(|(d, door)| {
                    env.doors[d] == DoorEnv::Sealed
                        && matches!(door.state, DoorState::Open { a, b }
                            if a == planetes_station_gen::RoomRef::Room(bonus)
                                || b == planetes_station_gen::RoomRef::Room(bonus))
                })?;
                Some((seed, door))
            })
            .expect("a seed with a bonus room");
        let mut app = station_app(seed, busy_env());
        regenerate(&mut app);
        let before = current_env(&app);
        let sealed_off = before.rooms.iter().filter(|room| room.sealed_off).count();
        assert!(sealed_off > 0);

        app.world_mut().trigger(OpenSealedDoor { door });
        app.update();
        let after = current_env(&app);
        assert_eq!(after.doors[door], DoorEnv::Open);
        assert_eq!(after.sealed_count(), before.sealed_count() - 1);
        assert!(after.rooms.iter().filter(|room| room.sealed_off).count() < sealed_off);
        let mut panels = app.world_mut().query::<&SealedDoor>();
        assert!(panels.iter(app.world()).all(|panel| panel.door != door));
        assert_eq!(panels.iter(app.world()).count(), after.sealed_count());

        // Opening it again (or an open door) changes nothing.
        app.world_mut().trigger(OpenSealedDoor { door });
        app.update();
        assert_eq!(current_env(&app), after);
    }

    #[test]
    fn changing_a_volume_retints_its_light() {
        let mut app = station_app(22, EnvSettings::default());
        regenerate(&mut app);
        let mut volumes = app
            .world_mut()
            .query_filtered::<(Entity, &StationPiece, &AtmosphereVolume), With<Sensor>>();
        let (volume, piece, _) = volumes
            .iter(app.world())
            .find(|(_, _, volume)| volume.0 == Atmosphere::Pressurized)
            .map(|(e, p, v)| (e, *p, *v))
            .expect("a pressurized piece");
        app.world_mut()
            .entity_mut(volume)
            .insert(AtmosphereVolume(Atmosphere::Vacuum));
        app.update();
        let mut lights = app.world_mut().query::<(&StationPiece, &PointLight)>();
        let light = lights
            .iter(app.world())
            .find(|(p, _)| **p == piece)
            .map(|(_, light)| *light)
            .unwrap();
        assert_eq!(light.color, atmosphere_light(Atmosphere::Vacuum).0);
        let vacuum = app
            .world()
            .resource::<StationMaterials>()
            .lamp(Atmosphere::Vacuum);
        let mut lamps = app
            .world_mut()
            .query_filtered::<(&StationPiece, &MeshMaterial3d<StandardMaterial>), With<RoomLamp>>();
        let lamp = lamps
            .iter(app.world())
            .find(|(p, _)| **p == piece)
            .map(|(_, material)| material.0.clone())
            .unwrap();
        assert_eq!(lamp, vacuum);
    }

    /// The layers work with avian: the player's capsule (on `PLAYER_LAYER`, kinematic like
    /// ahoy's controller) overlaps a room volume on a static station body, and a ray with
    /// the pickup filter cast from inside the volume passes through it to the wall.
    #[test]
    fn player_overlaps_volumes_and_rays_pass_through_them() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            MeshPlugin,
            PhysicsPlugins::default(),
        ))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
            1.0 / 60.0,
        )));
        app.finish();
        app.cleanup();
        let world = app.world_mut();
        let mut volume = Entity::PLACEHOLDER;
        let mut wall = Entity::PLACEHOLDER;
        world
            .spawn((RigidBody::Static, Transform::default()))
            .with_children(|station| {
                volume = station
                    .spawn((
                        AtmosphereVolume(Atmosphere::Pressurized),
                        Sensor,
                        Collider::cuboid(10.0, 5.0, 10.0),
                        trigger_layers(),
                        Transform::from_xyz(0.0, 2.5, 0.0),
                    ))
                    .id();
                wall = station
                    .spawn((
                        Collider::cuboid(0.2, 5.0, 10.0),
                        Transform::from_xyz(4.0, 2.5, 0.0),
                    ))
                    .id();
            });
        let player = world
            .spawn((
                RigidBody::Kinematic,
                Collider::capsule(1.0, 2.0),
                CollisionLayers::new(PLAYER_LAYER, LayerMask::ALL),
                CollidingEntities::default(),
                Transform::from_xyz(0.0, 2.0, 0.0),
            ))
            .id();
        // A loose prop on the default layer, in the volume: no contact with it.
        let prop = world
            .spawn((
                RigidBody::Static,
                Collider::cuboid(0.5, 0.5, 0.5),
                CollidingEntities::default(),
                Transform::from_xyz(-3.0, 1.0, -3.0),
            ))
            .id();
        for _ in 0..5 {
            app.update();
        }
        let colliding = app.world().get::<CollidingEntities>(player).unwrap();
        assert!(colliding.contains(&volume), "{colliding:?}");
        let colliding = app.world().get::<CollidingEntities>(prop).unwrap();
        assert!(!colliding.contains(&volume), "{colliding:?}");

        let mut cast = |filter: SpatialQueryFilter| {
            app.world_mut()
                .run_system_cached_with(
                    |filter: In<SpatialQueryFilter>, spatial: SpatialQuery| {
                        spatial.cast_ray(Vec3::new(0.0, 3.0, 2.5), Dir3::X, 20.0, true, &filter)
                    },
                    filter,
                )
                .unwrap()
                .map(|hit| hit.entity)
        };
        // Why the filter matters: unfiltered, the ray stops in the volume it starts in.
        assert_eq!(cast(SpatialQueryFilter::default()), Some(volume));
        assert_eq!(cast(pickup_query_filter()), Some(wall));
    }
}
