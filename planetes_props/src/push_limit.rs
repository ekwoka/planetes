//! Keeps the character from launching light props it walks into.
//!
//! ahoy's `apply_forces` (bevy_ahoy 0.3's `dynamics.rs`) gives every dynamic body the
//! character touches an impulse of the *character's* mass (10.5 kg for our capsule, from its
//! volume at avian's default density) times the approach speed along the touch normal, at the
//! touch point. On a light prop that is a velocity change of `character mass / prop mass` times
//! the approach speed: 52x for the 0.2 kg phone, so walking into it at 12 m/s would launch it at
//! over 600 m/s. It also misbehaves when the same body is touched more than once in a step
//! (sliding around a ball or a can): each impulse is computed from the velocity the previous one
//! left, so on a light body they alternate in sign and can add up to a push back *towards* the
//! character, which then stops at the prop as if it were a wall.
//!
//! A pusher that much heavier than the prop should just carry it along at its own speed, which
//! is what this module enforces: it records each touched body's velocities just before ahoy
//! pushes ([`record_pushed_bodies`]) and, right after, checks ahoy's change against that limit
//! ([`limit_character_pushes`], maths in [`limit_push`]). Pushes that respect it, which is what
//! heavy props get, are left exactly as ahoy made them.

use avian3d::prelude::{
    AngularVelocity, Collider, ColliderOf, ComputedAngularInertia, ComputedCenterOfMass,
    ComputedMass, LinearVelocity, LockedAxes, PhysicsSystems, Position, RigidBody, Rotation,
};
use bevy::ecs::entity::EntityHashMap;
use bevy::prelude::*;
use bevy_ahoy::{AhoySystems, CharacterControllerOutput};

/// The most angular velocity (in rad/s) a character's push may add to a prop, about 4 rev/s.
///
/// Limiting the touch point's speed (see [`limit_push`]) already keeps a push from spinning a
/// prop much faster than it carries it, but for a small prop clipped at its edge that can still
/// be hundreds of rad/s (12 m/s at the rim of a 3 cm can is 360 rad/s). Being brushed past by
/// the player should nudge a prop around, not turn it into a top.
pub const MAX_PUSH_SPIN: f32 = 25.0;

/// How far (in m) a touch point may be from the touched collider and still count as a touch on it.
///
/// avian's `move_and_slide` (`move_and_slide.rs`, the `intersections` callback) reports every
/// contact plane found after a sweep hit under the *sweep hit's* entity, so a wall or another
/// prop next to the pushed prop can show up as a touch on it, with that other surface's point
/// and normal. Real touches are either the sweep's hit point, which lies on the collider, or the
/// midpoint between the character and the collider, at most `skin_width` (0.015 m in ahoy's
/// config) off its surface; this leaves room for float error on top.
const TOUCH_TOLERANCE: f32 = 0.05;

/// Slack (in m/s) for comparing ahoy's push against the limit, so float error doesn't make a
/// push that is on the limit count as over it.
const SPEED_TOLERANCE: f32 = 1e-3;

/// Registers the push limiter around ahoy's `ApplyForcesToDynamicRigidBodies`.
pub fn plugin(app: &mut App) {
    app.init_resource::<PushedBodies>()
        // ahoy's `AhoyPlugins::default()` runs the KCC in `FixedPostUpdate`.
        .add_systems(
            FixedPostUpdate,
            (
                record_pushed_bodies
                    .after(AhoySystems::MoveCharacters)
                    .before(AhoySystems::ApplyForcesToDynamicRigidBodies),
                limit_character_pushes
                    .after(AhoySystems::ApplyForcesToDynamicRigidBodies)
                    .before(PhysicsSystems::First),
            ),
        );
}

/// Linear and angular velocities of the dynamic bodies the character touched this step, from
/// just before ahoy pushed them.
#[derive(Resource, Default)]
struct PushedBodies(EntityHashMap<(Vec3, Vec3)>);

/// Records the velocities of every dynamic body a character is about to push.
fn record_pushed_bodies(
    characters: Query<&CharacterControllerOutput>,
    colliders: Query<&ColliderOf>,
    bodies: Query<(&RigidBody, &LinearVelocity, &AngularVelocity)>,
    mut pushed: ResMut<PushedBodies>,
) {
    pushed.0.clear();
    for output in &characters {
        for touch in &output.touching_entities {
            let Ok(collider_of) = colliders.get(touch.entity) else {
                continue;
            };
            let Ok((rigid_body, velocity, angular_velocity)) = bodies.get(collider_of.body) else {
                continue;
            };
            if rigid_body.is_dynamic() {
                pushed
                    .0
                    .entry(collider_of.body)
                    .or_insert((velocity.0, angular_velocity.0));
            }
        }
    }
}

