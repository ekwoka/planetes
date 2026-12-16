//! [`VitalsSettings`]: every tuning number of the crate, as one serde resource.

use bevy_ecs::resource::Resource;
use planetes_station_env::Atmosphere;
use serde::{Deserialize, Serialize};

/// Tuning for every vitals rule. Loaded from RON/JSON by the game or left at its defaults.
///
/// All fields have serde defaults, so a settings file only needs the values it changes.
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VitalsSettings {
    /// Oxygen change per second in each atmosphere. See [`AtmosphereRates`].
    pub rates: AtmosphereRates,
    /// How hard a damaged suit leaks: drain is multiplied by
    /// `1 + leak_factor * (1 - integrity)`. See [`leak_multiplier`](crate::leak_multiplier).
    ///
    /// The default `2.0` means a fully broken suit drains three times as fast, a half
    /// broken one twice as fast.
    pub leak_factor: f32,
    /// Health lost per second while oxygen is at 0. Suffocation is damage over time rather
    /// than instant death, so running dry is a scramble for the ship, not a game over.
    ///
    /// The default `10.0` kills a 100 HP character in 10 seconds.
    pub suffocation_damage: f32,
    /// When the oxygen warnings fire. See [`OxygenThresholds`].
    pub thresholds: OxygenThresholds,
}

impl Default for VitalsSettings {
    fn default() -> Self {
        Self {
            rates: AtmosphereRates::default(),
            leak_factor: 2.0,
            suffocation_damage: 10.0,
            thresholds: OxygenThresholds::default(),
        }
    }
}

/// Oxygen drain per second, in seconds of oxygen, for each [`Atmosphere`].
///
/// [`Oxygen`](crate::Oxygen) is measured in seconds of breathing at the base rate, so a
/// rate of `1.0` empties a 300 s tank in 300 s. A **negative** rate is a refill: breathing
/// room air tops the tank back up.
///
/// Only drains (positive rates) are scaled by [`Exertion`](crate::Exertion) and the suit
/// leak: a refill comes from the room, not from the suit, so sprinting through a
/// pressurized room with a torn suit still refills at the full rate.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AtmosphereRates {
    /// Default `-10.0`: a refill fast enough that stepping into a safe room for a moment
    /// helps, slow enough that a near-empty 300 s tank takes half a minute to fill.
    pub pressurized: f32,
    /// Default `0.5`: thin air still drains, at half the vacuum rate.
    pub thin: f32,
    /// Default `1.0`: the base rate.
    pub vacuum: f32,
}

impl Default for AtmosphereRates {
    fn default() -> Self {
        Self {
            pressurized: -10.0,
            thin: 0.5,
            vacuum: 1.0,
        }
    }
}

impl AtmosphereRates {
    /// The rate for `atmosphere`.
    pub fn rate(&self, atmosphere: Atmosphere) -> f32 {
        match atmosphere {
            Atmosphere::Pressurized => self.pressurized,
            Atmosphere::Thin => self.thin,
            Atmosphere::Vacuum => self.vacuum,
        }
    }
}

/// Oxygen fractions (`current / capacity`) at which [`OxygenLevel`](crate::OxygenLevel)
/// changes. See [`oxygen_level`](crate::oxygen_level).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct OxygenThresholds {
    /// Below this fraction the level is at least `Low`. Default `0.3`.
    pub low: f32,
    /// Below this fraction the level is at least `Critical`. Default `0.1`.
    pub critical: f32,
    /// How far above a threshold the fraction must climb before the level improves past
    /// it again. Without it, a tank hovering right at a threshold (a refill racing a
    /// drain, float noise) would flip the level, and fire warnings, every frame.
    /// Default `0.02` (2% of the tank).
    pub hysteresis: f32,
}

impl Default for OxygenThresholds {
    fn default() -> Self {
        Self {
            low: 0.3,
            critical: 0.1,
            hysteresis: 0.02,
        }
    }
}
