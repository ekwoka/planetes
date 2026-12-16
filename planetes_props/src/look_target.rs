//! Works out what the player is looking at: the [`LookTarget`].
//!
//! [`PickupTarget`](crate::PickupTarget) only ever names a prop a press would grab, so it
//! can't point at anything the player can't pick up: a heavy item to push back to the
//! ship, a console, a hazard. [`LookTarget`] can. It is the body a ray from the player's
//! camera hits first, within [`LookReach`], when that body is worth naming:
//!
//! - a [`WorldItem`] (light or heavy),
//! - a [`HeavyProp`],
//! - or anything marked [`Lookable`], which games add to their own things (consoles,
//!   hazards, doors) to make them targetable.
//!
//! Anything else the ray hits first (a wall, a plain light prop) blocks the view and gives
//! no target, so nothing is targeted through a wall.
//!
//! [`LookTarget`] is updated every frame in [`LookTargetSystems`], at the same point in the
//! frame as [`PickupTarget`](crate::PickupTarget), and drives the floating labels of heavy
//! items (see the crate root). It is independent of [`PickupTarget`](crate::PickupTarget):
//! both can name the same light item, and neither changes the other.

use avian3d::prelude::{ColliderOf, SpatialQuery};
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCameraOf;
use bevy_ahoy::pickup::prelude::{AvianPickupActor, Holding};

use crate::pickup::pickup_query_filter;
use crate::{HeavyProp, WorldItem};

/// Default [`LookReach`] (in m): a few steps, about as far as one can read a label.
pub const DEFAULT_LOOK_REACH: f32 = 4.0;

/// Marks an entity as worth naming when the player looks at it, making it a possible
/// [`LookTarget`].
///
/// [`WorldItem`]s and [`HeavyProp`]s are lookable already; add this to anything else, such
/// as a console or a hazard. Put it on the rigid body when there is one (the ray's hit is
/// resolved from collider to body), otherwise on the collider itself.
///
/// A lookable entity with a [`FloatingLabel`](crate::FloatingLabel) shows the label while
/// it is the [`LookTarget`] and hides it otherwise (see the crate root), so give it a
/// `LabelShown(false)` to start hidden.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct Lookable;

/// The entity the player is looking at, if any: the body of the first collider a ray from
/// the pickup actor's camera hits within [`LookReach`], when that body is a [`WorldItem`],
/// a [`HeavyProp`] or [`Lookable`].
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LookTarget(pub Option<Entity>);

/// How far (in m) from the camera the [`LookTarget`] ray reaches. Defaults to
/// [`DEFAULT_LOOK_REACH`]; insert or change it to tune.
#[derive(Resource, Debug, Clone, Copy, PartialEq)]
pub struct LookReach(pub f32);

impl Default for LookReach {
    fn default() -> Self {
        Self(DEFAULT_LOOK_REACH)
    }
}

/// System sets for look targeting, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LookTargetSystems {
    /// Updates [`LookTarget`]. Readers should run after this set.
    Update,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<LookTarget>()
        .init_resource::<LookReach>();
    // Same place as `PickupTargetSystems::Update`, for the same reason: after transform
    // propagation, so the ray starts from this frame's camera pose.
    app.configure_sets(
        PostUpdate,
        LookTargetSystems::Update.after(TransformSystems::Propagate),
    );
    app.add_systems(
        PostUpdate,
        update_look_target.in_set(LookTargetSystems::Update),
    );
}

/// Whether a ray hit names an entity worth looking at, and which: the hit collider's body
/// (via [`ColliderOf`]) if that is lookable, else the collider itself if *it* is (a
/// [`Lookable`] collider without a body, or one on a child collider), else nothing.
fn looked_at(
    collider: Entity,
    bodies: &Query<&ColliderOf>,
    lookable: &Query<(), Or<(With<WorldItem>, With<HeavyProp>, With<Lookable>)>>,
) -> Option<Entity> {
    let body = bodies.get(collider).map_or(collider, |of| of.body);
    [body, collider]
        .into_iter()
        .find(|&entity| lookable.contains(entity))
}

