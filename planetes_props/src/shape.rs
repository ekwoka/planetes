//! Gray-boxed prop shapes, as data, and the scenes that spawn them.
//!
//! A prop's look and physics come from a [`PropShape`]: a display name, a list of primitive
//! [`Part`]s, a mass, a color and whether it is [`heavy`](PropShape::heavy). Shapes live in
//! the [`PropShapes`] registry, keyed by a short string (`"wrench"`, `"crate"`, ...). Spawn
//! code names a shape by its key ([`PropShapes::scene`], [`spawn_prop`]), so data elsewhere
//! (the station's loot, later item definitions in RON) can refer to props without knowing
//! their geometry. The types are serde-friendly so the registry can later be loaded from an
//! asset; for now [`PropShapes::default`] seeds it with the built-in shapes
//! ([`builtin_shapes`]).
//!
//! Two families of props come out of a shape:
//! - light (`heavy: false`, under the pickup limit) objects tagged with [`PickupItem`];
//! - heavy (`heavy: true`, at or over the pickup limit) objects tagged with [`HeavyProp`].
//!
//! Every prop is a single [`RigidBody::Dynamic`] entity carrying its [`Name`], marker,
//! [`Collider`] (a compound collider for multi-part shapes) and an explicit [`Mass`].
//! The visible meshes are child entities, one per part. Each body has
//! [`TransformInterpolation`], so its meshes move smoothly between physics ticks.

use std::collections::HashMap;

use avian3d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::{HeavyProp, PickupItem};

/// A primitive shape used for both the collider and the mesh of a prop part.
///
/// All dimensions are full extents in meters (not half extents).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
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
    pub fn bounding_radius(self) -> f32 {
        match self {
            Shape::Box(size) => size.length() * 0.5,
            Shape::Cylinder { radius, height } | Shape::Cone { radius, height } => {
                Vec2::new(radius, height * 0.5).length()
            }
            Shape::Sphere(radius) => radius,
        }
    }

    /// Half of the shape's extent along its local Y axis.
    pub fn half_height(self) -> f32 {
        match self {
            Shape::Box(size) => size.y * 0.5,
            Shape::Cylinder { height, .. } | Shape::Cone { height, .. } => height * 0.5,
            Shape::Sphere(radius) => radius,
        }
    }
}

/// One rigidly attached piece of a prop, positioned relative to the prop's origin.
///
/// `offset` and `rotation` default to none, so a data file only has to give the shape of a
/// part at the prop's origin.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub shape: Shape,
    #[serde(default)]
    pub offset: Vec3,
    #[serde(default)]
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
pub fn parts_collider(parts: &[Part]) -> Collider {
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
pub fn parts_bounding_radius(parts: &[Part]) -> f32 {
    parts
        .iter()
        .map(|part| part.offset.length() + part.shape.bounding_radius())
        .fold(0.0, f32::max)
}

/// Distance from the prop origin down to its lowest point when spawned upright.
pub fn parts_bottom(parts: &[Part]) -> f32 {
    parts
        .iter()
        .map(|part| part.shape.half_height() - part.offset.y)
        .fold(0.0, f32::max)
}

/// What a prop looks like and how it behaves physically.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PropShape {
    /// Display name, used for the prop's [`Name`] and its floating label.
    pub name: String,
    /// The parts making up the prop, in meters, relative to the prop's origin.
    pub parts: Vec<Part>,
    /// Mass in kilograms. Keep light props well under
    /// [`MAX_PICKUP_MASS`](crate::pickup::MAX_PICKUP_MASS) and heavy ones well over it.
    pub mass: f32,
    /// Color of every part's mesh.
    pub color: Color,
    /// Whether the prop is a [`HeavyProp`] (pushed, never picked up) rather than a
    /// [`PickupItem`].
    #[serde(default)]
    pub heavy: bool,
}

impl PropShape {
    /// Radius of a sphere around the prop origin containing every part.
    pub fn bounding_radius(&self) -> f32 {
        parts_bounding_radius(&self.parts)
    }

