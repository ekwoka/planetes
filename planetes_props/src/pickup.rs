//! Tuning for the player's pickup actor, the camera spawned by
//! [`player_rig`](crate::rig::player_rig).
//!
//! The player itself (its scene, input context and the input conditions that react to
//! holding a prop) lives in `planetes_character`. These are the avian_pickup settings the
//! rig gives the camera that holds props.

use avian3d::prelude::SpatialQueryFilter;
use planetes_character::{PLAYER_LAYER, SENSOR_LAYER};

/// Heaviest prop (in kg) the player can pull or pick up.
///
/// avian_pickup rejects any prop whose mass is `>= max_prop_mass`, so pickable props
/// should stay well below this and heavy, non-pickable bodies well above it. It is also
/// the threshold from which an item prop is a [`HeavyProp`](crate::HeavyProp)
/// ([`HEAVY_ITEM_MASS`](crate::item::HEAVY_ITEM_MASS)), so an item too heavy to pick up is
/// always labeled as one to push.
pub const MAX_PICKUP_MASS: f32 = 20.0;

/// How far (in m) in front of the camera the near edge of a held prop floats.
///
/// A held prop doesn't collide with the player (see [`crate::hold`]), so this isn't needed
/// to keep the hold from breaking. It is still kept past the player capsule's side (1.0 m
/// from the camera) on purpose: the KCC keeps every other prop out of the capsule, so a
/// held prop inside it couldn't touch other props, and one dropped inside it stays in its
/// release grace until the player walks off it. avian_pickup's default (0.6 m) would be
/// inside the capsule.
pub const HOLD_DISTANCE: f32 = 1.3;

/// How far (in radians) a held prop follows the camera's pitch up or down.
///
/// avian_pickup orients the held prop by this clamped pitch too, so beyond it the prop
/// stops tilting with the view. A held prop doesn't collide with the player (see
/// [`crate::hold`]), so there is no capsule to keep clear, and this is avian_pickup's
/// default (±75°): the prop follows nearly all of the view's pitch, and only looking almost
/// straight up or down stops it from turning with the view. Looking down, avian_pickup's
/// obstacle cast keeps the prop above the floor.
pub const HOLD_PITCH_LIMIT: f32 = 75.0_f32.to_radians();

/// avian_pickup's `angular_velocity_easing` for held props.
///
/// Every physics step the held prop's angular velocity is set to turn it `exp(-easing)` of
/// the way back to the rotation (relative to the camera) it had when it was picked up.
/// avian_pickup's default (1.6) closes only 20 % of the gap per step, so the prop visibly
/// trails the view; 0.5 closes 61 %, which keeps it locked to the view while still letting
/// collisions with other props nudge it for a moment.
pub const HOLD_ANGULAR_EASING: f32 = 0.5;

/// Spatial query filter for the pickup actor that ignores the player's own collider.
///
/// ahoy puts the camera (the pickup actor) inside the player capsule. With
/// avian_pickup's default "include everything" filters, its line-of-sight ray and its
/// hold shape cast hit the capsule at distance 0, so every prop looks occluded and a
/// held prop's target is pulled into the camera. Excluding by entity doesn't work for
/// the hold: avian_pickup replaces `excluded_entities` with the prop's colliders there.
/// The player's collider is on [`PLAYER_LAYER`], so this leaves that layer out.
///
/// It also leaves out [`SENSOR_LAYER`]: trigger volumes (a station room's atmosphere, a
/// live wire's damage area) are sensors, which avian's spatial queries still hit, and the
/// camera is usually inside one, so every ray would stop at distance 0.
pub fn pickup_query_filter() -> SpatialQueryFilter {
    SpatialQueryFilter::from_mask(!(PLAYER_LAYER | SENSOR_LAYER))
}
