//! The ship docked on the landing pad: how you arrive, and how you leave with your loot.
//!
//! The landing pad (from `planetes_station`) is the dock. A gray-box ship stands on the
//! back part of the pad, open toward the station's entrance, and the player spawns inside
//! it. It has:
//! - a **cabin** (walls, a roof and a wide front opening) that counts as "aboard"
//!   ([`ShipLayout::aboard`]);
//! - a **cargo hold**: a marked area of the cabin floor (green, with glowing corner posts
//!   and a "CARGO HOLD" label that stays visible from anywhere, as a way back). Items
//!   dropped in it are banked when the ship leaves ([`ShipLayout::in_hold`]);
//! - a **console** ([`ShipConsole`]): a desk with a glowing launch panel and a light, so
//!   it's easy to find. It is [`Interactable`] while playing: using it (`Interact`, F)
//!   asks to leave ([`RequestLeave`]), which starts the launch countdown (see
//!   [`run`](crate::run)), and again cancels it. Its [`InteractPrompt`] says which.
//!
//! # Geometry
//!
//! Everything is laid out in a ship-local frame ([`ShipLayout::frame`]): the origin is the
//! middle of the pad's back edge on the deck, +Z points toward the station's entrance,
//! +Y up. The pad is 15 m deep and the player spawns 4.5 m from its back edge, which is
//! inside the cabin; the cabin is sized for ahoy's 2 m wide, 4 m tall capsule. The layout
//! is pure ([`ShipLayout::new`]) and tested against the pad's own layout, so the ship
//! follows the entrance wherever it faces.
//!
//! # Volumes
//!
//! "In the hold" and "aboard" are point-in-box tests in the ship frame: an item is in the
//! hold when its body's center is, and the player is aboard when their capsule's center is
//! inside the cabin. That is exact, needs no physics step to have run, and is testable
//! without one.
//!
//! The hold still has an avian [`Sensor`] collider ([`HoldVolume`]) of the same box, so it
//! shows in avian's debug rendering and is there for later systems that want contact
//! events. It is on no collision layer: avian's ray casts hit sensors, and the pickup and
//! interaction rays must reach items *inside* the hold rather than stop at its boundary.

use std::f32::consts::FRAC_PI_2;

use avian3d::prelude::*;
use bevy::prelude::*;
use planetes_props::{InteractTargetSystems, Interactable, Interacted};
use planetes_station::geometry::PadLayout;
use planetes_station::{StationSettings, pad_layout, yaw_toward};
use planetes_ui::{FloatingLabel, InteractPrompt, LabelOffset, LabelShown};

use crate::run::{RequestLeave, RunState};

/// Height (in m) of the cabin's interior, deck to ceiling.
pub const CABIN_HEIGHT: f32 = 6.5;
/// Thickness (in m) of the hull's walls and roof.
pub const HULL_THICKNESS: f32 = 0.3;
/// Half the cabin's interior width (in m).
pub const CABIN_HALF_WIDTH: f32 = 6.0;
/// Where (in m from the pad's back edge) the back wall's inner face is: clear of the pad's
/// back railing (0.2 m).
pub const CABIN_BACK: f32 = 0.65;
/// Where (in m from the pad's back edge) the front bulkhead's inner face is.
pub const CABIN_FRONT: f32 = 7.6;
/// Half the width (in m) of the front opening: wide enough for the capsule (and a held
/// prop), narrow enough that the bulkhead frames the first-person view from the spawn
/// point, so you can tell you are aboard.
pub const OPENING_HALF_WIDTH: f32 = 1.6;
/// Height (in m) of the front opening.
pub const OPENING_HEIGHT: f32 = 4.6;
/// Furthest (in m) from the camera the console can be used.
pub const CONSOLE_REACH: f32 = 5.0;
/// The console's prompt while the ship is docked.
pub const CONSOLE_LABEL_LEAVE: &str = "Leave station [F]";
/// The console's prompt during the launch countdown.
pub const CONSOLE_LABEL_CANCEL: &str = "Cancel launch [F]";
/// The hold's always-on label.
pub const HOLD_LABEL: &str = "CARGO HOLD";