    /// Distance from the prop origin down to its lowest point when spawned upright.
    pub fn bottom(&self) -> f32 {
        parts_bottom(&self.parts)
    }
}

/// Every known [`PropShape`], by key.
///
/// Keeps the order shapes were inserted in, so anything that picks among them by index
/// (like the station's seeded loot) stays deterministic. [`Default`] holds the built-in
/// shapes ([`builtin_shapes`]); the plugin inserts it unless the app already has one.
#[derive(Resource, Clone, Debug)]
pub struct PropShapes {
    /// `(key, shape)`, in insertion order.
    shapes: Vec<(String, PropShape)>,
    /// Index into `shapes` by key.
    index: HashMap<String, usize>,
}

impl Default for PropShapes {
    fn default() -> Self {
        builtin_shapes().into_iter().collect()
    }
}

impl<K: Into<String>> FromIterator<(K, PropShape)> for PropShapes {
    fn from_iter<I: IntoIterator<Item = (K, PropShape)>>(iter: I) -> Self {
        let mut shapes = Self::empty();
        for (key, shape) in iter {
            shapes.insert(key, shape);
        }
        shapes
    }
}

impl PropShapes {
    /// A registry with no shapes.
    pub fn empty() -> Self {
        Self {
            shapes: Vec::new(),
            index: HashMap::new(),
        }
    }

    /// Adds `shape` under `key`. Replacing an existing key keeps its place in the order.
    pub fn insert(&mut self, key: impl Into<String>, shape: PropShape) {
        let key = key.into();
        match self.index.get(&key) {
            Some(&i) => self.shapes[i].1 = shape,
            None => {
                self.index.insert(key.clone(), self.shapes.len());
                self.shapes.push((key, shape));
            }
        }
    }

    /// The shape registered under `key`, if any.
    pub fn get(&self, key: &str) -> Option<&PropShape> {
        self.index.get(key).map(|&i| &self.shapes[i].1)
    }

    /// Every `(key, shape)`, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &PropShape)> {
        self.shapes.iter().map(|(key, shape)| (key.as_str(), shape))
    }

    /// Keys of the light (pickable) shapes, in insertion order.
    pub fn light_keys(&self) -> Vec<&str> {
        self.keys_where(|shape| !shape.heavy)
    }

    /// Keys of the heavy shapes, in insertion order.
    pub fn heavy_keys(&self) -> Vec<&str> {
        self.keys_where(|shape| shape.heavy)
    }

    fn keys_where(&self, filter: impl Fn(&PropShape) -> bool) -> Vec<&str> {
        self.iter()
            .filter(|(_, shape)| filter(shape))
            .map(|(key, _)| key)
            .collect()
    }

    /// The scene of the prop `key` at `transform`, or `None` for an unknown key.
    pub fn scene(&self, key: &str, transform: Transform) -> Option<impl Scene + use<>> {
        self.get(key).map(|shape| prop_scene(shape, transform))
    }
}

/// Spawns the prop `key` at `transform`. Warns and spawns nothing for an unknown key.
pub fn spawn_prop<'a>(
    commands: &'a mut Commands,
    shapes: &PropShapes,
    key: &str,
    transform: Transform,
) -> Option<EntityCommands<'a>> {
    let Some(scene) = shapes.scene(key, transform) else {
        warn!("Unknown prop shape \"{key}\"");
        return None;
    };
    Some(commands.spawn_scene(scene))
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

