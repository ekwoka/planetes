# planetes_market

A dynamic quick-sell price model. Prices react to what you sell, and recover and drift once per completed run.

`MarketState` keeps a price index (a multiplier on base value, 1.0 = base) per item id and per tag bucket. An item without its own index prices at the mean of its known tag indices, or 1.0. Every index stays within `MarketSettings::floor..=ceiling`.

```rust
use planetes_market::{MarketItem, MarketSettings, MarketState, SaleLine, commit, quote, tick};

let settings = MarketSettings::default();
let mut market = MarketState::default();
let tags = vec!["metal".to_string()];
let wire = MarketItem { id: "copper_wire", base_value: 40, tags: &tags };

let q = quote(&market, &settings, &[SaleLine { item: wire, count: 20 }]); // per-unit prices fall
commit(&mut market, &q).unwrap(); // pay out q.total; future prices are lower too
tick(&mut market, &settings, run_seed); // once per completed run: recover toward 1.0 + seeded drift
```

- `quote` prices a batch with in-batch sale pressure: each unit multiplies its item's index by `1 - pressure_per_unit`, so dumping lowers your own price. Unit prices are `round(base_value * index)` credits, at least 1.
- `commit` writes the pressure back (items, and a share of it to their tags). Quotes made against an older state revision are refused.
- `tick` mean-reverts every tracked index and adds drift hashed from `(seed, ticks, key)`, so it is deterministic. `tick_with` also takes `PricePressure`s, the seam for outside influence (other players, storefront/auction listings resolved on tick) later.

By default the crate knows no item catalog: items come in as `MarketItem` views or through the `Priced` trait. `MarketState` and `MarketSettings` are serde types; the state is meant to live in the player profile.

The optional `items` feature depends on `planetes_items` (without its `bevy` feature) and implements `Priced` for `ItemDef`, so quotes are keyed by item id with the def's tags as fallback. `sale_lines(&catalog, &instances)` turns `ItemInstance`s into sale lines, one per instance and in order. It prices charge: a tool or multi-use consumable sells at `base_value * (0.5 + 0.5 * charge_fraction)`, so an empty cutter fetches half what a full one does. Sale pressure stays per item id.

Pure and deterministic, no ECS; depends only on `serde` (plus `planetes_items` with `items`).