/// Size (in m) of the console desk: across, up, deep (ship frame).
const CONSOLE_SIZE: Vec3 = Vec3::new(1.6, 1.3, 2.6);
/// Height (in m) above the deck of the top of the launch panel standing behind the desk.
const CONSOLE_PANEL_TOP: f32 = 2.6;
/// Thickness (in m) of the launch panel.
const CONSOLE_PANEL_THICKNESS: f32 = 0.15;
/// Height (in m) above the deck of the hold's label.
const HOLD_LABEL_OFFSET: f32 = 3.0;
/// Width (in m) of the glowing strips outlining the hold.
const HOLD_STRIP: f32 = 0.1;
/// Height (in m) of the hold's glowing corner posts.
const HOLD_POST_HEIGHT: f32 = 0.8;

const HULL_COLOR: Color = Color::srgb(0.20, 0.24, 0.30);
const HULL_ACCENT: LinearRgba = LinearRgba::rgb(3.0, 1.4, 0.2);
const HOLD_FLOOR_COLOR: Color = Color::srgba(0.1, 0.8, 0.3, 0.18);
const HOLD_GLOW: LinearRgba = LinearRgba::rgb(0.2, 4.0, 0.8);
const CONSOLE_COLOR: Color = Color::srgb(0.30, 0.33, 0.38);
const CONSOLE_SCREEN: LinearRgba = LinearRgba::rgb(0.3, 2.0, 3.0);
const CONSOLE_LIGHT: Color = Color::srgb(0.4, 0.85, 1.0);
const ENGINE_COLOR: Color = Color::srgb(0.16, 0.17, 0.20);
const ENGINE_GLOW: LinearRgba = LinearRgba::rgb(0.6, 1.6, 4.0);

/// Spawns the ship at [`Startup`], and handles the console.
pub fn plugin(app: &mut App) {
    app.add_systems(Startup, spawn_ship)
        .add_observer(use_console)
        .add_systems(
            PostUpdate,
            update_console.before(InteractTargetSystems::Update),
        );
}

/// An axis-aligned box in the ship frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocalBox {
    pub min: Vec3,
    pub max: Vec3,
}

impl LocalBox {
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn size(&self) -> Vec3 {
        self.max - self.min
    }

    /// Whether `point` (ship frame) is inside, faces included.
    pub fn contains(&self, point: Vec3) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }
}

/// Where the ship and its parts are. See the [module docs](self).
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct ShipLayout {
    /// Ship frame to world: the middle of the pad's back edge on the deck, +Z toward the
    /// station.
    pub frame: Transform,
    /// The interior: where the player counts as aboard.
    pub cabin: LocalBox,
    /// The cargo hold: items whose center is in here are banked.
    pub hold: LocalBox,
    /// The console desk.
    pub console: LocalBox,
    /// The hull's solid pieces: back wall, side walls, roof, front bulkhead and lintel.
    pub hull: Vec<LocalBox>,
}

