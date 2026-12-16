//! Market tuning.

use serde::{Deserialize, Serialize};

/// Market tuning. Every field has a default, so a RON file only needs the ones it changes.
///
/// The fields are grouped by what they mainly move:
/// - **Sale pressure**: how fast prices fall as you sell;
/// - **Bounds**: how far an index may go;
/// - **Per-run tick**: how fast prices come back, and how much they wander.
///
/// Rules of thumb: a dump of `n` identical units ends at index `(1 - pressure_per_unit)^n`
/// (about 0.44 for 20 units at the default 0.04), and a fully pressed index gets back
/// `recovery_rate` of its distance to 1.0 per run (half, by default), so the market
/// forgets a dump in about 3 to 4 runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MarketSettings {
    // ------------------------------------------------------------------ Sale pressure
    /// **Sale pressure**. Each unit sold multiplies its item's index by `1 - this`, inside
    /// the batch and afterwards. `0` disables pressure; clamped to `0..=1`.
    pub pressure_per_unit: f32,
    /// **Sale pressure**. The fraction of `pressure_per_unit` each sold unit applies to each
    /// of the item's tag buckets. Moves the fallback price of never-sold items with the same
    /// tags. `0` keeps tag buckets out of it; clamped to `0..=1`.
    pub tag_pressure_share: f32,

    // ------------------------------------------------------------------ Bounds
    /// **Bounds**. Lowest index anything can reach (prices never fall below
    /// `base_value * floor`, rounded). Must be above 0.
    pub floor: f32,
    /// **Bounds**. Highest index anything can reach, by drift or external pressure.
    pub ceiling: f32,

    // ------------------------------------------------------------------ Per-run tick
    /// **Recovery**. Fraction (0..=1) of the distance to 1.0 that every index recovers per
    /// tick. `1` forgets everything each run; `0` never recovers.
    pub recovery_rate: f32,
    /// **Drift**. Max absolute random change added to every tracked index per tick, after
    /// recovery. `0` makes ticks pure recovery.
    pub drift: f32,
}

impl Default for MarketSettings {
    fn default() -> Self {
        Self {
            pressure_per_unit: 0.04,
            tag_pressure_share: 0.25,
            floor: 0.25,
            ceiling: 2.0,
            recovery_rate: 0.5,
            drift: 0.03,
        }
    }
}

impl MarketSettings {
    /// `index` clamped to `floor..=ceiling` (with a sane floor even for a bad config).
    pub fn clamp(&self, index: f32) -> f32 {
        let floor = self.floor.max(f32::EPSILON);
        let ceiling = self.ceiling.max(floor);
        if index.is_finite() {
            index.clamp(floor, ceiling)
        } else {
            1.0_f32.clamp(floor, ceiling)
        }
    }

    /// Index multiplier per unit sold, for an item.
    pub(crate) fn item_factor(&self) -> f32 {
        1.0 - self.pressure_per_unit.clamp(0.0, 1.0)
    }

    /// Index multiplier per unit sold, for each of the item's tags.
    pub(crate) fn tag_factor(&self) -> f32 {
        1.0 - self.pressure_per_unit.clamp(0.0, 1.0) * self.tag_pressure_share.clamp(0.0, 1.0)
    }
}
