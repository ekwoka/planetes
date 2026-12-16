//! The player rig: the player character plus the camera that sees and holds props.
//!
//! Everything in this crate assumes the player's camera is set up a particular way: it is
//! ahoy's `CharacterControllerCamera` of the player, avian_pickup's [`AvianPickupActor`]
//! (configured from [`pickup`](crate::pickup)'s tuning), and the [`UICamera`] that floating
//! labels are projected through. [`player_rig`] spawns exactly that, so every app that uses
//! these props gets the same player.

use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCamera;
use bevy_ahoy::pickup::prelude::{
    AvianPickupActor, AvianPickupActorHoldConfig, AvianPickupActorPullConfig,
};
use planetes_character::player;

use crate::pickup::{
    HOLD_ANGULAR_EASING, HOLD_DISTANCE, HOLD_PITCH_LIMIT, MAX_PICKUP_MASS, pickup_query_filter,
};

/// Identifies the camera to be used for anchored UI elements (`bevy_ui_anchor`'s
/// `AnchorUiPlugin`), such as the [floating labels](crate::labels).
#[derive(Component, Default, Clone)]
pub struct UICamera;

/// The player (`planetes_character::player`) at `spawn`, with its camera.
///
/// The camera is the avian_pickup actor (ahoy requires it on `CharacterControllerCameraOf`)
/// and the [`UICamera`]. It renders with `order: 2`, above anything else the app (or an
/// editor) draws.
pub fn player_rig(spawn: Transform) -> impl Scene {
    bsn! {
        #Player
        @player()
        spawn
        CharacterControllerCamera[
            #Camera
            Camera {
                order: 2,
                is_active: true
            }
            Camera3d
            UICamera
            // It sits inside the player capsule, so its queries must skip the player's own
            // collider. Held props don't collide with the player (see `hold`); the hold
            // constants are about looks and reaching other props (see `pickup`).
            // (`actor_filter` is unused by avian_pickup 0.7, so it keeps its default.)
            AvianPickupActor {
                prop_filter: {pickup_query_filter()},
                obstacle_filter: {pickup_query_filter()},
                pull: AvianPickupActorPullConfig { max_prop_mass: MAX_PICKUP_MASS },
                hold: AvianPickupActorHoldConfig {
                    preferred_distance: HOLD_DISTANCE,
                    pitch_range: {-HOLD_PITCH_LIMIT..=HOLD_PITCH_LIMIT},
                    angular_velocity_easing: HOLD_ANGULAR_EASING,
                },
            }
        ]
    }
}