impl ShipLayout {
    /// The ship for the landing pad `pad`.
    pub fn new(pad: &PadLayout) -> Self {
        let deck_depth = pad.deck.size().dot(pad.forward).abs();
        let origin = Vec3::new(pad.door.x, pad.deck.max.y, pad.door.z) - pad.forward * deck_depth;
        let frame = Transform::from_translation(origin)
            .with_rotation(Quat::from_rotation_y(yaw_toward(-pad.forward)));

        let (w, t, h) = (CABIN_HALF_WIDTH, HULL_THICKNESS, CABIN_HEIGHT);
        let (back, front) = (CABIN_BACK, CABIN_FRONT);
        let (ow, oh) = (OPENING_HALF_WIDTH, OPENING_HEIGHT);
        let hull = vec![
            // Back wall.
            LocalBox::new(Vec3::new(-w - t, 0.0, back - t), Vec3::new(w + t, h, back)),
            // Side walls.
            LocalBox::new(Vec3::new(-w - t, 0.0, back), Vec3::new(-w, h, front + t)),
            LocalBox::new(Vec3::new(w, 0.0, back), Vec3::new(w + t, h, front + t)),
            // Roof.
            LocalBox::new(
                Vec3::new(-w - t, h, back - t),
                Vec3::new(w + t, h + t, front + t),
            ),
            // Front bulkhead either side of the opening, and the lintel over it.
            LocalBox::new(Vec3::new(-w, 0.0, front), Vec3::new(-ow, h, front + t)),
            LocalBox::new(Vec3::new(ow, 0.0, front), Vec3::new(w, h, front + t)),
            LocalBox::new(Vec3::new(-ow, oh, front), Vec3::new(ow, h, front + t)),
        ];
        // The cabin reaches a little below the deck (a capsule's center never goes there,
        // but a body resting on the deck has its center just above it) and out to the
        // bulkhead's outer face, so standing in the opening still counts as aboard.
        let cabin = LocalBox::new(Vec3::new(-w, -1.0, back), Vec3::new(w, h, front + t));
        let hold = LocalBox::new(Vec3::new(-5.8, -0.5, 0.9), Vec3::new(-1.8, 4.0, 4.9));
        let console_center = Vec3::new(w - 0.2 - CONSOLE_SIZE.x * 0.5, 0.0, 2.6);
        let console = LocalBox::new(
            console_center - Vec3::new(CONSOLE_SIZE.x, 0.0, CONSOLE_SIZE.z) * 0.5,
            console_center + Vec3::new(CONSOLE_SIZE.x * 0.5, CONSOLE_SIZE.y, CONSOLE_SIZE.z * 0.5),
        );
        Self {
            frame,
            cabin,
            hold,
            console,
            hull,
        }
    }

    /// The ship for the station's settings.
    pub fn from_settings(settings: &StationSettings) -> Self {
        Self::new(&pad_layout(settings))
    }

    /// `world` in the ship frame.
    pub fn to_local(&self, world: Vec3) -> Vec3 {
        self.frame.rotation.inverse() * (world - self.frame.translation)
    }

    /// `local` (ship frame) in the world.
    pub fn to_world(&self, local: Vec3) -> Vec3 {
        self.frame.transform_point(local)
    }

    /// The world transform of something at `local`, turned with the ship.
    pub fn world_transform(&self, local: Vec3) -> Transform {
        Transform::from_translation(self.to_world(local)).with_rotation(self.frame.rotation)
    }

    /// Whether `world` is inside the cabin.
    pub fn aboard(&self, world: Vec3) -> bool {
        self.cabin.contains(self.to_local(world))
    }

    /// Whether `world` is inside the cargo hold.
    pub fn in_hold(&self, world: Vec3) -> bool {
        self.hold.contains(self.to_local(world))
    }
}

impl FromWorld for ShipLayout {
    fn from_world(world: &mut World) -> Self {
        match world.get_resource::<StationSettings>() {
            Some(settings) => Self::from_settings(settings),
            None => Self::from_settings(&StationSettings::default()),
        }
    }
}

/// The ship's hull (a static body; its walls are child colliders).
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct ShipHull;

/// The cargo hold's sensor volume. See "Volumes" in the [module docs](self).
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct HoldVolume;

/// The console that launches the ship.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct ShipConsole;

