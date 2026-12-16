//! How a held prop moves with the player, and how it leaves the player's hands.
//!
//! avian_pickup drives a held prop by setting its velocities towards a target in front of
//! the camera (`set_velocities` in avian_pickup 0.7's `interaction/hold/set_velocities.rs`).
//! On its own that has these problems with ahoy's player:
//!
//! - **The target hitches.** avian_pickup aims at the camera's `GlobalTransform`, which is
//!   the camera as last rendered (interpolated, and only updated once per frame), not where
//!   the player is in the physics step. With 64 Hz physics on a 60 Hz display some frames
//!   run zero or two steps, so the target jumps by a whole step's movement (or a whole
//!   frame's mouse look) now and then.
//! - **The prop can't keep up.** The drive eases towards a target it treats as static and
//!   is capped at 10 m/s, while ahoy's player runs at 12 m/s. Walking forward leaves the
//!   prop up to half a metre behind its target, i.e. inside the front of the capsule.
//! - **The capsule shoves and spins it.** ahoy's KCC ignores the held prop, but avian's
//!   solver doesn't: the kinematic capsule (moving at 12 m/s) pushes and rubs the
//!   overlapping prop every step, knocking it off its camera-relative orientation.
//! - **Letting go flings it.** On release ahoy re-includes the prop in the KCC's filter
//!   (`pickup_glue.rs`) while it still overlaps or touches the front of the capsule. The
//!   next step the KCC touches it and ahoy pushes it with an impulse of the *character's*
//!   mass times the approach speed (see `push_limit::limit_character_pushes`), and the
//!   solver ejects it from the overlap on top. avian_pickup also keeps whatever velocity
//!   the prop had (up to 7.5 m/s), so dropping while running throws it.
//!
//! This module fixes that with these pieces:
//!
//! 1. During avian_pickup's part of each physics step, the holding camera's
//!    `GlobalTransform` is replaced by a per-step view ([`use_physics_eye`]), and put back
//!    afterwards ([`restore_rendered_eye`]). Its position is the player's eye in the physics
//!    world, with ahoy's vertical camera smoothing replayed step by step. Its rotation is the
//!    mouse look, which only changes once per frame, eased across the steps in between.
//!    Both change on every step, each by that step's share of the motion.
//! 2. The eye's own motion this step is added on top of avian_pickup's hold velocity, so
//!    the drive only has to correct the offset from its target ([`carry_held_props`]).
//!    Motion into something the prop is touching isn't added: the target stops there too.
//! 3. While a prop is held, it doesn't collide with the player ([`PlayerCollisionGrace`]
//!    takes [`PLAYER_LAYER`] out of its collision filters). It still collides with
//!    everything else.
//! 4. On release a dropped prop keeps a capped share of the player's velocity plus at most
//!    a gentle toss, and a thrown one all of the player's velocity plus the throw
//!    ([`release_props`]). Either way it keeps ignoring the player (both the solver,
//!    via its layers, and the KCC, via its filter) until it is clear of the capsule
//!    ([`end_release_grace`]).
//!
//! The held prop's orientation follows the camera: avian_pickup steers the prop every step
//! towards a rotation relative to the camera's yaw and (clamped) pitch. [`on_hold_start`]
//! sets that rotation to the one the prop had at pickup, relative to the *clamped* view, so
//! the face that pointed at the camera keeps pointing at it, even when the prop was picked
//! up looking further down than the pitch clamp. With the capsule no longer knocking it
//! around, only real collisions nudge it, and
//! `AvianPickupActorHoldConfig::angular_velocity_easing` (see
//! [`HOLD_ANGULAR_EASING`](crate::pickup::HOLD_ANGULAR_EASING)) sets how firmly it
//! returns.

use std::time::Duration;

use avian3d::collision::collider::contact_query;
use avian3d::prelude::*;
use bevy::ecs::entity::Entities;
use bevy::prelude::*;
use bevy_ahoy::{
    AhoySystems, CharacterController, CharacterControllerDerivedProps, CharacterControllerState,
    camera::CharacterControllerCameraOf,
    pickup::prelude::{AvianPickupActor, AvianPickupSystem, Holding, PropForcedDrop, PropPushed},
    pickup::prop::{PitchRangeOverride, PreferredPickupRotation},
};

