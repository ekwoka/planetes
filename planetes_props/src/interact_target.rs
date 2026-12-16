//! Works out what the player would use with `Interact` (F): the [`InteractTarget`].
//!
//! The counterpart of [`LookTarget`](crate::LookTarget) for things the player *uses*
//! rather than reads. Mark the thing with [`Interactable`] (its reach, whether it can be
//! used right now), give it an [`InteractPrompt`] saying what F does, and observe
//! [`Interacted`] for what happens. Everything else is here, once for every interactable:
//!
//! - [`update_interact_target`] casts one ray from the player's camera and keeps the first
//!   hit when it is an enabled [`Interactable`] within its reach. Anything else the ray
//!   hits first blocks it, so nothing is used through a wall. It also hands the target to
//!   the on-screen prompt ([`PromptFocus`]).
//! - [`interact`] triggers [`Interacted`] on the target when `Interact` fires.
//!
//! Like the look target, the hit collider resolves to its rigid body (put [`Interactable`]
//! on the body; a collider without one can carry it itself).

use avian3d::prelude::{ColliderOf, SpatialQuery};
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCameraOf;
use bevy_ahoy::pickup::prelude::Holding;
use bevy_enhanced_input::prelude::Fire;
use planetes_character::Interact;
use planetes_ui::{InteractPrompt, InteractPromptSystems, PromptFocus};

use crate::pickup::pickup_query_filter;

/// Default [`Interactable::reach`] (in m): about arm's length plus a step.
pub const DEFAULT_INTERACT_REACH: f32 = 3.5;

/// Marks an entity the player can use with `Interact` (F): a button, a console, a door.
///
/// Give it an [`InteractPrompt`] for what F does there (it's required, empty by default)
/// and observe [`Interacted`] for the effect.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
#[require(InteractPrompt(String::new()))]
pub struct Interactable {
    /// Furthest (in m) from the camera it can be used.
    pub reach: f32,
    /// Whether it can be used now. A disabled interactable is never the target (and still
    /// blocks the ray, like any solid thing).
    pub enabled: bool,
}

impl Default for Interactable {
    fn default() -> Self {
        Self::within(DEFAULT_INTERACT_REACH)
    }
}

impl Interactable {
    /// Usable from up to `reach` m away.
    pub const fn within(reach: f32) -> Self {
        Self {
            reach,
            enabled: true,
        }
    }
}

/// The [`Interactable`] the player is aiming at and could use now, if any.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct InteractTarget(pub Option<Entity>);

/// Triggered on the [`InteractTarget`] when the player presses `Interact`.
#[derive(EntityEvent, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interacted {
    pub entity: Entity,
}

/// System sets for interaction targeting, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InteractTargetSystems {
    /// Updates [`InteractTarget`] (and [`PromptFocus`]). Owners that change an
    /// [`Interactable`] or its prompt from game state run before it.
    Update,
}

pub fn plugin(app: &mut App) {
    app.init_resource::<InteractTarget>().add_observer(interact);
    // Where the look target is: after transform propagation, so the ray starts from this
    // frame's camera pose; and before the prompt is drawn.
    app.configure_sets(
        PostUpdate,
        InteractTargetSystems::Update
            .after(TransformSystems::Propagate)
            .before(InteractPromptSystems::Apply),
    );
    app.add_systems(
        PostUpdate,
        update_interact_target.in_set(InteractTargetSystems::Update),
    );
}

/// Finds the current [`InteractTarget`] and focuses the prompt on it.
///
/// One ray along the player camera's forward, as long as the longest enabled reach, that
/// skips the player and the prop they hold. Its first hit counts when that (or its body)
/// is an enabled [`Interactable`] whose own reach covers the hit.
pub fn update_interact_target(
    camera: Query<(&GlobalTransform, Option<&Holding>), With<CharacterControllerCameraOf>>,
    spatial: SpatialQuery,
    bodies: Query<&ColliderOf>,
    interactables: Query<&Interactable>,
    mut target: ResMut<InteractTarget>,
    mut focus: Option<ResMut<PromptFocus>>,
) {
    let max_reach = interactables
        .iter()
        .filter(|i| i.enabled)
        .map(|i| i.reach)
        .fold(0.0_f32, f32::max);
    let found = (max_reach > 0.0)
        .then(|| camera.single().ok())
        .flatten()
        .and_then(|(transform, holding)| {
            let filter = pickup_query_filter().with_excluded_entities(holding.map(|held| held.0));
            let hit = spatial.cast_ray(
                transform.translation(),
                transform.forward(),
                max_reach,
                true,
                &filter,
            )?;
            let body = bodies.get(hit.entity).map_or(hit.entity, |of| of.body);
            [body, hit.entity].into_iter().find(|&entity| {
                interactables
                    .get(entity)
                    .is_ok_and(|i| i.enabled && hit.distance <= i.reach)
            })
        });
    target.set_if_neq(InteractTarget(found));
    if let Some(focus) = focus.as_mut() {
        focus.set_if_neq(PromptFocus(found));
    }
}

