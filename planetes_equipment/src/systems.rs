//! The use pipeline: input → [`UseRequest`] → resolve (hands, ray) → apply (charge
//! check, [`EquipmentUse`], payment, depletion).

use std::collections::HashSet;

use avian3d::prelude::{ColliderOf, SpatialQuery};
use bevy_ahoy::{camera::CharacterControllerCamera, pickup::prelude::Holding};
use bevy_ecs::{
    entity::Entity,
    message::{MessageReader, MessageWriter},
    query::{Has, With},
    resource::Resource,
    system::{Query, Res, ResMut},
    world::World,
};
use bevy_enhanced_input::prelude::{Action, ActionEvents, Actions};
use bevy_math::{Dir3, Vec3};
use bevy_time::Time;
use bevy_transform::components::GlobalTransform;
use planetes_character::{AltUseEquipped, PlayerInput, UseEquipped};
use planetes_props::pickup::pickup_query_filter;

use crate::{
    EquipmentDepleted, EquipmentSettings, EquipmentUse, Equipped, UseBlocked, UseHit, UseMode,
    UseRequest, UseSlot, rules,
};

/// Turns the player's use actions into [`UseRequest`]s: one per frame each button is
/// active, `pressed` on its first frame.
///
/// Reads the actions' [`ActionEvents`] (this frame's, as BEI evaluates them in
/// `PreUpdate`) rather than observing `Fire`, so both buttons of a frame land in the
/// same queue, in order, for [`resolve_uses`].
pub(crate) fn read_use_input(
    players: Query<(Entity, &Actions<PlayerInput>), With<Equipped>>,
    primary: Query<&ActionEvents, With<Action<UseEquipped>>>,
    alt: Query<&ActionEvents, With<Action<AltUseEquipped>>>,
    mut requests: MessageWriter<UseRequest>,
) {
    for (user, actions) in &players {
        for action in actions {
            let (slot, events) = if let Ok(events) = primary.get(action) {
                (UseSlot::Primary, events)
            } else if let Ok(events) = alt.get(action) {
                (UseSlot::Alt, events)
            } else {
                continue;
            };
            if events.contains(ActionEvents::FIRE) {
                requests.write(UseRequest {
                    user,
                    slot,
                    pressed: events.contains(ActionEvents::START),
                });
            }
        }
    }
}

/// A request that survived [`resolve_uses`]: the world facts [`apply_uses`] decides on.
#[derive(Debug)]
pub(crate) struct PendingUse {
    request: UseRequest,
    mode: UseMode,
    holding: bool,
    origin: Vec3,
    direction: Dir3,
    hit: Option<UseHit>,
}

/// Requests resolved this frame, waiting for [`apply_uses`].
#[derive(Resource, Default, Debug)]
pub(crate) struct PendingUses(Vec<PendingUse>);

/// The `(user, slot)` pairs whose current press was refused by the
/// [hands rule](crate#hands-rule): their held frames are dropped until a fresh press.
///
/// Without it, a hold tool could act on a press that started while a prop was held: with
/// the cutter equipped, pressing left mouse throws the prop (`HandsFull` for that frame),
/// and if the button stays down the following `pressed: false` frames find empty hands
/// and would light the torch without the player ever pressing "use". So a refused frame
/// disarms the pair, and only a request with `pressed` (a new press, in empty hands)
/// re-arms it. Press tools ignore held frames anyway; this only matters for holds.
#[derive(Resource, Default, Debug)]
pub(crate) struct DisarmedUses(HashSet<(Entity, UseSlot)>);

