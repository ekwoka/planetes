//! The per-run tick: recovery, drift and (later) outside pressure.

use serde::{Deserialize, Serialize};

use crate::settings::MarketSettings;
use crate::state::{MarketState, PriceKey};

/// An outside push on one index during a tick: the index is multiplied by `factor` (then
/// clamped), after recovery and drift. Below 1 lowers prices (others sold a lot of it),
/// above 1 raises them (demand).
///
/// This is the seam for influence from outside the player's own sales, such as other
/// players or resolved storefront/auction listings. Nothing produces these yet. A key the
/// market doesn't track yet starts from 1.0 (a pressure only knows the key, not an
/// item's tags) and becomes tracked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PricePressure {
    pub key: PriceKey,
    pub factor: f32,
}

/// Advances the market by one completed run: see [`tick_with`]. Same as `tick_with(state,
/// settings, seed, &[])`.
pub fn tick(state: &mut MarketState, settings: &MarketSettings, seed: u64) {
    tick_with(state, settings, seed, &[]);
}

/// Advances the market by one completed run (extraction or death):
/// 1. every tracked index (items and tags) moves `recovery_rate` of the way toward 1.0;
/// 2. then gets a drift in `[-drift, drift]`, a hash of `(seed, state.ticks, key)`;
/// 3. then each of `external`, in order, multiplies its key's index;
/// 4. every index is clamped to `floor..=ceiling` after each step;
/// 5. `ticks` and `revision` count up.
///
/// The same state, settings, seed and pressures always give the same result. Pass the
/// run's seed (salted, like every other per-run roll) or any other value the game keeps.
pub fn tick_with(
    state: &mut MarketState,
    settings: &MarketSettings,
    seed: u64,
    external: &[PricePressure],
) {
    let recovery = settings.recovery_rate.clamp(0.0, 1.0);
    let drift = settings.drift.max(0.0);
    let ticks = state.ticks;
    let step = |kind: u64, key: &str, index: &mut f32| {
        let recovered = 1.0 + (*index - 1.0) * (1.0 - recovery);
        let noise = unit_noise(seed, ticks, kind, key);
        *index = settings.clamp(recovered + drift * noise);
    };
    for (id, index) in &mut state.items {
        step(ITEM_SALT, id, index);
    }
    for (tag, index) in &mut state.tags {
        step(TAG_SALT, tag, index);
    }

    for pressure in external {
        match &pressure.key {
            PriceKey::Item(id) => {
                let current = state.items.get(id).copied().unwrap_or(1.0);
                state
                    .items
                    .insert(id.clone(), settings.clamp(current * pressure.factor));
            }
            PriceKey::Tag(tag) => {
                let current = state.tags.get(tag).copied().unwrap_or(1.0);
                state
                    .tags
                    .insert(tag.clone(), settings.clamp(current * pressure.factor));
            }
        }
    }

    state.ticks += 1;
    state.revision += 1;
}

const ITEM_SALT: u64 = 0x17E3_5EED_0000_0001;
const TAG_SALT: u64 = 0x7A65_5EED_0000_0002;

/// A deterministic value in `[-1, 1]` from the seed, tick count and key.
fn unit_noise(seed: u64, ticks: u64, kind: u64, key: &str) -> f32 {
    let mut h = splitmix64(seed ^ kind);
    h = splitmix64(h ^ ticks);
    h = splitmix64(h ^ fnv1a(key));
    // Top 24 bits as a fraction in [0, 1], mapped to [-1, 1].
    let unit = (h >> 40) as f32 / ((1u64 << 24) - 1) as f32;
    unit * 2.0 - 1.0
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// FNV-1a: a stable string hash (std's `DefaultHasher` may change between releases).
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3)
    })
}
