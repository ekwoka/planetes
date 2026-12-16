//! The item catalog, as one system parameter.
//!
//! The game uses the same catalog the station rolls its loot from:
//! `planetes_station`'s [`StationItems`] (the `items/default.items.ron` asset, or the
//! embedded default until it has loaded). [`Catalog`] wraps it so systems don't each take
//! two resources, and falls back to the embedded default when the station isn't there at
//! all (headless tests).

use std::sync::LazyLock;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use planetes_items::ItemCatalog;
use planetes_station::StationItems;

/// [`ItemCatalog::default_catalog`], parsed once.
static DEFAULT_CATALOG: LazyLock<ItemCatalog> = LazyLock::new(ItemCatalog::default_catalog);

/// The game's item catalog: see the [module docs](self).
#[derive(SystemParam)]
pub struct Catalog<'w> {
    items: Option<Res<'w, StationItems>>,
    assets: Option<Res<'w, Assets<ItemCatalog>>>,
}

impl Catalog<'_> {
    /// The loaded catalog asset, else the station's fallback, else the embedded default.
    pub fn get(&self) -> &ItemCatalog {
        match (&self.items, &self.assets) {
            (Some(items), Some(assets)) => items.get(assets),
            (Some(items), None) => &items.fallback,
            (None, _) => &DEFAULT_CATALOG,
        }
    }
}
