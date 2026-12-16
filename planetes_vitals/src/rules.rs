//! The vitals rules as pure functions. The systems only gather inputs and apply the
//! results, so every number here is testable without an `App`.

use planetes_station_env::Atmosphere;

use crate::{OxygenLevel, OxygenThresholds, VitalsSettings};

/// The atmosphere an entity breathes given the volumes it is inside: the **best** of them,
/// or [`Atmosphere::Vacuum`] when it is in none.
///
/// Best, not worst, because a volume is a room's air: if any part of you is inside a
/// pressurized room you are breathing, and a doorway where a pressurized room overlaps a
/// vented hallway should let you breathe rather than suffocate you on the threshold.
/// Outside every volume is open space.
///
/// [`Atmosphere`] is ordered best to worst, so the best is the minimum.
pub fn best_atmosphere(volumes: impl IntoIterator<Item = Atmosphere>) -> Atmosphere {
    volumes.into_iter().min().unwrap_or(Atmosphere::Vacuum)
}

/// How much a damaged suit multiplies oxygen drain: `1 + leak_factor * (1 - integrity)`.
///
/// Linear in the damage, so every point of suit integrity costs the same oxygen and a
/// patch kit's worth is easy to read: an intact suit (`integrity = 1`) does not leak
/// (`1.0`), a destroyed one (`integrity = 0`) drains `1 + leak_factor` times as fast.
/// `integrity` is clamped to `0..=1` and a negative `leak_factor` is treated as `0`, so
/// the multiplier never drops below `1`.
pub fn leak_multiplier(integrity: f32, leak_factor: f32) -> f32 {
    1.0 + leak_factor.max(0.0) * (1.0 - integrity.clamp(0.0, 1.0))
}

/// Oxygen drain per second for an entity: positive drains, negative refills.
///
/// `base(atmosphere) × exertion × leak(integrity)` for a drain; a refill (a negative
/// base rate, see [`AtmosphereRates`](crate::AtmosphereRates)) is the base rate as is,
/// since it comes from the room and not from the suit. A negative `exertion` counts as 0.
pub fn oxygen_rate(
    atmosphere: Atmosphere,
    exertion: f32,
    integrity: f32,
    settings: &VitalsSettings,
) -> f32 {
    let base = settings.rates.rate(atmosphere);
    if base <= 0.0 {
        return base;
    }
    base * exertion.max(0.0) * leak_multiplier(integrity, settings.leak_factor)
}

/// Oxygen after `dt` seconds at `rate` (from [`oxygen_rate`]), clamped to `0..=capacity`.
pub fn step_oxygen(current: f32, capacity: f32, rate: f32, dt: f32) -> f32 {
    (current - rate * dt).clamp(0.0, capacity.max(0.0))
}

/// Suffocation damage for a step of `dt` seconds: `damage_per_second * dt` once oxygen is
/// at 0, nothing otherwise.
///
/// Checked after the step's drain, at step granularity: the step that empties the tank
/// already hurts, for its whole length. At 60 Hz that is a sixtieth of a second early,
/// which nobody will notice.
pub fn suffocation_damage(oxygen: f32, damage_per_second: f32, dt: f32) -> f32 {
    if oxygen <= 0.0 {
        damage_per_second.max(0.0) * dt
    } else {
        0.0
    }
}

/// The [`OxygenLevel`] for a tank at `fraction` (`current / capacity`), given the level it
/// was at.
///
/// Getting worse is immediate: below [`OxygenThresholds::low`] is `Low`, below
/// [`OxygenThresholds::critical`] is `Critical`, and at 0 (or less) is `Depleted`.
/// Getting better needs the fraction to clear each threshold by
/// [`OxygenThresholds::hysteresis`], so a level never flickers around a threshold. The
/// result is never worse than the level the raw fraction gives.
pub fn oxygen_level(
    fraction: f32,
    previous: OxygenLevel,
    thresholds: &OxygenThresholds,
) -> OxygenLevel {
    let raw = classify(fraction, thresholds);
    if raw >= previous {
        // Same or worse: no hysteresis on the way down.
        return raw;
    }
    // Better: judge with the fraction lowered by the hysteresis, but never report a level
    // worse than where the entity was.
    classify(fraction - thresholds.hysteresis.max(0.0), thresholds).min(previous)
}

/// The level a fraction falls in, with no hysteresis.
fn classify(fraction: f32, thresholds: &OxygenThresholds) -> OxygenLevel {
    if fraction <= 0.0 {
        OxygenLevel::Depleted
    } else if fraction < thresholds.critical {
        OxygenLevel::Critical
    } else if fraction < thresholds.low {
        OxygenLevel::Low
    } else {
        OxygenLevel::Normal
    }
}
