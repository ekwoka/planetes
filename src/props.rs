//! Gray-boxed physics props scattered around the sandbox floor.
//!
//! Two families of props are spawned on [`Startup`]:
//! - [`ItemKind`]: small, light (<= 10 kg) objects tagged with [`PickupItem`].
//! - [`HeavyKind`]: large, heavy (>= 60 kg) objects tagged with [`HeavyProp`].
//!
//! Every prop is a single [`RigidBody::Dynamic`] entity carrying its [`Name`], marker,
//! [`Collider`] (a compound collider for multi-part shapes) and an explicit [`Mass`].
//! The visible meshes are child entities, one per part. Each body has
//! [`TransformInterpolation`], so its meshes move smoothly between physics ticks.

use std::f32::consts::{PI, TAU};

use avian3d::prelude::*;
use bevy::prelude::*;
use rand::{Rng, RngExt};

use crate::labels::{FloatingLabel, FloatingLabelSystems, LabelShown};
use crate::pickup_target::{PickupTarget, PickupTargetSystems};

/// Half the side length of the area props are scattered in (the floor spans [-50, 50]).
const SPAWN_HALF_EXTENT: f32 = 45.0;
/// Radius around the origin kept clear for the player spawn.
const SPAWN_CLEAR_RADIUS: f32 = 4.0;
/// Height of the floor's top surface.
const FLOOR_TOP: f32 = 1.0;
/// Number of pickable items to spawn.
const ITEM_COUNT: usize = 36;
/// Number of heavy bodies to spawn.
const HEAVY_COUNT: usize = 20;
/// Placement attempts per prop before giving up on it.
const MAX_PLACEMENT_ATTEMPTS: usize = 64;

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, spawn_props)
        .add_observer(label_pickup_items)
        .add_systems(
            PostUpdate,
            show_pickup_target_label
                .after(PickupTargetSystems::Update)
                .before(FloatingLabelSystems::ApplyVisibility),
        );
}

/// Marker for props light enough to be picked up by the player.
///
/// Named `PickupItem` rather than `Pickable` to avoid shadowing `bevy::picking::Pickable`.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct PickupItem;

/// Gives every [`PickupItem`] a floating label showing its [`Name`].
///
/// The label starts hidden; [`show_pickup_target_label`] shows it while the item is the
/// [`PickupTarget`].
fn label_pickup_items(add: On<Add<PickupItem>>, names: Query<&Name>, mut commands: Commands) {
    let Ok(name) = names.get(add.entity) else {
        return;
    };
    commands
        .entity(add.entity)
        .insert((FloatingLabel(name.as_str().to_owned()), LabelShown(false)));
}

/// Shows the label of the current [`PickupTarget`] and hides every other item's.
///
/// Rewrites all items rather than just the old and new target, so nothing goes stale
/// when a target despawns. `set_if_neq` keeps change detection quiet.
fn show_pickup_target_label(
    target: Res<PickupTarget>,
    mut items: Query<(Entity, &mut LabelShown), With<PickupItem>>,
) {
    for (item, mut shown) in &mut items {
        shown.set_if_neq(LabelShown(target.0 == Some(item)));
    }
}

/// Marker for dynamic props too heavy to be picked up.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct HeavyProp;

/// A primitive shape used for both the collider and the mesh of a prop part.
///
/// All dimensions are full extents in meters (not half extents).
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    Box(Vec3),
    Cylinder {
        radius: f32,
        height: f32,
    },
    Sphere(f32),
    /// Apex points along +Y, centered at half height.
    Cone {
        radius: f32,
        height: f32,
    },
}

impl Shape {
    pub fn collider(self) -> Collider {
        match self {
            Shape::Box(size) => Collider::cuboid(size.x, size.y, size.z),
            Shape::Cylinder { radius, height } => Collider::cylinder(radius, height),
            Shape::Sphere(radius) => Collider::sphere(radius),
            Shape::Cone { radius, height } => Collider::cone(radius, height),
        }
    }

