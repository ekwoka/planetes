//! Works out which prop the player would pick up if the pull button were pressed now.
//!
//! [`PickupTarget`] is updated every frame in [`PickupTargetSystems`] and can drive any UI
//! that should follow the pickup target, such as the floating labels of
//! [`PickupItem`](crate::props::PickupItem)s or an "E to pick up" prompt.

use avian3d::prelude::{ComputedMass, PhysicsSchedule};
use bevy::ecs::entity::Entities;
use bevy::prelude::*;
use bevy_ahoy::camera::CharacterControllerCameraOf;
use bevy_ahoy::pickup::prelude::{
    AvianPickupActor, AvianPickupSystem, HeldBy, Holding, PropFinder, PropForcedDrop,
};

use crate::props::PickupItem;

/// The [`PickupItem`] the player's pickup actor would grab if the pull button were
/// pressed this frame, if any.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PickupTarget(pub Option<Entity>);

/// System sets for pickup targeting, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PickupTargetSystems {
    /// Updates [`PickupTarget`]. Readers should run after this set.
    Update,
}

/// avian_pickup's `Pull` cooldown after a drop or throw (`Cooldown::drop` and
/// `Cooldown::throw` in avian_pickup 0.7's `cooldown.rs`; both are 0.5 s).
const RELEASE_PULL_COOLDOWN_SECS: f32 = 0.5;

/// Mirror of the `Pull` cooldown avian_pickup starts on an actor when it drops or throws its
/// prop. avian_pickup's own `Cooldown` is crate-private, so it can't be read directly.
#[derive(Component, Debug)]
struct ReleaseCooldown(Timer);

pub fn plugin(app: &mut App) {
    app.init_resource::<PickupTarget>();
    // After transform propagation, so the search uses this frame's camera pose: ahoy has
    // synced the camera's `Transform` to the character (in `RunFixedMainLoop`) and applied
    // the look rotation (in `Update`) by then, and physics has already written back the
    // props' transforms. Readers that feed UI visibility order themselves before
    // `VisibilitySystems::VisibilityPropagate` (see `labels::FloatingLabelSystems`).
    app.configure_sets(
        PostUpdate,
        PickupTargetSystems::Update.after(TransformSystems::Propagate),
    );
    app.add_systems(
        PostUpdate,
        update_pickup_target.in_set(PickupTargetSystems::Update),
    );
    app.add_observer(start_release_cooldown);
    // Same schedule, set and clock (`Time<Physics>`) avian_pickup ticks its own cooldowns on.
    app.add_systems(
        PhysicsSchedule,
        tick_release_cooldown.in_set(AvianPickupSystem::TickTimers),
    );
}

/// Starts [`ReleaseCooldown`] when the actor lets go of its prop by an explicit drop or
/// throw.
///
/// `Holding` is removed in four ways, and avian_pickup only starts the cooldown for the
/// first two (`input.rs`, `set_action_according_to_input`):
/// - drop and throw: cooldown starts.
/// - forced drop when the hold error grows too large (`update_targets.rs`): no cooldown. It
///   writes a [`PropForcedDrop`] just before queuing the removal, so the message is in the
///   current buffer when this observer runs.
/// - the prop despawning (`HeldBy`'s relationship hook removes `Holding`): no cooldown. The
///   removal is queued from the despawn, so the prop is gone when this observer runs.
fn start_release_cooldown(
    remove: On<Remove<Holding>>,
    holding: Query<&Holding>,
    entities: &Entities,
    forced_drops: Res<Messages<PropForcedDrop>>,
    mut commands: Commands,
) {
    let actor = remove.entity;
    let Ok(holding) = holding.get(actor) else {
        return;
    };
    let prop = holding.0;
    let forced = forced_drops
        .iter_current_update_messages()
        .any(|drop| drop.actor == actor && drop.prop == prop);
    if forced || !entities.contains_spawned(prop) {
        return;
    }
    commands
        .entity(actor)
        .try_insert(ReleaseCooldown(Timer::from_seconds(
            RELEASE_PULL_COOLDOWN_SECS,
            TimerMode::Once,
        )));
}

fn tick_release_cooldown(mut cooldowns: Query<&mut ReleaseCooldown>, time: Res<Time>) {
    for mut cooldown in &mut cooldowns {
        cooldown.0.tick(time.delta());
    }
}

/// Finds the current [`PickupTarget`] for the player's pickup actor.
///
/// Mirrors avian_pickup's `Pull` handling (`set_action_according_to_input`) by reusing its
/// [`PropFinder`] with the actor's own [`GlobalTransform`] and [`AvianPickupActor`] config,
/// then applying the same rejections: no target while the actor is [`Holding`] something
/// (a press drops instead) or during the 0.5 s [`ReleaseCooldown`] after a drop or throw
/// (a press is ignored), a prop already [`HeldBy`] someone, or one at least
/// `max_prop_mass` heavy. On top of that only [`PickupItem`]s count, so pointing at a heavy
/// body (or an unmarked dynamic body) gives no target rather than falling through to
/// another prop, exactly as a press would grab nothing.
///
/// Deliberately *not* gated on:
/// - avian_pickup's 0.1 s cooldown after every pull attempt. While the pull button is held it
///   re-arms each time it runs out, so roughly every 0.1 s, and gating on it would make the
///   label blink while the button is held.
/// - [`RequireReleaseAfterHold`](planetes_character::RequireReleaseAfterHold): it only blocks
///   a button that is still held from an earlier drop. A fresh press releases it first, so
///   the label still shows what a press would grab, and it doesn't vanish and reappear
///   when the button is let go.
///
/// Known, unfixable mismatch of up to one frame: avian_pickup handles the press in its
/// private `set_action_according_to_input`, which runs in [`PostUpdate`] unordered relative
/// to [`TransformSystems::Propagate`]. A press can therefore search from last frame's camera
/// [`GlobalTransform`] while this uses the current one.
fn update_pickup_target(
    actor: Query<
        (
            &GlobalTransform,
            &AvianPickupActor,
            Has<Holding>,
            Option<&ReleaseCooldown>,
        ),
        With<CharacterControllerCameraOf>,
    >,
    finder: PropFinder,
    props: Query<(Has<HeldBy>, &ComputedMass), With<PickupItem>>,
    mut target: ResMut<PickupTarget>,
) {
    let found = actor
        .single()
        .ok()
        .filter(|(_, _, holding, cooldown)| {
            !holding && cooldown.is_none_or(|cooldown| cooldown.0.is_finished())
        })
        .and_then(|(transform, config, _, _)| {
            let prop = finder.find_prop(*transform, config)?.entity;
            let (held, mass) = props.get(prop).ok()?;
            (!held && mass.value() < config.pull.max_prop_mass).then_some(prop)
        });
    target.set_if_neq(PickupTarget(found));
}