use planetes_character::PLAYER_LAYER;

/// Largest speed (in m/s) a dropped prop keeps on top of the motion it shared with the
/// player.
///
/// Enough for a gentle toss when the camera is swung while letting go; anything faster is
/// the hold drive's catch-up speed, not something the player meant. A force-dropped prop
/// (one that couldn't keep up with its hold) keeps at most this much in total.
pub const DROP_MAX_RELATIVE_SPEED: f32 = 2.5;

/// Largest horizontal speed (in m/s) a dropped prop inherits from the player.
///
/// Letting go while running should leave the prop falling just ahead of where it was, not
/// sliding on for metres: at ahoy's 12 m/s run, inheriting it all sends a dropped prop
/// about 7 m. A little forward motion still reads as "dropped on the move". A player who
/// keeps running after dropping catches up with the prop and pushes it; that is ordinary
/// physics, and the release grace isn't stretched to hide it.
///
/// Throws don't use this: a thrown prop inherits all of the player's velocity, so it always
/// leaves at avian_pickup's throw speed (`push.linear_speed_range`) relative to the player.
/// With a capped share, a player running faster than throw speed plus cap (5 + 3.5 m/s)
/// would catch the prop a few steps after throwing it and shove it.
pub const DROP_MAX_INHERITED_SPEED: f32 = 3.5;

/// Largest upward speed (in m/s) a dropped prop inherits from the player.
///
/// Letting go mid-jump shouldn't launch the prop upwards with the jump's take-off speed.
/// Downward motion (falling with the player) is inherited in full, so a prop dropped while
/// falling doesn't hang in the air above the player. Like [`DROP_MAX_INHERITED_SPEED`],
/// this doesn't apply to throws, which inherit the player's velocity in full.
pub const DROP_MAX_INHERITED_RISE: f32 = 1.0;

/// Largest angular speed (in rad/s) a dropped prop keeps (half a turn per second).
pub const DROP_MAX_ANGULAR_SPEED: f32 = std::f32::consts::PI;

/// How far (in m) a released prop must be from the player's collider before the two
/// collide again.
const GRACE_CLEARANCE: f32 = 0.05;

/// How far (in m) the eye can move in one physics step before it counts as a teleport.
///
/// A teleported player's held prop isn't carried along (that would launch it through
/// whatever is in between at hundreds of m/s); avian_pickup force-drops it instead.
const EYE_TELEPORT_DISTANCE: f32 = 1.0;

pub fn plugin(app: &mut App) {
    app.register_required_components::<CharacterControllerCameraOf, PhysicsEye>()
        .add_observer(on_hold_start)
        .add_observer(on_hold_end)
        .add_observer(on_grace_removed);
    // ahoy's `AhoyPlugins::default()` moves the character in `FixedPostUpdate`.
    app.add_systems(
        FixedPostUpdate,
        record_eye_start.before(AhoySystems::MoveCharacters),
    );
    // `AvianPickupSystem::First` runs before avian_pickup computes the hold targets
    // (`HandleVerb`). `AvianPickupSystem::Last` runs after it has set the held props'
    // velocities (`HandleVerb`) and launched thrown props (`HandlePush`), and before the
    // physics step.
    app.add_systems(
        PhysicsSchedule,
        use_physics_eye.in_set(AvianPickupSystem::First),
    )
    .add_systems(
        PhysicsSchedule,
        (
            carry_held_props,
            restore_rendered_eye,
            release_props,
            end_release_grace,
        )
            .chain()
            .in_set(AvianPickupSystem::Last),
    );
}

/// On the player's camera (the pickup actor): where the player's eye is, and where it looks,
/// in the physics world this step.
#[derive(Component, Debug, Default)]
pub struct PhysicsEye {
    /// The (unsmoothed) eye's position before the character moved this step.
    start: Option<Vec3>,
    /// The eye's height after the last step, with ahoy's camera smoothing replayed step by
    /// step (see [`smoothed_eye_height`]).
    smoothed_height: Option<f32>,
    /// The view rotation the last step used, and that step's `Time<Fixed>` elapsed time
    /// (see [`step_view_rotation`]).
    view: Option<(Quat, Duration)>,
    /// The (smoothed) eye's velocity this step (its movement divided by the step's
    /// duration).
    velocity: Vec3,
    /// The camera's `GlobalTransform` before [`use_physics_eye`] replaced it.
    rendered: Option<GlobalTransform>,
}