/// One touch of the character on a body, relative to the body.
#[derive(Clone, Copy, Debug)]
struct PushTouch {
    /// Touch point minus the body's global centre of mass.
    offset: Vec3,
    /// Unit direction from the character into the body (the negated touch normal).
    direction: Vec3,
    /// The character's speed along `direction` in the slide iteration that made the touch.
    character_speed: f32,
}

/// Replaces ahoy's push on each touched body with a capped one where it breaks the limit.
///
/// Only bodies recorded by [`record_pushed_bodies`] are looked at, and their velocities are only
/// ever set to the recorded ones plus a push, so whatever else changes their velocities (the
/// solver, other props) is untouched. Bodies with [`LockedAxes`] are skipped, as the maths here
/// assumes a free body.
fn limit_character_pushes(
    characters: Query<&CharacterControllerOutput>,
    colliders: Query<(&ColliderOf, &Collider, &Position, &Rotation)>,
    mut bodies: Query<
        (
            &mut LinearVelocity,
            &mut AngularVelocity,
            &ComputedMass,
            &ComputedAngularInertia,
            &ComputedCenterOfMass,
            &Position,
            &Rotation,
        ),
        Without<LockedAxes>,
    >,
    pushed: Res<PushedBodies>,
) {
    let mut touches = EntityHashMap::<Vec<PushTouch>>::default();
    for output in &characters {
        for touch in &output.touching_entities {
            let Ok((collider_of, collider, collider_position, collider_rotation)) =
                colliders.get(touch.entity)
            else {
                continue;
            };
            let body = collider_of.body;
            if !pushed.0.contains_key(&body) {
                continue;
            }
            let Ok((_, _, _, _, center_of_mass, position, rotation)) = bodies.get(body) else {
                continue;
            };
            if !touch_is_on_collider(collider, collider_position, collider_rotation, touch.point) {
                continue;
            }
            let direction = -*touch.normal;
            touches.entry(body).or_default().push(PushTouch {
                offset: touch.point - (position.0 + rotation.0 * center_of_mass.0),
                direction,
                character_speed: touch.character_velocity.dot(direction),
            });
        }
    }
    for (body, touches) in touches {
        let (
            Some(&before),
            Ok((mut velocity, mut angular_velocity, mass, angular_inertia, _, _, rotation)),
        ) = (pushed.0.get(&body), bodies.get_mut(body))
        else {
            continue;
        };
        if let Some((linear, angular)) = limit_push(
            before,
            (velocity.0, angular_velocity.0),
            mass.inverse(),
            world_inverse_inertia(*angular_inertia, rotation),
            &touches,
        ) {
            velocity.0 = linear;
            angular_velocity.0 = angular;
        }
    }
}

/// Whether a touch at `point` is on the collider at `position` and `rotation`, rather than on
/// some other surface that avian labelled with this collider (see [`TOUCH_TOLERANCE`]).
fn touch_is_on_collider(
    collider: &Collider,
    position: &Position,
    rotation: &Rotation,
    point: Vec3,
) -> bool {
    collider.distance_to_point(position.0, *rotation, point, true) <= TOUCH_TOLERANCE
}

/// The inverse angular inertia of a body at `rotation` in world space, `R I⁻¹ Rᵀ`, from its
/// local [`ComputedAngularInertia`].
fn world_inverse_inertia(inertia: ComputedAngularInertia, rotation: &Rotation) -> Mat3 {
    inertia.rotated(rotation.0).inverse().to_mat3()
}