    pub fn mesh(self) -> Mesh {
        match self {
            Shape::Box(size) => Cuboid::from_size(size).into(),
            Shape::Cylinder { radius, height } => Cylinder::new(radius, height).into(),
            Shape::Sphere(radius) => Sphere::new(radius).into(),
            Shape::Cone { radius, height } => Cone { radius, height }.into(),
        }
    }

    /// Radius of a sphere around the shape's center that fully contains it.
    fn bounding_radius(self) -> f32 {
        match self {
            Shape::Box(size) => size.length() * 0.5,
            Shape::Cylinder { radius, height } | Shape::Cone { radius, height } => {
                Vec2::new(radius, height * 0.5).length()
            }
            Shape::Sphere(radius) => radius,
        }
    }

    /// Half of the shape's extent along its local Y axis.
    fn half_height(self) -> f32 {
        match self {
            Shape::Box(size) => size.y * 0.5,
            Shape::Cylinder { height, .. } | Shape::Cone { height, .. } => height * 0.5,
            Shape::Sphere(radius) => radius,
        }
    }
}

/// One rigidly attached piece of a prop, positioned relative to the prop's origin.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    pub shape: Shape,
    pub offset: Vec3,
    pub rotation: Quat,
}

impl Part {
    pub const fn new(shape: Shape) -> Self {
        Self {
            shape,
            offset: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }

    pub const fn at(shape: Shape, offset: Vec3) -> Self {
        Self {
            shape,
            offset,
            rotation: Quat::IDENTITY,
        }
    }
}

/// Builds the collider for a set of parts, using a compound collider only when needed.
fn parts_collider(parts: &[Part]) -> Collider {
    match parts {
        [part] if part.offset == Vec3::ZERO && part.rotation == Quat::IDENTITY => {
            part.shape.collider()
        }
        _ => Collider::compound(
            parts
                .iter()
                .map(|part| (part.offset, part.rotation, part.shape.collider()))
                .collect(),
        ),
    }
}

/// Radius of a sphere around the prop origin containing every part (rotation independent).
fn parts_bounding_radius(parts: &[Part]) -> f32 {
    parts
        .iter()
        .map(|part| part.offset.length() + part.shape.bounding_radius())
        .fold(0.0, f32::max)
}

/// Distance from the prop origin down to its lowest point when spawned upright.
fn parts_bottom(parts: &[Part]) -> f32 {
    parts
        .iter()
        .map(|part| part.shape.half_height() - part.offset.y)
        .fold(0.0, f32::max)
}

/// Light, pickable item types.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Phone,
    Wrench,
    Toaster,
    CoffeeMug,
    SodaCan,
    Hammer,
    Book,
    Ball,
    Bottle,
    TrafficCone,
    Toolbox,
}