/// Where ahoy puts the camera for a character at `position`, before smoothing its height.
///
/// Same as ahoy's `sync_camera_transform` (camera.rs), but from the physics position
/// instead of the interpolated `Transform`. [`smoothed_eye_height`] does the smoothing.
fn eye_position(
    position: &Position,
    controller: &CharacterController,
    state: &CharacterControllerState,
    derived: &CharacterControllerDerivedProps,
) -> Vec3 {
    // ahoy measures from the standing collider even while crouching: crouching changes
    // the collider, not the character's position.
    let height = derived
        .standing_collider
        .aabb(Vec3::ZERO, Rotation::default(), 0.0)
        .size()
        .y;
    let view_height = if state.crouching {
        controller.crouch_view_height
    } else {
        controller.standing_view_height
    };
    position.0 + Vec3::Y * (view_height - height / 2.0)
}

type EyeQueryData = (
    &'static Position,
    &'static CharacterController,
    &'static CharacterControllerState,
    &'static CharacterControllerDerivedProps,
);

/// Records where each player's eye is before the KCC moves the player this step.
fn record_eye_start(
    mut cameras: Query<(&CharacterControllerCameraOf, &mut PhysicsEye)>,
    players: Query<EyeQueryData>,
) {
    for (camera_of, mut eye) in &mut cameras {
        eye.start = players.get(camera_of.character_controller).ok().map(
            |(position, controller, state, derived)| {
                eye_position(position, controller, state, derived)
            },
        );
    }
}

/// ahoy's camera height after one step of its vertical smoothing towards `target`.
///
/// ahoy's `sync_camera_transform` (camera.rs) eases the rendered camera's height towards
/// the eye once per frame, from the interpolated `Transform`: with a decay rate of
/// `ln(1e8)` normally, `ln(1e5)` for `step_smooth_time` after a step up or down, snapping
/// when the eye rises by `teleport_detection_distance` or more. The rendered camera trails
/// the eye by about 0.05 s of vertical motion (half a metre at a 10 m/s fall, and a step's
/// height just after a step), so a prop held at the unsmoothed eye would sit that much off
/// the view. This replays the same rule on every physics step, from the physics eye; the
/// prop is drawn interpolated between steps like the player, so its target ends up
/// following the rendered camera's height without lagging it.
///
/// The step stopwatches are ticked by the KCC every physics step, so they read the same
/// here as they would for a frame at this step's time.
fn smoothed_eye_height(
    previous: f32,
    target: f32,
    camera: &CharacterControllerCameraOf,
    state: &CharacterControllerState,
    dt: f32,
) -> f32 {
    if !camera.enable_smoothing {
        return target;
    }
    let decay_rate = if state.last_step_up.elapsed() < camera.step_smooth_time
        || state.last_step_down.elapsed() < camera.step_smooth_time
    {
        f32::ln(100_000.0)
    } else if target - previous < camera.teleport_detection_distance {
        f32::ln(100_000_000.0)
    } else {
        return target;
    };
    let mut height = previous;
    height.smooth_nudge(&target, decay_rate, dt);
    height
}

/// The view rotation for the physics step at `step_time`.
///
/// Mouse look changes the camera's rotation once per frame, at the frame's time
/// (`Time<Virtual>`'s elapsed time, `frame_time`), but a frame runs zero, one or two
/// physics steps at times (`Time<Fixed>`'s elapsed time) up to one step behind it. Using
/// the frame's rotation as is turns the hold target by a whole frame's look in one step
/// and not at all in the next. Instead each step turns from the rotation the last step
/// used towards the frame's, by the share of the time from the last step to the frame
/// that this step covers. That is the look interpolated over time and sampled at each
/// step: a frame with two steps spreads its turn over both, a frame with none leaves its
/// turn to the next frame's steps, and the view stays less than a step's time behind the
/// mouse (no more than the interpolated position the player is drawn at).
fn step_view_rotation(
    last: Option<(Quat, Duration)>,
    frame_rotation: Quat,
    frame_time: Duration,
    step_time: Duration,
) -> Quat {
    let Some((last_rotation, last_time)) = last else {
        return frame_rotation;
    };
    if frame_time <= last_time {
        return frame_rotation;
    }
    let share =
        step_time.saturating_sub(last_time).as_secs_f32() / (frame_time - last_time).as_secs_f32();
    last_rotation.slerp(frame_rotation, share.clamp(0.0, 1.0))
}