/// Spawns the ship from [`ShipLayout`]: hull, hold markings and sensor, console, lights.
fn spawn_ship(
    layout: Res<ShipLayout>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut commands: Commands,
) {
    let hull = HullAssets {
        hull: materials.add(StandardMaterial {
            base_color: HULL_COLOR,
            perceptual_roughness: 0.7,
            ..default()
        }),
        accent: materials.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: HULL_ACCENT,
            ..default()
        }),
        engine_mesh: meshes.add(Cylinder::new(0.8, 3.0)),
        nozzle_mesh: meshes.add(Cylinder::new(0.55, 0.1)),
        engine: materials.add(StandardMaterial {
            base_color: ENGINE_COLOR,
            ..default()
        }),
        nozzle: materials.add(StandardMaterial {
            base_color: Color::BLACK,
            emissive: ENGINE_GLOW,
            ..default()
        }),
    };
    let glow = materials.add(StandardMaterial {
        base_color: Color::BLACK,
        emissive: HOLD_GLOW,
        ..default()
    });
    commands.spawn_scene(hull_scene(&layout, &hull));
    commands.spawn_scene(hold_scene(&layout, &glow));
    commands.spawn_scene(console_scene(&layout));
}

/// The hull's materials and meshes shared by several of its pieces.
struct HullAssets {
    hull: Handle<StandardMaterial>,
    accent: Handle<StandardMaterial>,
    engine_mesh: Handle<Mesh>,
    nozzle_mesh: Handle<Mesh>,
    engine: Handle<StandardMaterial>,
    nozzle: Handle<StandardMaterial>,
}

/// A box mesh of `size` at `center`, in `material`.
fn ship_box(
    name: Name,
    size: Vec3,
    center: Vec3,
    material: Handle<StandardMaterial>,
) -> impl Scene {
    let transform = Transform::from_translation(center);
    bsn! {
        name
        Mesh3d(asset_value(Cuboid::from_size(size)))
        MeshMaterial3d::<StandardMaterial>(material)
        transform
    }
}

/// A piece of the hull: a box with a collider.
fn hull_piece(i: usize, piece: LocalBox, material: Handle<StandardMaterial>) -> impl Scene {
    let size = piece.size();
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let mesh = ship_box(
        Name::new(format!("Ship Hull {i}")),
        size,
        piece.center(),
        material,
    );
    bsn! {
        @{mesh}
        collider
    }
}

/// A mesh of the hull's, only for looks.
fn hull_mesh(
    name: &'static str,
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
    transform: Transform,
) -> impl Scene {
    bsn! {
        Name(name)
        Mesh3d(mesh)
        MeshMaterial3d::<StandardMaterial>(material)
        transform
    }
}

/// The hull: one static body, a collider and mesh per piece, plus an amber stripe over the
/// opening, two engines on the roof (just for looks) and the cabin's light.
fn hull_scene(layout: &ShipLayout, assets: &HullAssets) -> impl Scene + use<> {
    let lintel = layout.hull[layout.hull.len() - 1];
    let stripe = LocalBox::new(
        Vec3::new(lintel.min.x, lintel.min.y + 0.2, lintel.max.z),
        Vec3::new(lintel.max.x, lintel.min.y + 0.45, lintel.max.z + 0.05),
    );
    let mut children: Vec<Box<dyn Scene>> = Vec::new();
    for (i, &piece) in layout.hull.iter().enumerate() {
        children.push(Box::new(hull_piece(i, piece, assets.hull.clone())));
    }
    children.push(Box::new(ship_box(
        Name::new("Ship Stripe"),
        stripe.size(),
        stripe.center(),
        assets.accent.clone(),
    )));
    let roof_top = CABIN_HEIGHT + HULL_THICKNESS;
    for x in [-3.5, 3.5] {
        // Cylinders stand along Y; lay them along Z, nozzles facing away from the
        // station.
        let axis = Quat::from_rotation_x(FRAC_PI_2);
        let center = Vec3::new(x, roof_top + 0.8, CABIN_BACK + 1.4);
        children.push(Box::new(hull_mesh(
            "Ship Engine",
            assets.engine_mesh.clone(),
            assets.engine.clone(),
            Transform::from_translation(center).with_rotation(axis),
        )));
        children.push(Box::new(hull_mesh(
            "Ship Engine Nozzle",
            assets.nozzle_mesh.clone(),
            assets.nozzle.clone(),
            Transform::from_translation(center - Vec3::Z * 1.55).with_rotation(axis),
        )));
    }
    let light_transform =
        Transform::from_xyz(0.0, CABIN_HEIGHT - 0.6, (CABIN_BACK + CABIN_FRONT) * 0.5);
    children.push(Box::new(bsn! {
        Name("Ship Cabin Light")
        PointLight {
            intensity: 250_000.0,
            range: 16.0,
            shadow_maps_enabled: false,
        }
        light_transform
    }));
    let frame = layout.frame;
    bsn! {
        Name("Ship Hull")
        ShipHull
        RigidBody::Static
        frame
        Visibility
        Children [ {children} ]
    }
}