impl ItemKind {
    pub const ALL: [ItemKind; 11] = [
        ItemKind::Phone,
        ItemKind::Wrench,
        ItemKind::Toaster,
        ItemKind::CoffeeMug,
        ItemKind::SodaCan,
        ItemKind::Hammer,
        ItemKind::Book,
        ItemKind::Ball,
        ItemKind::Bottle,
        ItemKind::TrafficCone,
        ItemKind::Toolbox,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            ItemKind::Phone => "Phone",
            ItemKind::Wrench => "Wrench",
            ItemKind::Toaster => "Toaster",
            ItemKind::CoffeeMug => "Coffee Mug",
            ItemKind::SodaCan => "Soda Can",
            ItemKind::Hammer => "Hammer",
            ItemKind::Book => "Book",
            ItemKind::Ball => "Ball",
            ItemKind::Bottle => "Bottle",
            ItemKind::TrafficCone => "Traffic Cone",
            ItemKind::Toolbox => "Toolbox",
        }
    }

    /// Mass in kilograms (always <= 10).
    pub fn mass(self) -> f32 {
        match self {
            ItemKind::Phone => 0.2,
            ItemKind::Wrench => 0.4,
            ItemKind::Toaster => 1.8,
            ItemKind::CoffeeMug => 0.35,
            ItemKind::SodaCan => 0.37,
            ItemKind::Hammer => 0.7,
            ItemKind::Book => 0.6,
            ItemKind::Ball => 0.43,
            ItemKind::Bottle => 1.0,
            ItemKind::TrafficCone => 2.0,
            ItemKind::Toolbox => 6.0,
        }
    }

    pub fn color(self) -> Color {
        match self {
            ItemKind::Phone => Color::srgb(0.22, 0.22, 0.25),
            ItemKind::Wrench => Color::srgb(0.62, 0.64, 0.68),
            ItemKind::Toaster => Color::srgb(0.75, 0.73, 0.70),
            ItemKind::CoffeeMug => Color::srgb(0.85, 0.84, 0.80),
            ItemKind::SodaCan => Color::srgb(0.66, 0.58, 0.58),
            ItemKind::Hammer => Color::srgb(0.52, 0.47, 0.42),
            ItemKind::Book => Color::srgb(0.48, 0.52, 0.58),
            ItemKind::Ball => Color::srgb(0.92, 0.92, 0.92),
            ItemKind::Bottle => Color::srgb(0.55, 0.62, 0.57),
            ItemKind::TrafficCone => Color::srgb(0.70, 0.62, 0.55),
            ItemKind::Toolbox => Color::srgb(0.40, 0.42, 0.45),
        }
    }

    /// The parts making up this item, in meters, relative to the item's origin.
    pub fn parts(self) -> Vec<Part> {
        match self {
            ItemKind::Phone => vec![Part::new(Shape::Box(Vec3::new(0.075, 0.01, 0.15)))],
            // Combination wrench: a flat handle with a wider head at each end.
            ItemKind::Wrench => vec![
                Part::new(Shape::Box(Vec3::new(0.20, 0.012, 0.025))),
                Part::at(
                    Shape::Box(Vec3::new(0.04, 0.012, 0.045)),
                    Vec3::new(0.115, 0.0, 0.0),
                ),
                Part::at(
                    Shape::Box(Vec3::new(0.04, 0.012, 0.04)),
                    Vec3::new(-0.115, 0.0, 0.0),
                ),
            ],
            ItemKind::Toaster => vec![Part::new(Shape::Box(Vec3::new(0.28, 0.20, 0.16)))],
            // Mug body plus a small block standing in for the handle.
            ItemKind::CoffeeMug => vec![
                Part::new(Shape::Cylinder {
                    radius: 0.045,
                    height: 0.10,
                }),
                Part::at(
                    Shape::Box(Vec3::new(0.025, 0.06, 0.015)),
                    Vec3::new(0.0575, 0.0, 0.0),
                ),
            ],
            ItemKind::SodaCan => vec![Part::new(Shape::Cylinder {
                radius: 0.033,
                height: 0.122,
            })],
            // Handle along Y with the head across the top.
            ItemKind::Hammer => vec![
                Part::new(Shape::Cylinder {
                    radius: 0.015,
                    height: 0.30,
                }),
                Part::at(
                    Shape::Box(Vec3::new(0.12, 0.035, 0.03)),
                    Vec3::new(0.0, 0.16, 0.0),
                ),
            ],
            ItemKind::Book => vec![Part::new(Shape::Box(Vec3::new(0.16, 0.03, 0.24)))],
            ItemKind::Ball => vec![Part::new(Shape::Sphere(0.11))],
            // Body plus neck.
            ItemKind::Bottle => vec![
                Part::new(Shape::Cylinder {
                    radius: 0.04,
                    height: 0.22,
                }),
                Part::at(
                    Shape::Cylinder {
                        radius: 0.014,
                        height: 0.07,
                    },
                    Vec3::new(0.0, 0.145, 0.0),
                ),
            ],
            // Cone on a flat square base.
            ItemKind::TrafficCone => vec![
                Part::new(Shape::Cone {
                    radius: 0.15,
                    height: 0.45,
                }),
                Part::at(
                    Shape::Box(Vec3::new(0.32, 0.03, 0.32)),
                    Vec3::new(0.0, -0.24, 0.0),
                ),
            ],
            ItemKind::Toolbox => vec![
                Part::new(Shape::Box(Vec3::new(0.45, 0.20, 0.22))),
                Part::at(
                    Shape::Box(Vec3::new(0.20, 0.03, 0.03)),
                    Vec3::new(0.0, 0.115, 0.0),
                ),
            ],
        }
    }
}