/// Tracks the player's eye in the physics world, and moves a holding camera's
/// `GlobalTransform` there.
///
/// avian_pickup aims the held prop from the actor's `GlobalTransform`, which here is the
/// camera as ahoy last placed it: once per frame, from the player's interpolated (and
/// smoothed) `Transform`, and rotated as of the last frame. That lags the physics player,
/// and only moves between frames, so with zero or two physics steps in a frame the target
/// jumps by a step's movement. This view moves once per step, in step with the prop:
///
/// - its position is the physics eye after the KCC's move this step, with its height
///   smoothed like the rendered camera's ([`smoothed_eye_height`]);
/// - its rotation is the camera's current `Transform` rotation (the mouse look this
///   frame), eased in per step ([`step_view_rotation`]).
///
/// Both are tracked every step for every player camera, holding or not, so a hold starts
/// from up-to-date values. Only a holding camera's transform is replaced (the pickup ray
/// and highlight keep using the rendered camera). Nothing else in the physics step reads
/// the camera; [`restore_rendered_eye`] puts the rendered transform back before anything
/// outside it sees this one.
fn use_physics_eye(
    time: Res<Time>,
    fixed_time: Res<Time<Fixed>>,
    virtual_time: Res<Time<Virtual>>,
    mut cameras: Query<(
        &CharacterControllerCameraOf,
        &Transform,
        &mut PhysicsEye,
        &mut GlobalTransform,
        Has<Holding>,
    )>,
    players: Query<EyeQueryData>,
) {
    let dt = time.delta_secs();
    for (camera_of, transform, mut eye, mut global_transform, holding) in &mut cameras {
        let Ok((position, controller, state, derived)) =
            players.get(camera_of.character_controller)
        else {
            *eye = PhysicsEye::default();
            continue;
        };
        let end = eye_position(position, controller, state, derived);
        let start = eye.start.take().unwrap_or(end);
        // Before the first step, the rendered camera's height is ahoy's smoothed height.
        let previous_height = eye.smoothed_height.unwrap_or(transform.translation.y);
        let height = smoothed_eye_height(previous_height, end.y, camera_of, state, dt);
        eye.smoothed_height = Some(height);
        let rotation = step_view_rotation(
            eye.view,
            transform.rotation,
            virtual_time.elapsed(),
            fixed_time.elapsed(),
        );
        eye.view = Some((rotation, fixed_time.elapsed()));

        // The hold target follows the smoothed height, so its vertical motion is the
        // smoothed eye's, not the physics eye's.
        let movement = end - start;
        eye.velocity = if dt > 0.0 && movement.length() <= EYE_TELEPORT_DISTANCE {
            Vec3::new(movement.x, height - previous_height, movement.z) / dt
        } else {
            Vec3::ZERO
        };

        if holding {
            eye.rendered = Some(*global_transform);
            *global_transform = GlobalTransform::from(Transform {
                translation: Vec3::new(end.x, height, end.z),
                rotation,
                scale: transform.scale,
            });
        }
    }
}

/// Puts back the camera `GlobalTransform` that [`use_physics_eye`] replaced, so systems
/// after the physics step (labels, UI anchors, the pickup highlight) see the rendered
/// camera.
fn restore_rendered_eye(mut cameras: Query<(&mut PhysicsEye, &mut GlobalTransform)>) {
    for (mut eye, mut global_transform) in &mut cameras {
        if let Some(rendered) = eye.rendered.take() {
            *global_transform = rendered;
        }
    }
}

/// Marks a [`PreferredPickupRotation`] that [`on_hold_start`] added, so [`on_hold_end`]
/// removes only that one, not one the prop came with.
#[derive(Component, Debug)]
struct ViewLockedRotation;