/// The hold: a translucent green floor, a glowing outline (in `glow`) with corner posts,
/// the sensor and the label (on the sensor entity, which sits on the deck).
fn hold_scene(layout: &ShipLayout, glow: &Handle<StandardMaterial>) -> impl Scene + use<> {
    let hold = layout.hold;
    let floor = LocalBox::new(
        Vec3::new(hold.min.x, 0.0, hold.min.z),
        Vec3::new(hold.max.x, 0.02, hold.max.z),
    );
    let (x0, x1, z0, z1) = (hold.min.x, hold.max.x, hold.min.z, hold.max.z);
    let s = HOLD_STRIP;
    let outline = [
        LocalBox::new(Vec3::new(x0, 0.0, z0), Vec3::new(x1, 0.04, z0 + s)),
        LocalBox::new(Vec3::new(x0, 0.0, z1 - s), Vec3::new(x1, 0.04, z1)),
        LocalBox::new(Vec3::new(x0, 0.0, z0), Vec3::new(x0 + s, 0.04, z1)),
        LocalBox::new(Vec3::new(x1 - s, 0.0, z0), Vec3::new(x1, 0.04, z1)),
    ];
    let posts = [(x0, z0), (x1, z0), (x0, z1), (x1, z1)].map(|(x, z)| {
        let x = x.clamp(x0 + s * 0.5, x1 - s * 0.5);
        let z = z.clamp(z0 + s * 0.5, z1 - s * 0.5);
        LocalBox::new(
            Vec3::new(x - s * 0.5, 0.0, z - s * 0.5),
            Vec3::new(x + s * 0.5, HOLD_POST_HEIGHT, z + s * 0.5),
        )
    });
    let size = hold.size();
    let deck_center = Vec3::new(hold.center().x, 0.0, hold.center().z);
    // Box centered on the hold, so offset from this entity (on the deck).
    let collider = Collider::compound(vec![(
        Vec3::Y * hold.center().y,
        Quat::IDENTITY,
        Collider::cuboid(size.x, size.y, size.z),
    )]);
    let transform = layout.world_transform(deck_center);
    let floor_transform = Transform::from_translation(floor.center() - deck_center);
    let floor_size = floor.size();
    let floor_material = StandardMaterial {
        base_color: HOLD_FLOOR_COLOR,
        emissive: HOLD_GLOW * 0.05,
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        ..default()
    };
    let markings: Vec<_> = outline
        .iter()
        .chain(posts.iter())
        .map(|piece| {
            ship_box(
                Name::new("Cargo Hold Marking"),
                piece.size(),
                piece.center() - deck_center,
                glow.clone(),
            )
        })
        .collect();
    bsn! {
        Name("Cargo Hold")
        HoldVolume
        Sensor
        collider
        // See "Volumes" in the module docs: invisible to rays and contacts.
        ~{CollisionLayers::NONE}
        transform
        Visibility
        ~{FloatingLabel(HOLD_LABEL.to_owned())}
        LabelShown(true)
        ~{LabelOffset(HOLD_LABEL_OFFSET)}
        Children [
            Name("Cargo Hold Floor")
            Mesh3d(asset_value(Cuboid::from_size(floor_size)))
            MeshMaterial3d::<StandardMaterial>(asset_value(floor_material))
            floor_transform
            --
            {markings}
        ]
    }
}

