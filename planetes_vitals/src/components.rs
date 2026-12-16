//! The vitals components, on the entity that breathes and on the volumes around it.

use avian3d::prelude::CollidingEntities;
use bevy_ecs::component::Component;
use planetes_station_env::Atmosphere;
use serde::{Deserialize, Serialize};

/// Oxygen left, in **seconds of breathing at the base rate** (an
/// [`AtmosphereRates`](crate::AtmosphereRates) rate of `1.0`). A 300 s tank lasts five
/// minutes in vacuum, at rest, in an intact suit.
///
/// Requires [`InAtmosphere`] and [`OxygenLevel`], which the systems keep up to date, and
/// avian's [`CollidingEntities`], which is how the entity finds the
/// [`AtmosphereVolume`]s it is in. Put it on the entity with the collider (the player
/// capsule), not on a parent or child of it.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[require(InAtmosphere, OxygenLevel, CollidingEntities)]
pub struct Oxygen {
    /// Seconds left, in `0..=capacity`.
    pub current: f32,
    /// Seconds in a full tank.
    pub capacity: f32,
}

impl Oxygen {
    /// A full tank of `capacity` seconds.
    pub fn full(capacity: f32) -> Self {
        Self {
            current: capacity,
            capacity,
        }
    }

    /// `current / capacity`, or 0 for an empty-capacity tank.
    pub fn fraction(&self) -> f32 {
        if self.capacity > 0.0 {
            self.current / self.capacity
        } else {
            0.0
        }
    }

    /// Adds up to `amount` seconds (an O2 canister), clamped to the capacity. Returns how
    /// much was actually added, so the game can decide whether a canister was wasted.
    pub fn restore(&mut self, amount: f32) -> f32 {
        let before = self.current;
        self.current = (self.current + amount.max(0.0)).min(self.capacity);
        self.current - before
    }
}

/// Hit points. Damage arrives through [`Damage`](crate::Damage) messages; reaching 0 marks
/// the entity [`Dead`] and triggers [`Died`](crate::Died).
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Health {
    /// In `0..=max`.
    pub current: f32,
    pub max: f32,
}

impl Health {
    /// Full health of `max`.
    pub fn full(max: f32) -> Self {
        Self { current: max, max }
    }

    /// Adds up to `amount`, clamped to `max`. Returns how much was actually healed.
    ///
    /// Does not revive: a [`Dead`] entity stays dead until the game removes the marker.
    pub fn heal(&mut self, amount: f32) -> f32 {
        let before = self.current;
        self.current = (self.current + amount.max(0.0)).min(self.max);
        self.current - before
    }
}

/// How intact the suit is, in `0..=1`. Below 1 the suit leaks, multiplying oxygen drain by
/// [`leak_multiplier`](crate::leak_multiplier). Hazards with
/// [`DamageVolume::suit_damage_per_second`] wear it down.
///
/// Optional: without it an entity counts as having an intact suit.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SuitIntegrity {
    pub current: f32,
}

impl Default for SuitIntegrity {
    fn default() -> Self {
        Self { current: 1.0 }
    }
}

impl SuitIntegrity {
    /// Restores up to `amount` integrity (a patch kit), clamped to 1. Returns how much was
    /// actually repaired.
    pub fn repair(&mut self, amount: f32) -> f32 {
        let before = self.current;
        self.current = (self.current + amount.max(0.0)).min(1.0);
        self.current - before
    }

    /// Removes up to `amount` integrity, clamped to 0.
    pub fn wear(&mut self, amount: f32) {
        self.current = (self.current - amount.max(0.0)).max(0.0);
    }
}

/// A multiplier on oxygen drain from effort, set by the app: for example `1.0` walking and
/// `1.5` while sprinting. It does not slow refills.
///
/// Optional: without it an entity counts as `1.0`.
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Exertion(pub f32);

impl Default for Exertion {
    fn default() -> Self {
        Self(1.0)
    }
}

/// The atmosphere an entity is breathing, written every vitals step from the
/// [`AtmosphereVolume`]s it overlaps (the best of them; see
/// [`best_atmosphere`](crate::best_atmosphere)). Read it for the HUD; react to changes with
/// `Changed<InAtmosphere>`, which only fires when the atmosphere really changes.
///
/// Starts as [`Atmosphere::Vacuum`], like an entity in no volume.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct InAtmosphere(pub Atmosphere);

impl Default for InAtmosphere {
    fn default() -> Self {
        Self(Atmosphere::Vacuum)
    }
}

/// How full the oxygen tank is, by [`OxygenThresholds`](crate::OxygenThresholds).
/// Ordered best to worst. Kept up to date on every [`Oxygen`] entity; a change triggers
/// [`OxygenLevelChanged`](crate::OxygenLevelChanged) and, when it gets worse,
/// [`OxygenLow`](crate::OxygenLow) or [`OxygenDepleted`](crate::OxygenDepleted).
#[derive(
    Component,
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
pub enum OxygenLevel {
    #[default]
    Normal,
    Low,
    Critical,
    /// The tank is empty: the entity is suffocating.
    Depleted,
}

/// A room's air, on an avian **sensor** collider (`Sensor` + a `Collider`) covering the
/// room. Entities with [`Oxygen`] inside it breathe its atmosphere; see
/// [`InAtmosphere`] for how overlapping volumes combine.
///
/// The sensor's `CollisionLayers` must collide with the breathing entity's layer, or avian
/// never reports the overlap.
///
/// # Changing at runtime
///
/// The effective atmosphere is recomputed from the current volume values every step, so
/// changing this component is the whole hook: set it to `Vacuum` when a breach vents the
/// room, back to `Pressurized` when a patch kit seals it, and every entity inside follows
/// on the next step. A gradual transition is the game stepping it through `Thin` on a
/// timer (Pressurized → Thin → Vacuum while venting, the reverse while re-pressurizing).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtmosphereVolume(pub Atmosphere);

/// A hazard on an avian sensor collider: hurts every living entity with
/// [`Health`] inside it, by sending [`Damage`](crate::Damage) every step, and optionally
/// wears down their [`SuitIntegrity`]. Overlapping volumes stack.
///
/// Like [`AtmosphereVolume`], the sensor must collide with the entity's layer, and the
/// entity needs avian's `CollidingEntities` (which [`Oxygen`] already requires; add it
/// yourself for entities with health but no oxygen).
#[derive(Component, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DamageVolume {
    /// Health lost per second inside the volume.
    pub per_second: f32,
    /// What the damage counts as, for [`Died::cause`](crate::Died::cause).
    pub kind: DamageKind,
    /// Suit integrity lost per second inside the volume (`0` for none).
    pub suit_damage_per_second: f32,
}

/// What hurt an entity: carried by [`Damage`](crate::Damage) and reported by
/// [`Died`](crate::Died).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DamageKind {
    /// Out of oxygen.
    Suffocation,
    /// Live wires and other shocks.
    Electrical,
    /// Falls and blunt hits.
    Impact,
    /// Anything else, debug kills included.
    #[default]
    Generic,
}

/// Marks an entity whose health reached 0. Vitals stop processing it: no drain, no damage,
/// no more events. What a death means is the game's business; to revive, remove the marker
/// and heal.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dead;