/// Large, heavy dynamic body types that cannot be picked up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeavyKind {
    Crate,
    Barrel,
    Boulder,
    Pillar,
    PalletStack,
}

impl HeavyKind {
    pub const ALL: [HeavyKind; 5] = [
        HeavyKind::Crate,
        HeavyKind::Barrel,
        HeavyKind::Boulder,
        HeavyKind::Pillar,
        HeavyKind::PalletStack,
    ];

    pub fn display_name(self) -> &'static str {
        match self {
            HeavyKind::Crate => "Large Crate",
            HeavyKind::Barrel => "Barrel",
            HeavyKind::Boulder => "Boulder",
            HeavyKind::Pillar => "Pillar Block",
            HeavyKind::PalletStack => "Pallet Stack",
        }
    }

    /// Mass in kilograms (always >= 60).
    pub fn mass(self) -> f32 {
        match self {
            HeavyKind::Crate => 120.0,
            HeavyKind::Barrel => 180.0,
            HeavyKind::Boulder => 400.0,
            HeavyKind::Pillar => 800.0,
            HeavyKind::PalletStack => 250.0,
        }
    }

    pub fn color(self) -> Color {
        match self {
            HeavyKind::Crate => Color::srgb(0.58, 0.55, 0.50),
            HeavyKind::Barrel => Color::srgb(0.45, 0.50, 0.52),
            HeavyKind::Boulder => Color::srgb(0.50, 0.49, 0.47),
            HeavyKind::Pillar => Color::srgb(0.68, 0.68, 0.66),
            HeavyKind::PalletStack => Color::srgb(0.60, 0.57, 0.62),
        }
    }

    /// The parts making up this body, in meters, relative to the body's origin.
    pub fn parts(self) -> Vec<Part> {
        match self {
            HeavyKind::Crate => vec![Part::new(Shape::Box(Vec3::splat(1.2)))],
            HeavyKind::Barrel => vec![Part::new(Shape::Cylinder {
                radius: 0.3,
                height: 0.9,
            })],
            HeavyKind::Boulder => vec![Part::new(Shape::Sphere(0.6))],
            HeavyKind::Pillar => vec![Part::new(Shape::Box(Vec3::new(0.6, 2.0, 0.6)))],
            // A pallet with a wrapped load sitting on top.
            HeavyKind::PalletStack => vec![
                Part::at(
                    Shape::Box(Vec3::new(1.2, 0.15, 1.0)),
                    Vec3::new(0.0, -0.45, 0.0),
                ),
                Part::at(
                    Shape::Box(Vec3::new(1.1, 0.9, 0.9)),
                    Vec3::new(0.0, 0.075, 0.0),
                ),
            ],
        }
    }
}

/// A single visible part of a prop, spawned as a child of the prop's rigid body.
fn part_mesh(part: Part, color: Color) -> impl Scene {
    let transform = Transform::from_translation(part.offset).with_rotation(part.rotation);
    let mesh = part.shape.mesh();
    bsn! {
        Mesh3d(asset_value(mesh))
        MeshMaterial3d::<StandardMaterial>(asset_value(color))
        transform
    }
}