/// The console: a desk, with a tall glowing launch panel behind it (against the side wall)
/// that can be seen and aimed at from across the cabin, and a light.
fn console_scene(layout: &ShipLayout) -> impl Scene + use<> {
    let console = layout.console;
    let desk = console.size();
    let desk_center = Vec3::new(console.center().x, 0.0, console.center().z);
    let panel = Vec3::new(
        CONSOLE_PANEL_THICKNESS,
        CONSOLE_PANEL_TOP - desk.y,
        desk.z * 0.9,
    );
    let panel_center = Vec3::new((desk.x - panel.x) * 0.5, desk.y + panel.y * 0.5, 0.0);
    let collider = Collider::compound(vec![
        (
            Vec3::Y * desk.y * 0.5,
            Quat::IDENTITY,
            Collider::cuboid(desk.x, desk.y, desk.z),
        ),
        (
            panel_center,
            Quat::IDENTITY,
            Collider::cuboid(panel.x, panel.y, panel.z),
        ),
    ]);
    let transform = layout.world_transform(desk_center);
    // Enabled while playing (see `update_console`).
    let interactable = Interactable {
        reach: CONSOLE_REACH,
        enabled: false,
    };
    let prompt = InteractPrompt(CONSOLE_LABEL_LEAVE.to_owned());
    let desk_transform = Transform::from_translation(Vec3::Y * desk.y * 0.5);
    let desk_material = StandardMaterial {
        base_color: CONSOLE_COLOR,
        ..default()
    };
    let screen_material = StandardMaterial {
        base_color: Color::BLACK,
        emissive: CONSOLE_SCREEN,
        ..default()
    };
    let panel_transform = Transform::from_translation(panel_center);
    let light_transform =
        Transform::from_translation(Vec3::new(-1.0, CONSOLE_PANEL_TOP - 0.5, 0.0));
    bsn! {
        Name("Ship Console")
        ShipConsole
        RigidBody::Static
        collider
        transform
        Visibility
        interactable
        prompt
        Children [
            Mesh3d(asset_value(Cuboid::from_size(desk)))
            MeshMaterial3d::<StandardMaterial>(asset_value(desk_material))
            desk_transform
            --
            Name("Ship Console Launch Panel")
            Mesh3d(asset_value(Cuboid::from_size(panel)))
            MeshMaterial3d::<StandardMaterial>(asset_value(screen_material))
            panel_transform
            --
            Name("Ship Console Light")
            PointLight {
                color: CONSOLE_LIGHT,
                intensity: 60_000.0,
                range: 6.0,
                shadow_maps_enabled: false,
            }
            light_transform
        ]
    }
}

/// Keeps the console's [`Interactable`] and prompt in step with the run: usable while
/// playing, and saying what F would do now (leave, or cancel the launch).
pub(crate) fn update_console(
    state: Res<State<RunState>>,
    mut consoles: Query<(&mut Interactable, &mut InteractPrompt), With<ShipConsole>>,
) {
    let playing = state.is_playing();
    let text = if *state.get() == RunState::Extracting {
        CONSOLE_LABEL_CANCEL
    } else {
        CONSOLE_LABEL_LEAVE
    };
    for (mut interactable, mut prompt) in &mut consoles {
        if interactable.enabled != playing {
            interactable.enabled = playing;
        }
        if prompt.0 != text {
            prompt.set(text);
        }
    }
}

