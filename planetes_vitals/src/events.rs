//! What goes in ([`Damage`]) and what comes out ([`Died`] and the oxygen level events).

use bevy_ecs::{entity::Entity, event::EntityEvent, message::Message};

use crate::{DamageKind, OxygenLevel};

/// Hurt `target` by `amount` health. Anything can write it (fall damage, a debug kill
/// key); suffocation and [`DamageVolume`](crate::DamageVolume)s use it too, so every kind
/// of damage goes through one place.
///
/// Applied in [`VitalsSystems`](crate::VitalsSystems). Ignored for targets without
/// [`Health`](crate::Health), for [`Dead`](crate::Dead) targets, and for amounts `<= 0`
/// (healing is [`Health::heal`](crate::Health::heal), not negative damage).
#[derive(Message, Clone, Copy, Debug, PartialEq)]
pub struct Damage {
    pub target: Entity,
    pub amount: f32,
    pub kind: DamageKind,
}

/// Triggered once when an entity's health reaches 0, as the [`Dead`](crate::Dead) marker
/// is added. Observe it globally (`app.add_observer`) or on the entity.
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Died {
    pub entity: Entity,
    /// The kind of the damage that brought health to 0.
    pub cause: DamageKind,
}

/// Triggered when an entity's [`OxygenLevel`] changes, in either direction. The general
/// event; [`OxygenLow`] and [`OxygenDepleted`] are the warnings.
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct OxygenLevelChanged {
    pub entity: Entity,
    pub previous: OxygenLevel,
    pub level: OxygenLevel,
}

/// Triggered when oxygen gets worse into [`OxygenLevel::Low`] or
/// [`OxygenLevel::Critical`]: once per crossing, not every frame. Hook the HUD warning
/// and the alarm sound here.
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct OxygenLow {
    pub entity: Entity,
    /// `Low` or `Critical`.
    pub level: OxygenLevel,
}

/// Triggered when the tank runs dry ([`OxygenLevel::Depleted`]): suffocation starts.
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct OxygenDepleted {
    pub entity: Entity,
}
