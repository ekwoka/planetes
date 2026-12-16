//! Catches whatever falls off the landing pad (or out of the station) into space.
//!
//! The pad's railings keep the player on it (see [`pad`](crate::pad)), but anything
//! that ends up more than [`FALL_RESET_DEPTH`] below the pad's deck anyway ([`fall_reset_y`]):
//! - the player is put back at [`player_spawn`], at rest and facing the entrance;
//! - props ([`StationLoot`], [`PickupItem`] and [`HeavyProp`]) are despawned. They aren't
//!   replaced; the next station brings new loot.
//!
//! It also turns the player's camera to [`player_spawn`]'s facing when it is first spawned:
//! ahoy steers the character by its camera's yaw (copied into `CharacterLook`), not by the
//! character's own rotation.
//!
//! # Teleport timing
//!
//! ahoy's `CharacterController` requires `TranslationInterpolation`, so between physics ticks
//! the player's rendered `Transform` is eased from its translation at the start of the last
//! tick to the one at its end (bevy_transform_interpolation, re-exported by avian). A jump
//! made *during* a tick (in `FixedUpdate`, say) becomes that tick's easing. The frames before
//! the next tick would then slide the player, and ahoy's camera, which copies the eased x/z,
//! the ~100 m from where they fell to the spawn.
//!
//! So [`reset_fallen_player`] runs in [`FixedFirst`], after
//! [`TransformEasingSystems::Reset`] and before [`TransformEasingSystems::UpdateStart`]:
//! - the previous tick's easing has already been completed (`complete_translation_easing`
//!   writes its `end` back, before `Reset`) and cleared (`Reset`), so nothing writes the
//!   fallen position back over the jump;
//! - `UpdateStart` then records the spawn as this tick's start, so the tick eases from the
//!   spawn to the spawn (avian writes the teleported `Position` back over the KCC's move
//!   this tick), and motion resumes on the next tick.
//!
//! Teleporting outside the fixed loop (`RunFixedMainLoop`, `PreUpdate`, `Update`) would rely
//! on `reset_easing_states_on_transform_change` spotting the change before the next tick.
//! That system is only ordered before the easing itself, not against the fixed loop. If it
//! runs after the loop, the tick's `complete_translation_easing` first puts the fallen
//! position back, undoing the jump (and avian then syncs that into `Position`).
//!
//! ahoy's camera follows. `sync_camera_transform` (after the easing, in `RunFixedMainLoop`)
//! copies the eased x/z, now the spawn's, and snaps y because the rise is beyond its
//! `teleport_detection_distance`. The camera's rotation and `CharacterLook` are both set
//! here: ahoy copies camera to `CharacterLook` before the fixed loop and the controller reads
//! `CharacterLook` in `FixedPostUpdate`, so this tick already moves the player with the new
//! facing, and next frame's copy reads the turned camera back.

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::camera::{CharacterControllerCamera, CharacterControllerCameraOf};
use bevy_ahoy::{CharacterController, CharacterControllerState, CharacterLook};

use crate::geometry::{pad_layout, player_spawn};
use crate::{StationLoot, StationSettings};
use planetes_props::{HeavyProp, PickupItem};

/// How far (in m) below the landing pad's deck something must fall to be reset.
///
/// Well below the station's lowest floor: with the default generator settings the station
/// reaches at most `max_extent.y - 1 = 3` cells (16.5 m) below the pad.
pub const FALL_RESET_DEPTH: f32 = 100.0;

pub fn plugin(app: &mut App) {
    // See "Teleport timing" in the module docs.
    app.add_systems(
        FixedFirst,
        reset_fallen_player
            .after(TransformEasingSystems::Reset)
            .before(TransformEasingSystems::UpdateStart),
    )
    .add_systems(FixedUpdate, despawn_fallen_props)
    .add_systems(Update, face_spawn_direction);
}

/// The height (in m) below which the player is reset and props are despawned.
pub fn fall_reset_y(settings: &StationSettings) -> f32 {
    pad_layout(settings).deck.max.y - FALL_RESET_DEPTH
}

/// The yaw of `rotation` (about +Y), dropping pitch and roll.
fn yaw_of(rotation: Quat) -> f32 {
    rotation.to_euler(EulerRot::YXZ).0
}