/// Put on a prop while the player holds it and until it is clear of the player after
/// being let go. Keeps the prop and the player from colliding.
#[derive(Component, Debug)]
pub struct PlayerCollisionGrace {
    /// The player's character controller.
    player: Entity,
    /// The prop's colliders, and whether [`on_hold_start`] took [`PLAYER_LAYER`] out of
    /// their filters (and so has to put it back).
    colliders: Vec<(Entity, bool)>,
    /// Whether the prop has been let go (dropped, thrown, or force-dropped).
    released: bool,
    /// The prop's velocities when it was let go, until [`release_props`] applies them.
    pending_release: Option<(Vec3, Vec3)>,
}

/// When the player's camera picks up a prop, lock the prop's rotation to the view and stop
/// the prop and the player from colliding.
///
/// avian_pickup stores the prop's rotation relative to the camera's *actual* rotation
/// (`on_add_holding.rs`), but applies it relative to the camera's *clamped* pitch
/// (`update_targets.rs`). Picking a prop up while looking further down than the pitch
/// range would tilt it by the difference for the whole hold. So this sets the prop's
/// [`PreferredPickupRotation`] (which avian_pickup prefers over its stored rotation, in the
/// same clamped-camera frame) to the prop's rotation relative to the clamped view. Props
/// that already have a [`PreferredPickupRotation`] keep theirs.
///
/// ahoy's glue already takes the prop out of the KCC's movement filter while it is held;
/// this takes [`PLAYER_LAYER`] out of the prop's collision filters, so avian's solver
/// ignores the pair too.
fn on_hold_start(
    insert: On<Insert<Holding>>,
    actors: Query<(
        &Holding,
        &CharacterControllerCameraOf,
        &AvianPickupActor,
        &GlobalTransform,
    )>,
    props: Query<(
        &GlobalTransform,
        Option<&PitchRangeOverride>,
        Has<PreferredPickupRotation>,
        Has<ViewLockedRotation>,
    )>,
    mut graces: Query<&mut PlayerCollisionGrace>,
    bodies: Query<&RigidBodyColliders>,
    layers: Query<&CollisionLayers>,
    mut commands: Commands,
) {
    let Ok((holding, camera_of, actor, actor_transform)) = actors.get(insert.entity) else {
        return;
    };
    let prop = holding.0;
    let player = camera_of.character_controller;

    if let Ok((prop_transform, pitch_override, has_preferred, view_locked)) = props.get(prop)
        && (!has_preferred || view_locked)
    {
        let pitch_range = pitch_override.map_or(&actor.hold.pitch_range, |range| &range.0);
        let (yaw, pitch, roll) = actor_transform.rotation().to_euler(EulerRot::YXZ);
        let clamped_pitch = pitch.clamp(*pitch_range.start(), *pitch_range.end());
        let clamped_view = Quat::from_euler(EulerRot::YXZ, yaw, clamped_pitch, roll);
        commands.entity(prop).try_insert((
            PreferredPickupRotation(clamped_view.inverse() * prop_transform.rotation()),
            ViewLockedRotation,
        ));
    }

    // Picked up again before the release grace ran out: its layers are still changed.
    if let Ok(mut grace) = graces.get_mut(prop) {
        grace.player = player;
        grace.released = false;
        grace.pending_release = None;
        return;
    }
    let Ok(prop_colliders) = bodies.get(prop) else {
        return;
    };
    let mut colliders = Vec::new();
    for collider in prop_colliders.iter() {
        let current = layers.get(collider).copied().unwrap_or_default();
        let collides_with_player = current.filters & PLAYER_LAYER != LayerMask::NONE;
        colliders.push((collider, collides_with_player));
        if collides_with_player {
            commands.entity(collider).try_insert(CollisionLayers::new(
                current.memberships,
                current.filters & !PLAYER_LAYER,
            ));
        }
    }
    commands.entity(prop).try_insert(PlayerCollisionGrace {
        player,
        colliders,
        released: false,
        pending_release: None,
    });
}

