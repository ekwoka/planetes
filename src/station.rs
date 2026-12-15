//! A landing pad floating in space, and the space station its button generates.
//!
//! On [`Startup`] only the landing pad exists: a platform the player spawns on, a
//! [`GenerateButton`] on a pedestal near its middle, and the station's entrance door frame
//! (sealed by an [`EntranceSeal`] panel) at its front edge, in front of the player. Railings
//! ([`pad_railings`]) run along the pad's other edges and either side of the door frame, so
//! the door is the only way off the pad (falling off anyway is handled by
//! [`fall_reset`](crate::fall_reset)). Pressing
//! the button ([`Interact`] while looking at it from within [`BUTTON_REACH`]) triggers
//! [`RegenerateStation`], which:
//!
//! 1. despawns the previous [`StationRoot`] (and with it all of its geometry and lights),
//!    every [`StationLoot`] prop, and the entrance seal;
//! 2. calls [`planetes_station_gen::generate`] with [`StationSettings`] and the
//!    [`StationCatalog`] (the `station/default.rooms.ron` asset, or the embedded default
//!    until it has loaded);
//! 3. builds gray-box geometry for the layout ([`station_geometry`]) under a new
//!    [`StationRoot`], and spawns loot at its [`LootSpawn`]s.
//!
//! # Grid
//!
//! The generator works on a grid of cells. Cell `c` spans
//! `[c * cell_size, (c + 1) * cell_size)` on every axis (see
//! [`planetes_station_gen::cell_min`]), so the floor of a cell is at
//! `y = c.y * cell_size.y`. [`StationSettings::cell_size`] is the one place to
//! change how big a cell is. The landing pad is laid out on the same grid, from
//! [`StationSettings::entrance`]: the entrance cell is the pad's front cell, the entrance
//! door sits on its `facing` face, and the pad's top is the entrance cell's floor, so the
//! pad and the first room's floor are flush.
//!
//! # Geometry
//!
//! Every placed room is an axis-aligned box of cells. Each gets one floor and one ceiling
//! slab (rooms taller than one cell have no floors in between), and walls on every cell
//! face that leads out of the room. A doorway on such a face cuts a door-sized opening into
//! the wall ([`wall_rects`]); the generator lists each doorway once, from one side, so the
//! walls look doorways up by the normalized face ([`FaceKey`]) to find it from both sides.
//! Doorways get a frame, and capped ones (connectors that got no room, so always at the
//! station's edge, facing empty space) a closed panel. The
//! entrance gets neither (the pad has its frame), except a panel when no room fits behind it.
//! Hallways are drawn as a narrower and lower corridor inset in their cells, with their
//! doors still centered on the cell faces.
//!
//! No two pieces overlap, they only touch (checked by the `station_geometry_never_overlaps`
//! test): overlapping pieces poke through each other, and coplanar faces z-fight. So walls
//! stand on the floor slab and stop under the ceiling slab, the walls meeting in a room's
//! corner don't both take the corner, doorways cut an opening the size of door plus frame
//! ([`door_opening`]) so the frame sits flush in it, and frames and panels stop at the face
//! plane on the landing pad's side, where the railings stand.
//!
//! All geometry pieces are cuboid colliders on the single static body of the
//! [`StationRoot`], with one mesh each (shared between pieces of the same size, see
//! [`BlockMeshes`]). Each room also gets a shadowless point light.
//!
//! The renderer only draws what the default catalog needs: no floors between the layers of
//! a tall room (so a door on an upper layer opens into mid-air) and hallway walls only on a
//! hallway's bottom layer. A (hot reloaded) custom catalog can still use such defs; each one
//! placed gets a single warning ([`unsupported_room_defs`]).
//!
//! # Loot
//!
//! What loot spawns where is drawn from an RNG seeded from the layout's seed
//! ([`plan_loot`]), so a fixed [`GenSettings::seed`] rebuilds the same loot too.
//!
//! # Held loot
//!
//! Loot props are ordinary dynamic bodies tagged [`StationLoot`], not children of the
//! station. Regenerating despawns them, including one the player is holding: avian_pickup's
//! `Holding`/`HeldBy` is a plain relationship (not `linked_spawn`), so despawning the held
//! prop just removes `Holding` from the camera, and every observer of that removal already
//! handles a despawned prop (no drop cooldown in `pickup_target`, no release grace in
//! `hold`, jumping re-enabled by `planetes_character`). The player's hands are simply empty
//! afterwards.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{PI, TAU};

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCameraOf;
use bevy_ahoy::pickup::prelude::Holding;
use bevy_enhanced_input::prelude::Fire;
use planetes_character::Interact;
use planetes_station_gen::{
    DoorState, Doorway, Entrance, Facing, GenSettings, LootSpawn, PlacedRoom, RoomCatalog, RoomDef,
    RoomKind, RoomRef, StationGenPlugin, StationLayout, cell_floor_center, cell_min,
};
use rand::rngs::StdRng;
use rand::{Rng, RngExt, SeedableRng};

use crate::labels::{FloatingLabel, FloatingLabelSystems, LabelOffset, LabelShown};
use crate::pickup::pickup_query_filter;
use crate::props::{self, HeavyKind, ItemKind};

/// Thickness (in m) of floor and ceiling slabs.
///
/// A floor slab hangs below its cell's floor, `[floor - SLAB, floor]`, and a ceiling slab
/// sits one slab below the cell's top, `[top - 2 * SLAB, top - SLAB]`, so the ceiling of a
/// cell and the floor of the cell above it never overlap.
pub const SLAB_THICKNESS: f32 = 0.2;
/// Thickness (in m) of walls. A room's wall sits inside its own cell, against the face, so
/// two rooms sharing a face each have their own wall, back to back. Walls run from the top
/// of the floor slab to the bottom of the ceiling slab.
pub const WALL_THICKNESS: f32 = 0.2;
/// Width (in m) of the jambs and header of a door frame.
pub const FRAME_WIDTH: f32 = 0.15;
/// How far (in m) a door frame stands out of the walls on either side.
pub const FRAME_PROTRUSION: f32 = 0.06;
/// Thickness (in m) of a closed door panel.
pub const PANEL_THICKNESS: f32 = 0.12;

/// Size of the landing pad, in cells across (centered on the entrance cell).
pub const PAD_WIDTH_CELLS: i32 = 3;
/// Size of the landing pad, in cells from the entrance cell away from the station.
pub const PAD_DEPTH_CELLS: i32 = 3;
/// Thickness (in m) of the landing pad's deck.
pub const PAD_THICKNESS: f32 = 0.5;
/// How far (in m) behind the entrance door the button stands.
pub const BUTTON_DISTANCE: f32 = 6.0;
/// How far (in m) behind the entrance door the player spawns.
pub const SPAWN_DISTANCE: f32 = 10.5;
/// Height (in m) above the pad at which the player's capsule center spawns. The capsule is
/// 4 m tall, so this drops it from a metre up.
pub const SPAWN_HEIGHT: f32 = 3.0;

/// Furthest (in m) from the camera the button can be pressed.
pub const BUTTON_REACH: f32 = 3.5;
/// Text of the button's floating label.
pub const BUTTON_LABEL: &str = "Generate station";

const PEDESTAL_SIZE: Vec3 = Vec3::new(0.6, 1.0, 0.6);
const BUTTON_RADIUS: f32 = 0.2;
const BUTTON_HEIGHT: f32 = 0.1;
/// How far (in m) the button cap sinks at the bottom of a press.
const BUTTON_PRESS_DEPTH: f32 = 0.07;
/// How long (in s) the press animation (sink, glow) lasts.
const BUTTON_PRESS_SECS: f32 = 0.35;
/// Height (in m) above the pad of the button's label.
const BUTTON_LABEL_OFFSET: f32 = 1.5;

/// Height (in m) of the railings around the landing pad, from the deck to the top rail.
///
/// The player must not get over them, even from on top of a prop pushed against one. ahoy's
/// `CharacterController` jumps `jump_height` (1.8 m) and steps up ledges of up to
/// `step_size` (0.7 m) on the ground *and in the air* (`air_move` steps too), so a jump
/// lifts the feet 2.5 m above whatever they jumped from. `planetes_character` keeps both
/// defaults, crouching shrinks the capsule from the top (no crouch-jump gain), and the crane
/// and mantle moves aren't bound.
///
/// Guaranteed: standing on the tallest heavy prop as it spawns (upright), the Pillar Block
/// at 2 m, a jump plus a step reaches 4.5 m, 0.5 m short of the top. That margin also
/// covers a heavy prop balanced on an edge or corner (the pillar's diagonal is 2.17 m).
/// Heavy props can't be picked up, so they can't be stacked; light items stacked on top
/// of one aren't covered, and the fall reset catches anyone who climbs over. 5 m stays
/// below the default 5.5 m `cell_size.y`.
pub const RAILING_HEIGHT: f32 = 5.0;
/// Thickness (in m) of the railings' collider, kick plate and top rail.
pub const RAILING_THICKNESS: f32 = 0.2;
/// Height (in m) of the solid kick plate at the bottom of a railing.
const RAILING_KICK_HEIGHT: f32 = 0.6;
/// Height (in m) of a railing's top rail.
const RAILING_TOP_RAIL: f32 = 0.15;
/// Width (in m) of a railing's posts, and the most room (in m) between two of them.
const RAILING_POST_WIDTH: f32 = 0.15;
const RAILING_POST_SPACING: f32 = 2.5;
/// Thickness (in m) of the glass panes between a railing's posts.
const RAILING_GLASS_THICKNESS: f32 = 0.04;

/// Light emitted (in lumens) per floor cell of a room, and of a hallway.
const ROOM_LUMENS_PER_CELL: f32 = 80_000.0;
const HALLWAY_LUMENS_PER_CELL: f32 = 40_000.0;

/// Chance of a heavy prop instead of an item at a loot spot of a big room.
const HEAVY_LOOT_CHANCE: f32 = 0.2;
/// Smallest floor area (in cells) of a room that can get heavy loot.
const HEAVY_LOOT_MIN_CELLS: u32 = 4;
/// Mixed into [`StationLayout::seed`] to seed the loot RNG, so loot doesn't replay the
/// generator's own random stream.
const LOOT_SEED_SALT: u64 = 0x1007_5EED_C0FF_EE00;

const PAD_COLOR: Color = Color::srgb(0.26, 0.27, 0.30);
const PEDESTAL_COLOR: Color = Color::srgb(0.35, 0.37, 0.40);
const BUTTON_COLOR: Color = Color::srgb(0.75, 0.10, 0.08);
const BUTTON_FLASH: LinearRgba = LinearRgba::rgb(6.0, 1.2, 0.4);

/// Path (under `assets/`) of the room catalog the station is generated from.
pub const CATALOG_PATH: &str = "station/default.rooms.ron";

pub fn plugin(app: &mut App) {
    if !app.is_plugin_added::<StationGenPlugin>() {
        app.add_plugins(StationGenPlugin);
    }
    app.add_plugins(crate::fall_reset::plugin);
    app.init_resource::<StationSettings>()
        .init_resource::<StationCatalog>()
        .init_resource::<StationMaterials>()
        .init_resource::<BlockMeshes>()
        .init_resource::<ButtonTarget>()
        .init_resource::<CurrentStation>()
        .add_systems(Startup, spawn_landing_pad)
        .add_observer(press_targeted_button)
        .add_observer(regenerate_station)
        .add_systems(Update, animate_button_press);
    // Same place in the frame as `PickupTarget`: after transform propagation, so the ray
    // starts from this frame's camera pose, and before the labels apply `LabelShown`.
    app.configure_sets(
        PostUpdate,
        StationSystems::TargetButton.after(TransformSystems::Propagate),
    );
    app.add_systems(
        PostUpdate,
        (
            update_button_target.in_set(StationSystems::TargetButton),
            show_button_label
                .after(StationSystems::TargetButton)
                .before(FloatingLabelSystems::ApplyVisibility),
        ),
    );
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

/// The panel closing the landing pad's door frame until the first station is generated.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct EntranceSeal;

/// The button that regenerates the station when the player [`Interact`]s with it.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct GenerateButton;

/// The moving cap of a [`GenerateButton`], a child of it. `rest` is its resting position.
#[derive(Component, Default, Clone, Copy, Debug)]
struct ButtonCap {
    rest: Vec3,
}

/// A running press animation on a [`GenerateButton`].
#[derive(Component, Debug)]
struct ButtonPress(Timer);

impl Default for ButtonPress {
    fn default() -> Self {
        Self(Timer::from_seconds(BUTTON_PRESS_SECS, TimerMode::Once))
    }
}

/// The [`GenerateButton`] the player is looking at within [`BUTTON_REACH`], if any.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ButtonTarget(pub Option<Entity>);

/// The layout of the current station, or `None` until the first one is generated. Set by
/// [`regenerate_station`] every time it builds a station, so readers can rebuild on change.
#[derive(Resource, Debug, Default, Clone)]
pub struct CurrentStation(pub Option<StationLayout>);

// ---------------------------------------------------------------------------------------
// Grid and geometry helpers (pure)
// ---------------------------------------------------------------------------------------

/// The four wall facings.
const FACINGS: [Facing; 4] = [Facing::PosX, Facing::NegX, Facing::PosZ, Facing::NegZ];

/// Unit vector out through face `facing`.
fn normal(facing: Facing) -> Vec3 {
    facing.offset().as_vec3()
}

/// Unit vector (positive axis) along face `facing`, horizontally.
fn tangent(facing: Facing) -> Vec3 {
    match facing {
        Facing::PosX | Facing::NegX => Vec3::Z,
        Facing::PosZ | Facing::NegZ => Vec3::X,
    }
}

/// The facing whose normal is `direction` (an axis-aligned horizontal unit vector).
fn facing_toward(direction: Vec3) -> Facing {
    if direction.x > 0.5 {
        Facing::PosX
    } else if direction.x < -0.5 {
        Facing::NegX
    } else if direction.z > 0.5 {
        Facing::PosZ
    } else {
        Facing::NegZ
    }
}

/// Half the size of a cell along the (signed) axis `axis`.
fn half_along(axis: Vec3, cell_size: Vec3) -> f32 {
    (axis.abs() * cell_size).element_sum() * 0.5
}

/// Horizontal axis a face lies across.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FaceAxis {
    X,
    Z,
}