/// Finds the current [`LookTarget`]: casts a ray along the pickup actor camera's forward,
/// up to [`LookReach`], and keeps the first hit if it is lookable (see [`looked_at`]).
///
/// The ray skips the player's own capsule ([`pickup_query_filter`]) and the prop the
/// actor is [`Holding`], so a held prop never hides what is behind it nor targets itself.
fn update_look_target(
    camera: Query<
        (&GlobalTransform, Option<&Holding>),
        (With<CharacterControllerCameraOf>, With<AvianPickupActor>),
    >,
    reach: Res<LookReach>,
    spatial: SpatialQuery,
    bodies: Query<&ColliderOf>,
    lookable: Query<(), Or<(With<WorldItem>, With<HeavyProp>, With<Lookable>)>>,
    mut target: ResMut<LookTarget>,
) {
    let found = camera.single().ok().and_then(|(transform, holding)| {
        let filter = pickup_query_filter().with_excluded_entities(holding.map(|held| held.0));
        let hit = spatial.cast_ray(
            transform.translation(),
            transform.forward(),
            reach.0,
            true,
            &filter,
        )?;
        looked_at(hit.entity, &bodies, &lookable)
    });
    target.set_if_neq(LookTarget(found));
}

#[cfg(test)]
mod tests {
    use super::*;
    use avian3d::prelude::{Collider, Gravity, PhysicsPlugins, RigidBody};
    use bevy::time::TimeUpdateStrategy;
    use core::time::Duration;

    const TIMESTEP: f64 = 1.0 / 64.0;

    /// A headless app with avian and look targeting, a camera at the origin facing -Z (the
    /// pickup actor of an otherwise empty "character"), and zero gravity so bodies stay put.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            PhysicsPlugins::default(),
            plugin,
        ))
        .insert_resource(Gravity(Vec3::ZERO))
        .insert_resource(Time::<Fixed>::from_seconds(TIMESTEP))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            TIMESTEP,
        )));
        app.finish();
        let character = app.world_mut().spawn(Transform::default()).id();
        app.world_mut().spawn((
            CharacterControllerCameraOf::new(character),
            Transform::default(),
        ));
        app
    }

    fn body(app: &mut App, z: f32, bundle: impl Bundle) -> Entity {
        app.world_mut()
            .spawn((
                RigidBody::Dynamic,
                Collider::cuboid(0.5, 0.5, 0.5),
                Transform::from_xyz(0.0, 0.0, z),
                bundle,
            ))
            .id()
    }

    fn look_target(app: &mut App) -> Option<Entity> {
        for _ in 0..3 {
            app.update();
        }
        app.world().resource::<LookTarget>().0
    }

    #[test]
    fn targets_a_heavy_prop_within_reach() {
        let mut app = app();
        let heavy = body(&mut app, -2.0, HeavyProp);
        assert_eq!(look_target(&mut app), Some(heavy));
    }

    #[test]
    fn targets_lookables_and_resolves_child_colliders_to_their_body() {
        let mut app = app();
        let console = app
            .world_mut()
            .spawn((
                RigidBody::Static,
                Lookable,
                Transform::from_xyz(0.0, 0.0, -2.0),
                children![Collider::cuboid(0.5, 0.5, 0.5)],
            ))
            .id();
        assert_eq!(look_target(&mut app), Some(console));
    }

    #[test]
    fn nothing_beyond_reach() {
        let mut app = app();
        body(&mut app, -(DEFAULT_LOOK_REACH + 1.0), HeavyProp);
        assert_eq!(look_target(&mut app), None);
        app.insert_resource(LookReach(DEFAULT_LOOK_REACH + 2.0));
        assert!(look_target(&mut app).is_some());
    }

    #[test]
    fn unmarked_bodies_block_the_view() {
        let mut app = app();
        body(&mut app, -1.5, ());
        body(&mut app, -3.0, HeavyProp);
        assert_eq!(look_target(&mut app), None);
    }
}