/// When the player's camera lets go of a prop, unlock its rotation and start its release
/// grace.
///
/// ahoy's glue puts the prop back into the KCC's movement filter in its `Discard<Holding>`
/// observer, which runs before this one. Taking it out again here keeps the KCC from
/// touching the prop (and ahoy from pushing it) until [`end_release_grace`] sees it clear.
/// The prop's current velocities are saved for [`release_props`] here, before avian_pickup
/// clamps them in its own `Remove<HeldBy>` observer.
fn on_hold_end(
    remove: On<Remove<Holding>>,
    actors: Query<&Holding>,
    entities: &Entities,
    mut props: Query<(&mut PlayerCollisionGrace, &LinearVelocity, &AngularVelocity)>,
    view_locked: Query<(), With<ViewLockedRotation>>,
    mut controllers: Query<&mut CharacterController>,
    mut commands: Commands,
) {
    let Ok(holding) = actors.get(remove.entity) else {
        return;
    };
    let prop = holding.0;
    // The prop is being despawned; `on_grace_removed` cleans up.
    if !entities.contains_spawned(prop) {
        return;
    }
    if view_locked.contains(prop) {
        commands
            .entity(prop)
            .try_remove::<(PreferredPickupRotation, ViewLockedRotation)>();
    }
    let Ok((mut grace, velocity, angular_velocity)) = props.get_mut(prop) else {
        return;
    };
    grace.released = true;
    grace.pending_release = Some((velocity.0, angular_velocity.0));
    if let Ok(mut controller) = controllers.get_mut(grace.player) {
        controller
            .filter
            .excluded_entities
            .extend(grace.colliders.iter().map(|&(collider, _)| collider));
    }
}

/// Puts a released prop back into the KCC's movement filter once its grace ends, or when
/// it is despawned during it.
fn on_grace_removed(
    remove: On<Remove<PlayerCollisionGrace>>,
    graces: Query<&PlayerCollisionGrace>,
    mut controllers: Query<&mut CharacterController>,
) {
    let Ok(grace) = graces.get(remove.entity) else {
        return;
    };
    // While held, the prop's place in the filter is ahoy's glue's business.
    if !grace.released {
        return;
    }
    if let Ok(mut controller) = controllers.get_mut(grace.player) {
        for (collider, _) in &grace.colliders {
            controller.filter.excluded_entities.remove(collider);
        }
    }
}

/// Moves held props along with the player's eye.
///
/// avian_pickup's drive sets the prop's velocity to `exp(-linear_velocity_easing)` of the
/// way to its target per step (capped at 10 m/s), as if the target stood still. The target
/// already moved with the eye this step ([`use_physics_eye`]), so on its own the drive
/// covers only that fraction of the eye's movement and the prop trails behind (at ahoy's
/// 12 m/s run, further every step until the hold breaks). Adding the rest of the eye's
/// velocity makes the prop move with the eye exactly, and leaves the drive easing out only
/// the prop's offset from it.
///
/// The target doesn't always move with the eye, though. avian_pickup casts the prop along
/// the view and holds it no further than the first obstacle (`update_targets.rs`): while
/// the prop rests against a wall, walking towards the wall leaves the target where it is.
/// Carrying the eye's velocity then would make the prop overshoot into the wall every step
/// (by about a third of a metre at a 12 m/s run). The target itself (avian_pickup's
/// `ShadowParams`) isn't public, so the prop's contacts stand in for it: the part of the
/// eye's velocity going into a surface the prop touches isn't carried. A target pinned by
/// an obstacle is pinned where the prop touches it, so that is exactly the motion the
/// target doesn't follow; motion along or away from the surface, and all motion while the
/// prop touches nothing, is still carried. Contacts are from the previous physics step.
fn carry_held_props(
    actors: Query<(
        &Holding,
        &AvianPickupActor,
        &PhysicsEye,
        &CharacterControllerCameraOf,
    )>,
    mut props: Query<(&mut LinearVelocity, &RigidBodyColliders)>,
    contact_graph: Res<ContactGraph>,
) {
    for (holding, actor, eye, camera_of) in &actors {
        let carried = 1.0 - f32::exp(-actor.hold.linear_velocity_easing);
        let Ok((mut velocity, colliders)) = props.get_mut(holding.0) else {
            continue;
        };
        let mut eye_velocity = eye.velocity;
        for collider in colliders.iter() {
            for pair in contact_graph.contact_pairs_with(collider) {
                if !pair.is_touching() || !pair.generates_constraints() {
                    continue;
                }
                let (other_body, sign) = if pair.collider1 == collider {
                    (pair.body2, -1.0)
                } else {
                    (pair.body1, 1.0)
                };
                if other_body == Some(camera_of.character_controller) {
                    continue;
                }
                for manifold in &pair.manifolds {
                    // From the obstacle towards the prop.
                    let normal = manifold.normal * sign;
                    let into = eye_velocity.dot(normal);
                    if into < 0.0 {
                        eye_velocity -= normal * into;
                    }
                }
            }
        }
        velocity.0 += eye_velocity * carried;
    }
}

