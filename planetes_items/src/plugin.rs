//! Bevy integration: [`ItemCatalog`] as an asset loaded from `*.items.ron`.

use bevy_app::{App, Plugin};
use bevy_asset::io::Reader;
use bevy_asset::{AssetApp, AssetLoader, LoadContext};
use bevy_reflect::TypePath;

use crate::catalog::{CatalogError, ItemCatalog};

/// Registers the [`ItemCatalog`] asset and its `*.items.ron` loader. Needs Bevy's
/// `AssetPlugin` (part of `DefaultPlugins`). Same as calling [`register`].
pub struct ItemsPlugin;

impl Plugin for ItemsPlugin {
    fn build(&self, app: &mut App) {
        register(app);
    }
}

/// Registers the [`ItemCatalog`] asset and its `*.items.ron` loader on `app`.
pub fn register(app: &mut App) {
    app.init_asset::<ItemCatalog>()
        .register_asset_loader(ItemCatalogLoader);
}

/// Loads `*.items.ron` files with [`ItemCatalog::from_ron`] (so they are validated).
#[derive(Default, TypePath)]
pub struct ItemCatalogLoader;

/// Why a `*.items.ron` asset failed to load.
#[derive(Debug)]
pub enum ItemCatalogLoadError {
    Io(std::io::Error),
    Utf8(std::str::Utf8Error),
    Catalog(CatalogError),
}

impl std::fmt::Display for ItemCatalogLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "could not read item catalog: {e}"),
            Self::Utf8(e) => write!(f, "item catalog is not UTF-8: {e}"),
            Self::Catalog(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for ItemCatalogLoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Utf8(e) => Some(e),
            Self::Catalog(e) => Some(e),
        }
    }
}

impl AssetLoader for ItemCatalogLoader {
    type Asset = ItemCatalog;
    type Settings = ();
    type Error = ItemCatalogLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<ItemCatalog, ItemCatalogLoadError> {
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(ItemCatalogLoadError::Io)?;
        let source = std::str::from_utf8(&bytes).map_err(ItemCatalogLoadError::Utf8)?;
        ItemCatalog::from_ron(source).map_err(ItemCatalogLoadError::Catalog)
    }

    fn extensions(&self) -> &[&str] {
        &["items.ron"]
    }
}