/// A cell face, normalized: the face between `cell` and `cell` + one step along `axis`.
///
/// The same face seen from either side (`PosX` of a cell, `NegX` of its +X neighbour) has
/// the same key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FaceKey {
    pub cell: IVec3,
    pub axis: FaceAxis,
}

impl FaceKey {
    pub fn new(cell: IVec3, facing: Facing) -> Self {
        match facing {
            Facing::PosX => Self {
                cell,
                axis: FaceAxis::X,
            },
            Facing::NegX => Self {
                cell: cell - IVec3::X,
                axis: FaceAxis::X,
            },
            Facing::PosZ => Self {
                cell,
                axis: FaceAxis::Z,
            },
            Facing::NegZ => Self {
                cell: cell - IVec3::Z,
                axis: FaceAxis::Z,
            },
        }
    }

    /// The cell and facing of this face from its lower side (`PosX` or `PosZ`).
    pub fn cell_and_facing(self) -> (IVec3, Facing) {
        match self.axis {
            FaceAxis::X => (self.cell, Facing::PosX),
            FaceAxis::Z => (self.cell, Facing::PosZ),
        }
    }
}

/// What a doorway looks like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoorKind {
    /// A passable doorway between two rooms: an opening with a frame.
    Open,
    /// The doorway to the landing pad: an opening only (the pad has the frame).
    Entrance,
    /// A connector that got no room: an opening with a frame and a closed panel.
    Capped,
    /// The entrance when no room fits behind it (the layout has no rooms): only a closed
    /// panel, since the pad already has the frame.
    SealedEntrance,
}

impl DoorKind {
    pub fn of(state: DoorState) -> Self {
        match state {
            DoorState::Open { a, b } if a == RoomRef::Entrance || b == RoomRef::Entrance => {
                DoorKind::Entrance
            }
            DoorState::Open { .. } => DoorKind::Open,
            DoorState::Capped {
                room: RoomRef::Entrance,
            } => DoorKind::SealedEntrance,
            DoorState::Capped { .. } => DoorKind::Capped,
        }
    }

    /// Which kind wins when one face is listed more than once: the more open one (the
    /// entrance over an open doorway over a capped one).
    fn openness(self) -> u8 {
        match self {
            DoorKind::Capped | DoorKind::SealedEntrance => 0,
            DoorKind::Open => 1,
            DoorKind::Entrance => 2,
        }
    }
}

/// Every doorway of a layout, once per face, in the order first listed.
///
/// The generator lists each doorway once, but if it ever lists a face twice, the duplicates
/// merge into the most open [`DoorKind`] ([`DoorKind::openness`]) instead of spawning the
/// frame (and a panel) twice.
pub fn dedupe_doors(doors: &[Doorway]) -> Vec<(FaceKey, DoorKind)> {
    let mut index: HashMap<FaceKey, usize> = HashMap::new();
    let mut unique: Vec<(FaceKey, DoorKind)> = Vec::new();
    for door in doors {
        let key = FaceKey::new(door.cell, door.facing);
        let kind = DoorKind::of(door.state);
        match index.get(&key) {
            Some(&i) => {
                let entry = &mut unique[i].1;
                if kind.openness() > entry.openness() {
                    *entry = kind;
                }
            }
            None => {
                index.insert(key, unique.len());
                unique.push((key, kind));
            }
        }
    }
    unique
}

/// Every doorway of a layout (as [`dedupe_doors`] lists them) by its normalized face, so
/// walls on either side find it.
pub fn door_lookup(unique: &[(FaceKey, DoorKind)]) -> HashMap<FaceKey, DoorKind> {
    unique.iter().copied().collect()
}

/// Splits the rectangle `wall` of a cell face (`u` along the face, centered on the face's
/// middle, `v` up from the floor) into rectangles around an optional opening of `opening`
/// (width, height), centered on `u = 0` and running from the wall's bottom up.
///
/// Without an opening, that's the whole wall. With one, a piece left and right of it and a
/// lintel above it; there's no sill, since walls stand on the floor slab. Empty pieces (an
/// opening as wide or as tall as the wall) are left out.
pub fn wall_rects(wall: Rect, opening: Option<Vec2>) -> Vec<Rect> {
    let Some(opening) = opening else {
        return vec![wall];
    };
    let half = opening.x * 0.5;
    // Built unnormalized, so a piece the opening swallows comes out empty.
    let piece = |min: Vec2, max: Vec2| Rect { min, max }.intersect(wall);
    [
        piece(wall.min, Vec2::new(-half, wall.max.y)),
        piece(Vec2::new(half, wall.min.y), wall.max),
        piece(Vec2::new(-half, opening.y), Vec2::new(half, wall.max.y)),
    ]
    .into_iter()
    .filter(|rect| rect.width() > 1e-4 && rect.height() > 1e-4)
    .collect()
}

/// The opening a doorway cuts into the walls on its face: the door (width, height) plus its
/// frame, so the frame's jambs and header fill the rest of the opening flush against the
/// wall instead of running into it.
///
/// Every doorway has a frame, the entrance's being the landing pad's, so every doorway cuts
/// this.
pub fn door_opening(settings: &StationSettings) -> Vec2 {
    settings.door_size + Vec2::new(2.0 * FRAME_WIDTH, FRAME_WIDTH)
}

/// The jambs and header of a frame around a door opening of `door` (width, height), in the
/// same face coordinates as [`wall_rects`]. Together with the door they fill
/// [`door_opening`].
pub fn frame_rects(door: Vec2, frame_width: f32) -> [Rect; 3] {
    let half = door.x * 0.5;
    [
        Rect::new(-half - frame_width, 0.0, -half, door.y + frame_width),
        Rect::new(half, 0.0, half + frame_width, door.y + frame_width),
        Rect::new(-half, door.y, half, door.y + frame_width),
    ]
}

/// What a geometry piece is, which picks its material.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Surface {
    RoomWall,
    HallwayWall,
    Floor,
    Ceiling,
    DoorFrame,
    ClosedDoor,
    /// The landing pad's railings: their colliders, kick plates, posts and top rails.
    Railing,
    /// The glass panes of the landing pad's railings.
    Glass,
}

impl Surface {
    fn name(self) -> &'static str {
        match self {
            Surface::RoomWall => "Room Wall",
            Surface::HallwayWall => "Hallway Wall",
            Surface::Floor => "Floor",
            Surface::Ceiling => "Ceiling",
            Surface::DoorFrame => "Door Frame",
            Surface::ClosedDoor => "Closed Door",
            Surface::Railing => "Railing",
            Surface::Glass => "Railing Glass",
        }
    }
}

/// An axis-aligned box of station geometry, in world space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub min: Vec3,
    pub max: Vec3,
    pub surface: Surface,
}

impl Block {
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }
}

/// A box on a cell face: `rect` spans `u` along `tangent` and `v` up from `base`, and
/// `depth` spans distances along `normal` from `base`.
///
/// `base` is the center of the cell's floor; `tangent` and `normal` are horizontal
/// axis-aligned unit vectors (either sign).
fn face_block(
    base: Vec3,
    tangent: Vec3,
    normal: Vec3,
    rect: Rect,
    depth: (f32, f32),
    surface: Surface,
) -> Block {
    let a = base + tangent * rect.min.x + Vec3::Y * rect.min.y + normal * depth.0;
    let b = base + tangent * rect.max.x + Vec3::Y * rect.max.y + normal * depth.1;
    Block {
        min: a.min(b),
        max: a.max(b),
        surface,
    }
}

/// How far (in m) a door frame reaches out of the face plane on each side: through the
/// wall, and [`FRAME_PROTRUSION`] beyond it.
const FRAME_DEPTH: f32 = WALL_THICKNESS + FRAME_PROTRUSION;

/// The frame around the doorway on face `facing` of `cell`, centered on the face plane and
/// standing out of the walls on both sides.
pub fn door_frame_blocks(cell: IVec3, facing: Facing, settings: &StationSettings) -> Vec<Block> {
    frame_blocks(cell, facing, settings, (-FRAME_DEPTH, FRAME_DEPTH))
}

/// The frame around the doorway on face `facing` of `cell`, spanning `depth` (distances
/// along `facing` from the face plane).
fn frame_blocks(
    cell: IVec3,
    facing: Facing,
    settings: &StationSettings,
    depth: (f32, f32),
) -> Vec<Block> {
    let base = cell_floor_center(cell, settings.cell_size);
    let n = normal(facing);
    let plane = half_along(n, settings.cell_size);
    frame_rects(settings.door_size, FRAME_WIDTH)
        .into_iter()
        .map(|rect| {
            face_block(
                base,
                tangent(facing),
                n,
                rect,
                (plane + depth.0, plane + depth.1),
                Surface::DoorFrame,
            )
        })
        .collect()
}

/// The closed panel filling the doorway on face `facing` of `cell`, centered on the face
/// plane.
pub fn door_panel_block(cell: IVec3, facing: Facing, settings: &StationSettings) -> Block {
    let half = PANEL_THICKNESS * 0.5;
    panel_block(cell, facing, settings, (-half, half))
}

/// The closed panel filling the doorway on face `facing` of `cell`, spanning `depth`
/// (distances along `facing` from the face plane).
fn panel_block(
    cell: IVec3,
    facing: Facing,
    settings: &StationSettings,
    depth: (f32, f32),
) -> Block {
    let base = cell_floor_center(cell, settings.cell_size);
    let n = normal(facing);
    let plane = half_along(n, settings.cell_size);
    let half = settings.door_size.x * 0.5;
    face_block(
        base,
        tangent(facing),
        n,
        Rect::new(-half, 0.0, half, settings.door_size.y),
        (plane + depth.0, plane + depth.1),
        Surface::ClosedDoor,
    )
}

/// A room's light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoomLight {
    pub position: Vec3,
    pub intensity: f32,
    pub range: f32,
}

/// Everything [`regenerate_station`] spawns for a layout, apart from loot.
#[derive(Clone, Debug, Default)]
pub struct StationGeometry {
    pub blocks: Vec<Block>,
    pub lights: Vec<RoomLight>,
}

/// Clear height (in m) of a hallway's corridor: [`StationSettings::hallway_size`], capped by
/// what fits in the room.
fn hallway_height(room: &PlacedRoom, settings: &StationSettings) -> f32 {
    let available = room.size.y as f32 * settings.cell_size.y - 2.0 * SLAB_THICKNESS;
    settings.hallway_size.y.min(available)
}