/// Triggers [`Interacted`] on the [`InteractTarget`] when `Interact` fires.
///
/// Uses the target of the previous frame: input fires in [`PreUpdate`], before this frame's
/// target is worked out in [`PostUpdate`]. Checks it's still enabled, in case its owner
/// turned it off since.
fn interact(
    _fire: On<Fire<Interact>>,
    target: Res<InteractTarget>,
    interactables: Query<&Interactable>,
    mut commands: Commands,
) {
    if let Some(entity) = target.0
        && interactables.get(entity).is_ok_and(|i| i.enabled)
    {
        commands.trigger(Interacted { entity });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use avian3d::prelude::{Collider, Gravity, PhysicsPlugins, RigidBody};
    use bevy::time::TimeUpdateStrategy;
    use core::time::Duration;

    const TIMESTEP: f64 = 1.0 / 64.0;

    /// A headless app with avian and interaction targeting, and a camera at the origin
    /// facing -Z.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            TransformPlugin,
            AssetPlugin::default(),
            bevy::mesh::MeshPlugin,
            PhysicsPlugins::default(),
        ))
        .init_resource::<InteractTarget>()
        .init_resource::<PromptFocus>()
        .add_systems(
            PostUpdate,
            update_interact_target.after(TransformSystems::Propagate),
        )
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

    fn thing(app: &mut App, z: f32, bundle: impl Bundle) -> Entity {
        app.world_mut()
            .spawn((
                RigidBody::Static,
                Transform::from_xyz(0.0, 0.0, z),
                children![Collider::cuboid(0.5, 0.5, 0.5)],
                bundle,
            ))
            .id()
    }

    fn target(app: &mut App) -> Option<Entity> {
        for _ in 0..3 {
            app.update();
        }
        let target = app.world().resource::<InteractTarget>().0;
        assert_eq!(app.world().resource::<PromptFocus>().0, target);
        target
    }

    #[test]
    fn targets_an_interactable_body_within_its_reach() {
        let mut app = app();
        let button = thing(&mut app, -2.0, Interactable::within(3.0));
        assert_eq!(target(&mut app), Some(button));
        // Out of its own reach, even when another interactable reaches further.
        app.world_mut()
            .entity_mut(button)
            .insert(Interactable::within(1.0));
        thing(&mut app, 10.0, Interactable::within(8.0));
        assert_eq!(target(&mut app), None);
    }

    #[test]
    fn disabled_and_unmarked_things_are_not_targets_and_block_the_ray() {
        let mut app = app();
        let console = thing(&mut app, -3.0, Interactable::within(5.0));
        let wall = thing(&mut app, -1.5, ());
        assert_eq!(target(&mut app), None);
        app.world_mut().entity_mut(wall).despawn();
        assert_eq!(target(&mut app), Some(console));
        app.world_mut()
            .get_mut::<Interactable>(console)
            .unwrap()
            .enabled = false;
        assert_eq!(target(&mut app), None);
    }

    #[test]
    fn interact_triggers_on_the_target_only_while_enabled() {
        #[derive(Resource, Default)]
        struct Used(Vec<Entity>);
        let mut app = app();
        app.init_resource::<Used>()
            .add_observer(interact)
            .add_observer(|used: On<Interacted>, mut log: ResMut<Used>| {
                log.0.push(used.entity);
            });
        let button = thing(&mut app, -2.0, Interactable::default());
        assert_eq!(target(&mut app), Some(button));
        let fire = |app: &mut App| {
            app.world_mut().trigger(Fire::<Interact> {
                context: Entity::PLACEHOLDER,
                action: Entity::PLACEHOLDER,
                value: Default::default(),
                state: bevy_enhanced_input::prelude::TriggerState::Fired,
                fired_secs: 0.0,
                elapsed_secs: 0.0,
            });
            app.update();
        };
        fire(&mut app);
        assert_eq!(app.world().resource::<Used>().0, vec![button]);
        app.world_mut()
            .get_mut::<Interactable>(button)
            .unwrap()
            .enabled = false;
        fire(&mut app);
        assert_eq!(app.world().resource::<Used>().0, vec![button]);
    }
}
