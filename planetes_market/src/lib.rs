//! A dynamic quick-sell price model. Prices react to what you sell, and recover and drift
//! once per completed run.
//!
//! The crate is pure (no ECS, no RNG state) and, by default, knows nothing about any item
//! catalog: items come in as plain data ([`MarketItem`]: an id, a base value and tags), or
//! through the [`Priced`] trait. The optional `items` feature adds `planetes_items`
//! support (see [below](#items-feature)). Credits, wallets and UI belong to the game.
//!
//! ```
//! use planetes_market::{MarketItem, MarketSettings, MarketState, SaleLine, commit, quote, tick};
//!
//! let settings = MarketSettings::default();
//! let mut market = MarketState::default();
//! let tags = vec!["metal".to_string()];
//! let wire = MarketItem { id: "copper_wire", base_value: 40, tags: &tags };
//!
//! let q = quote(&market, &settings, &[SaleLine { item: wire, count: 5 }]);
//! assert_eq!(q.lines[0].unit_prices[0], 40); // a fresh market sells at base value
//! assert!(q.lines[0].unit_prices[4] < 40); // the fifth wire in the batch sells for less
//! commit(&mut market, &q).unwrap(); // the game adds `q.total` credits
//!
//! tick(&mut market, &settings, 0xC0FFEE); // once per completed run: prices recover
//! ```
//!
//! # `items` feature
//!
//! With the `items` feature, the crate depends on `planetes_items` (without its `bevy`
//! feature) and implements [`Priced`] for its `ItemDef`: prices are keyed by item **id**,
//! and fall back to the def's tags. (A third crate can't add that impl: the orphan rule.)
//! `sale_lines(&catalog, &instances)` builds one [`SaleLine`] per `ItemInstance`, in order,
//! and prices charge: a tool (or multi-use consumable) sells at
//! `base_value * (0.5 + 0.5 * charge_fraction)`, so an empty cutter fetches half a full one.
//! Charge only scales that line's base value; sale pressure stays per item id.
//!
//! # Price indices
//!
//! [`MarketState`] holds a price **index** (a multiplier, 1.0 = base value) per item id and
//! per tag ("bucket"). An item's current index is
//! 1. its own index, if it has been sold (or [tracked](MarketState::track_item)) before;
//! 2. otherwise the mean of the indices of its tags that the market knows, so a new item
//!    prices like the things it is filed with;
//! 3. otherwise 1.0.
//!
//! See [`MarketState::index_of`]. Every index stays within
//! [`MarketSettings::floor`]..=[`MarketSettings::ceiling`].
//!
//! # Selling: quote, then commit
//!
//! [`quote`] prices a batch of [`SaleLine`]s (an item times a count) without changing
//! anything. **Sale pressure** applies inside the batch: every unit sold multiplies its
//! item's index by `1 - pressure_per_unit` (never below the floor), so the 10th identical
//! item sells for less than the 1st and dumping lowers your own price. Lines with the same
//! item id share that pressure, in line order. Unit prices are
//! `round(base_value * index)` credits (nearest, halves away from zero), at least 1 credit
//! for an item with a non-zero base value, and never rise within a batch.
//!
//! [`commit`] then writes the indices the quote ended at back into the state, so selling
//! also lowers future prices. Each sold unit also pushes each of the item's tags down by
//! `pressure_per_unit * tag_pressure_share`, which moves the fallback price of items that
//! were never sold. (Tag pressure is tracked across the lines of a quote, so a never-sold
//! item later in the same batch already sees it.)
//!
//! A quote remembers the [`MarketState::revision`] it was made against; committing it after
//! the state changed (another commit, or a tick) is refused with [`StaleQuote`]. Quote
//! again instead.
//!
//! # The per-run tick
//!
//! [`tick`] runs once per completed run (extraction **or** death). Every tracked index
//! moves `recovery_rate` of the way back toward 1.0, then gets a seeded drift of up to
//! `±drift` and is clamped. The drift is a hash of `(seed, MarketState::ticks, key)`, so
//! the same state, settings and seed always tick the same way, in any key order. Then
//! `ticks` counts up.
//!
//! Only tracked keys (sold or [tracked](MarketState::track_item) items, and tags) drift.
//! An item the market has never seen stays at its tag fallback.
//!
//! **External pressure seam:** [`tick_with`] also takes a list of [`PricePressure`]s,
//! multipliers on item or tag indices applied after recovery and drift. Nothing produces
//! them yet; later they carry outside influence such as other players' sales or simulated
//! demand. [`tick`] is `tick_with` with an empty list.
//!
//! # Future: storefront and auction (not built)
//!
//! Crafted items and gear will be *listed* rather than quick-sold: a `Listing { item,
//! count, ask }` placed in a player's storefront or an auction, kept in `MarketState`, and
//! resolved on `tick_with` against simulated demand (the listing's ask versus the item's
//! index), producing sales and leftover listings. That resolution is the same seam as
//! [`PricePressure`]: listings that sell push their index down like quick-sales do. Base
//! materials stay quick-sell only. None of this exists yet; nothing in the current types
//! needs to change for it beyond adding a field to `MarketState` (it is `#[serde(default)]`,
//! so old saves still load).
//!
//! # Persistence
//!
//! [`MarketState`] and [`MarketSettings`] are serde types. The state belongs in the player
//! profile; it uses sorted maps, so it serializes the same way every time.

mod item;
#[cfg(feature = "items")]
mod items;
mod quote;
mod settings;
mod state;
#[cfg(test)]
mod tests;
mod tick;

pub use item::{MarketItem, Priced, SaleLine};
#[cfg(feature = "items")]
pub use items::{UnknownItem, charge_factor, sale_lines, unit_value};
pub use quote::{Quote, QuoteLine, StaleQuote, commit, quote};
pub use settings::MarketSettings;
pub use state::{MarketState, PriceKey};
pub use tick::{PricePressure, tick, tick_with};
