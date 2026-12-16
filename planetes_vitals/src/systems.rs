//! The thin ECS layer over [`rules`](crate::rules): each system gathers inputs, calls a
//! pure function and writes the result. Run in order by [`VitalsPlugin`](crate::VitalsPlugin).

use avian3d::prelude::CollidingEntities;
use bevy_ecs::{
    change_detection::DetectChangesMut,
    entity::Entity,
    message::{MessageReader, MessageWriter},
    query::Without,
    system::{Commands, Query, Res},
};
use bevy_time::Time;

use crate::{
    AtmosphereVolume, Damage, DamageKind, DamageVolume, Dead, Died, Exertion, Health, InAtmosphere,
    Oxygen, OxygenDepleted, OxygenLevel, OxygenLevelChanged, OxygenLow, SuitIntegrity,
    VitalsSettings, best_atmosphere, oxygen_level, oxygen_rate, step_oxygen, suffocation_damage,
};

/// Writes each entity's [`InAtmosphere`]: the best [`AtmosphereVolume`] among the entities
/// it collides with, Vacuum for none. Uses `set_if_neq` so `Changed<InAtmosphere>` means a
/// real change.
pub(crate) fn track_atmosphere(
    mut breathers: Query<(&CollidingEntities, &mut InAtmosphere), Without<Dead>>,
    volumes: Query<&AtmosphereVolume>,
) {
    for (colliding, mut in_atmosphere) in &mut breathers {
        // Despawned volumes can linger in `CollidingEntities` for a step; `get` skips them.
        let best = best_atmosphere(
            colliding
                .iter()
                .filter_map(|&e| volumes.get(e).ok())
                .map(|v| v.0),
        );
        in_atmosphere.set_if_neq(InAtmosphere(best));
    }
}

/// Drains or refills [`Oxygen`] for the step, and sends suffocation [`Damage`] once empty.
pub(crate) fn breathe(
    time: Res<Time>,
    settings: Res<VitalsSettings>,
    mut breathers: Query<
        (
            Entity,
            &mut Oxygen,
            &InAtmosphere,
            Option<&Exertion>,
            Option<&SuitIntegrity>,
        ),
        Without<Dead>,
    >,
    mut damage: MessageWriter<Damage>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }
    for (entity, mut oxygen, atmosphere, exertion, suit) in &mut breathers {
        let rate = oxygen_rate(
            atmosphere.0,
            exertion.copied().unwrap_or_default().0,
            suit.copied().unwrap_or_default().current,
            &settings,
        );
        let next = step_oxygen(oxygen.current, oxygen.capacity, rate, dt);
        if next != oxygen.current {
            oxygen.current = next;
        }
        let amount = suffocation_damage(oxygen.current, settings.suffocation_damage, dt);
        if amount > 0.0 {
            damage.write(Damage {
                target: entity,
                amount,
                kind: DamageKind::Suffocation,
            });
        }
    }
}

/// Sends [`Damage`] and wears [`SuitIntegrity`] for every [`DamageVolume`] each living
/// entity overlaps.
pub(crate) fn apply_damage_volumes(
    time: Res<Time>,
    mut victims: Query<(Entity, &CollidingEntities, Option<&mut SuitIntegrity>), Without<Dead>>,
    volumes: Query<&DamageVolume>,
    mut damage: MessageWriter<Damage>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }
    for (entity, colliding, mut suit) in &mut victims {
        for volume in colliding.iter().filter_map(|&e| volumes.get(e).ok()) {
            if volume.per_second > 0.0 {
                damage.write(Damage {
                    target: entity,
                    amount: volume.per_second * dt,
                    kind: volume.kind,
                });
            }
            if let Some(suit) = suit.as_mut()
                && volume.suit_damage_per_second > 0.0
            {
                suit.wear(volume.suit_damage_per_second * dt);
            }
        }
    }
}

/// Applies every [`Damage`] message to [`Health`], marking the entity [`Dead`] and
/// triggering [`Died`] the moment health reaches 0.
///
/// Exactly once: health is changed in place, so after the killing blow later messages in
/// the same batch see 0 and are skipped even though the `Dead` insert is still deferred, and
/// from the next step on the `Without<Dead>` filter skips the entity.
pub(crate) fn apply_damage(
    mut messages: MessageReader<Damage>,
    mut targets: Query<&mut Health, Without<Dead>>,
    mut commands: Commands,
) {
    for message in messages.read() {
        if message.amount <= 0.0 {
            continue;
        }
        let Ok(mut health) = targets.get_mut(message.target) else {
            continue;
        };
        if health.current <= 0.0 {
            continue;
        }
        health.current = (health.current - message.amount).max(0.0);
        if health.current <= 0.0 {
            commands.entity(message.target).insert(Dead);
            commands.trigger(Died {
                entity: message.target,
                cause: message.kind,
            });
        }
    }
}

/// Updates [`OxygenLevel`] and triggers the level events on a change.
pub(crate) fn update_oxygen_level(
    settings: Res<VitalsSettings>,
    mut breathers: Query<(Entity, &Oxygen, &mut OxygenLevel), Without<Dead>>,
    mut commands: Commands,
) {
    for (entity, oxygen, mut level) in &mut breathers {
        let previous = *level;
        let next = oxygen_level(oxygen.fraction(), previous, &settings.thresholds);
        if next == previous {
            continue;
        }
        *level = next;
        commands.trigger(OxygenLevelChanged {
            entity,
            previous,
            level: next,
        });
        if next > previous {
            match next {
                OxygenLevel::Low | OxygenLevel::Critical => {
                    commands.trigger(OxygenLow {
                        entity,
                        level: next,
                    });
                }
                OxygenLevel::Depleted => commands.trigger(OxygenDepleted { entity }),
                OxygenLevel::Normal => {}
            }
        }
    }
}
