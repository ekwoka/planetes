//! Spawning gray-box [`Block`]s and room lights as entities.
//!
//! Every piece is a cuboid with a [`Surface`]-specific material ([`StationMaterials`]) and
//! a mesh shared by every piece of the same size ([`BlockMeshes`]), so rebuilding a station
//! doesn't add assets per piece.

use std::collections::HashMap;

use avian3d::prelude::*;
use bevy::prelude::*;

use planetes_station_env::{Atmosphere, StationEnv};

use crate::StationRoot;
use crate::environment::{RoomLamp, RoomLightBase, StationPiece, atmosphere_light, tint_light};
use crate::geometry::{Block, RoomLight, StationGeometry, Surface};

/// Shared materials of the station's geometry, one per [`Surface`], plus a lamp material
/// per [`Atmosphere`] ([`Self::lamp`]).
#[derive(Resource, Debug)]
pub struct StationMaterials {
    surfaces: HashMap<Surface, Handle<StandardMaterial>>,
    lamps: HashMap<Atmosphere, Handle<StandardMaterial>>,
}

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
        // Lamps are unlit: a flat, bright panel in the color of their light.
        let mut lamp = |atmosphere: Atmosphere| {
            materials.add(StandardMaterial {
                base_color: atmosphere_light(atmosphere).0,
                unlit: true,
                ..default()
            })
        };
        let lamps = HashMap::from(
            [
                Atmosphere::Pressurized,
                Atmosphere::Thin,
                Atmosphere::Vacuum,
            ]
            .map(|atmosphere| (atmosphere, lamp(atmosphere))),
        );
        let mut material = |color: Color, emissive: LinearRgba| {
            materials.add(StandardMaterial {
                base_color: color,
                emissive,
                perceptual_roughness: 0.85,
                ..default()
            })
        };
        let none = LinearRgba::BLACK;
        let surfaces = HashMap::from([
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
            // Environment markers (see `environment`): a welded door is a darker, browner orange
            // than a capped one's red, crossed by glowing weld seams.
            (
                Surface::SealedDoor,
                material(Color::srgb(0.42, 0.17, 0.05), none),
            ),
            (
                Surface::WeldSeam,
                material(
                    Color::srgb(1.0, 0.62, 0.18),
                    LinearRgba::rgb(2.4, 0.9, 0.12),
                ),
            ),
            (
                Surface::BreachGlow,
                material(
                    Color::srgb(0.9, 0.08, 0.04),
                    LinearRgba::rgb(3.0, 0.15, 0.05),
                ),
            ),
            (
                Surface::BreachHole,
                material(Color::srgb(0.02, 0.02, 0.025), none),
            ),
            (
                Surface::WarningYellow,
                material(
                    Color::srgb(0.95, 0.78, 0.08),
                    LinearRgba::rgb(0.35, 0.25, 0.0),
                ),
            ),
            (
                Surface::WarningBlack,
                material(Color::srgb(0.05, 0.05, 0.05), none),
            ),
            (
                Surface::Locker,
                material(Color::srgb(0.42, 0.56, 0.64), none),
            ),
            (
                Surface::LockLight,
                material(Color::srgb(1.0, 0.15, 0.1), LinearRgba::rgb(4.0, 0.3, 0.2)),
            ),
        ]);
        // Lamps (`Surface::Lamp`) are looked up by atmosphere instead: see `Self::get`.
        Self { surfaces, lamps }
    }
}

impl StationMaterials {
    /// The material of `surface`. For [`Surface::Lamp`], the pressurized lamp: use
    /// [`Self::lamp`] for a piece's own.
    pub fn get(&self, surface: Surface) -> Handle<StandardMaterial> {
        match surface {
            Surface::Lamp => self.lamp(Atmosphere::Pressurized),
            _ => self.surfaces.get(&surface).cloned().unwrap_or_default(),
        }
    }

    /// The material of a lamp ([`Surface::Lamp`]) in a piece with `atmosphere`: unlit, in
    /// the color of [`atmosphere_light`].
    pub fn lamp(&self, atmosphere: Atmosphere) -> Handle<StandardMaterial> {
        self.lamps.get(&atmosphere).cloned().unwrap_or_default()
    }
}

