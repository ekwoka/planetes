//! Items as data: a RON [`ItemCatalog`] of [`ItemDef`]s, [`ItemInstance`]s with
//! deterministic [`ItemUid`]s, and depth-scaled [`LootTable`]s.
//!
//! The crate is pure (no `bevy_ecs`): where items are in the world, how they are stowed
//! and what they sell for are up to other crates (`planetes_props`, `planetes_inventory`,
//! `planetes_market`).
//!
//! ```
//! use planetes_items::{DEFAULT_LOOT_TABLE, ItemCatalog, ItemUidSource};
//! use rand::SeedableRng;
//! use rand::rngs::StdRng;
//!
//! let catalog = ItemCatalog::default_catalog();
//! let wire = catalog.get("copper_wire").unwrap();
//! assert_eq!(wire.name, "Copper Wire");
//!
//! // One loot spawn in a depth-3 room, reproducible from the run seed.
//! let run_seed = 42;
//! let mut uids = ItemUidSource::new(run_seed);
//! let mut rng = StdRng::seed_from_u64(run_seed);
//! let items = catalog.roll_loot(DEFAULT_LOOT_TABLE, 3, &mut rng, &mut uids).unwrap();
//! # let _ = items;
//! ```
//!
//! # Items
//!
//! An [`ItemDef`] is one kind of item: id, name, [`ItemCategory`], [`Rarity`], base value
//! (credits), mass (kg), grid footprint (`size`, or `None` for hand-carry only), max
//! `stack`, the `prop` shape the world draws it as, `tags`, and typed params per category
//! (`container` grid, [`ToolParams`], [`ConsumableParams`]).
//!
//! An [`ItemInstance`] is one stack of a def: `uid`, `def` id, `count` and a small
//! [`ItemState`] (charge). The same value travels between the world, grids and saves.
//!
//! **Bags.** A bag's contents are not part of its `ItemInstance`. Only an *empty* bag may
//! be placed in a grid, so the one bag that holds anything is the equipped one, which
//! `planetes_inventory` stores as a `Bag` (instance + grid). This keeps `ItemInstance`
//! plain data, with no recursion and no dependency cycle between the two crates (a generic
//! `ItemInstance<Contents>` would infect every signature for a case the rules forbid).
//!
//! # Uids
//!
//! [`ItemUid::new`]`(seed, index)` is a documented SplitMix64 step over a scrambled seed,
//! so uids are the same on every machine for the same run. Hand them out with an
//! [`ItemUidSource`]; give each spawn source its own salted seed.
//!
//! # Loot
//!
//! Loot tables are named and live in the catalog file (`loot_tables`), so one validation
//! pass checks every item and nested table they name. [`roll`] (or
//! [`ItemCatalog::roll_loot`]) draws `rolls` times from a table; each draw picks an
//! eligible [`LootEntry`] (an item with a count range, a nested table, or nothing) by
//! weight. Weights scale by depth through the table's [`RarityCurve`]: one
//! [`DepthCurve`] per rarity, so deeper rooms can fade commons out and bring rares in.
//! Nested tables inherit the curve unless they set their own. Rolls only use the given
//! `rng` and uid source, so they are reproducible per seed.
//!
//! # Catalog
//!
//! See `assets/items/default.items.ron` for a commented example, embedded as
//! [`ItemCatalog::default_catalog`]; its `"station"` table ([`DEFAULT_LOOT_TABLE`]) rolls
//! one station loot spawn. [`ItemCatalog::validate`] lists what is rejected.
//!
//! # Bevy
//!
//! With the `bevy` feature (default), [`ItemCatalog`] is an `Asset` and [`ItemsPlugin`]
//! (or [`register`]) adds a loader for `*.items.ron` files.

mod catalog;
mod id;
mod instance;
mod loot;
#[cfg(feature = "bevy")]
mod plugin;
#[cfg(test)]
mod tests;

pub use catalog::{
    CatalogError, ConsumableParams, DEFAULT_CATALOG_RON, DEFAULT_LOOT_TABLE, ItemCatalog,
    ItemCategory, ItemDef, ItemProblem, Rarity, ToolKind, ToolParams,
};
pub use id::{ItemId, ItemUid, ItemUidSource};
pub use instance::{ItemInstance, ItemState};
pub use loot::{
    CountRange, DepthCurve, LootDrop, LootEntry, LootProblem, LootTable, RarityCurve, roll,
};
#[cfg(feature = "bevy")]
pub use plugin::{ItemCatalogLoadError, ItemCatalogLoader, ItemsPlugin, register};