/// Builds the gray-box geometry and lights of a whole layout.
pub fn station_geometry(layout: &StationLayout, settings: &StationSettings) -> StationGeometry {
    let unique_doors = dedupe_doors(&layout.doors);
    let doors = door_lookup(&unique_doors);
    let mut geometry = StationGeometry::default();
    for room in &layout.rooms {
        room_shell(room, settings, &mut geometry.blocks);
        match room.kind {
            RoomKind::Room => room_walls(room, &doors, settings, &mut geometry.blocks),
            RoomKind::Hallway => hallway_walls(room, &doors, settings, &mut geometry.blocks),
        }
        geometry.lights.push(room_light(room, settings));
    }
    // Frames and panels are centered on the face plane, so either side's cell gives the same
    // blocks. Except on the landing pad's side of a face, where the pad's railings stand
    // against the face plane: there they stop flush with it, keeping their usual depth on the
    // station's side.
    let pad_cells: HashSet<IVec3> = pad_layout(settings).cells.into_iter().collect();
    for (face, kind) in unique_doors {
        let (cell, facing) = face.cell_and_facing();
        // `near` is on `cell`'s side of the face plane (negative), `far` on its neighbour's.
        let clip = |(near, far): (f32, f32)| {
            if pad_cells.contains(&(cell + facing.offset())) {
                (near, 0.0)
            } else if pad_cells.contains(&cell) {
                (0.0, far)
            } else {
                (near, far)
            }
        };
        let frame_depth = clip((-FRAME_DEPTH, FRAME_DEPTH));
        let panel_depth = clip((-PANEL_THICKNESS * 0.5, PANEL_THICKNESS * 0.5));
        match kind {
            // The landing pad has the entrance's frame (and its seal, until now).
            DoorKind::Entrance => {}
            // No room behind the entrance: the pad's frame stays, closed by a panel in place
            // of the `EntranceSeal` that regenerating despawned.
            DoorKind::SealedEntrance => {
                geometry
                    .blocks
                    .push(door_panel_block(cell, facing, settings));
            }
            DoorKind::Open => {
                geometry
                    .blocks
                    .extend(frame_blocks(cell, facing, settings, frame_depth));
            }
            DoorKind::Capped => {
                geometry
                    .blocks
                    .extend(frame_blocks(cell, facing, settings, frame_depth));
                geometry
                    .blocks
                    .push(panel_block(cell, facing, settings, panel_depth));
            }
        }
    }
    geometry
}

/// Why a room def can't be drawn properly by [`station_geometry`], if it can't.
///
/// - A door on an upper layer (connector `cell.y > 0`) opens into mid-air: tall rooms get no
///   floors between their layers.
/// - A hallway more than a cell high only gets walls on its bottom layer.
pub fn unsupported_reason(def: &RoomDef) -> Option<&'static str> {
    if def.kind == RoomKind::Hallway && def.size.y > 1 {
        Some("hallways taller than one cell only get walls on their bottom layer")
    } else if def.connectors.iter().any(|connector| connector.cell.y > 0) {
        Some("doors above the bottom layer open into mid-air (no floors between layers)")
    } else {
        None
    }
}

/// The defs placed in `layout` that [`station_geometry`] can't draw properly, each once, with
/// [`unsupported_reason`].
pub fn unsupported_room_defs<'a>(
    catalog: &'a RoomCatalog,
    layout: &StationLayout,
) -> Vec<(&'a str, &'static str)> {
    let mut seen = HashSet::new();
    layout
        .rooms
        .iter()
        .filter(|room| seen.insert(room.def))
        .filter_map(|room| {
            let def = catalog.rooms.get(room.def)?;
            Some((def.name.as_str(), unsupported_reason(def)?))
        })
        .collect()
}

/// The floor and ceiling slabs of a room: one each over its whole footprint.
fn room_shell(room: &PlacedRoom, settings: &StationSettings, out: &mut Vec<Block>) {
    let min = cell_min(room.origin, settings.cell_size);
    let max = cell_min(room.origin + room.size.as_ivec3(), settings.cell_size);
    out.push(Block {
        min: Vec3::new(min.x, min.y - SLAB_THICKNESS, min.z),
        max: Vec3::new(max.x, min.y, max.z),
        surface: Surface::Floor,
    });
    let (ceiling_bottom, ceiling_top) = match room.kind {
        RoomKind::Room => (max.y - 2.0 * SLAB_THICKNESS, max.y - SLAB_THICKNESS),
        RoomKind::Hallway => {
            let height = min.y + hallway_height(room, settings);
            (height, height + SLAB_THICKNESS)
        }
    };
    out.push(Block {
        min: Vec3::new(min.x, ceiling_bottom, min.z),
        max: Vec3::new(max.x, ceiling_top, max.z),
        surface: Surface::Ceiling,
    });
}

/// Whether walls on face `facing` run along the X axis (the face is a Z face).
fn runs_along_x(facing: Facing) -> bool {
    matches!(facing, Facing::PosZ | Facing::NegZ)
}

/// A room's walls: one per cell face leading out of the room, against the face inside the
/// cell, with an opening ([`door_opening`]) where a doorway is.
///
/// Walls stand on the floor slab and stop under the ceiling slab, so they never overlap
/// either; a tall room's wall is one piece per layer, stacked. Where two walls of a cell
/// meet in a corner, the one on the X face (running along Z) takes the corner and the one
/// on the Z face stops against it.
fn room_walls(
    room: &PlacedRoom,
    doors: &HashMap<FaceKey, DoorKind>,
    settings: &StationSettings,
    out: &mut Vec<Block>,
) {
    let cell_size = settings.cell_size;
    let ceiling = cell_min(room.end(), cell_size).y - 2.0 * SLAB_THICKNESS;
    for cell in room.cells() {
        let base = cell_floor_center(cell, cell_size);
        let top = (ceiling - base.y).min(cell_size.y);
        let walled = |facing: Facing| !room.contains(cell + facing.offset());
        for facing in FACINGS.into_iter().filter(|&facing| walled(facing)) {
            let (n, t) = (normal(facing), tangent(facing));
            let plane = half_along(n, cell_size);
            let half_t = half_along(t, cell_size);
            let trim = |end: Facing| {
                if runs_along_x(facing) && walled(end) {
                    WALL_THICKNESS
                } else {
                    0.0
                }
            };
            let wall = Rect::new(
                -half_t + trim(facing_toward(-t)),
                0.0,
                half_t - trim(facing_toward(t)),
                top,
            );
            let opening = doors
                .contains_key(&FaceKey::new(cell, facing))
                .then(|| door_opening(settings));
            for rect in wall_rects(wall, opening) {
                out.push(face_block(
                    base,
                    t,
                    n,
                    rect,
                    (plane - WALL_THICKNESS, plane),
                    Surface::RoomWall,
                ));
            }
        }
    }
}

/// A hallway's walls: a corridor [`StationSettings::hallway_size`] wide and high, centered
/// in its bottom layer of cells, standing on the floor slab and under the ceiling slab.
///
/// Per cell, a face is *connected* if the hallway continues through it or a doorway sits on
/// it. The corridor is a central square plus an arm out to each connected face. On each of
/// the four sides of the square, a line of wall [`WALL_THICKNESS`] thick runs along the
/// corridor's edge, made of up to five spans:
/// - the middle, across the square, if that face isn't connected;
/// - a corner column at each end, owned by the lines on the X faces so no two overlap;
/// - an arm's side wall beyond each corner, out to the cell face, if the face on that side
///   is connected.
///
/// A doorway face also gets an end wall across its arm, on the cell face between the arm's
/// side walls, with the opening. A face the hallway continues through gets nothing, so a
/// multi-cell hallway has no walls between its own cells.
fn hallway_walls(
    room: &PlacedRoom,
    doors: &HashMap<FaceKey, DoorKind>,
    settings: &StationSettings,
    out: &mut Vec<Block>,
) {
    let cell_size = settings.cell_size;
    let inner = settings.hallway_size.x * 0.5;
    let outer = inner + WALL_THICKNESS;
    let height = hallway_height(room, settings);
    for cell in room.cells().filter(|cell| cell.y == room.origin.y) {
        let base = cell_floor_center(cell, cell_size);
        let in_room = |facing: Facing| room.contains(cell + facing.offset());
        let has_door = |facing: Facing| doors.contains_key(&FaceKey::new(cell, facing));
        let connected = |facing: Facing| in_room(facing) || has_door(facing);
        for facing in FACINGS {
            let (n, t) = (normal(facing), tangent(facing));
            let half_t = half_along(t, cell_size);
            let corners = !runs_along_x(facing);
            let spans = [
                (connected(facing_toward(-t)), (-half_t, -outer)),
                (corners, (-outer, -inner)),
                (!connected(facing), (-inner, inner)),
                (corners, (inner, outer)),
                (connected(facing_toward(t)), (outer, half_t)),
            ];
            // Merge touching spans into one block each.
            let mut merged: Vec<(f32, f32)> = Vec::new();
            for (_, (start, end)) in spans.into_iter().filter(|(present, _)| *present) {
                match merged.last_mut() {
                    Some(last) if (last.1 - start).abs() < 1e-4 => last.1 = end,
                    _ => merged.push((start, end)),
                }
            }
            for (start, end) in merged {
                out.push(face_block(
                    base,
                    t,
                    n,
                    Rect::new(start, 0.0, end, height),
                    (inner, outer),
                    Surface::HallwayWall,
                ));
            }
            if has_door(facing) && !in_room(facing) {
                let plane = half_along(n, cell_size);
                let wall = Rect::new(-inner, 0.0, inner, height);
                for rect in wall_rects(wall, Some(door_opening(settings))) {
                    out.push(face_block(
                        base,
                        t,
                        n,
                        rect,
                        (plane - WALL_THICKNESS, plane),
                        Surface::HallwayWall,
                    ));
                }
            }
        }
    }
}

/// One shadowless point light under the ceiling of a room, brighter for bigger rooms.
fn room_light(room: &PlacedRoom, settings: &StationSettings) -> RoomLight {
    let min = cell_min(room.origin, settings.cell_size);
    let max = cell_min(room.origin + room.size.as_ivec3(), settings.cell_size);
    let floor_cells = (room.size.x * room.size.z) as f32;
    let (height, lumens) = match room.kind {
        RoomKind::Room => (
            max.y - 2.0 * SLAB_THICKNESS - 0.6,
            ROOM_LUMENS_PER_CELL * floor_cells,
        ),
        RoomKind::Hallway => (
            min.y + hallway_height(room, settings) - 0.4,
            HALLWAY_LUMENS_PER_CELL * floor_cells,
        ),
    };
    let center = (min + max) * 0.5;
    RoomLight {
        position: Vec3::new(center.x, height, center.z),
        intensity: lumens,
        range: (max - min).length() * 0.5 + settings.cell_size.y,
    }
}

/// Where the landing pad and the things on it are, derived from
/// [`StationSettings::entrance`].
#[derive(Clone, Debug, PartialEq)]
pub struct PadLayout {
    /// Grid cells the pad covers, the entrance cell among them. A station room in any of these
    /// would cut through the pad.
    pub cells: Vec<IVec3>,
    /// The pad's deck. Its top is the entrance cell's floor.
    pub deck: Block,
    /// Unit vector from the pad towards the station.
    pub forward: Vec3,
    /// Center of the entrance door's threshold.
    pub door: Vec3,
    /// Where the button's pedestal stands.
    pub button: Vec3,
    /// Where the player's capsule spawns.
    pub spawn: Vec3,
}

/// Lays out the landing pad for `settings`.
pub fn pad_layout(settings: &StationSettings) -> PadLayout {
    let Entrance { cell, facing } = settings.entrance;
    let cell_size = settings.cell_size;
    let forward = normal(facing);
    let side = tangent(facing);
    let back = -facing.offset();
    let across = side.as_ivec3();
    let half_width = PAD_WIDTH_CELLS / 2;
    let cells: Vec<IVec3> = (0..PAD_DEPTH_CELLS)
        .flat_map(|depth| {
            (-half_width..=half_width).map(move |offset| cell + back * depth + across * offset)
        })
        .collect();
    let (mut min, mut max) = (Vec3::MAX, Vec3::MIN);
    for &pad_cell in &cells {
        min = min.min(cell_min(pad_cell, cell_size));
        max = max.max(cell_min(pad_cell + IVec3::ONE, cell_size));
    }
    let floor = cell_min(cell, cell_size).y;
    let deck = Block {
        min: Vec3::new(min.x, floor - PAD_THICKNESS, min.z),
        max: Vec3::new(max.x, floor, max.z),
        surface: Surface::Floor,
    };
    let door = cell_floor_center(cell, cell_size) + forward * half_along(forward, cell_size);
    PadLayout {
        cells,
        deck,
        forward,
        door,
        button: door - forward * BUTTON_DISTANCE,
        spawn: door - forward * SPAWN_DISTANCE + Vec3::Y * SPAWN_HEIGHT,
    }
}

/// The player's spawn transform: on the landing pad, behind the button, turned to face the
/// entrance door.
///
/// The player's own rotation doesn't steer ahoy's controller (its camera's yaw does, through
/// `CharacterLook`); [`fall_reset`](crate::fall_reset) turns the camera to match it.
pub fn player_spawn(settings: &StationSettings) -> Transform {
    let pad = pad_layout(settings);
    Transform::from_translation(pad.spawn)
        .with_rotation(Quat::from_rotation_y(yaw_toward(pad.forward)))
}

/// The yaw (rotation about +Y) that turns Bevy's forward (-Z) to look along the horizontal
/// `direction`.
pub fn yaw_toward(direction: Vec3) -> f32 {
    (-direction.x).atan2(-direction.z)
}