/// Gives a prop that was just let go a sensible velocity.
///
/// Dropped (or force-dropped): the prop's velocity when it was let go is split into the
/// share of the player's velocity it was actually moving with, and the rest.
///
/// - The shared motion is inherited, capped at [`DROP_MAX_INHERITED_SPEED`] horizontally
///   and [`DROP_MAX_INHERITED_RISE`] upwards. A prop that was keeping up with its hold
///   shares all of the player's velocity; one that was stuck on something shares none of
///   it, so it isn't launched at the player's speed into whatever held it back.
///   A force-drop (avian_pickup's [`PropForcedDrop`], when the prop got too far from its
///   target) shares none by definition.
/// - The rest is kept up to [`DROP_MAX_RELATIVE_SPEED`], the spin up to
///   [`DROP_MAX_ANGULAR_SPEED`].
///
/// Thrown: avian_pickup has just set the velocity to `push.linear_speed_range` along the
/// view direction, ignoring the player's own motion. All of the player's velocity is added,
/// uncapped, so the throw leaves at that speed relative to the player whatever the player
/// is doing, and a running player can't catch up with it and shove it.
fn release_props(
    mut pushed: MessageReader<PropPushed>,
    mut forced_drops: MessageReader<PropForcedDrop>,
    mut props: Query<(
        Entity,
        &mut PlayerCollisionGrace,
        &mut LinearVelocity,
        &mut AngularVelocity,
    )>,
    players: Query<&LinearVelocity, (With<CharacterController>, Without<PlayerCollisionGrace>)>,
) {
    let thrown: Vec<Entity> = pushed.read().map(|pushed| pushed.prop).collect();
    let forced: Vec<Entity> = forced_drops.read().map(|forced| forced.prop).collect();
    for (prop, mut grace, mut velocity, mut angular_velocity) in &mut props {
        let Some((released_velocity, released_angular_velocity)) = grace.pending_release.take()
        else {
            continue;
        };
        let player_velocity = players
            .get(grace.player)
            .map(|velocity| velocity.0)
            .unwrap_or_default();
        if thrown.contains(&prop) {
            velocity.0 += player_velocity;
            continue;
        }
        let shared = if forced.contains(&prop) {
            Vec3::ZERO
        } else {
            shared_velocity(released_velocity, player_velocity)
        };
        velocity.0 = cap_inherited_velocity(shared)
            + (released_velocity - shared).clamp_length_max(DROP_MAX_RELATIVE_SPEED);
        angular_velocity.0 = released_angular_velocity.clamp_length_max(DROP_MAX_ANGULAR_SPEED);
    }
}

/// The part of `player_velocity` the prop was moving with: the prop's velocity projected
/// onto the player's, between none and all of it.
fn shared_velocity(prop_velocity: Vec3, player_velocity: Vec3) -> Vec3 {
    let player_speed_squared = player_velocity.length_squared();
    if player_speed_squared < 1e-6 {
        return Vec3::ZERO;
    }
    let share = (prop_velocity.dot(player_velocity) / player_speed_squared).clamp(0.0, 1.0);
    player_velocity * share
}

/// Caps the player motion a dropped prop inherits: [`DROP_MAX_INHERITED_SPEED`] horizontally,
/// [`DROP_MAX_INHERITED_RISE`] upwards, and falling in full.
fn cap_inherited_velocity(velocity: Vec3) -> Vec3 {
    let horizontal =
        Vec3::new(velocity.x, 0.0, velocity.z).clamp_length_max(DROP_MAX_INHERITED_SPEED);
    horizontal + Vec3::Y * velocity.y.min(DROP_MAX_INHERITED_RISE)
}

