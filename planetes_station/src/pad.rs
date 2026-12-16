//! The landing pad: a platform floating in front of the station's entrance, with railings,
//! the entrance's door frame (sealed by an [`EntranceSeal`] until the first station is
//! built) and a [`GenerateButton`] that triggers [`RegenerateStation`].
//!
//! Its layout (where the deck, door, button and spawn are) is pure, in
//! [`pad_layout`](crate::geometry::pad_layout). The pieces are spawned separately so a game
//! can keep the pad (as a ship dock, say) without the button: [`spawn_pad`] builds the
//! deck, railings and entrance, [`generate_button`] the button and [`pad_light`] its light.
//! [`spawn_landing_pad`] spawns all three, which is what the crate's plugin does at
//! [`Startup`]. A game that generates the station some other way (DERELICT generates it
//! when a run deploys) inserts [`PadOptions`] with `generate_button: false` before
//! [`Startup`] to leave the button out.
//!
//! Pressing the button is [`Interact`] while looking at it from within [`BUTTON_REACH`]
//! ([`ButtonTarget`]).

use std::f32::consts::PI;

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCameraOf;
use bevy_ahoy::pickup::prelude::Holding;
use bevy_enhanced_input::prelude::Fire;
use planetes_character::Interact;
use planetes_props::pickup::pickup_query_filter;
use planetes_props::{FloatingLabel, FloatingLabelSystems, LabelOffset, LabelShown, ShowAllLabels};
use planetes_station_gen::Entrance;

use crate::geometry::{
    Block, PadLayout, door_frame_blocks, door_panel_block, pad_layout, pad_railings, railing_parts,
};
use crate::render::{BlockMeshes, StationMaterials, block_bundle, mesh_bundle};
use crate::{RegenerateStation, StationSettings, StationSystems};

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

const PAD_COLOR: Color = Color::srgb(0.26, 0.27, 0.30);
const PEDESTAL_COLOR: Color = Color::srgb(0.35, 0.37, 0.40);
const BUTTON_COLOR: Color = Color::srgb(0.75, 0.10, 0.08);
const BUTTON_FLASH: LinearRgba = LinearRgba::rgb(6.0, 1.2, 0.4);

/// Registers the button: its targeting, label, press and animation.
pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<ButtonTarget>()
        .add_observer(press_targeted_button)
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

/// How far the button cap is pushed in, `progress` (0..=1) through a press.
fn press_depth(progress: f32) -> f32 {
    (progress.clamp(0.0, 1.0) * PI).sin() * BUTTON_PRESS_DEPTH
}

/// A static gray box for the landing pad.
pub fn pad_box(name: &'static str, block: Block, color: Color) -> impl Scene {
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
pub fn generate_button(position: Vec3) -> impl Scene {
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

/// What [`spawn_landing_pad`] spawns. Optional: without this resource it spawns everything.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadOptions {
    /// Whether the [`GenerateButton`] is spawned. Turn it off when the game generates the
    /// station itself (e.g. at the start of a run) rather than on the player's command.
    pub generate_button: bool,
}

impl Default for PadOptions {
    fn default() -> Self {
        Self {
            generate_button: true,
        }
    }
}

/// Spawns the landing pad, its button (unless [`PadOptions`] turns it off) and its light,
/// from [`StationSettings`].
pub fn spawn_landing_pad(
    settings: Res<StationSettings>,
    options: Option<Res<PadOptions>>,
    materials: Res<StationMaterials>,
    mut block_meshes: ResMut<BlockMeshes>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    let pad = spawn_pad(
        &mut commands,
        &settings,
        &materials,
        &mut block_meshes,
        &mut meshes,
    );
    if options.is_none_or(|options| options.generate_button) {
        commands.spawn_scene(generate_button(pad.button));
    }
    commands.spawn(pad_light(&pad));
}

/// Spawns the landing pad's structure: its deck, its railings, and the entrance's door
/// frame closed by an [`EntranceSeal`]. Returns where everything on it goes.
pub fn spawn_pad(
    commands: &mut Commands,
    settings: &StationSettings,
    materials: &StationMaterials,
    block_meshes: &mut BlockMeshes,
    meshes: &mut Assets<Mesh>,
) -> PadLayout {
    let pad = pad_layout(settings);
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
            for railing in pad_railings(&pad, settings) {
                let size = railing.size();
                parent.spawn((
                    Name::new(railing.surface.name()),
                    Collider::cuboid(size.x, size.y, size.z),
                    Transform::from_translation(railing.center()),
                ));
                for part in railing_parts(railing) {
                    parent.spawn(mesh_bundle(part, materials, block_meshes, meshes));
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
            for block in door_frame_blocks(cell, facing, settings) {
                parent.spawn(block_bundle(block, materials, block_meshes, meshes));
            }
            parent.spawn((
                EntranceSeal,
                block_bundle(
                    door_panel_block(cell, facing, settings),
                    materials,
                    block_meshes,
                    meshes,
                ),
            ));
        });
    pad
}

/// The pad's light, above between the door and the button. Space is dark; this lights the
/// door and the button.
pub fn pad_light(pad: &PadLayout) -> impl Bundle {
    (
        Name::new("Landing Pad Light"),
        PointLight {
            intensity: 400_000.0,
            range: 30.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_translation((pad.door + pad.button) * 0.5 + Vec3::Y * 6.0),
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

/// Shows the label of the targeted button and hides the others' (or shows them all, with
/// `planetes_props::ShowAllLabels`).
fn show_button_label(
    target: Res<ButtonTarget>,
    show_all: Option<Res<ShowAllLabels>>,
    mut buttons: Query<(Entity, &mut LabelShown), With<GenerateButton>>,
) {
    let show_all = show_all.is_some_and(|show_all| show_all.0);
    for (button, mut shown) in &mut buttons {
        shown.set_if_neq(LabelShown(show_all || target.0 == Some(button)));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_goes_down_and_back_up() {
        assert_eq!(press_depth(0.0), 0.0);
        assert!((press_depth(0.5) - BUTTON_PRESS_DEPTH).abs() < 1e-6);
        assert!(press_depth(1.0).abs() < 1e-6);
    }
}