/// Turns the camera (and the look ahoy steers by) to `yaw`, level.
fn look_toward(
    yaw: f32,
    look: Option<Mut<CharacterLook>>,
    camera: Option<&CharacterControllerCamera>,
    cameras: &mut Query<
        &mut Transform,
        (
            With<CharacterControllerCameraOf>,
            Without<CharacterController>,
        ),
    >,
) {
    if let Some(mut look) = look {
        *look = CharacterLook { yaw, pitch: 0.0 };
    }
    if let Some(mut transform) = camera.and_then(|camera| cameras.get_mut(camera.get()).ok()) {
        transform.rotation = Quat::from_rotation_y(yaw);
    }
}

/// Puts a player who fell below [`fall_reset_y`] back at [`player_spawn`], at rest and facing
/// the entrance.
///
/// Runs in [`FixedFirst`] between the easing's `Reset` and `UpdateStart`, so the jump isn't
/// eased (see "Teleport timing" in the [module docs](self)), and before ahoy's controller
/// and the physics step (both in `FixedPostUpdate`). It moves both the `Transform` and
/// avian's `Position` so neither drags the player back.
fn reset_fallen_player(
    settings: Res<StationSettings>,
    mut players: Query<
        (
            &mut Transform,
            Option<&mut Position>,
            Option<&mut LinearVelocity>,
            Option<&mut CharacterControllerState>,
            Option<&mut CharacterLook>,
            Option<&CharacterControllerCamera>,
        ),
        With<CharacterController>,
    >,
    mut cameras: Query<
        &mut Transform,
        (
            With<CharacterControllerCameraOf>,
            Without<CharacterController>,
        ),
    >,
) {
    let threshold = fall_reset_y(&settings);
    for (mut transform, position, velocity, state, look, camera) in &mut players {
        if transform.translation.y >= threshold {
            continue;
        }
        let spawn = player_spawn(&settings);
        info!("Player fell into space; back to the landing pad");
        *transform = spawn;
        if let Some(mut position) = position {
            position.0 = spawn.translation;
        }
        if let Some(mut velocity) = velocity {
            velocity.0 = Vec3::ZERO;
        }
        if let Some(mut state) = state {
            state.platform_velocity = Vec3::ZERO;
            state.platform_angular_velocity = Vec3::ZERO;
        }
        look_toward(yaw_of(spawn.rotation), look, camera, &mut cameras);
    }
}

/// Despawns props that fell below [`fall_reset_y`].
fn despawn_fallen_props(
    settings: Res<StationSettings>,
    props: Query<(Entity, &Position), Or<(With<StationLoot>, With<PickupItem>, With<HeavyProp>)>>,
    mut commands: Commands,
) {
    let threshold = fall_reset_y(&settings);
    for (prop, position) in &props {
        if position.y < threshold {
            commands.entity(prop).despawn();
        }
    }
}

/// Turns a newly spawned player camera to the facing of its character's `Transform` (which
/// [`player_spawn`] sets).
fn face_spawn_direction(
    added: Query<&CharacterControllerCameraOf, Added<CharacterControllerCameraOf>>,
    mut players: Query<
        (
            &Transform,
            Option<&mut CharacterLook>,
            Option<&CharacterControllerCamera>,
        ),
        With<CharacterController>,
    >,
    mut cameras: Query<
        &mut Transform,
        (
            With<CharacterControllerCameraOf>,
            Without<CharacterController>,
        ),
    >,
) {
    for camera_of in &added {
        let Ok((transform, look, camera)) = players.get_mut(camera_of.character_controller) else {
            continue;
        };
        look_toward(yaw_of(transform.rotation), look, camera, &mut cameras);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::yaw_toward;

    #[test]
    fn threshold_is_well_below_the_lowest_floor() {
        let settings = StationSettings::default();
        let pad_top = pad_layout(&settings).deck.max.y;
        let lowest_floor = pad_top
            - (settings.generator.max_extent.y.saturating_sub(1)) as f32 * settings.cell_size.y;
        assert!(fall_reset_y(&settings) < lowest_floor - 50.0);
    }

    #[test]
    fn yaw_round_trips() {
        for direction in [Vec3::NEG_Z, Vec3::Z, Vec3::X, Vec3::NEG_X] {
            let rotation = Quat::from_rotation_y(yaw_toward(direction));
            let yaw = yaw_of(rotation);
            let forward = Quat::from_rotation_y(yaw) * Vec3::NEG_Z;
            assert!((forward - direction).length() < 1e-5, "{direction}");
        }
    }
}
