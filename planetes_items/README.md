# planetes_items

Items as data: a RON item catalog, item instances with deterministic ids, and depth-scaled loot tables.

Item defs (id, name, category, rarity, base value, mass, grid footprint, stack size, prop shape key, tags, and container/tool/consumable params) and named loot tables come from a commented RON catalog; the default one is `assets/items/default.items.ron`, also embedded as `ItemCatalog::default_catalog()`.

```rust
use planetes_items::{DEFAULT_LOOT_TABLE, ItemCatalog, ItemUidSource};
use rand::SeedableRng;
use rand::rngs::StdRng;

let catalog = ItemCatalog::default_catalog();
let mut uids = ItemUidSource::new(run_seed);
let mut rng = StdRng::seed_from_u64(run_seed);
// One loot spawn in a room at depth 3.
let items = catalog.roll_loot(DEFAULT_LOOT_TABLE, 3, &mut rng, &mut uids).unwrap();
```

`ItemUid::new(seed, index)` is a documented SplitMix64 step over a scrambled seed, so the same run spawns the same uids everywhere. Loot tables pick weighted entries (an item with a count range, a nested table, or nothing); weights scale by room depth through a per-rarity curve, so deeper rooms drop rarer items.

A bag's contents are not part of its `ItemInstance`: only empty bags go in grids, and `planetes_inventory` keeps the equipped bag as a `Bag` (instance + grid). See the crate docs for why.

The crate is pure and deterministic; it doesn't touch `bevy_ecs`. With the `bevy` feature (default), `ItemCatalog` is an asset and `ItemsPlugin` registers a loader for `*.items.ron` files. Depends only on the Bevy subcrates it uses (`bevy_math`, plus `bevy_app`/`bevy_asset`/`bevy_reflect` for the `bevy` feature).
