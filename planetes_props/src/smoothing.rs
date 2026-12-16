//! Keeps the first-person view smooth between fixed physics ticks.
//!
//! How motion reaches the screen:
//! - Physics and ahoy's character controller run in `FixedPostUpdate` at 64 Hz.
//! - The character has avian's `TranslationInterpolation` (required by
//!   `CharacterController`), and props have `TransformInterpolation` (see [`crate::shape`]).
//!   bevy_transform_interpolation eases their `Transform`s between the last two ticks in
//!   `RunFixedMainLoop` (`AfterFixedMainLoop`), every frame.
//! - ahoy's `sync_camera_transform` runs right after that easing, so the camera follows the
//!   interpolated character, not the raw physics position.
//! - Mouse look is applied to the camera's `Transform` by ahoy's `rotate_camera` observer
//!   when bevy_enhanced_input fires `RotateCamera` in `PreUpdate`, i.e. every frame.
//!
//! This module only restores ahoy's camera defaults; see [`restore_camera_defaults`].

use std::time::Duration;

use bevy::ecs::relationship::RelationshipHookMode;
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCameraOf;

pub fn plugin(app: &mut App) {
    app.add_observer(restore_camera_defaults);
}

/// Gives a camera spawned through the `CharacterControllerCamera[...]` relationship list the
/// settings of [`CharacterControllerCameraOf::new`].
///
/// Spawning through the relationship builds the component with `Relationship::from`, which
/// fills every field other than the target with `Default::default()`: view smoothing off, a
/// zero step-smoothing time, a zero teleport distance and a zero yank speed. Without
/// smoothing the camera height copies every step-up, step-down and ground snap the
/// controller makes. ahoy's examples all use `new()`, so this puts those values back.
///
/// Only an all-default component is touched, so a camera configured on purpose is left alone.
/// The component is immutable (it is a relationship), so it is re-inserted with relationship
/// hooks skipped: the target is unchanged and the player's `CharacterControllerCamera`
/// already lists the camera.
fn restore_camera_defaults(
    add: On<Add<CharacterControllerCameraOf>>,
    cameras: Query<&CharacterControllerCameraOf>,
    mut commands: Commands,
) {
    let Ok(camera) = cameras.get(add.entity) else {
        return;
    };
    let zeroed = !camera.enable_smoothing
        && camera.step_smooth_time == Duration::ZERO
        && camera.teleport_detection_distance == 0.0
        && camera.yank_speed == 0.0;
    if !zeroed {
        return;
    }
    let restored = CharacterControllerCameraOf::new(camera.character_controller);
    commands
        .entity(add.entity)
        .queue(move |mut entity: EntityWorldMut| {
            entity.insert_with_relationship_hook_mode(restored, RelationshipHookMode::Skip);
        });
}