/// Checks ahoy's push on one body and returns the `(linear, angular)` velocities it should have
/// instead, or `None` to keep ahoy's.
///
/// `before` and `after` are the body's velocities around ahoy's push, `touches` the character's
/// touches on it this step. The limit is on the velocity of the *touch point* `p` along the push
/// direction `d`, `(v + ω × r)·d` with `r = p − centre of mass`, so that it covers spin too: a
/// pushed prop's surface may not leave faster than the character arrives. The allowed speed `S`
/// is the character's largest approach speed `s = v_char·d` over the touches, taken from the
/// first, most head-on touch rather than later ones whose velocity move-and-slide had already
/// slid along the prop (which would allow ~0 and stop the prop like a wall). With `u₀` and `c`
/// the touch point's speed along `d` before the push and ahoy's change to it, for the touch `T`
/// with that largest `s`:
///
/// - `u₀ ≥ S`: the prop already moves away at least as fast as the character, which can't push
///   it, so ahoy's push (here only ever a pull back) is undone.
/// - `0 ≤ c ≤ S − u₀` at `T`, no touch point ends faster than `max(S, u₀)` along its own
///   direction, and the added spin is at most [`MAX_PUSH_SPIN`]: ahoy's push is kept. This is
///   every push on a prop heavier than the character, which ahoy moves less than its own speed.
/// - Otherwise ahoy's push overshoots (light props) or points backwards (repeated touches), and
///   is replaced by the impulse at `T` that brings its touch point to exactly `S`: a fully
///   inelastic push from a much heavier pusher, the same impulse a contact solver would use,
///   `j = (S − u₀) / (1/m + ((I⁻¹(r × d)) × r)·d)`, giving `Δv = j d / m` and
///   `Δω = I⁻¹(r × d) j`. The added spin is then capped at [`MAX_PUSH_SPIN`]. A head-on push
///   moves the prop at `S`, an off-centre one moves it slower and turns it, but its centre of
///   mass never ends faster than `S` along `d` and its surface never faster than the character.
fn limit_push(
    before: (Vec3, Vec3),
    after: (Vec3, Vec3),
    inverse_mass: f32,
    inverse_inertia: Mat3,
    touches: &[PushTouch],
) -> Option<(Vec3, Vec3)> {
    let (linear_before, angular_before) = before;
    let (linear_change, angular_change) = (after.0 - linear_before, after.1 - angular_before);
    let point_speed = |linear: Vec3, angular: Vec3, touch: &PushTouch| {
        (linear + angular.cross(touch.offset)).dot(touch.direction)
    };

    let main = touches
        .iter()
        .max_by(|a, b| a.character_speed.total_cmp(&b.character_speed))?;
    let allowed_speed = main.character_speed;
    let allowed_change = allowed_speed - point_speed(linear_before, angular_before, main);
    if allowed_change <= 0.0 {
        return Some(before);
    }

    let main_change = point_speed(linear_change, angular_change, main);
    let within_limit = main_change >= 0.0
        && main_change <= allowed_change + SPEED_TOLERANCE
        && angular_change.length() <= MAX_PUSH_SPIN
        && touches.iter().all(|touch| {
            let speed_before = point_speed(linear_before, angular_before, touch);
            let speed_after = point_speed(after.0, after.1, touch);
            speed_after <= speed_before.max(allowed_speed) + SPEED_TOLERANCE
        });
    if within_limit {
        return None;
    }

    // Spin per unit impulse along `direction` at the touch point.
    let spin_per_impulse = inverse_inertia * main.offset.cross(main.direction);
    let inverse_effective_mass =
        inverse_mass + spin_per_impulse.cross(main.offset).dot(main.direction);
    if inverse_effective_mass <= f32::EPSILON {
        return None;
    }
    let impulse = allowed_change / inverse_effective_mass;
    let spin = (spin_per_impulse * impulse).clamp_length_max(MAX_PUSH_SPIN);
    Some((
        linear_before + main.direction * (impulse * inverse_mass),
        angular_before + spin,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Inverse inertia of a solid box of the given mass and full extents.
    fn box_inverse_inertia(mass: f32, size: Vec3) -> Mat3 {
        let i = |a: f32, b: f32| mass * (a * a + b * b) / 12.0;
        Mat3::from_diagonal(Vec3::new(
            1.0 / i(size.y, size.z),
            1.0 / i(size.x, size.z),
            1.0 / i(size.x, size.y),
        ))
    }

    /// Velocities after ahoy's single impulse, `m_char * (s - v·d) * d` at the touch point.
    fn ahoy_push(
        before: (Vec3, Vec3),
        inverse_mass: f32,
        inverse_inertia: Mat3,
        character_mass: f32,
        touch: &PushTouch,
    ) -> (Vec3, Vec3) {
        let impulse = touch.direction
            * (character_mass * (touch.character_speed - before.0.dot(touch.direction)));
        (
            before.0 + impulse * inverse_mass,
            before.1 + inverse_inertia * touch.offset.cross(impulse),
        )
    }

    fn touch(offset: Vec3, direction: Vec3, character_speed: f32) -> PushTouch {
        PushTouch {
            offset,
            direction,
            character_speed,
        }
    }

    const CHARACTER_MASS: f32 = 10.5;

    #[test]
    fn heavy_prop_keeps_ahoys_push() {
        let mass = 40.0;
        let inertia = box_inverse_inertia(mass, Vec3::splat(1.0));
        let t = touch(Vec3::new(0.0, 0.1, -0.5), Vec3::Z, 12.0);
        let before = (Vec3::ZERO, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert_eq!(limit_push(before, after, 1.0 / mass, inertia, &[t]), None);
    }

    #[test]
    fn light_prop_moves_at_character_speed() {
        let mass = 0.2;
        let inertia = box_inverse_inertia(mass, Vec3::splat(0.1));
        let t = touch(Vec3::new(0.0, 0.0, -0.05), Vec3::Z, 12.0);
        let before = (Vec3::ZERO, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert!(after.0.z > 600.0);
        let (linear, angular) = limit_push(before, after, 1.0 / mass, inertia, &[t]).unwrap();
        assert!((linear - Vec3::Z * 12.0).length() < 1e-3);
        assert!(angular.length() < 1e-3);
    }

    #[test]
    fn repeated_touch_does_not_block() {
        // Sliding round a can: a head-on touch, then a glancing one after move-and-slide has
        // projected the character's velocity. ahoy's second impulse uses the velocity the
        // first left, so on a light prop it ends up pulling the prop back.
        let mass = 0.4;
        let inertia = box_inverse_inertia(mass, Vec3::new(0.07, 0.12, 0.07));
        let first = touch(Vec3::new(0.0, 0.0, -0.035), Vec3::Z, 12.0);
        let second = touch(
            Vec3::new(0.005, 0.0, -0.035),
            Vec3::new(0.15, 0.0, 1.0).normalize(),
            0.5,
        );
        let before = (Vec3::ZERO, Vec3::ZERO);
        let mid = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &first);
        let after = ahoy_push(mid, 1.0 / mass, inertia, CHARACTER_MASS, &second);
        assert!(after.0.z < 0.0);
        let (linear, angular) =
            limit_push(before, after, 1.0 / mass, inertia, &[first, second]).unwrap();
        let point_speed = (linear + angular.cross(first.offset)).dot(first.direction);
        assert!((point_speed - 12.0).abs() < 1e-3);
    }

    #[test]
    fn corner_hit_is_limited_in_spin() {
        // Clipping the corner of a 0.6 kg book.
        let mass = 0.6;
        let size = Vec3::new(0.2, 0.04, 0.28);
        let inertia = box_inverse_inertia(mass, size);
        let t = touch(Vec3::new(0.1, 0.0, -0.14), Vec3::Z, 12.0);
        let before = (Vec3::ZERO, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert!(after.1.length() > 100.0);
        let (linear, angular) = limit_push(before, after, 1.0 / mass, inertia, &[t]).unwrap();
        assert!(angular.length() <= MAX_PUSH_SPIN + 1e-3);
        assert!(linear.dot(t.direction) <= 12.0 + 1e-3);
        assert!((linear + angular.cross(t.offset)).dot(t.direction) <= 12.0 + 1e-3);
    }

    #[test]
    fn faster_prop_is_not_pulled_back() {
        let mass = 0.5;
        let inertia = box_inverse_inertia(mass, Vec3::splat(0.2));
        let t = touch(Vec3::new(0.0, 0.0, -0.1), Vec3::Z, 5.0);
        let before = (Vec3::Z * 8.0, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert!(after.0.z < 8.0);
        assert_eq!(
            limit_push(before, after, 1.0 / mass, inertia, &[t]),
            Some(before)
        );
    }

    /// Principal moments of inertia of a solid box of the given mass and full extents.
    fn box_inertia(mass: f32, size: Vec3) -> Vec3 {
        let i = |a: f32, b: f32| mass * (a * a + b * b) / 12.0;
        Vec3::new(i(size.y, size.z), i(size.x, size.z), i(size.x, size.y))
    }

    /// `R M Rᵀ`, worked out here rather than through avian, to check [`world_inverse_inertia`].
    fn rotate_tensor(tensor: Mat3, rotation: Quat) -> Mat3 {
        let r = Mat3::from_quat(rotation);
        r * tensor * r.transpose()
    }

    /// `(v + ω × r)·d`, the touch point's speed along the push direction.
    fn point_speed((linear, angular): (Vec3, Vec3), touch: &PushTouch) -> f32 {
        (linear + angular.cross(touch.offset)).dot(touch.direction)
    }

    fn assert_close(actual: f32, expected: f32, tolerance: f32) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} is not within {tolerance} of {expected}"
        );
    }

    /// Asserts that the velocity change from `before` to `after` is what a single impulse along
    /// `touch.direction` at the touch point gives a body with the given (world) inverse inertia:
    /// the linear change is along `d`, and `I Δω = r × (m Δv)`.
    fn assert_single_impulse(
        before: (Vec3, Vec3),
        after: (Vec3, Vec3),
        mass: f32,
        world_inverse_inertia: Mat3,
        touch: &PushTouch,
    ) {
        let impulse = (after.0 - before.0) * mass;
        assert!(
            impulse.cross(touch.direction).length() <= 1e-4 * impulse.length(),
            "impulse {impulse} is not along {}",
            touch.direction
        );
        let angular_impulse = world_inverse_inertia.inverse() * (after.1 - before.1);
        let expected = touch.offset.cross(impulse);
        assert!(
            (angular_impulse - expected).length() <= 1e-3 * expected.length().max(1e-3),
            "angular impulse {angular_impulse} doesn't match r × J = {expected}"
        );
    }

    #[test]
    fn world_inverse_inertia_rotates_the_local_tensor() {
        let principal = box_inertia(0.5, Vec3::new(1.0, 0.05, 0.1));
        let rotation = Quat::from_euler(EulerRot::YXZ, 0.7, 0.3, -0.4);
        let actual =
            world_inverse_inertia(ComputedAngularInertia::new(principal), &Rotation(rotation));
        let expected = rotate_tensor(Mat3::from_diagonal(principal.recip()), rotation);
        let scale = principal.recip().max_element();
        assert!(
            actual.abs_diff_eq(expected, 1e-5 * scale),
            "{actual} != {expected}"
        );
        // A rotation that matters: the local tensor is far from the world one.
        assert!(!Mat3::from_diagonal(principal.recip()).abs_diff_eq(expected, 0.1 * scale));
    }

    #[test]
    fn rotated_plank_is_pushed_at_its_touch_point() {
        // A 1 m plank turned about all three axes, clipped 35 cm off its centre on a broad face.
        let mass = 0.5;
        let size = Vec3::new(1.0, 0.05, 0.1);
        let rotation = Quat::from_euler(EulerRot::YXZ, 0.7, 0.3, -0.4);
        let inertia = world_inverse_inertia(
            ComputedAngularInertia::new(box_inertia(mass, size)),
            &Rotation(rotation),
        );
        let true_inertia = rotate_tensor(box_inverse_inertia(mass, size), rotation);
        let t = touch(
            rotation * Vec3::new(0.35, 0.0, -size.z / 2.0),
            rotation * Vec3::Z,
            12.0,
        );
        let before = (Vec3::ZERO, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, true_inertia, CHARACTER_MASS, &t);
        assert!(point_speed(after, &t) > 12.0);

        let limited = limit_push(before, after, 1.0 / mass, inertia, &[t]).unwrap();
        assert_close(point_speed(limited, &t), 12.0, 1e-3);
        let center_speed = limited.0.dot(t.direction);
        assert!(center_speed > 0.0 && center_speed < 12.0, "{center_speed}");
        // Not capped, so the spin is all from the impulse.
        assert!(limited.1.length() < MAX_PUSH_SPIN);
        assert_single_impulse(before, limited, mass, true_inertia, &t);
    }

    #[test]
    fn non_main_touch_over_the_limit_forces_a_replacement() {
        let mass = 2.0;
        let inertia = box_inverse_inertia(mass, Vec3::splat(1.0));
        // Head-on at the centre of the near face, then a slow touch at its edge.
        let main = touch(Vec3::new(0.0, 0.0, -0.5), Vec3::Z, 12.0);
        let edge = touch(Vec3::new(0.5, 0.0, -0.5), Vec3::Z, 1.0);
        let before = (Vec3::ZERO, Vec3::ZERO);
        // A push that moves the main touch point at 6 m/s but spins the edge to 16 m/s.
        let after = (Vec3::Z * 6.0, Vec3::NEG_Y * 20.0);
        assert_close(point_speed(after, &main), 6.0, 1e-4);
        assert_close(point_speed(after, &edge), 16.0, 1e-4);

        assert_eq!(
            limit_push(before, after, 1.0 / mass, inertia, &[main]),
            None
        );
        let limited = limit_push(before, after, 1.0 / mass, inertia, &[main, edge]).unwrap();
        assert_close(point_speed(limited, &main), 12.0, 1e-3);
        assert!(point_speed(limited, &edge) <= 12.0 + 1e-3);
    }

    #[test]
    fn ball_rolling_into_a_standing_player_stops() {
        // A 0.45 kg football rolling at 4 m/s into a player standing still (S = 0).
        let (mass, radius) = (0.45, 0.11);
        let inertia = Mat3::from_diagonal(Vec3::splat(1.0 / (0.4 * mass * radius * radius)));
        let t = touch(Vec3::NEG_Z * radius, Vec3::Z, 0.0);
        let before = (Vec3::NEG_Z * 4.0, Vec3::NEG_X * (4.0 / radius));
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        // ahoy bounces it off at ~90 m/s, as off a 10.5 kg wall.
        assert!(after.0.z > 50.0);

        let limited = limit_push(before, after, 1.0 / mass, inertia, &[t]).unwrap();
        // It stops at the player instead: no push away, and its roll is untouched.
        assert_close(point_speed(limited, &t), 0.0, 1e-3);
        assert!(limited.0.length() < 1e-3);
        assert!((limited.1 - before.1).length() < 1e-3);
    }

    #[test]
    fn character_backing_away_does_not_pull() {
        // S < 0: the touch's character velocity points out of the prop.
        let mass = 0.2;
        let inertia = box_inverse_inertia(mass, Vec3::splat(0.1));
        let t = touch(Vec3::new(0.0, 0.0, -0.05), Vec3::Z, -2.0);
        let before = (Vec3::ZERO, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert!(after.0.z < -50.0);
        assert_eq!(
            limit_push(before, after, 1.0 / mass, inertia, &[t]),
            Some(before)
        );
    }

    #[test]
    fn pull_back_is_replaced_by_a_push() {
        // ahoy's change at the main touch is negative although the prop is slower than S.
        let mass = 0.5;
        let inertia = box_inverse_inertia(mass, Vec3::splat(0.2));
        let t = touch(Vec3::new(0.0, 0.0, -0.1), Vec3::Z, 12.0);
        let before = (Vec3::Z * 2.0, Vec3::ZERO);
        let after = (Vec3::Z * 1.5, Vec3::ZERO);
        let limited = limit_push(before, after, 1.0 / mass, inertia, &[t]).unwrap();
        assert_close(point_speed(limited, &t), 12.0, 1e-3);
        assert!((limited.0 - Vec3::Z * 12.0).length() < 1e-3);
    }

    #[test]
    fn spinning_prop_whose_touch_point_is_faster_is_restored() {
        // The centre moves away at 2 m/s, slower than the character's 5 m/s, so ahoy (which
        // only looks at the linear velocity) pushes it; but its spin already carries the touch
        // point away at 6 m/s, so the character can't push it.
        let mass = 0.5;
        let inertia = box_inverse_inertia(mass, Vec3::splat(0.2));
        let t = touch(Vec3::new(0.1, 0.0, -0.1), Vec3::Z, 5.0);
        let before = (Vec3::Z * 2.0, Vec3::NEG_Y * 40.0);
        assert_close(point_speed(before, &t), 6.0, 1e-4);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert!(after.0.z > 2.0);
        assert_eq!(
            limit_push(before, after, 1.0 / mass, inertia, &[t]),
            Some(before)
        );
    }

    #[test]
    fn touch_tolerance_filters_far_points() {
        // The 1 cm thin phone, somewhere in the world at an angle.
        let collider = Collider::cuboid(0.07, 0.01, 0.15);
        let position = Position(Vec3::new(1.0, 2.0, 3.0));
        let rotation = Rotation(Quat::from_euler(EulerRot::YXZ, 0.9, -0.5, 0.2));
        let on = |local: Vec3| {
            touch_is_on_collider(
                &collider,
                &position,
                &rotation,
                position.0 + rotation.0 * local,
            )
        };
        assert!(on(Vec3::new(0.02, 0.005, -0.03)), "on the top face");
        assert!(on(Vec3::new(0.02, -0.005, 0.075)), "on a bottom edge");
        assert!(on(Vec3::new(0.0, 0.0, 0.0)), "inside");
        assert!(on(Vec3::new(0.035 + 0.04, 0.0, 0.0)), "4 cm off the side");
        assert!(!on(Vec3::new(0.02, 0.005 + 0.1, -0.03)), "10 cm above");
        assert!(!on(Vec3::new(0.035 + 0.1, 0.0, 0.0)), "10 cm off the side");
        assert!(!on(Vec3::new(0.035 + 0.06, 0.0, 0.0)), "6 cm off the side");
    }

    #[test]
    fn corner_hit_on_phone_is_capped_at_max_spin() {
        // Clipping the corner of the 0.2 kg phone lying flat.
        let mass = 0.2;
        let size = Vec3::new(0.07, 0.01, 0.15);
        let inertia = box_inverse_inertia(mass, size);
        let t = touch(Vec3::new(0.035, 0.0, -0.075), Vec3::Z, 12.0);
        let before = (Vec3::ZERO, Vec3::ZERO);
        let after = ahoy_push(before, 1.0 / mass, inertia, CHARACTER_MASS, &t);
        assert!(after.1.length() > 1000.0);

        let limited = limit_push(before, after, 1.0 / mass, inertia, &[t]).unwrap();
        // The inelastic impulse alone would spin it at ~120 rad/s; the cap holds it to 25,
        // about the vertical (the axis a flat corner hit turns it around), and leaves its
        // linear part alone.
        assert_close(limited.1.length(), MAX_PUSH_SPIN, 1e-3);
        assert!(limited.1.normalize().abs_diff_eq(Vec3::NEG_Y, 1e-4));
        let spin_per_impulse = inertia * t.offset.cross(t.direction);
        let impulse = 12.0 / (1.0 / mass + spin_per_impulse.cross(t.offset).dot(t.direction));
        assert!((spin_per_impulse * impulse).length() > 100.0);
        assert!(limited.0.abs_diff_eq(Vec3::Z * impulse / mass, 1e-3));
        assert!(point_speed(limited, &t) <= 12.0 + 1e-3);
    }

    mod app {
        use super::*;
        use avian3d::prelude::{Gravity, Mass, PhysicsPlugins};
        use bevy::ecs::intern::Interned;
        use bevy::ecs::schedule::ScheduleLabel;
        use bevy::time::TimeUpdateStrategy;
        use bevy_ahoy::{AhoyDynamicPlugin, AhoySchedulePlugin, TouchingEntity};
        use core::time::Duration;

        const TIMESTEP: f64 = 1.0 / 64.0;

        /// The velocities of every body right after the limiter, in the first step that had
        /// touches.
        #[derive(Resource, Default)]
        struct Captured(Option<EntityHashMap<(Vec3, Vec3)>>);

        fn capture(
            characters: Query<&CharacterControllerOutput>,
            bodies: Query<(Entity, &LinearVelocity, &AngularVelocity), With<RigidBody>>,
            mut captured: ResMut<Captured>,
        ) {
            let touching = characters
                .iter()
                .any(|output| !output.touching_entities.is_empty());
            if captured.0.is_none() && touching {
                captured.0 = Some(
                    bodies
                        .iter()
                        .map(|(entity, linear, angular)| (entity, (linear.0, angular.0)))
                        .collect(),
                );
            }
        }

        /// A headless app with avian, ahoy's set ordering and its real `apply_forces`, and the
        /// limiter, but not ahoy's KCC or input: the character's touches are written by hand.
        fn app() -> App {
            let schedule: Interned<dyn ScheduleLabel> = FixedPostUpdate.intern();
            let mut app = App::new();
            app.add_plugins((
                MinimalPlugins,
                TransformPlugin,
                AssetPlugin::default(),
                bevy::mesh::MeshPlugin,
                PhysicsPlugins::default(),
                AhoySchedulePlugin { schedule },
                AhoyDynamicPlugin { schedule },
                plugin,
            ))
            .insert_resource(Gravity(Vec3::ZERO))
            .insert_resource(Time::<Fixed>::from_seconds(TIMESTEP))
            .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
                TIMESTEP,
            )))
            .init_resource::<Captured>()
            .add_systems(
                FixedPostUpdate,
                capture
                    .after(AhoySystems::ApplyForcesToDynamicRigidBodies)
                    .after(limit_character_pushes)
                    .before(PhysicsSystems::First),
            );
            app.finish();
            app
        }

        #[test]
        fn limits_ahoys_real_push_in_the_schedule() {
            let mut app = app();
            let rotation = Quat::from_euler(EulerRot::YXZ, 0.7, 0.3, -0.4);
            let size = Vec3::new(1.0, 0.05, 0.1);
            let plank = app
                .world_mut()
                .spawn((
                    RigidBody::Dynamic,
                    Collider::cuboid(size.x, size.y, size.z),
                    Mass(0.5),
                    Transform::from_xyz(0.0, 1.0, 0.0).with_rotation(rotation),
                ))
                .id();
            // A 40 kg crate, heavier than the character, a few metres away.
            let crate_ = app
                .world_mut()
                .spawn((
                    RigidBody::Dynamic,
                    Collider::cuboid(1.0, 1.0, 1.0),
                    Mass(40.0),
                    Transform::from_xyz(5.0, 1.0, 0.0),
                ))
                .id();
            let character = app
                .world_mut()
                .spawn((
                    ComputedMass::new(CHARACTER_MASS),
                    CharacterControllerOutput::default(),
                ))
                .id();
            for _ in 0..3 {
                app.update();
            }

            let world = app.world();
            let body = |entity: Entity| {
                let entity = world.entity(entity);
                (
                    entity.get::<Position>().unwrap().0,
                    entity.get::<Rotation>().unwrap().0,
                    *entity.get::<ComputedAngularInertia>().unwrap(),
                    entity.get::<ComputedMass>().unwrap().value(),
                    entity.get::<ComputedCenterOfMass>().unwrap().0,
                )
            };
            let (plank_position, plank_rotation, plank_inertia, plank_mass, plank_com) =
                body(plank);
            let (crate_position, _, _, crate_mass, _) = body(crate_);
            assert_close(plank_mass, 0.5, 1e-4);
            assert!(plank_rotation.abs_diff_eq(rotation, 1e-5));

            // The character walks into the plank's broad face 35 cm off its centre at 12 m/s
            // along the face normal (plus some sideways), and head-on into the crate at 3 m/s.
            let plank_direction = rotation * Vec3::Z;
            let plank_point = plank_position + rotation * Vec3::new(0.35, 0.0, -size.z / 2.0);
            let crate_point = crate_position + Vec3::new(0.0, 0.0, -0.5);
            let touching = |entity, point: Vec3, direction: Vec3, velocity: Vec3| TouchingEntity {
                entity,
                distance: 0.0,
                point,
                normal: Dir3::new(-direction).unwrap(),
                character_position: point - direction * 0.5,
                character_velocity: velocity,
                collision_distance: 0.0,
            };
            app.world_mut()
                .get_mut::<CharacterControllerOutput>(character)
                .unwrap()
                .touching_entities = vec![
                touching(
                    plank,
                    plank_point,
                    plank_direction,
                    plank_direction * 12.0 + rotation * Vec3::X * 3.0,
                ),
                touching(crate_, crate_point, Vec3::Z, Vec3::Z * 3.0),
            ];
            app.update();

            let captured = app
                .world_mut()
                .resource_mut::<Captured>()
                .0
                .take()
                .expect("no fixed step ran with the touches");

            // The plank: brought to the character's speed at the touch point, by a single
            // impulse there through its world-space inertia.
            let plank_touch = touch(
                plank_point - (plank_position + rotation * plank_com),
                plank_direction,
                12.0,
            );
            let plank_after = captured[&plank];
            assert_close(point_speed(plank_after, &plank_touch), 12.0, 1e-3);
            let center_speed = plank_after.0.dot(plank_direction);
            assert!(center_speed > 0.0 && center_speed < 12.0, "{center_speed}");
            let true_inertia = rotate_tensor(plank_inertia.inverse().to_mat3(), rotation);
            assert_single_impulse(
                (Vec3::ZERO, Vec3::ZERO),
                plank_after,
                plank_mass,
                true_inertia,
                &plank_touch,
            );

            // The crate: ahoy's own push, `m_char · s / m` head-on, left as it is.
            let crate_after = captured[&crate_];
            assert!(
                crate_after
                    .0
                    .abs_diff_eq(Vec3::Z * (CHARACTER_MASS * 3.0 / crate_mass), 1e-4),
                "{}",
                crate_after.0
            );
            assert!(crate_after.1.length() < 1e-4);

            // And the physics step that follows keeps it (no gravity, nothing to hit).
            let plank_velocity = app.world().get::<LinearVelocity>(plank).unwrap().0;
            assert!(
                plank_velocity.abs_diff_eq(plank_after.0, 1e-3),
                "{plank_velocity}"
            );
        }
    }
}