/// Gathers what each request needs from the world: whether the hands are full and what
/// the camera ray hits.
///
/// Drops requests with nothing equipped, and the held frames of press tools, before
/// casting any ray. The ray starts at the user's camera (ahoy's
/// `CharacterControllerCamera`, which is also the avian_pickup actor) or, without one,
/// the user itself, and uses [`pickup_query_filter`] so it sees exactly what the pickup
/// actor sees and never the player's own capsule. It uses last frame's propagated
/// [`GlobalTransform`]: a frame of aim lag nobody can feel.
pub(crate) fn resolve_uses(
    mut requests: MessageReader<UseRequest>,
    settings: Res<EquipmentSettings>,
    users: Query<(
        &Equipped,
        &GlobalTransform,
        Option<&CharacterControllerCamera>,
    )>,
    eyes: Query<(&GlobalTransform, Has<Holding>)>,
    holders: Query<(), With<Holding>>,
    colliders: Query<&ColliderOf>,
    spatial: SpatialQuery,
    mut pending: ResMut<PendingUses>,
    mut disarmed: ResMut<DisarmedUses>,
) {
    let filter = pickup_query_filter();
    for &request in requests.read() {
        let Ok((equipped, user_transform, camera)) = users.get(request.user) else {
            continue;
        };
        let Some(item) = equipped.item() else {
            continue;
        };
        let mode = settings.mode(item.tool.kind);
        if mode == UseMode::Press && !request.pressed {
            continue;
        }
        let (eye, camera_holding) = camera
            .and_then(|camera| eyes.get(camera.get()).ok())
            .unwrap_or((user_transform, false));
        let holding = camera_holding || holders.contains(request.user);
        // The hands rule for holds: see `DisarmedUses`.
        let key = (request.user, request.slot);
        if holding {
            disarmed.0.insert(key);
        } else if request.pressed {
            disarmed.0.remove(&key);
        } else if disarmed.0.contains(&key) {
            continue;
        }
        let (origin, direction) = (eye.translation(), eye.forward());
        let hit = if holding {
            None
        } else {
            spatial
                .cast_ray(
                    origin,
                    direction,
                    settings.range(item.tool.kind),
                    true,
                    &filter,
                )
                .map(|hit| UseHit {
                    entity: hit.entity,
                    body: colliders.get(hit.entity).ok().map(|of| of.body),
                    point: origin + direction * hit.distance,
                    normal: hit.normal,
                    distance: hit.distance,
                })
        };
        pending.0.push(PendingUse {
            request,
            mode,
            holding,
            origin,
            direction,
            hit,
        });
    }
}

/// Decides each pending use and runs it: [`UseBlocked`], or [`EquipmentUse`] and, if an
/// observer consumed it, the payment and [`EquipmentDepleted`].
///
/// Exclusive so it can trigger [`EquipmentUse`] by reference and read back whether an
/// observer [consumed](EquipmentUse::consume) it. The charge is checked here, against
/// the item as it is right now, rather than in [`resolve_uses`]: an earlier use in the
/// same frame (Use and AltUse together, or a request from game code) or an observer may
/// already have spent it or swapped the item.
pub(crate) fn apply_uses(world: &mut World) {
    let pending = std::mem::take(&mut world.resource_mut::<PendingUses>().0);
    if pending.is_empty() {
        return;
    }
    let dt = world.resource::<Time>().delta_secs();
    for PendingUse {
        request,
        mode,
        holding,
        origin,
        direction,
        hit,
    } in pending
    {
        let Some(item) = world
            .get::<Equipped>(request.user)
            .and_then(Equipped::item)
            .cloned()
        else {
            continue;
        };
        let cost = match rules::decide_use(&item.tool, item.charge(), mode, holding, dt) {
            Ok(cost) => cost,
            Err(reason) => {
                if request.pressed {
                    world.trigger(UseBlocked {
                        user: request.user,
                        slot: request.slot,
                        reason,
                    });
                }
                continue;
            }
        };
        let mut event = EquipmentUse::new(
            request.user,
            &item.instance,
            item.tool.kind,
            request.slot,
            mode,
            request.pressed,
            origin,
            direction,
            hit,
            dt,
            cost,
        );
        world.trigger_ref(&mut event);
        if event.is_consumed() {
            pay(world, request.user, &event);
        }
    }
}

/// Takes `event`'s cost from the user's equipped item, if it is still the one that was
/// used, and handles running dry.
fn pay(world: &mut World, user: Entity, event: &EquipmentUse) {
    let Some(mut equipped) = world.get_mut::<Equipped>(user) else {
        return;
    };
    let Some(item) = equipped.0.as_mut() else {
        return;
    };
    // An observer may have swapped the item; never charge the wrong one.
    if item.instance.uid != event.item {
        return;
    }
    let before = item.charge();
    let after = rules::spend(before, event.cost());
    item.instance.state.charge = Some(after);
    if before <= 0.0 || after > 0.0 {
        return;
    }
    let removed = item.tool.consumed_when_empty;
    let depleted = EquipmentDepleted {
        user,
        item: item.instance.clone(),
        tool: item.tool.kind,
        removed,
    };
    if removed {
        equipped.unequip();
    }
    world.trigger(depleted);
}