/// A dynamic prop of `shape`: rigid body, collider and mass on the root, meshes as children,
/// and [`PickupItem`] or [`HeavyProp`] depending on [`PropShape::heavy`].
pub fn prop_scene(shape: &PropShape, transform: Transform) -> impl Scene + use<> {
    let name = Name::new(shape.name.clone());
    let marker: Box<dyn Scene> = if shape.heavy {
        Box::new(bsn! { HeavyProp })
    } else {
        Box::new(bsn! { PickupItem })
    };
    let collider = parts_collider(&shape.parts);
    let mass = shape.mass;
    let color = shape.color;
    let meshes: Vec<_> = shape
        .parts
        .iter()
        .map(|&part| part_mesh(part, color))
        .collect();
    bsn! {
        name
        @{marker}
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

/// A light prop.
fn light(name: &str, mass: f32, color: Color, parts: Vec<Part>) -> PropShape {
    PropShape {
        name: name.to_owned(),
        parts,
        mass,
        color,
        heavy: false,
    }
}

/// A heavy prop.
fn heavy(name: &str, mass: f32, color: Color, parts: Vec<Part>) -> PropShape {
    PropShape {
        heavy: true,
        ..light(name, mass, color, parts)
    }
}

/// The built-in prop shapes, in the order [`PropShapes::default`] lists them: the original
/// sandbox props (light items, all <= 10 kg, then heavy props, all >= 60 kg), then gray
/// boxes for the item catalog's other props (all pickable).
///
/// The keys are what `planetes_items` item definitions name in their `prop` field.
///
/// Parts are in meters, relative to each prop's origin.
pub fn builtin_shapes() -> Vec<(&'static str, PropShape)> {
    vec![
        (
            "phone",
            light(
                "Phone",
                0.2,
                Color::srgb(0.22, 0.22, 0.25),
                vec![Part::new(Shape::Box(Vec3::new(0.075, 0.01, 0.15)))],
            ),
        ),
        (
            "wrench",
            // Combination wrench: a flat handle with a wider head at each end.
            light(
                "Wrench",
                0.4,
                Color::srgb(0.62, 0.64, 0.68),
                vec![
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
            ),
        ),
        (
            "toaster",
            light(
                "Toaster",
                1.8,
                Color::srgb(0.75, 0.73, 0.70),
                vec![Part::new(Shape::Box(Vec3::new(0.28, 0.20, 0.16)))],
            ),
        ),
        (
            "coffee_mug",
            // Mug body plus a small block standing in for the handle.
            light(
                "Coffee Mug",
                0.35,
                Color::srgb(0.85, 0.84, 0.80),
                vec![
                    Part::new(Shape::Cylinder {
                        radius: 0.045,
                        height: 0.10,
                    }),
                    Part::at(
                        Shape::Box(Vec3::new(0.025, 0.06, 0.015)),
                        Vec3::new(0.0575, 0.0, 0.0),
                    ),
                ],
            ),
        ),
        (
            "soda_can",
            light(
                "Soda Can",
                0.37,
                Color::srgb(0.66, 0.58, 0.58),
                vec![Part::new(Shape::Cylinder {
                    radius: 0.033,
                    height: 0.122,
                })],
            ),
        ),
        (
            "hammer",
            // Handle along Y with the head across the top.
            light(
                "Hammer",
                0.7,
                Color::srgb(0.52, 0.47, 0.42),
                vec![
                    Part::new(Shape::Cylinder {
                        radius: 0.015,
                        height: 0.30,
                    }),
                    Part::at(
                        Shape::Box(Vec3::new(0.12, 0.035, 0.03)),
                        Vec3::new(0.0, 0.16, 0.0),
                    ),
                ],
            ),
        ),
        (
            "book",
            light(
                "Book",
                0.6,
                Color::srgb(0.48, 0.52, 0.58),
                vec![Part::new(Shape::Box(Vec3::new(0.16, 0.03, 0.24)))],
            ),
        ),
        (
            "ball",
            light(
                "Ball",
                0.43,
                Color::srgb(0.92, 0.92, 0.92),
                vec![Part::new(Shape::Sphere(0.11))],
            ),
        ),
        (
            "bottle",
            // Body plus neck.
            light(
                "Bottle",
                1.0,
                Color::srgb(0.55, 0.62, 0.57),
                vec![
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
            ),
        ),
        (
            "traffic_cone",
            // Cone on a flat square base.
            light(
                "Traffic Cone",
                2.0,
                Color::srgb(0.70, 0.62, 0.55),
                vec![
                    Part::new(Shape::Cone {
                        radius: 0.15,
                        height: 0.45,
                    }),
                    Part::at(
                        Shape::Box(Vec3::new(0.32, 0.03, 0.32)),
                        Vec3::new(0.0, -0.24, 0.0),
                    ),
                ],
            ),
        ),
        (
            "toolbox",
            light(
                "Toolbox",
                6.0,
                Color::srgb(0.40, 0.42, 0.45),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.45, 0.20, 0.22))),
                    Part::at(
                        Shape::Box(Vec3::new(0.20, 0.03, 0.03)),
                        Vec3::new(0.0, 0.115, 0.0),
                    ),
                ],
            ),
        ),
        (
            "crate",
            heavy(
                "Large Crate",
                120.0,
                Color::srgb(0.58, 0.55, 0.50),
                vec![Part::new(Shape::Box(Vec3::splat(1.2)))],
            ),
        ),
        (
            "barrel",
            heavy(
                "Barrel",
                180.0,
                Color::srgb(0.45, 0.50, 0.52),
                vec![Part::new(Shape::Cylinder {
                    radius: 0.3,
                    height: 0.9,
                })],
            ),
        ),
        (
            "boulder",
            heavy(
                "Boulder",
                400.0,
                Color::srgb(0.50, 0.49, 0.47),
                vec![Part::new(Shape::Sphere(0.6))],
            ),
        ),
        (
            "pillar",
            heavy(
                "Pillar Block",
                800.0,
                Color::srgb(0.68, 0.68, 0.66),
                vec![Part::new(Shape::Box(Vec3::new(0.6, 2.0, 0.6)))],
            ),
        ),
        (
            "pallet_stack",
            // A pallet with a wrapped load sitting on top.
            heavy(
                "Pallet Stack",
                250.0,
                Color::srgb(0.60, 0.57, 0.62),
                vec![
                    Part::at(
                        Shape::Box(Vec3::new(1.2, 0.15, 1.0)),
                        Vec3::new(0.0, -0.45, 0.0),
                    ),
                    Part::at(
                        Shape::Box(Vec3::new(1.1, 0.9, 0.9)),
                        Vec3::new(0.0, 0.075, 0.0),
                    ),
                ],
            ),
        ),
        // Gray boxes for the item catalog (`planetes_items`) that no prop above stands in
        // for. All pickable; the server rack and reactor core are the hand-carry-only items,
        // still under `MAX_PICKUP_MASS` so they can be carried, just big.
        (
            "scrap_metal",
            // Two bent offcuts of plate.
            light(
                "Scrap Metal",
                1.5,
                Color::srgb(0.50, 0.44, 0.38),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.35, 0.02, 0.25))),
                    Part::at(
                        Shape::Box(Vec3::new(0.15, 0.02, 0.20)),
                        Vec3::new(0.12, 0.02, 0.05),
                    ),
                ],
            ),
        ),
        (
            "copper_wire",
            // A spool: the wound wire between two flanges.
            light(
                "Copper Wire",
                1.2,
                Color::srgb(0.72, 0.45, 0.22),
                vec![
                    Part::new(Shape::Cylinder {
                        radius: 0.08,
                        height: 0.10,
                    }),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.10,
                            height: 0.015,
                        },
                        Vec3::new(0.0, 0.0575, 0.0),
                    ),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.10,
                            height: 0.015,
                        },
                        Vec3::new(0.0, -0.0575, 0.0),
                    ),
                ],
            ),
        ),
        (
            "polymer_sheet",
            light(
                "Polymer Sheet",
                0.8,
                Color::srgb(0.80, 0.82, 0.85),
                vec![Part::new(Shape::Box(Vec3::new(0.50, 0.01, 0.35)))],
            ),
        ),
        (
            "circuit_board",
            // A board with one chip on top.
            light(
                "Circuit Board",
                0.15,
                Color::srgb(0.20, 0.45, 0.25),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.16, 0.006, 0.10))),
                    Part::at(
                        Shape::Box(Vec3::new(0.04, 0.006, 0.04)),
                        Vec3::new(0.0, 0.006, 0.0),
                    ),
                ],
            ),
        ),
        (
            "servo",
            // Housing plus its output shaft.
            light(
                "Servo",
                0.3,
                Color::srgb(0.15, 0.15, 0.17),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.06, 0.05, 0.04))),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.012,
                            height: 0.02,
                        },
                        Vec3::new(0.015, 0.035, 0.0),
                    ),
                ],
            ),
        ),
        (
            "power_cell",
            // A fat cell with a terminal on top.
            light(
                "Power Cell",
                0.9,
                Color::srgb(0.30, 0.55, 0.75),
                vec![
                    Part::new(Shape::Cylinder {
                        radius: 0.04,
                        height: 0.18,
                    }),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.015,
                            height: 0.02,
                        },
                        Vec3::new(0.0, 0.10, 0.0),
                    ),
                ],
            ),
        ),
        (
            "data_chip",
            light(
                "Data Chip",
                0.02,
                Color::srgb(0.25, 0.65, 0.80),
                vec![Part::new(Shape::Box(Vec3::new(0.05, 0.005, 0.03)))],
            ),
        ),
        (
            "black_box",
            // Flight recorders are orange.
            light(
                "Black Box",
                4.5,
                Color::srgb(0.85, 0.45, 0.10),
                vec![Part::new(Shape::Box(Vec3::new(0.30, 0.18, 0.18)))],
            ),
        ),
        (
            "o2_canister",
            // A tall cylinder with its valve on top.
            light(
                "O2 Canister",
                3.0,
                Color::srgb(0.85, 0.86, 0.88),
                vec![
                    Part::new(Shape::Cylinder {
                        radius: 0.07,
                        height: 0.45,
                    }),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.02,
                            height: 0.05,
                        },
                        Vec3::new(0.0, 0.25, 0.0),
                    ),
                ],
            ),
        ),
        (
            "cutter",
            // Body, nozzle out the front (+Z) and a grip underneath.
            light(
                "Cutter",
                2.5,
                Color::srgb(0.80, 0.65, 0.15),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.08, 0.12, 0.30))),
                    Part::at(
                        Shape::Box(Vec3::new(0.03, 0.03, 0.12)),
                        Vec3::new(0.0, 0.02, 0.21),
                    ),
                    Part::at(
                        Shape::Box(Vec3::new(0.04, 0.12, 0.05)),
                        Vec3::new(0.0, -0.11, -0.05),
                    ),
                ],
            ),
        ),
        (
            "scanner",
            // A handheld slab with a sensor head.
            light(
                "Scanner",
                0.8,
                Color::srgb(0.30, 0.32, 0.36),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.10, 0.04, 0.18))),
                    Part::at(
                        Shape::Box(Vec3::new(0.05, 0.03, 0.05)),
                        Vec3::new(0.0, 0.035, 0.05),
                    ),
                ],
            ),
        ),
        (
            "patch_kit",
            light(
                "Patch Kit",
                0.6,
                Color::srgb(0.75, 0.20, 0.18),
                vec![Part::new(Shape::Box(Vec3::new(0.20, 0.08, 0.14)))],
            ),
        ),
        (
            "sling_bag",
            // The bag plus its strap.
            light(
                "Sling Bag",
                0.8,
                Color::srgb(0.35, 0.38, 0.30),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.35, 0.25, 0.12))),
                    Part::at(
                        Shape::Box(Vec3::new(0.05, 0.30, 0.02)),
                        Vec3::new(0.0, 0.27, 0.0),
                    ),
                ],
            ),
        ),
        (
            "backpack",
            // The pack plus a front pocket.
            light(
                "Backpack",
                1.5,
                Color::srgb(0.28, 0.33, 0.38),
                vec![
                    Part::new(Shape::Box(Vec3::new(0.35, 0.50, 0.22))),
                    Part::at(
                        Shape::Box(Vec3::new(0.25, 0.20, 0.06)),
                        Vec3::new(0.0, -0.10, 0.14),
                    ),
                ],
            ),
        ),
        (
            "server_rack",
            light(
                "Server Rack",
                16.0,
                Color::srgb(0.18, 0.19, 0.21),
                vec![Part::new(Shape::Box(Vec3::new(0.6, 1.0, 0.5)))],
            ),
        ),
        (
            "reactor_core",
            // A core with a wider cap at each end.
            light(
                "Reactor Core",
                14.0,
                Color::srgb(0.40, 0.75, 0.65),
                vec![
                    Part::new(Shape::Cylinder {
                        radius: 0.25,
                        height: 0.70,
                    }),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.30,
                            height: 0.06,
                        },
                        Vec3::new(0.0, 0.38, 0.0),
                    ),
                    Part::at(
                        Shape::Cylinder {
                            radius: 0.30,
                            height: 0.06,
                        },
                        Vec3::new(0.0, -0.38, 0.0),
                    ),
                ],
            ),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pickup::MAX_PICKUP_MASS;

    #[test]
    fn builtin_shapes_keep_their_order_and_families() {
        let shapes = PropShapes::default();
        assert_eq!(
            shapes.light_keys(),
            [
                "phone",
                "wrench",
                "toaster",
                "coffee_mug",
                "soda_can",
                "hammer",
                "book",
                "ball",
                "bottle",
                "traffic_cone",
                "toolbox",
                "scrap_metal",
                "copper_wire",
                "polymer_sheet",
                "circuit_board",
                "servo",
                "power_cell",
                "data_chip",
                "black_box",
                "o2_canister",
                "cutter",
                "scanner",
                "patch_kit",
                "sling_bag",
                "backpack",
                "server_rack",
                "reactor_core",
            ]
        );
        assert_eq!(
            shapes.heavy_keys(),
            ["crate", "barrel", "boulder", "pillar", "pallet_stack"]
        );
    }

    #[test]
    fn builtin_masses_stay_clear_of_the_pickup_limit() {
        for (key, shape) in PropShapes::default().iter() {
            assert!(!shape.parts.is_empty(), "{key}");
            if shape.heavy {
                assert!(shape.mass >= 60.0, "{key}");
            } else {
                // The big hand-carry items still leave a margin under the limit.
                assert!(shape.mass <= MAX_PICKUP_MASS - 2.0, "{key}");
            }
            assert_eq!(shape.mass < MAX_PICKUP_MASS, !shape.heavy, "{key}");
        }
    }

    #[test]
    fn insert_replaces_in_place() {
        let mut shapes = PropShapes::default();
        let mut ball = shapes.get("ball").expect("ball").clone();
        ball.mass = 1.0;
        shapes.insert("ball", ball.clone());
        assert_eq!(shapes.get("ball"), Some(&ball));
        assert_eq!(shapes.light_keys()[7], "ball");
        assert!(shapes.get("nope").is_none());
    }

    #[test]
    fn shapes_round_trip_through_ron() {
        for (key, shape) in PropShapes::default().iter() {
            let text = ron::to_string(shape).expect("serializes");
            let back: PropShape = ron::from_str(&text).expect("deserializes");
            assert_eq!(&back, shape, "{key}: {text}");
        }
        // `offset`, `rotation` and `heavy` may be left out.
        let minimal: PropShape = ron::from_str(
            "(name: \"Cube\", parts: [(shape: Box((0.1, 0.1, 0.1)))], mass: 1.0, \
             color: Srgba((red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)))",
        )
        .expect("minimal shape");
        assert_eq!(minimal.parts[0].offset, Vec3::ZERO);
        assert_eq!(minimal.parts[0].rotation, Quat::IDENTITY);
        assert!(!minimal.heavy);
    }
}