/// A dynamic prop: rigid body, collider and mass on the root, meshes as children.
fn prop<M: Component + Clone + Unpin>(
    marker: M,
    name: &'static str,
    parts: Vec<Part>,
    mass: f32,
    color: Color,
    transform: Transform,
) -> impl Scene {
    let collider = parts_collider(&parts);
    let meshes: Vec<_> = parts.iter().map(|&part| part_mesh(part, color)).collect();
    bsn! {
        Name(name)
        marker
        RigidBody::Dynamic
        collider
        // A `Mass` on the body already overrides the mass of its own collider. `NoAutoMass`
        // is a guard for later: it keeps any child colliders added in the future from adding
        // their mass on top. Inertia is still derived from the collider shapes and scaled
        // to match `Mass`.
        Mass(mass)
        NoAutoMass
        // Physics steps at a fixed 64 Hz, so without easing the body's `Transform` only
        // changes on frames where a tick ran and moving props judder (most visibly a held
        // prop next to the smoothly interpolated camera). This renders the body between its
        // last two physics poses instead. It is visual only: avian restores the physics pose
        // in `FixedFirst`, before avian_pickup and the solver read it.
        TransformInterpolation
        transform
        Visibility
        Children [ {meshes} ]
    }
}

pub fn item(kind: ItemKind, transform: Transform) -> impl Scene {
    prop(
        PickupItem,
        kind.display_name(),
        kind.parts(),
        kind.mass(),
        kind.color(),
        transform,
    )
}

pub fn heavy(kind: HeavyKind, transform: Transform) -> impl Scene {
    prop(
        HeavyProp,
        kind.display_name(),
        kind.parts(),
        kind.mass(),
        kind.color(),
        transform,
    )
}

/// Tracks footprints of already placed props so new ones don't spawn inside them.
#[derive(Default)]
struct Placer {
    placed: Vec<(Vec2, f32)>,
}

impl Placer {
    /// Finds a free spot for a prop with the given horizontal footprint radius.
    fn place(&mut self, rng: &mut impl Rng, radius: f32) -> Option<Vec2> {
        let limit = SPAWN_HALF_EXTENT - radius;
        for _ in 0..MAX_PLACEMENT_ATTEMPTS {
            let pos = Vec2::new(
                rng.random_range(-limit..limit),
                rng.random_range(-limit..limit),
            );
            if pos.length() < SPAWN_CLEAR_RADIUS + radius {
                continue;
            }
            if self
                .placed
                .iter()
                .any(|&(other, other_radius)| other.distance(pos) < other_radius + radius)
            {
                continue;
            }
            self.placed.push((pos, radius));
            return Some(pos);
        }
        None
    }
}

fn spawn_props(mut commands: Commands) {
    let mut rng = rand::rng();
    let mut placer = Placer::default();

    // Heavy bodies first: they're large, so they get first pick of the free space.
    for i in 0..HEAVY_COUNT {
        let kind = HeavyKind::ALL[i % HeavyKind::ALL.len()];
        let parts = kind.parts();
        // Spawned upright with a random yaw; a small gap lets them settle onto the floor.
        let Some(pos) = placer.place(&mut rng, parts_bounding_radius(&parts)) else {
            continue;
        };
        let y = FLOOR_TOP + parts_bottom(&parts) + 0.05;
        let transform = Transform::from_xyz(pos.x, y, pos.y)
            .with_rotation(Quat::from_rotation_y(rng.random_range(0.0..TAU)));
        commands.spawn_scene(heavy(kind, transform));
    }

    for i in 0..ITEM_COUNT {
        let kind = ItemKind::ALL[i % ItemKind::ALL.len()];
        let radius = parts_bounding_radius(&kind.parts());
        let Some(pos) = placer.place(&mut rng, radius) else {
            continue;
        };
        // Random orientation, dropped from a little above the floor so it tumbles and settles.
        let y = FLOOR_TOP + radius + rng.random_range(0.2..1.0);
        let rotation = Quat::from_euler(
            EulerRot::YXZ,
            rng.random_range(0.0..TAU),
            rng.random_range(-PI..PI),
            rng.random_range(-PI..PI),
        );
        let transform = Transform::from_xyz(pos.x, y, pos.y).with_rotation(rotation);
        commands.spawn_scene(item(kind, transform));
    }
}
