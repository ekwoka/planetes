//! Bevy integration: [`RoomCatalog`] as an asset loaded from `*.rooms.ron`.

use bevy_app::{App, Plugin};
use bevy_asset::io::Reader;
use bevy_asset::{AssetApp, AssetLoader, LoadContext};
use bevy_reflect::TypePath;

use crate::catalog::{CatalogError, RoomCatalog};

/// Registers the [`RoomCatalog`] asset and its `*.rooms.ron` loader. Needs Bevy's
/// `AssetPlugin` (part of `DefaultPlugins`). Same as calling [`register`].
pub struct StationGenPlugin;

impl Plugin for StationGenPlugin {
    fn build(&self, app: &mut App) {
        register(app);
    }
}

/// Registers the [`RoomCatalog`] asset and its `*.rooms.ron` loader on `app`.
pub fn register(app: &mut App) {
    app.init_asset::<RoomCatalog>()
        .register_asset_loader(RoomCatalogLoader);
}

/// Loads `*.rooms.ron` files with [`RoomCatalog::from_ron`] (so they are validated).
#[derive(Default, TypePath)]
pub struct RoomCatalogLoader;

/// Why a `*.rooms.ron` asset failed to load.
#[derive(Debug)]
pub enum RoomCatalogLoadError {
    Io(std::io::Error),
    Utf8(std::str::Utf8Error),
    Catalog(CatalogError),
}

impl std::fmt::Display for RoomCatalogLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "could not read room catalog: {e}"),
            Self::Utf8(e) => write!(f, "room catalog is not UTF-8: {e}"),
            Self::Catalog(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for RoomCatalogLoadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Utf8(e) => Some(e),
            Self::Catalog(e) => Some(e),
        }
    }
}

impl AssetLoader for RoomCatalogLoader {
    type Asset = RoomCatalog;
    type Settings = ();
    type Error = RoomCatalogLoadError;

    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _load_context: &mut LoadContext<'_>,
    ) -> Result<RoomCatalog, RoomCatalogLoadError> {
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(RoomCatalogLoadError::Io)?;
        let source = std::str::from_utf8(&bytes).map_err(RoomCatalogLoadError::Utf8)?;
        RoomCatalog::from_ron(source).map_err(RoomCatalogLoadError::Catalog)
    }

    fn extensions(&self) -> &[&str] {
        &["rooms.ron"]
    }
}