/// Ends the grace of released props that are clear of the player: lets their colliders
/// collide with the player again, and (through [`on_grace_removed`]) puts them back into
/// the KCC's filter.
///
/// Only the [`PLAYER_LAYER`] bit [`on_hold_start`] took out is put back, so other changes
/// to the colliders' layers during the hold survive.
fn end_release_grace(
    graces: Query<(Entity, &PlayerCollisionGrace)>,
    players: Query<&RigidBodyColliders, With<CharacterController>>,
    colliders: Query<(&Collider, &Position, &Rotation)>,
    layers: Query<&CollisionLayers>,
    mut commands: Commands,
) {
    for (prop, grace) in &graces {
        if !grace.released || grace.pending_release.is_some() {
            continue;
        }
        if let Ok(player_colliders) = players.get(grace.player) {
            let near = player_colliders.iter().any(|player_collider| {
                grace.colliders.iter().any(|&(prop_collider, _)| {
                    is_within_clearance(&colliders, player_collider, prop_collider)
                })
            });
            if near {
                continue;
            }
        }
        for &(collider, removed_player) in &grace.colliders {
            if !removed_player {
                continue;
            }
            if let Ok(&current) = layers.get(collider) {
                commands.entity(collider).try_insert(CollisionLayers::new(
                    current.memberships,
                    current.filters | PLAYER_LAYER,
                ));
            }
        }
        commands.entity(prop).remove::<PlayerCollisionGrace>();
    }
}

/// Whether two colliders are closer than [`GRACE_CLEARANCE`]. Missing colliders and shapes
/// parry can't measure count as clear.
fn is_within_clearance(
    colliders: &Query<(&Collider, &Position, &Rotation)>,
    a: Entity,
    b: Entity,
) -> bool {
    let (Ok((collider_a, position_a, rotation_a)), Ok((collider_b, position_b, rotation_b))) =
        (colliders.get(a), colliders.get(b))
    else {
        return false;
    };
    contact_query::distance(
        collider_a,
        position_a.0,
        rotation_a.0,
        collider_b,
        position_b.0,
        rotation_b.0,
    )
    .is_ok_and(|distance| distance < GRACE_CLEARANCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_micros(15_625);

    fn yaw(rotation: Quat) -> f32 {
        rotation.to_euler(EulerRot::YXZ).0
    }

    #[test]
    fn view_turns_steadily_over_two_steps() {
        let last_time = STEP * 10;
        // Two steps, and the frame half a step after the second.
        let frame_time = last_time + STEP * 5 / 2;
        let frame_rotation = Quat::from_rotation_y(0.3);
        let first = step_view_rotation(
            Some((Quat::IDENTITY, last_time)),
            frame_rotation,
            frame_time,
            last_time + STEP,
        );
        let second = step_view_rotation(
            Some((first, last_time + STEP)),
            frame_rotation,
            frame_time,
            last_time + STEP * 2,
        );
        assert!((yaw(first) - 0.12).abs() < 1e-4);
        assert!((yaw(second) - 0.24).abs() < 1e-4);
    }

    #[test]
    fn view_turn_of_a_frame_without_steps_carries_over() {
        let last_time = STEP * 10;
        // The next step comes half a step before the frame's time.
        let rotation = step_view_rotation(
            Some((Quat::IDENTITY, last_time)),
            Quat::from_rotation_y(0.2),
            last_time + STEP * 3 / 2,
            last_time + STEP,
        );
        assert!((yaw(rotation) - 0.2 / 1.5).abs() < 1e-4);
    }

    #[test]
    fn view_starts_at_the_frame_rotation() {
        let frame_rotation = Quat::from_rotation_y(1.0);
        assert_eq!(
            step_view_rotation(None, frame_rotation, STEP * 3, STEP * 2),
            frame_rotation
        );
    }

    #[test]
    fn eye_height_snaps_without_smoothing() {
        let mut camera = CharacterControllerCameraOf::new(Entity::PLACEHOLDER);
        let state = CharacterControllerState::default();
        let smoothed = smoothed_eye_height(0.0, 1.0, &camera, &state, 1.0 / 64.0);
        assert!(smoothed > 0.0 && smoothed < 1.0);
        camera.enable_smoothing = false;
        assert_eq!(
            smoothed_eye_height(0.0, 1.0, &camera, &state, 1.0 / 64.0),
            1.0
        );
    }
}