/// Cuboid meshes of geometry pieces, shared by every piece of the same size (to the
/// millimetre), so regenerating the station doesn't add a mesh asset per piece.
#[derive(Resource, Debug, Default)]
pub struct BlockMeshes(HashMap<[u32; 3], Handle<Mesh>>);

impl BlockMeshes {
    /// The cuboid mesh of `size`, made on first use.
    pub fn get(&mut self, size: Vec3, meshes: &mut Assets<Mesh>) -> Handle<Mesh> {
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

/// Mesh, material and collider of one geometry piece, for a child of a static body.
pub fn block_scene(
    block: Block,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> impl Scene + use<> {
    let size = block.size();
    let collider = Collider::cuboid(size.x, size.y, size.z);
    let mesh = mesh_scene(block, materials, block_meshes, meshes);
    bsn! {
        collider
        @{mesh}
    }
}

/// Mesh and material of one geometry piece, without a collider.
pub fn mesh_scene(
    block: Block,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> impl Scene + use<> {
    let name = Name::new(block.surface.name());
    let mesh = block_meshes.get(block.size(), meshes);
    let material = materials.get(block.surface);
    let transform = Transform::from_translation(block.center());
    bsn! {
        name
        Mesh3d(mesh)
        MeshMaterial3d::<StandardMaterial>(material)
        transform
    }
}

/// Spawns `geometry` as a new [`StationRoot`]: one static body whose children are the
/// blocks (a collider and a mesh each) and the rooms' shadowless point lights and lamp
/// panels. Despawning the returned root removes all of it.
///
/// `geometry.lights` is parallel to the layout's rooms, so light `i` and its lamp are
/// tagged [`StationPiece`]`(i)` (the light with its untinted intensity in
/// [`RoomLightBase`], the lamp with [`RoomLamp`]) and, given the station's `env`, tinted
/// by room `i`'s atmosphere ([`tint_light`], [`StationMaterials::lamp`]). Without one
/// they stay neutral white until [`tint_room_lights`](crate::environment::tint_room_lights)
/// sees the volumes.
pub fn spawn_station(
    commands: &mut Commands,
    geometry: &StationGeometry,
    env: Option<&StationEnv>,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> Entity {
    let mut children: Vec<Box<dyn Scene>> = geometry
        .blocks
        .iter()
        .map(|&block| -> Box<dyn Scene> {
            Box::new(block_scene(block, materials, block_meshes, meshes))
        })
        .collect();
    for (piece, light) in geometry.lights.iter().enumerate() {
        let atmosphere = env
            .and_then(|env| env.rooms.get(piece))
            .map_or(Atmosphere::Pressurized, |room| room.atmosphere);
        children.push(Box::new(room_light(piece, light, atmosphere)));
        let lamp = mesh_scene(light.lamp, materials, block_meshes, meshes);
        children.push(Box::new(room_lamp(piece, lamp, materials.lamp(atmosphere))));
    }
    commands
        .spawn_scene(bsn! {
            Name("Station")
            StationRoot
            RigidBody::Static
            Transform
            Visibility
            Children [ {children} ]
        })
        .id()
}

/// Room `piece`'s shadowless point light, tinted for its `atmosphere`.
fn room_light(piece: usize, light: &RoomLight, atmosphere: Atmosphere) -> impl Scene + use<> {
    let mut point = PointLight {
        intensity: light.intensity,
        range: light.range,
        shadow_maps_enabled: false,
        ..default()
    };
    tint_light(&mut point, light.intensity, atmosphere);
    let piece = StationPiece(piece);
    let base = RoomLightBase {
        intensity: light.intensity,
    };
    let transform = Transform::from_translation(light.position);
    bsn! {
        Name("Room Light")
        point
        piece
        base
        transform
    }
}

/// Room `piece`'s lamp panel (its `mesh`), in the lamp `material` of its atmosphere.
fn room_lamp(piece: usize, mesh: impl Scene, material: Handle<StandardMaterial>) -> impl Scene {
    let piece = StationPiece(piece);
    bsn! {
        @{mesh}
        piece
        RoomLamp
        MeshMaterial3d::<StandardMaterial>(material)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