/// Asks to leave (or to cancel leaving) when the player uses the console.
pub(crate) fn use_console(
    interacted: On<Interacted>,
    consoles: Query<(), With<ShipConsole>>,
    mut commands: Commands,
) {
    if consoles.contains(interacted.entity) {
        commands.trigger(RequestLeave);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use planetes_station::geometry::{pad_railings, player_spawn};

    fn layout() -> (StationSettings, PadLayout, ShipLayout) {
        let settings = StationSettings::default();
        let pad = pad_layout(&settings);
        let ship = ShipLayout::new(&pad);
        (settings, pad, ship)
    }

    #[test]
    fn player_spawns_aboard_and_out_of_the_hold() {
        let (settings, _, ship) = layout();
        let spawn = player_spawn(&settings).translation;
        assert!(ship.aboard(spawn), "{:?}", ship.to_local(spawn));
        assert!(!ship.in_hold(spawn));
        // Settled on the deck (capsule center 2 m up) too.
        let standing = Vec3::new(spawn.x, ship.frame.translation.y + 2.0, spawn.z);
        assert!(ship.aboard(standing));
    }

    #[test]
    fn the_door_and_button_spot_are_outside() {
        let (_, pad, ship) = layout();
        assert!(!ship.aboard(pad.door + Vec3::Y * 2.0));
        assert!(!ship.aboard(pad.button + Vec3::Y * 2.0));
    }

    #[test]
    fn hold_and_console_are_inside_the_cabin_and_apart() {
        let (_, _, ship) = layout();
        for corner in [ship.hold.min.max(Vec3::ZERO), ship.hold.max] {
            assert!(ship.cabin.contains(corner), "{corner}");
        }
        assert!(ship.cabin.contains(ship.console.min));
        assert!(ship.cabin.contains(ship.console.max));
        let overlap = ship.hold.min.cmplt(ship.console.max).all()
            && ship.console.min.cmplt(ship.hold.max).all();
        assert!(!overlap);
    }

    #[test]
    fn hull_stays_on_the_pad_and_clear_of_the_railings() {
        for facing in [
            planetes_station_gen::Facing::NegZ,
            planetes_station_gen::Facing::PosX,
        ] {
            let mut settings = StationSettings::default();
            settings.entrance.facing = facing;
            let pad = pad_layout(&settings);
            let ship = ShipLayout::new(&pad);
            let railings = pad_railings(&pad, &settings);
            for piece in &ship.hull {
                let (a, b) = (ship.to_world(piece.min), ship.to_world(piece.max));
                let (min, max) = (a.min(b), a.max(b));
                // On (or above) the deck, within its footprint.
                assert!(min.x >= pad.deck.min.x - 1e-3 && max.x <= pad.deck.max.x + 1e-3);
                assert!(min.z >= pad.deck.min.z - 1e-3 && max.z <= pad.deck.max.z + 1e-3);
                assert!(min.y >= pad.deck.max.y - 1e-3);
                for railing in &railings {
                    let overlap =
                        min.cmplt(railing.max - 1e-3).all() && railing.min.cmplt(max - 1e-3).all();
                    assert!(!overlap, "{facing:?}: {piece:?} hits {railing:?}");
                }
            }
        }
    }

    // The front opening and the cabin fit ahoy's capsule (2 m wide, 4 m tall) with room
    // to spare.
    const _: () = assert!(OPENING_HALF_WIDTH * 2.0 > 2.0 + 1.0);
    const _: () = assert!(OPENING_HEIGHT > 4.0 + 0.5);
    const _: () = assert!(CABIN_HEIGHT > OPENING_HEIGHT);

    #[test]
    fn the_cabin_is_deep_enough_to_turn_around_in() {
        let (_, _, ship) = layout();
        assert!(ship.cabin.size().z > 4.0);
    }

    #[test]
    fn frame_round_trips() {
        let (_, _, ship) = layout();
        let p = Vec3::new(1.0, 2.0, 3.0);
        assert!((ship.to_local(ship.to_world(p)) - p).length() < 1e-4);
    }
}