/// The railings around the landing pad: one along each side edge, one along the back edge,
/// and one either side of the entrance door frame on the front edge, flush against the
/// frame's jambs. The door is the only way off the pad.
///
/// Each is a solid block (its collider) [`RAILING_HEIGHT`] tall, standing on the deck inside
/// its edge; [`railing_parts`] dresses it up as a railing. The front and back ones fit
/// between the side ones, so no two overlap.
pub fn pad_railings(pad: &PadLayout, settings: &StationSettings) -> Vec<Block> {
    let side = tangent(settings.entrance.facing);
    let back = -pad.forward;
    let size = pad.deck.size();
    let half_width = (size * side.abs()).element_sum() * 0.5;
    let depth = (size * back.abs()).element_sum();
    let jamb = settings.door_size.x * 0.5 + FRAME_WIDTH;
    let t = RAILING_THICKNESS;
    // (u along `side` from the door, w from the front edge towards the back.)
    let spans = [
        // Sides.
        ((-half_width, -half_width + t), (0.0, depth)),
        ((half_width - t, half_width), (0.0, depth)),
        // Back.
        ((-half_width + t, half_width - t), (depth - t, depth)),
        // Front, either side of the door frame.
        ((-half_width + t, -jamb), (0.0, t)),
        ((jamb, half_width - t), (0.0, t)),
    ];
    spans
        .into_iter()
        .filter(|((u0, u1), _)| u1 - u0 > 1e-4)
        .map(|((u0, u1), depth)| {
            face_block(
                pad.door,
                side,
                back,
                Rect::new(u0, 0.0, u1, RAILING_HEIGHT),
                depth,
                Surface::Railing,
            )
        })
        .collect()
}

/// The visible pieces of a railing `block`: a kick plate along the bottom, a top rail,
/// posts at both ends and at most [`RAILING_POST_SPACING`] apart, and glass panes between
/// them. Together they fill the block's outline, which is what collides.
pub fn railing_parts(block: Block) -> Vec<Block> {
    let size = block.size();
    let along = if size.x >= size.z { Vec3::X } else { Vec3::Z };
    let across = Vec3::X + Vec3::Z - along;
    let (start, length) = (block.min.dot(along), size.dot(along));
    let (bottom, top) = (block.min.y, block.max.y);
    let mid_bottom = bottom + RAILING_KICK_HEIGHT;
    let mid_top = top - RAILING_TOP_RAIL;
    // A box spanning `a..b` along, `c..d` across and `y0..y1` up.
    let piece = |(a, b): (f32, f32), (c, d): (f32, f32), (y0, y1): (f32, f32), surface| {
        let min = along * a + across * c + Vec3::Y * y0;
        let max = along * b + across * d + Vec3::Y * y1;
        Block { min, max, surface }
    };
    let full_along = (start, start + length);
    let full_across = (block.min.dot(across), block.max.dot(across));
    let center_across = (full_across.0 + full_across.1) * 0.5;
    let glass_across = (
        center_across - RAILING_GLASS_THICKNESS * 0.5,
        center_across + RAILING_GLASS_THICKNESS * 0.5,
    );
    let mut parts = vec![
        piece(
            full_along,
            full_across,
            (bottom, mid_bottom),
            Surface::Railing,
        ),
        piece(full_along, full_across, (mid_top, top), Surface::Railing),
    ];
    if mid_top <= mid_bottom {
        return parts;
    }
    let post = RAILING_POST_WIDTH.min(length);
    let gaps = ((length - post) / RAILING_POST_SPACING).ceil().max(1.0) as usize;
    let step = (length - post) / gaps as f32;
    let mut previous_end = None;
    for i in 0..=gaps {
        let post_start = start + step * i as f32;
        if let Some(previous_end) = previous_end
            && post_start - previous_end > 1e-4
        {
            parts.push(piece(
                (previous_end, post_start),
                glass_across,
                (mid_bottom, mid_top),
                Surface::Glass,
            ));
        }
        parts.push(piece(
            (post_start, post_start + post),
            full_across,
            (mid_bottom, mid_top),
            Surface::Railing,
        ));
        previous_end = Some(post_start + post);
    }
    parts
}

/// How far the button cap is pushed in, `progress` (0..=1) through a press.
fn press_depth(progress: f32) -> f32 {
    (progress.clamp(0.0, 1.0) * PI).sin() * BUTTON_PRESS_DEPTH
}

// ---------------------------------------------------------------------------------------
// Spawning
// ---------------------------------------------------------------------------------------

/// Shared materials of the station's geometry, one per [`Surface`].
#[derive(Resource, Debug)]
struct StationMaterials(HashMap<Surface, Handle<StandardMaterial>>);

impl FromWorld for StationMaterials {
    fn from_world(world: &mut World) -> Self {
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let glass = materials.add(StandardMaterial {
            base_color: Color::srgba(0.55, 0.75, 0.90, 0.18),
            alpha_mode: AlphaMode::Blend,
            perceptual_roughness: 0.1,
            reflectance: 0.6,
            ..default()
        });
        let mut material = |color: Color, emissive: LinearRgba| {
            materials.add(StandardMaterial {
                base_color: color,
                emissive,
                perceptual_roughness: 0.85,
                ..default()
            })
        };
        let none = LinearRgba::BLACK;
        Self(HashMap::from([
            (
                Surface::RoomWall,
                material(Color::srgb(0.62, 0.64, 0.67), none),
            ),
            (
                Surface::HallwayWall,
                material(Color::srgb(0.36, 0.42, 0.50), none),
            ),
            (
                Surface::Floor,
                material(Color::srgb(0.30, 0.31, 0.33), none),
            ),
            (
                Surface::Ceiling,
                material(Color::srgb(0.48, 0.49, 0.52), none),
            ),
            (
                Surface::DoorFrame,
                material(Color::srgb(0.80, 0.62, 0.18), none),
            ),
            (
                Surface::ClosedDoor,
                material(
                    Color::srgb(0.80, 0.24, 0.10),
                    LinearRgba::rgb(0.25, 0.04, 0.01),
                ),
            ),
            (
                Surface::Railing,
                material(Color::srgb(0.85, 0.66, 0.12), none),
            ),
            (Surface::Glass, glass),
        ]))
    }
}

impl StationMaterials {
    fn get(&self, surface: Surface) -> Handle<StandardMaterial> {
        self.0.get(&surface).cloned().unwrap_or_default()
    }
}

/// Cuboid meshes of geometry pieces, shared by every piece of the same size (to the
/// millimetre), so regenerating the station doesn't add a mesh asset per piece.
#[derive(Resource, Debug, Default)]
pub struct BlockMeshes(HashMap<[u32; 3], Handle<Mesh>>);

impl BlockMeshes {
    /// The cuboid mesh of `size`, made on first use.
    fn get(&mut self, size: Vec3, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
        let key = mesh_size_key(size);
        self.0
            .entry(key)
            .or_insert_with(|| {
                meshes.add(Cuboid::from_size(UVec3::from_array(key).as_vec3() / 1000.0))
            })
            .clone()
    }
}

/// `size` in whole millimetres, the key of [`BlockMeshes`].
fn mesh_size_key(size: Vec3) -> [u32; 3] {
    (size * 1000.0)
        .round()
        .max(Vec3::ZERO)
        .as_uvec3()
        .to_array()
}

/// A static gray box for the landing pad.
fn pad_box(name: &'static str, block: Block, color: Color) -> impl Scene {
    let size = block.size();
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let mesh = Mesh::from(Cuboid::from_size(size));
    let transform = Transform::from_translation(block.center());
    bsn! {
        Name(name)
        RigidBody::Static
        collider
        Mesh3d(asset_value(mesh))
        MeshMaterial3d::<StandardMaterial>(asset_value(color))
        transform
    }
}

/// The button on its pedestal, standing at `position` on the pad.
fn generate_button(position: Vec3) -> impl Scene {
    let transform = Transform::from_translation(position);
    let pedestal_center = Vec3::Y * PEDESTAL_SIZE.y * 0.5;
    let cap_center = Vec3::Y * (PEDESTAL_SIZE.y + BUTTON_HEIGHT * 0.5);
    let collider = Collider::compound(vec![
        (
            pedestal_center,
            Quat::IDENTITY,
            Collider::cuboid(PEDESTAL_SIZE.x, PEDESTAL_SIZE.y, PEDESTAL_SIZE.z),
        ),
        (
            cap_center,
            Quat::IDENTITY,
            Collider::cylinder(BUTTON_RADIUS, BUTTON_HEIGHT),
        ),
    ]);
    let label = FloatingLabel(BUTTON_LABEL.to_owned());
    let hidden = LabelShown(false);
    let offset = LabelOffset(BUTTON_LABEL_OFFSET);
    let pedestal_mesh = Mesh::from(Cuboid::from_size(PEDESTAL_SIZE));
    let pedestal_transform = Transform::from_translation(pedestal_center);
    let cap_mesh = Mesh::from(Cylinder::new(BUTTON_RADIUS, BUTTON_HEIGHT));
    let cap_transform = Transform::from_translation(cap_center);
    let cap = ButtonCap { rest: cap_center };
    bsn! {
        Name("Station Button")
        GenerateButton
        label
        hidden
        offset
        RigidBody::Static
        collider
        transform
        Visibility
        Children [
            Mesh3d(asset_value(pedestal_mesh))
            MeshMaterial3d::<StandardMaterial>(asset_value(PEDESTAL_COLOR))
            pedestal_transform
            --
            cap
            Mesh3d(asset_value(cap_mesh))
            MeshMaterial3d::<StandardMaterial>(asset_value(BUTTON_COLOR))
            cap_transform
        ]
    }
}

/// Spawns the landing pad: deck, railings, the sealed entrance frame, the button and a light.
fn spawn_landing_pad(
    settings: Res<StationSettings>,
    materials: Res<StationMaterials>,
    mut block_meshes: ResMut<BlockMeshes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    let pad = pad_layout(&settings);
    commands.spawn_scene(pad_box("Landing Pad", pad.deck, PAD_COLOR));
    // Each railing collides as one solid block; its pieces are only for show.
    commands
        .spawn((
            Name::new("Landing Pad Railings"),
            RigidBody::Static,
            Transform::default(),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for railing in pad_railings(&pad, &settings) {
                let size = railing.size();
                parent.spawn((
                    Name::new(railing.surface.name()),
                    Collider::cuboid(size.x, size.y, size.z),
                    Transform::from_translation(railing.center()),
                ));
                for part in railing_parts(railing) {
                    parent.spawn(mesh_bundle(
                        part,
                        &materials,
                        &mut block_meshes,
                        &mut meshes,
                    ));
                }
            }
        });
    let Entrance { cell, facing } = settings.entrance;
    commands
        .spawn((
            Name::new("Station Entrance"),
            RigidBody::Static,
            Transform::default(),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for block in door_frame_blocks(cell, facing, &settings) {
                parent.spawn(block_bundle(
                    block,
                    &materials,
                    &mut block_meshes,
                    &mut meshes,
                ));
            }
            parent.spawn((
                EntranceSeal,
                block_bundle(
                    door_panel_block(cell, facing, &settings),
                    &materials,
                    &mut block_meshes,
                    &mut meshes,
                ),
            ));
        });
    commands.spawn_scene(generate_button(pad.button));
    // Space is dark; light the door and the button.
    commands.spawn((
        Name::new("Landing Pad Light"),
        PointLight {
            intensity: 400_000.0,
            range: 30.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation((pad.door + pad.button) * 0.5 + Vec3::Y * 6.0),
    ));
}

/// Mesh, material and collider of one geometry piece, for a child of a static body.
fn block_bundle(
    block: Block,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> impl Bundle {
    let size = block.size();
    (
        Collider::cuboid(size.x, size.y, size.z),
        mesh_bundle(block, materials, block_meshes, meshes),
    )
}

/// Mesh and material of one geometry piece, without a collider.
fn mesh_bundle(
    block: Block,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> impl Bundle {
    (
        Name::new(block.surface.name()),
        Mesh3d(block_meshes.get(block.size(), meshes)),
        MeshMaterial3d(materials.get(block.surface)),
        Transform::from_translation(block.center()),
    )
}

/// Updates [`ButtonTarget`]: a ray from the player's camera, ignoring the player and the
/// prop they hold, that hits a [`GenerateButton`] within [`BUTTON_REACH`].
fn update_button_target(
    camera: Query<(&GlobalTransform, Option<&Holding>), With<CharacterControllerCameraOf>>,
    spatial: SpatialQuery,
    buttons: Query<(), With<GenerateButton>>,
    mut target: ResMut<ButtonTarget>,
) {
    let found = camera.single().ok().and_then(|(transform, holding)| {
        let filter = pickup_query_filter().with_excluded_entities(holding.map(|held| held.0));
        let hit = spatial.cast_ray(
            transform.translation(),
            transform.forward(),
            BUTTON_REACH,
            true,
            &filter,
        )?;
        buttons.contains(hit.entity).then_some(hit.entity)
    });
    target.set_if_neq(ButtonTarget(found));
}

/// Shows the label of the targeted button and hides the others'.
fn show_button_label(
    target: Res<ButtonTarget>,
    mut buttons: Query<(Entity, &mut LabelShown), With<GenerateButton>>,
) {
    for (button, mut shown) in &mut buttons {
        shown.set_if_neq(LabelShown(target.0 == Some(button)));
    }
}

/// Presses the targeted button (if any) when [`Interact`] fires.
///
/// Reads the [`ButtonTarget`] of the previous frame: input fires in [`PreUpdate`], before
/// this frame's target is worked out in [`PostUpdate`].
fn press_targeted_button(
    _fire: On<Fire<Interact>>,
    target: Res<ButtonTarget>,
    mut commands: Commands,
) {
    let Some(button) = target.0 else {
        return;
    };
    commands.entity(button).try_insert(ButtonPress::default());
    commands.trigger(RegenerateStation);
}

/// Sinks the cap of a pressed button and flashes it, then puts it back.
fn animate_button_press(
    time: Res<Time>,
    mut buttons: Query<(Entity, &mut ButtonPress, &Children)>,
    mut caps: Query<(
        &ButtonCap,
        &mut Transform,
        &MeshMaterial3d<StandardMaterial>,
    )>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut commands: Commands,
) {
    for (button, mut press, children) in &mut buttons {
        press.0.tick(time.delta());
        let finished = press.0.is_finished();
        let progress = if finished { 1.0 } else { press.0.fraction() };
        for &child in children {
            let Ok((cap, mut transform, material)) = caps.get_mut(child) else {
                continue;
            };
            transform.translation = cap.rest - Vec3::Y * press_depth(progress);
            if let Some(mut material) = materials.get_mut(&material.0) {
                material.emissive = BUTTON_FLASH * (1.0 - progress);
            }
        }
        if finished {
            commands.entity(button).remove::<ButtonPress>();
        }
    }
}

/// Replaces the station: despawns the old one and its loot, generates a new layout, and
/// spawns its geometry and loot. See the [module docs](self).
fn regenerate_station(
    _regenerate: On<RegenerateStation>,
    settings: Res<StationSettings>,
    catalog: Res<StationCatalog>,
    catalogs: Res<Assets<RoomCatalog>>,
    materials: Res<StationMaterials>,
    mut block_meshes: ResMut<BlockMeshes>,
    mut meshes: ResMut<Assets<Mesh>>,
    old: Query<Entity, Or<(With<StationRoot>, With<StationLoot>, With<EntranceSeal>)>>,
    mut current: ResMut<CurrentStation>,
    // `(def name, reason)`s already warned about, so each is warned about once.
    mut warned: Local<HashSet<(String, &'static str)>>,
    mut commands: Commands,
) {
    // Held loot too: see "Held loot" in the module docs.
    for entity in &old {
        commands.entity(entity).despawn();
    }

    let catalog = catalog.get(&catalogs);
    let layout = planetes_station_gen::generate(catalog, &settings.generator, settings.entrance);
    for (name, reason) in unsupported_room_defs(catalog, &layout) {
        if warned.insert((name.to_owned(), reason)) {
            warn!("Room def \"{name}\" isn't fully supported by the sandbox renderer: {reason}");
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

    let geometry = station_geometry(&layout, &settings);
    commands
        .spawn((
            Name::new("Station"),
            StationRoot,
            RigidBody::Static,
            Transform::default(),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for &block in &geometry.blocks {
                parent.spawn(block_bundle(
                    block,
                    &materials,
                    &mut block_meshes,
                    &mut meshes,
                ));
            }
            for light in &geometry.lights {
                parent.spawn((
                    Name::new("Room Light"),
                    PointLight {
                        intensity: light.intensity,
                        range: light.range,
                        shadow_maps_enabled: false,
                        ..default()
                    },
                    Transform::from_translation(light.position),
                ));
            }
        });

    for loot in plan_loot(&layout, &settings) {
        match loot {
            LootPick::Item(kind, transform) => commands.spawn_scene(props::item(kind, transform)),
            LootPick::Heavy(kind, transform) => commands.spawn_scene(props::heavy(kind, transform)),
        }
        .insert(StationLoot);
    }
    current.0 = Some(layout);
}

/// One loot prop to spawn, and where.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LootPick {
    Item(ItemKind, Transform),
    Heavy(HeavyKind, Transform),
}

/// The loot of a layout, one [`LootPick`] per [`LootSpawn`], drawn from an RNG seeded from
/// [`StationLayout::seed`]: the same layout always gets the same loot.
pub fn plan_loot(layout: &StationLayout, settings: &StationSettings) -> Vec<LootPick> {
    let mut rng = StdRng::seed_from_u64(layout.seed ^ LOOT_SEED_SALT);
    layout
        .loot
        .iter()
        .map(|spawn| pick_loot(spawn, layout, settings, &mut rng))
        .collect()
}

/// Picks the loot prop of a [`LootSpawn`]: usually a random item, dropped from a little
/// above the floor near the cell's center, sometimes a heavy prop in a big room.
fn pick_loot(
    spawn: &LootSpawn,
    layout: &StationLayout,
    settings: &StationSettings,
    rng: &mut impl Rng,
) -> LootPick {
    let room = layout.rooms.get(spawn.room);
    let is_hallway = room.is_some_and(|room| room.kind == RoomKind::Hallway);
    let big_room = room.is_some_and(|room| {
        room.kind == RoomKind::Room && room.size.x * room.size.z >= HEAVY_LOOT_MIN_CELLS
    });
    // Half the floor space around the cell center that is clear of walls.
    let clear_half = if is_hallway {
        settings.hallway_size.x * 0.5
    } else {
        settings.cell_size.x.min(settings.cell_size.z) * 0.5 - WALL_THICKNESS
    };
    let floor = cell_floor_center(spawn.cell, settings.cell_size);
    // A random spot on the floor where a prop of `radius` stays clear of the walls.
    let spot = |rng: &mut dyn Rng, radius: f32| {
        let limit = clear_half - radius - 0.1;
        if limit <= 0.0 {
            return floor;
        }
        floor
            + Vec3::new(
                rng.random_range(-limit..limit),
                0.0,
                rng.random_range(-limit..limit),
            )
    };

    if big_room && rng.random_range(0.0..1.0) < HEAVY_LOOT_CHANCE {
        let kind = HeavyKind::ALL[rng.random_range(0..HeavyKind::ALL.len())];
        let parts = kind.parts();
        let position = spot(rng, props::parts_bounding_radius(&parts));
        // Upright with a random yaw, a small gap above the floor to settle.
        let transform =
            Transform::from_translation(position + Vec3::Y * (props::parts_bottom(&parts) + 0.05))
                .with_rotation(Quat::from_rotation_y(rng.random_range(0.0..TAU)));
        return LootPick::Heavy(kind, transform);
    }

    let kind = ItemKind::ALL[rng.random_range(0..ItemKind::ALL.len())];
    let radius = props::parts_bounding_radius(&kind.parts());
    let position = spot(rng, radius);
    // Random orientation, dropped from a little above the floor so it tumbles and settles.
    let height = radius + rng.random_range(0.1..0.4);
    let rotation = Quat::from_euler(
        EulerRot::YXZ,
        rng.random_range(0.0..TAU),
        rng.random_range(-PI..PI),
        rng.random_range(-PI..PI),
    );
    LootPick::Item(
        kind,
        Transform::from_translation(position + Vec3::Y * height).with_rotation(rotation),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::math::UVec3;
    use planetes_station_gen::ConnectorDef;

    fn settings() -> StationSettings {
        StationSettings::default()
    }

    fn room(kind: RoomKind, origin: IVec3, size: UVec3) -> PlacedRoom {
        PlacedRoom {
            def: 0,
            kind,
            origin,
            size,
            quarter_turns: 0,
            depth: 1,
        }
    }

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).abs().max_element() < 1e-4
    }

    /// The door map the walls see for raw `doors`, as [`station_geometry`] builds it.
    fn door_map(doors: &[Doorway]) -> HashMap<FaceKey, DoorKind> {
        door_lookup(&dedupe_doors(doors))
    }

    #[test]
    fn face_block_spans_the_rect_on_the_face() {
        // The +X face of a 4 x 3.5 x 4 cell at (1, 2, -1), whose floor center is (6, 7, -2).
        let base = cell_floor_center(IVec3::new(1, 2, -1), Vec3::new(4.0, 3.5, 4.0));
        let block = face_block(
            base,
            tangent(Facing::PosX),
            normal(Facing::PosX),
            Rect::new(-2.0, 0.0, 1.0, 3.0),
            (1.8, 2.0),
            Surface::RoomWall,
        );
        assert!(approx(block.min, Vec3::new(7.8, 7.0, -4.0)));
        assert!(approx(block.max, Vec3::new(8.0, 10.0, -1.0)));
        // A negative normal flips the depth to the other side of the center.
        let block = face_block(
            base,
            tangent(Facing::NegZ),
            normal(Facing::NegZ),
            Rect::new(-1.0, 0.0, 1.0, 1.0),
            (1.8, 2.0),
            Surface::RoomWall,
        );
        assert!(approx(block.min, Vec3::new(5.0, 7.0, -4.0)));
        assert!(approx(block.max, Vec3::new(7.0, 8.0, -3.8)));
    }

    #[test]
    fn face_keys_match_from_both_sides() {
        let cell = IVec3::new(3, 1, -2);
        for facing in FACINGS {
            let neighbour = cell + facing.offset();
            assert_eq!(
                FaceKey::new(cell, facing),
                FaceKey::new(neighbour, facing.opposite()),
                "{facing:?}"
            );
        }
        // Different faces of the same cell differ.
        assert_ne!(
            FaceKey::new(cell, Facing::PosX),
            FaceKey::new(cell, Facing::NegX)
        );
        assert_ne!(
            FaceKey::new(cell, Facing::PosX),
            FaceKey::new(cell, Facing::PosZ)
        );
    }

    #[test]
    fn door_lookup_finds_doorways_from_either_side() {
        let doors = [
            Doorway {
                cell: IVec3::ZERO,
                facing: Facing::PosX,
                state: DoorState::Open {
                    a: RoomRef::Room(0),
                    b: RoomRef::Room(1),
                },
            },
            // The generator lists the entrance from the pad's cell, facing into the room.
            Doorway {
                cell: IVec3::new(0, 0, 1),
                facing: Facing::NegZ,
                state: DoorState::Open {
                    a: RoomRef::Entrance,
                    b: RoomRef::Room(0),
                },
            },
            Doorway {
                cell: IVec3::ZERO,
                facing: Facing::NegZ,
                state: DoorState::Capped {
                    room: RoomRef::Room(0),
                },
            },
        ];
        let lookup = door_map(&doors);
        // Room 1's wall finds the door room 0 listed.
        assert_eq!(
            lookup.get(&FaceKey::new(IVec3::X, Facing::NegX)),
            Some(&DoorKind::Open)
        );
        // Room 0's wall finds the entrance listed from the pad's side.
        assert_eq!(
            lookup.get(&FaceKey::new(IVec3::ZERO, Facing::PosZ)),
            Some(&DoorKind::Entrance)
        );
        assert_eq!(
            lookup.get(&FaceKey::new(IVec3::new(0, 0, -1), Facing::PosZ)),
            Some(&DoorKind::Capped)
        );
        assert_eq!(lookup.get(&FaceKey::new(IVec3::ZERO, Facing::NegX)), None);
    }

    #[test]
    fn wall_without_door_is_one_piece() {
        let wall = Rect::new(-2.0, 0.0, 2.0, 3.3);
        assert_eq!(wall_rects(wall, None), vec![wall]);
    }

    #[test]
    fn wall_with_door_leaves_the_opening() {
        let door = Vec2::new(1.6, 2.4);
        // Off center, as a wall trimmed at one corner is.
        let wall = Rect::new(-2.0, 0.0, 1.8, 3.3);
        let rects = wall_rects(wall, Some(door));
        assert_eq!(rects.len(), 3);
        let area: f32 = rects.iter().map(|rect| rect.width() * rect.height()).sum();
        // The whole wall minus the opening.
        let expected = 3.8 * 3.3 - door.x * door.y;
        assert!((area - expected).abs() < 1e-4, "{area} vs {expected}");
        // Nothing overlaps the opening, or another piece, or leaves the wall.
        let opening = Rect::new(-0.8, 0.0, 0.8, 2.4);
        for (i, rect) in rects.iter().enumerate() {
            assert!(rect.intersect(opening).is_empty(), "{rect:?}");
            assert_eq!(rect.intersect(wall), *rect);
            for other in &rects[i + 1..] {
                assert!(rect.intersect(*other).is_empty(), "{rect:?} / {other:?}");
            }
        }
    }

    #[test]
    fn door_as_wide_as_the_wall_leaves_only_the_lintel() {
        let rects = wall_rects(Rect::new(-1.0, 0.0, 1.0, 3.0), Some(Vec2::new(2.0, 2.5)));
        assert_eq!(rects, vec![Rect::new(-1.0, 2.5, 1.0, 3.0)]);
    }

    #[test]
    fn frame_fills_the_door_opening() {
        let settings = settings();
        let opening = door_opening(&settings);
        let frame_area: f32 = frame_rects(settings.door_size, FRAME_WIDTH)
            .iter()
            .map(|rect| rect.width() * rect.height())
            .sum();
        let door_area = settings.door_size.x * settings.door_size.y;
        assert!((frame_area + door_area - opening.x * opening.y).abs() < 1e-3);
    }

    #[test]
    fn frame_surrounds_the_opening() {
        let door = Vec2::new(2.0, 3.0);
        let [left, right, header] = frame_rects(door, 0.1);
        let opening = Rect::new(-1.0, 0.0, 1.0, 3.0);
        for rect in [left, right, header] {
            assert!(rect.intersect(opening).is_empty(), "{rect:?}");
        }
        assert_eq!(left.max.x, -1.0);
        assert_eq!(right.min.x, 1.0);
        assert_eq!(header.min.y, 3.0);
    }

    #[test]
    fn wall_blocks_sit_inside_their_cell_against_the_face() {
        let settings = settings();
        let single = room(RoomKind::Room, IVec3::ZERO, UVec3::ONE);
        let mut blocks = Vec::new();
        room_walls(&single, &HashMap::new(), &settings, &mut blocks);
        assert_eq!(blocks.len(), 4);
        let cell_max = settings.cell_size;
        for block in &blocks {
            assert!(block.min.x >= -1e-4 && block.min.z >= -1e-4, "{block:?}");
            assert!(block.max.x <= cell_max.x + 1e-4, "{block:?}");
            assert!(block.max.z <= cell_max.z + 1e-4, "{block:?}");
        }
        // The +X wall is flush with the face at x = cell_size.x.
        assert!(
            blocks
                .iter()
                .any(|block| (block.max.x - cell_max.x).abs() < 1e-4
                    && (block.size().x - WALL_THICKNESS).abs() < 1e-4)
        );
    }

    #[test]
    fn neighbouring_rooms_both_open_a_shared_doorway() {
        let settings = settings();
        let a = room(RoomKind::Room, IVec3::ZERO, UVec3::ONE);
        let b = room(RoomKind::Room, IVec3::X, UVec3::ONE);
        // Listed once, from `a`'s side.
        let doors = door_map(&[Doorway {
            cell: IVec3::ZERO,
            facing: Facing::PosX,
            state: DoorState::Open {
                a: RoomRef::Room(0),
                b: RoomRef::Room(1),
            },
        }]);
        for placed in [&a, &b] {
            let mut blocks = Vec::new();
            room_walls(placed, &doors, &settings, &mut blocks);
            // Three walls plus a wall split around the door.
            assert_eq!(blocks.len(), 3 + 3, "{placed:?}");
        }
    }

    #[test]
    fn tall_rooms_have_no_floors_between_layers() {
        let settings = settings();
        let tall = room(RoomKind::Room, IVec3::ZERO, UVec3::new(2, 2, 1));
        let mut blocks = Vec::new();
        room_shell(&tall, &settings, &mut blocks);
        let floors: Vec<_> = blocks
            .iter()
            .filter(|block| block.surface == Surface::Floor)
            .collect();
        assert_eq!(floors.len(), 1);
        assert!((floors[0].max.y).abs() < 1e-4);
        let ceiling = blocks
            .iter()
            .find(|block| block.surface == Surface::Ceiling)
            .expect("ceiling");
        assert!((ceiling.max.y - (2.0 * settings.cell_size.y - SLAB_THICKNESS)).abs() < 1e-4);
    }

    /// Checks the walls of `hallway` with `doors` on a grid across each of its cells, at
    /// waist height: the corridor (a square plus an arm to each connected face) is clear,
    /// a band of [`WALL_THICKNESS`] around it is solid, anything further out is clear, and
    /// a doorway face is closed by an end wall except for the opening.
    fn check_hallway_walls(hallway: &PlacedRoom, raw_doors: &[Doorway]) {
        let settings = settings();
        let doors = door_map(raw_doors);
        let mut blocks = Vec::new();
        hallway_walls(hallway, &doors, &settings, &mut blocks);
        let inner = settings.hallway_size.x * 0.5;
        let outer = inner + WALL_THICKNESS;
        let opening = door_opening(&settings).x * 0.5;
        for cell in hallway.cells() {
            let center = cell_floor_center(cell, settings.cell_size);
            let in_room = |facing: Facing| hallway.contains(cell + facing.offset());
            let has_door = |facing: Facing| doors.contains_key(&FaceKey::new(cell, facing));
            let connected = |facing: Facing| in_room(facing) || has_door(facing);
            // Within `width` of the corridor's center line (the square, or an arm).
            let within = |p: Vec3, width: f32| {
                (p.x.abs() < width && p.z.abs() < width)
                    || FACINGS.into_iter().any(|facing| {
                        connected(facing)
                            && p.dot(normal(facing)) > 0.0
                            && p.dot(tangent(facing)).abs() < width
                    })
            };
            let end_wall = |p: Vec3| {
                FACINGS.into_iter().any(|facing| {
                    let (along, across) = (p.dot(normal(facing)), p.dot(tangent(facing)).abs());
                    let plane = half_along(normal(facing), settings.cell_size);
                    has_door(facing)
                        && !in_room(facing)
                        && along > plane - WALL_THICKNESS
                        && across < inner
                        && across > opening
                })
            };
            let steps = 50;
            for i in 0..steps {
                for j in 0..steps {
                    let offset = Vec3::new(
                        (i as f32 + 0.137) / steps as f32 - 0.5,
                        0.0,
                        (j as f32 + 0.137) / steps as f32 - 0.5,
                    ) * settings.cell_size;
                    let point = center + offset + Vec3::Y;
                    let expected =
                        end_wall(offset) || (within(offset, outer) && !within(offset, inner));
                    let solid = blocks
                        .iter()
                        .any(|block| point.cmpgt(block.min).all() && point.cmplt(block.max).all());
                    assert_eq!(solid, expected, "{hallway:?} {raw_doors:?}: {offset}");
                }
            }
        }
    }

    #[test]
    fn hallway_walls_close_the_corridor() {
        let capped = |cell: IVec3, facing| Doorway {
            cell,
            facing,
            state: DoorState::Capped {
                room: RoomRef::Room(0),
            },
        };
        // Every combination of doorways on a single cell.
        let single = room(RoomKind::Hallway, IVec3::ZERO, UVec3::ONE);
        for mask in 0..16 {
            let doors: Vec<_> = FACINGS
                .into_iter()
                .enumerate()
                .filter(|(i, _)| mask & (1 << i) != 0)
                .map(|(_, facing)| capped(IVec3::ZERO, facing))
                .collect();
            check_hallway_walls(&single, &doors);
        }
        // A long straight hallway, with a door on its side.
        let straight = room(RoomKind::Hallway, IVec3::new(1, 0, -2), UVec3::new(1, 1, 4));
        check_hallway_walls(
            &straight,
            &[
                capped(IVec3::new(1, 0, -2), Facing::NegZ),
                capped(IVec3::new(1, 0, 1), Facing::PosZ),
                capped(IVec3::new(1, 0, 0), Facing::PosX),
            ],
        );
        // A multi-cell footprint, with doors at two corners.
        let wide = room(RoomKind::Hallway, IVec3::ZERO, UVec3::new(2, 1, 2));
        check_hallway_walls(
            &wide,
            &[
                capped(IVec3::ZERO, Facing::NegZ),
                capped(IVec3::new(1, 0, 1), Facing::PosX),
            ],
        );
    }

    #[test]
    fn pad_is_flush_with_the_entrance_and_faces_it() {
        let mut settings = settings();
        settings.entrance = Entrance {
            cell: IVec3::new(2, 1, 0),
            facing: Facing::NegZ,
        };
        let pad = pad_layout(&settings);
        let floor = settings.cell_size.y;
        assert!((pad.deck.max.y - floor).abs() < 1e-4);
        assert!(pad.cells.contains(&settings.entrance.cell));
        assert_eq!(
            pad.cells.len(),
            (PAD_WIDTH_CELLS * PAD_DEPTH_CELLS) as usize
        );
        // The door is on the entrance cell's -Z face, at the deck's front edge.
        assert!(approx(pad.door, Vec3::new(12.5, floor, 0.0)));
        assert!((pad.deck.min.z - pad.door.z).abs() < 1e-4);
        assert!(approx(pad.forward, Vec3::NEG_Z));
        // Button and spawn are behind the door, on the pad.
        assert!(pad.button.z > pad.door.z && pad.spawn.z > pad.button.z);
        assert!(pad.spawn.z < pad.deck.max.z);
        assert_eq!(pad_railings(&pad, &settings).len(), 5);
    }

    /// Whether the horizontal footprint of `block` contains `point`.
    fn footprint_contains(block: &Block, point: Vec3) -> bool {
        point.x > block.min.x
            && point.x < block.max.x
            && point.z > block.min.z
            && point.z < block.max.z
    }

    /// Height (in m) of `parts` standing upright, as spawned.
    fn upright_height(parts: &[props::Part]) -> f32 {
        let half_height = |shape: props::Shape| match shape {
            props::Shape::Box(size) => size.y * 0.5,
            props::Shape::Cylinder { height, .. } | props::Shape::Cone { height, .. } => {
                height * 0.5
            }
            props::Shape::Sphere(radius) => radius,
        };
        let top = parts
            .iter()
            .map(|part| part.offset.y + half_height(part.shape))
            .fold(f32::MIN, f32::max);
        let bottom = parts
            .iter()
            .map(|part| part.offset.y - half_height(part.shape))
            .fold(f32::MAX, f32::min);
        top - bottom
    }

    #[test]
    fn heavy_prop_heights() {
        let heights: Vec<_> = HeavyKind::ALL
            .iter()
            .map(|kind| upright_height(&kind.parts()))
            .collect();
        // Crate, barrel, boulder, pillar, pallet stack.
        let expected = [1.2, 0.9, 1.2, 2.0, 1.05];
        for (height, expected) in heights.iter().zip(expected) {
            assert!((height - expected).abs() < 1e-4, "{heights:?}");
        }
    }

    #[test]
    fn railings_close_the_pad_except_the_door() {
        let ahoy = bevy_ahoy::CharacterController::default();
        // Standing on the tallest heavy prop (upright), a jump and then a step in the air
        // (ahoy's `air_move` steps up too) mustn't reach the top of a railing.
        let tallest_prop = HeavyKind::ALL
            .iter()
            .map(|kind| upright_height(&kind.parts()))
            .fold(0.0, f32::max);
        let reach = tallest_prop + ahoy.jump_height + ahoy.step_size;
        for facing in FACINGS {
            let mut settings = settings();
            settings.entrance = Entrance {
                cell: IVec3::new(1, -1, 2),
                facing,
            };
            let pad = pad_layout(&settings);
            let railings = pad_railings(&pad, &settings);
            let frame = door_frame_blocks(settings.entrance.cell, facing, &settings);
            for railing in &railings {
                // Standing on the deck, too tall to get over even from the tallest heavy
                // prop, with 0.5 m to spare (see `RAILING_HEIGHT`).
                assert!((railing.min.y - pad.deck.max.y).abs() < 1e-4);
                assert!(
                    railing.size().y >= reach + 0.5 - 1e-4,
                    "{} vs {reach}",
                    railing.size().y
                );
                // Below the station's cell height, like the rest of the pad.
                assert!(railing.size().y < settings.cell_size.y);
                // Clear of the spawn and the button.
                assert!(!footprint_contains(railing, pad.spawn), "{facing:?}");
                assert!(!footprint_contains(railing, pad.button), "{facing:?}");
            }
            for (i, a) in railings.iter().enumerate() {
                for b in &railings[i + 1..] {
                    let overlap =
                        a.min.cmplt(b.max - 1e-4).all() && b.min.cmplt(a.max - 1e-4).all();
                    assert!(!overlap, "{facing:?}: {a:?} overlaps {b:?}");
                }
            }
            // Walk around the pad just inside its edge: every point is blocked by a railing or
            // the door frame, except in the door opening.
            let (min, max) = (pad.deck.min, pad.deck.max);
            let inset = RAILING_THICKNESS * 0.5;
            let side = tangent(facing);
            let door_half = settings.door_size.x * 0.5;
            let steps = 400;
            let mut open = 0;
            for i in 0..steps {
                let t = (i as f32 + 0.5) / steps as f32;
                let x = min.x + (max.x - min.x) * t;
                let z = min.z + (max.z - min.z) * t;
                for point in [
                    Vec3::new(x, 0.0, min.z + inset),
                    Vec3::new(x, 0.0, max.z - inset),
                    Vec3::new(min.x + inset, 0.0, z),
                    Vec3::new(max.x - inset, 0.0, z),
                ] {
                    let blocked = railings
                        .iter()
                        .chain(&frame)
                        // Only what stands on the deck: the frame's header is overhead.
                        .filter(|block| block.min.y <= pad.deck.max.y + 1e-3)
                        .any(|block| footprint_contains(block, point));
                    let offset = point - pad.door;
                    let in_door = offset.dot(side).abs() < door_half
                        && offset.dot(pad.forward).abs() < RAILING_THICKNESS;
                    assert_eq!(blocked, !in_door, "{facing:?}: {point}");
                    open += usize::from(in_door);
                }
            }
            assert!(open > 0, "{facing:?}: the door gap was never sampled");
        }
    }

    #[test]
    fn railing_parts_fill_their_railing() {
        let settings = settings();
        let pad = pad_layout(&settings);
        for railing in pad_railings(&pad, &settings) {
            let parts = railing_parts(railing);
            let posts = parts
                .iter()
                .filter(|part| {
                    part.surface == Surface::Railing
                        && part.max.y < railing.max.y - 1e-4
                        && part.min.y > railing.min.y + 1e-4
                })
                .count();
            let glass = parts
                .iter()
                .filter(|part| part.surface == Surface::Glass)
                .count();
            assert!(posts >= 2, "{railing:?}");
            assert_eq!(glass, posts - 1, "{railing:?}");
            for part in &parts {
                assert!(part.size().min_element() > 0.0, "{part:?}");
                assert!(
                    part.min.cmpge(railing.min - 1e-4).all(),
                    "{part:?} in {railing:?}"
                );
                assert!(
                    part.max.cmple(railing.max + 1e-4).all(),
                    "{part:?} in {railing:?}"
                );
            }
        }
    }

    #[test]
    fn player_spawns_facing_the_door() {
        for facing in FACINGS {
            let mut settings = settings();
            settings.entrance.facing = facing;
            let spawn = player_spawn(&settings);
            let pad = pad_layout(&settings);
            assert!(approx(spawn.forward().as_vec3(), pad.forward), "{facing:?}");
            assert!(approx(spawn.translation, pad.spawn));
        }
    }

    #[test]
    fn duplicate_doorways_merge_and_open_wins() {
        let capped = Doorway {
            cell: IVec3::ZERO,
            facing: Facing::PosX,
            state: DoorState::Capped {
                room: RoomRef::Room(0),
            },
        };
        // The same face, listed from the other side.
        let open = Doorway {
            cell: IVec3::X,
            facing: Facing::NegX,
            state: DoorState::Open {
                a: RoomRef::Room(1),
                b: RoomRef::Room(0),
            },
        };
        let other = Doorway {
            cell: IVec3::ZERO,
            facing: Facing::PosZ,
            state: DoorState::Capped {
                room: RoomRef::Room(0),
            },
        };
        let unique = dedupe_doors(&[capped, other, open, capped]);
        assert_eq!(
            unique,
            vec![
                (FaceKey::new(IVec3::ZERO, Facing::PosX), DoorKind::Open),
                (FaceKey::new(IVec3::ZERO, Facing::PosZ), DoorKind::Capped),
            ]
        );
        // Open first, capped after: still open.
        assert_eq!(dedupe_doors(&[open, capped])[0].1, DoorKind::Open);

        // The geometry has one frame and no panel on the shared face.
        let settings = settings();
        let layout = StationLayout {
            rooms: vec![
                room(RoomKind::Room, IVec3::ZERO, UVec3::ONE),
                room(RoomKind::Room, IVec3::X, UVec3::ONE),
            ],
            doors: vec![capped, open, capped],
            ..default()
        };
        let geometry = station_geometry(&layout, &settings);
        let count = |surface| {
            geometry
                .blocks
                .iter()
                .filter(|block| block.surface == surface)
                .count()
        };
        assert_eq!(count(Surface::DoorFrame), 3);
        assert_eq!(count(Surface::ClosedDoor), 0);
    }

    #[test]
    fn entrance_without_rooms_gets_only_a_panel() {
        // What the generator returns when nothing fits behind the entrance.
        let settings = settings();
        let Entrance { cell, facing } = settings.entrance;
        let layout = StationLayout {
            doors: vec![Doorway {
                cell,
                facing,
                state: DoorState::Capped {
                    room: RoomRef::Entrance,
                },
            }],
            ..default()
        };
        let geometry = station_geometry(&layout, &settings);
        let pad = pad_layout(&settings);
        // Everything near the entrance face, which here is everything.
        let at_entrance = |block: &&Block| {
            let center = block.center() - pad.door;
            center.dot(pad.forward).abs() < 0.5
        };
        let frames = geometry
            .blocks
            .iter()
            .filter(at_entrance)
            .filter(|block| block.surface == Surface::DoorFrame)
            .count();
        let panels: Vec<_> = geometry
            .blocks
            .iter()
            .filter(at_entrance)
            .filter(|block| block.surface == Surface::ClosedDoor)
            .collect();
        assert_eq!(frames, 0, "the pad already has the entrance frame");
        assert_eq!(panels.len(), 1);
        assert_eq!(geometry.blocks.len(), 1);
        // The panel fills the doorway exactly where the pad's seal did.
        assert_eq!(*panels[0], door_panel_block(cell, facing, &settings));
    }

    #[test]
    fn pad_side_frames_and_panels_stop_at_the_face_plane() {
        // A capped door on the station's wall facing the pad, next to the entrance. For every
        // entrance facing, so both sides of the normalized face key are the pad's.
        for entrance_facing in Facing::ALL {
            let mut settings = settings();
            settings.entrance = Entrance {
                cell: IVec3::ZERO,
                facing: entrance_facing,
            };
            let pad = pad_layout(&settings);
            let pad_cell = settings.entrance.cell + tangent(entrance_facing).as_ivec3();
            assert!(pad.cells.contains(&pad_cell));
            let layout = StationLayout {
                doors: vec![Doorway {
                    cell: pad_cell + entrance_facing.offset(),
                    facing: entrance_facing.opposite(),
                    state: DoorState::Capped {
                        room: RoomRef::Room(0),
                    },
                }],
                ..default()
            };
            let geometry = station_geometry(&layout, &settings);
            // Extent of a block along `forward` (toward the station), from the face plane:
            // (pad side, station side).
            let plane = pad.door.dot(pad.forward);
            let extent = |block: &Block| {
                let (a, b) = (block.min.dot(pad.forward), block.max.dot(pad.forward));
                (a.min(b) - plane, a.max(b) - plane)
            };
            let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
            let of = |surface| {
                geometry
                    .blocks
                    .iter()
                    .filter(move |block| block.surface == surface)
            };
            assert_eq!(of(Surface::DoorFrame).count(), 3, "{entrance_facing:?}");
            assert_eq!(of(Surface::ClosedDoor).count(), 1, "{entrance_facing:?}");
            for frame in of(Surface::DoorFrame) {
                let (pad_side, station_side) = extent(frame);
                assert!(close(pad_side, 0.0), "{entrance_facing:?}: {frame:?}");
                assert!(
                    close(station_side, WALL_THICKNESS + FRAME_PROTRUSION),
                    "{entrance_facing:?}: {frame:?}"
                );
            }
            for panel in of(Surface::ClosedDoor) {
                let (pad_side, station_side) = extent(panel);
                assert!(close(pad_side, 0.0), "{entrance_facing:?}: {panel:?}");
                assert!(
                    close(station_side, PANEL_THICKNESS * 0.5),
                    "{entrance_facing:?}: {panel:?}"
                );
            }
        }
    }

    #[test]
    fn loot_is_reproducible_from_the_seed() {
        let catalog = RoomCatalog::default_catalog();
        let mut settings = settings();
        let mut plans = Vec::new();
        for seed in [3, 3, 4] {
            settings.generator.seed = Some(seed);
            let layout =
                planetes_station_gen::generate(&catalog, &settings.generator, settings.entrance);
            let plan = plan_loot(&layout, &settings);
            assert_eq!(plan.len(), layout.loot.len());
            plans.push(plan);
        }
        assert!(!plans[0].is_empty());
        assert_eq!(plans[0], plans[1]);
        assert_ne!(plans[0], plans[2]);
    }

    #[test]
    fn unsupported_defs_are_reported_once() {
        let mut catalog = RoomCatalog::default_catalog();
        let template = catalog.rooms[0].clone();
        let mut tall_hallway = template.clone();
        tall_hallway.name = "tall hallway".into();
        tall_hallway.kind = RoomKind::Hallway;
        tall_hallway.size = UVec3::new(1, 2, 1);
        let mut upper_door = template.clone();
        upper_door.name = "upper door".into();
        upper_door.kind = RoomKind::Room;
        upper_door.size = UVec3::new(2, 2, 2);
        upper_door.connectors = vec![ConnectorDef {
            cell: UVec3::new(0, 1, 0),
            facing: Facing::NegX,
        }];
        let mut fine = template;
        fine.name = "fine".into();
        fine.kind = RoomKind::Room;
        fine.size = UVec3::new(2, 2, 2);
        fine.connectors = vec![ConnectorDef {
            cell: UVec3::ZERO,
            facing: Facing::NegX,
        }];
        catalog.rooms = vec![tall_hallway, upper_door, fine];
        let placed = |def| PlacedRoom {
            def,
            ..room(RoomKind::Room, IVec3::ZERO, UVec3::ONE)
        };
        let layout = StationLayout {
            rooms: vec![placed(0), placed(1), placed(2), placed(0), placed(1)],
            ..default()
        };
        let names: Vec<_> = unsupported_room_defs(&catalog, &layout)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(names, vec!["tall hallway", "upper door"]);
        // The default catalog draws fine.
        let default = RoomCatalog::default_catalog();
        assert!(
            default
                .rooms
                .iter()
                .all(|def| unsupported_reason(def).is_none())
        );
    }

    #[test]
    fn mesh_keys_quantize_to_millimetres() {
        assert_eq!(mesh_size_key(Vec3::new(0.2, 5.0, 2.5)), [200, 5000, 2500]);
        assert_eq!(
            mesh_size_key(Vec3::new(0.2 + 1e-5, 5.0, 2.5)),
            mesh_size_key(Vec3::new(0.2, 5.0, 2.5))
        );
        assert_ne!(
            mesh_size_key(Vec3::new(0.201, 5.0, 2.5)),
            mesh_size_key(Vec3::new(0.2, 5.0, 2.5))
        );
    }

    #[test]
    fn default_settings_fit_together() {
        let settings = settings();
        let interior = settings.cell_size.y - 2.0 * SLAB_THICKNESS;
        let framed = settings.door_size + Vec2::new(2.0 * FRAME_WIDTH, FRAME_WIDTH);
        assert!(settings.hallway_size.y <= interior);
        assert!(framed.y <= settings.hallway_size.y);
        assert!(framed.x <= settings.hallway_size.x);
        assert!(
            settings.hallway_size.x + 2.0 * WALL_THICKNESS
                <= settings.cell_size.x.min(settings.cell_size.z)
        );
        // ahoy's player capsule is 2 m wide and 4 m tall.
        assert!(settings.door_size.x > 2.0 && settings.door_size.y > 4.0);
    }

    #[test]
    fn press_goes_down_and_back_up() {
        assert_eq!(press_depth(0.0), 0.0);
        assert!((press_depth(0.5) - BUTTON_PRESS_DEPTH).abs() < 1e-6);
        assert!(press_depth(1.0).abs() < 1e-6);
    }

    #[test]
    fn generated_stations_fit_the_pad() {
        let catalog = RoomCatalog::default_catalog();
        let mut settings = settings();
        let pad = pad_layout(&settings);
        for seed in 0..20 {
            settings.generator.seed = Some(seed);
            let layout =
                planetes_station_gen::generate(&catalog, &settings.generator, settings.entrance);
            assert!(!layout.rooms.is_empty(), "seed {seed}");
            // The pad stays clear of the station.
            for room in &layout.rooms {
                assert!(
                    pad.cells.iter().all(|&cell| !room.contains(cell)),
                    "seed {seed}: {room:?} overlaps the pad"
                );
                // Hallway walls are only drawn on a hallway's bottom layer.
                if room.kind == RoomKind::Hallway {
                    assert_eq!(room.size.y, 1, "seed {seed}: {room:?}");
                }
            }
            // The first doorway is the pad's door, and the first room's wall opens onto it.
            let entrance = layout
                .doors
                .iter()
                .find(|door| DoorKind::of(door.state) == DoorKind::Entrance)
                .expect("entrance doorway");
            assert_eq!(entrance.cell, settings.entrance.cell);
            assert_eq!(entrance.facing, settings.entrance.facing);
            let geometry = station_geometry(&layout, &settings);
            assert_eq!(geometry.lights.len(), layout.rooms.len());
            for block in &geometry.blocks {
                assert!(block.size().min_element() > 0.0, "seed {seed}: {block:?}");
            }
            // Nothing blocks the doorway between the pad and the first room.
            let half = settings.door_size.x * 0.5 - 0.01;
            let opening_min = pad.door - Vec3::new(half, -0.01, 0.5);
            let opening_max = pad.door + Vec3::new(half, settings.door_size.y - 0.01, 0.5);
            for block in &geometry.blocks {
                let overlaps =
                    block.min.cmplt(opening_max).all() && block.max.cmpgt(opening_min).all();
                assert!(!overlaps, "seed {seed}: {block:?} blocks the entrance");
            }
        }
    }

    /// Geometry overlap checker: what makes station geometry render badly.
    mod overlap {
        use std::collections::BTreeMap;

        use planetes_station_gen::GenSettings;

        use super::*;

        /// How far (in m) two blocks may run into each other before it counts.
        const EPS: f32 = 1e-3;

        /// Why two blocks conflict.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
        pub enum ConflictKind {
            /// Faces on the same plane, facing the same way, sharing area: they z-fight.
            CoplanarFaces,
            /// The blocks' interiors overlap (without coplanar same-facing faces): edges of
            /// one poke out of the other, and the colliders overlap.
            Interpenetrate,
        }

        /// A conflict between blocks `a` and `b` (indices into the checked list).
        #[derive(Clone, Copy, Debug)]
        pub struct Conflict {
            pub kind: ConflictKind,
            pub a: usize,
            pub b: usize,
        }

        /// Every pair of `blocks` that overlaps by more than [`EPS`] on every axis, or that
        /// has a pair of coplanar same-facing faces sharing more than [`EPS`] of extent on
        /// both of the plane's axes.
        ///
        /// Faces that touch back to back (coplanar, opposite normals) are fine: where they
        /// touch, each face is covered by the other block, so neither is ever visible.
        pub fn conflicts(blocks: &[Block]) -> Vec<Conflict> {
            let mut order: Vec<usize> = (0..blocks.len()).collect();
            order.sort_by(|&a, &b| blocks[a].min.x.total_cmp(&blocks[b].min.x));
            let mut found = Vec::new();
            for (i, &a) in order.iter().enumerate() {
                let block_a = &blocks[a];
                for &b in &order[i + 1..] {
                    let block_b = &blocks[b];
                    if block_b.min.x > block_a.max.x + EPS {
                        break;
                    }
                    let overlap = block_a.max.min(block_b.max) - block_a.min.max(block_b.min);
                    // Same-facing coplanar faces share area: overlapping on the two other
                    // axes, with the same min or max on this one.
                    let coplanar = (0..3).any(|axis| {
                        let others = (0..3)
                            .filter(|&other| other != axis)
                            .all(|other| overlap[other] > EPS);
                        others
                            && ((block_a.min[axis] - block_b.min[axis]).abs() < EPS
                                || (block_a.max[axis] - block_b.max[axis]).abs() < EPS)
                    });
                    let kind = if coplanar {
                        ConflictKind::CoplanarFaces
                    } else if overlap.cmpgt(Vec3::splat(EPS)).all() {
                        ConflictKind::Interpenetrate
                    } else {
                        continue;
                    };
                    found.push(Conflict { kind, a, b });
                }
            }
            found
        }

        /// Everything drawn while a station stands: the landing pad (deck, railing pieces,
        /// entrance frame; the entrance seal is gone by then) and the station's geometry.
        fn scene_blocks(layout: &StationLayout, settings: &StationSettings) -> Vec<Block> {
            let pad = pad_layout(settings);
            let mut blocks = vec![pad.deck];
            blocks.extend(
                pad_railings(&pad, settings)
                    .into_iter()
                    .flat_map(railing_parts),
            );
            let Entrance { cell, facing } = settings.entrance;
            blocks.extend(door_frame_blocks(cell, facing, settings));
            blocks.extend(station_geometry(layout, settings).blocks);
            blocks
        }

        /// A catalog with what the generator is likely to get next: long straight hallways,
        /// multi-cell hallways (L-shaped and wide footprints, doors on their long sides), on
        /// top of the default catalog's rooms and tall rooms.
        fn synthetic_catalog() -> RoomCatalog {
            let mut catalog = RoomCatalog::default_catalog();
            let connector = |x, z, facing| ConnectorDef {
                cell: UVec3::new(x, 0, z),
                facing,
            };
            let hallway = |name: &str, size: UVec3, connectors| RoomDef {
                name: name.into(),
                kind: RoomKind::Hallway,
                size,
                connectors,
                weight: 1.5,
                loot_slots: 1,
            };
            catalog.rooms.extend([
                hallway(
                    "hall_straight_4",
                    UVec3::new(1, 1, 4),
                    vec![connector(0, 0, Facing::NegZ), connector(0, 3, Facing::PosZ)],
                ),
                hallway(
                    "hall_straight_4_side",
                    UVec3::new(1, 1, 4),
                    vec![
                        connector(0, 0, Facing::NegZ),
                        connector(0, 2, Facing::PosX),
                        connector(0, 1, Facing::NegX),
                        connector(0, 3, Facing::PosZ),
                    ],
                ),
                hallway(
                    "hall_l_2x2",
                    UVec3::new(2, 1, 2),
                    vec![connector(0, 0, Facing::NegZ), connector(1, 1, Facing::PosX)],
                ),
                hallway(
                    "hall_l_3x3",
                    UVec3::new(3, 1, 3),
                    vec![
                        connector(0, 0, Facing::NegZ),
                        connector(2, 2, Facing::PosX),
                        connector(1, 2, Facing::PosZ),
                    ],
                ),
                hallway(
                    "hall_wide",
                    UVec3::new(2, 1, 1),
                    vec![
                        connector(0, 0, Facing::NegZ),
                        connector(1, 0, Facing::PosZ),
                        connector(1, 0, Facing::PosX),
                    ],
                ),
            ]);
            catalog.validate().expect("synthetic catalog is valid");
            catalog
        }

        /// Framed doorways (open or capped) of `layout` on a face between the station and
        /// the landing pad, whose frames [`station_geometry`] clips at the face plane.
        fn pad_side_doors(layout: &StationLayout, settings: &StationSettings) -> usize {
            let pad_cells: HashSet<IVec3> = pad_layout(settings).cells.into_iter().collect();
            dedupe_doors(&layout.doors)
                .into_iter()
                .filter(|&(_, kind)| matches!(kind, DoorKind::Open | DoorKind::Capped))
                .filter(|&(face, _)| {
                    let (cell, facing) = face.cell_and_facing();
                    pad_cells.contains(&cell) || pad_cells.contains(&(cell + facing.offset()))
                })
                .count()
        }

        /// Conflicts in the stations of `seeds` generated from `catalog` with the entrance
        /// facing `entrance_facing`, by category (`(kind, surface, surface)`), with an
        /// example of each; and how many framed doorways on the pad's side came up.
        fn conflicts_by_category(
            catalog: &RoomCatalog,
            generator: GenSettings,
            entrance_facing: Facing,
            seeds: std::ops::Range<u64>,
        ) -> (
            BTreeMap<(ConflictKind, String, String), (usize, String)>,
            usize,
        ) {
            let mut settings = settings();
            settings.generator = generator;
            settings.entrance.facing = entrance_facing;
            let mut categories = BTreeMap::new();
            let mut pad_side = 0;
            for seed in seeds {
                settings.generator.seed = Some(seed);
                let layout =
                    planetes_station_gen::generate(catalog, &settings.generator, settings.entrance);
                pad_side += pad_side_doors(&layout, &settings);
                let blocks = scene_blocks(&layout, &settings);
                for conflict in conflicts(&blocks) {
                    let (a, b) = (blocks[conflict.a], blocks[conflict.b]);
                    let (a, b) = if a.surface.name() <= b.surface.name() {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    let key = (
                        conflict.kind,
                        a.surface.name().to_owned(),
                        b.surface.name().to_owned(),
                    );
                    let entry = categories
                        .entry(key)
                        .or_insert_with(|| (0, format!("seed {seed}: {a:?} / {b:?}")));
                    entry.0 += 1;
                }
            }
            (categories, pad_side)
        }

        fn report(
            categories: &BTreeMap<(ConflictKind, String, String), (usize, String)>,
        ) -> String {
            categories
                .iter()
                .map(|((kind, a, b), (count, example))| {
                    format!("{kind:?} {a} / {b}: {count} (e.g. {example})")
                })
                .collect::<Vec<_>>()
                .join("\n")
        }

        #[test]
        fn checker_flags_overlaps_and_coplanar_faces_but_not_contact() {
            let block = |min: Vec3, max: Vec3| Block {
                min,
                max,
                surface: Surface::RoomWall,
            };
            let a = block(Vec3::ZERO, Vec3::ONE);
            // Back to back: fine.
            let touching = block(Vec3::X, Vec3::new(2.0, 1.0, 1.0));
            // Sharing a corner region inside: interpenetrating.
            let inside = block(Vec3::splat(0.5), Vec3::splat(1.5));
            // Same top face, half as thick: coplanar.
            let flush = block(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.5, 1.0, 0.5));
            let kinds = |b: Block| {
                conflicts(&[a, b])
                    .into_iter()
                    .map(|c| c.kind)
                    .collect::<Vec<_>>()
            };
            // Same +X face (and nothing else on the boundary), a quarter as wide: coplanar.
            let flush_max = block(Vec3::new(0.5, 0.25, 0.25), Vec3::new(1.0, 0.75, 0.75));
            // Touching along an edge only (x = 1, y = 1), sharing the z span: fine.
            let edge = block(Vec3::new(1.0, 1.0, 0.0), Vec3::new(2.0, 2.0, 1.0));
            assert_eq!(kinds(touching), vec![]);
            assert_eq!(kinds(inside), vec![ConflictKind::Interpenetrate]);
            assert_eq!(kinds(flush), vec![ConflictKind::CoplanarFaces]);
            assert_eq!(kinds(flush_max), vec![ConflictKind::CoplanarFaces]);
            assert_eq!(kinds(edge), vec![]);
        }

        #[test]
        fn checker_sweep_finds_overlaps_past_unrelated_blocks() {
            let block = |min: Vec3, max: Vec3| Block {
                min,
                max,
                surface: Surface::RoomWall,
            };
            // Sorted by min.x: `long`, then `near` (within `long`'s x span, clear of it in
            // y, and ending before `late` starts, so `near`'s sweep breaks at `late`), then
            // `late`, which still overlaps `long`.
            let long = block(Vec3::ZERO, Vec3::new(10.0, 1.0, 1.0));
            let near = block(Vec3::new(1.0, 2.0, 0.0), Vec3::new(2.0, 3.0, 1.0));
            let late = block(Vec3::new(5.0, 0.5, 0.5), Vec3::new(6.0, 1.5, 1.5));
            // Given in any order, the sweep finds the one conflict.
            for blocks in [[long, near, late], [late, near, long], [near, late, long]] {
                let found = conflicts(&blocks);
                assert_eq!(found.len(), 1, "{blocks:?}");
                let pair = [blocks[found[0].a], blocks[found[0].b]];
                assert!(pair.contains(&long) && pair.contains(&late), "{blocks:?}");
                assert_eq!(found[0].kind, ConflictKind::Interpenetrate);
            }
        }

        /// Station geometry never overlaps itself or the landing pad.
        ///
        /// For every entrance facing, for [`SEEDS_PER_FACING`] seeds each of the default
        /// catalog and of a synthetic catalog with long and multi-cell hallways (see
        /// [`synthetic_catalog`]), no two drawn blocks (station geometry, the pad's deck,
        /// railing pieces and entrance frame) overlap by more than a millimetre, and no two
        /// have coplanar same-facing faces sharing area. Blocks only ever touch, back to
        /// back. That rules out z-fighting (coplanar faces) and pieces poking through each
        /// other, and keeps the colliders from overlapping.
        ///
        /// Looping over the facings puts the pad on either side of the normalized face keys,
        /// so both of [`station_geometry`]'s pad-side clips are checked; the test makes sure
        /// framed doorways onto the pad do come up.
        #[test]
        fn station_geometry_never_overlaps() {
            const SEEDS_PER_FACING: u64 = 100;
            let mut failures = Vec::new();
            for (name, catalog) in [
                ("default", RoomCatalog::default_catalog()),
                ("synthetic", synthetic_catalog()),
            ] {
                for facing in Facing::ALL {
                    let (categories, pad_side) = conflicts_by_category(
                        &catalog,
                        GenSettings::default(),
                        facing,
                        0..SEEDS_PER_FACING,
                    );
                    if !categories.is_empty() {
                        failures.push(format!(
                            "{name} catalog, entrance {facing:?}:\n{}",
                            report(&categories)
                        ));
                    }
                    if pad_side == 0 {
                        failures.push(format!(
                            "{name} catalog, entrance {facing:?}: no framed doorway onto the pad"
                        ));
                    }
                }
            }
            assert!(failures.is_empty(), "{}", failures.join("\n\n"));
        }
    }
}
