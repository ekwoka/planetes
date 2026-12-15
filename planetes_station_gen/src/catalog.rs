//! The RON room catalog: room/hallway templates and their validation.

use std::fmt;

use bevy_math::UVec3;
use serde::{Deserialize, Serialize};

use crate::grid::{Facing, rotate_cell, rotate_size};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RoomKind {
    Hallway,
    Room,
}

/// Where a doorway can attach: face `facing` of local cell `cell` (in the unrotated def).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectorDef {
    pub cell: UVec3,
    pub facing: Facing,
}

impl ConnectorDef {
    /// This connector after rotating its def (of unrotated `size`) by `quarter_turns`.
    pub fn rotated(self, size: UVec3, quarter_turns: u8) -> Self {
        Self {
            cell: rotate_cell(self.cell, size, quarter_turns),
            facing: self.facing.rotated(quarter_turns),
        }
    }
}

/// One room/hallway template, as written in the RON catalog.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoomDef {
    pub name: String,
    pub kind: RoomKind,
    /// Size in grid cells (x, y, z), unrotated.
    pub size: UVec3,
    pub connectors: Vec<ConnectorDef>,
    /// Relative chance of picking this def among the defs that fit. `0` disables it.
    /// Multiplied by `GenSettings::hallway_weight` or `room_weight` by kind. Default `1.0`.
    #[serde(default = "default_weight")]
    pub weight: f32,
    /// Max loot spawns in this def. Each slot spawns with `GenSettings::loot_chance` (plus
    /// the depth bonus). Default `0`.
    #[serde(default)]
    pub loot_slots: u32,
}

fn default_weight() -> f32 {
    1.0
}

impl RoomDef {
    /// Size after `quarter_turns` counter-clockwise quarter turns.
    pub fn rotated_size(&self, quarter_turns: u8) -> UVec3 {
        rotate_size(self.size, quarter_turns)
    }

    /// Connectors after `quarter_turns`, in the same order as [`RoomDef::connectors`].
    /// Cells are local to the rotated footprint.
    pub fn rotated_connectors(&self, quarter_turns: u8) -> impl Iterator<Item = ConnectorDef> + '_ {
        self.connectors
            .iter()
            .map(move |c| c.rotated(self.size, quarter_turns))
    }
}

/// The whole RON catalog.
///
/// With the `bevy` feature this is an `Asset`, loaded from `*.rooms.ron` files by
/// [`RoomCatalogLoader`](crate::RoomCatalogLoader).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_asset::Asset, bevy_reflect::TypePath))]
#[serde(deny_unknown_fields)]
pub struct RoomCatalog {
    pub rooms: Vec<RoomDef>,
}

/// The source of [`RoomCatalog::default_catalog`], `assets/station/default.rooms.ron`.
pub const DEFAULT_CATALOG_RON: &str = include_str!("../../assets/station/default.rooms.ron");

impl RoomCatalog {
    /// Parses a RON catalog and [validates](RoomCatalog::validate) it.
    pub fn from_ron(source: &str) -> Result<Self, CatalogError> {
        let catalog: Self = ron::from_str(source).map_err(CatalogError::Parse)?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// The catalog shipped at `assets/station/default.rooms.ron`, embedded at compile time.
    pub fn default_catalog() -> Self {
        // Checked by the `default_catalog_parses` unit test.
        Self::from_ron(DEFAULT_CATALOG_RON).expect("the embedded default catalog is valid")
    }

    /// Checks that every def can be placed. Rejects:
    /// - an empty catalog;
    /// - a def with a zero size on any axis;
    /// - a def with no connectors (it could never attach to anything);
    /// - a connector whose cell is outside the def's size;
    /// - a connector on a face that is not on the def's outer boundary;
    /// - the same connector listed twice;
    /// - a negative or non-finite weight.
    ///
    /// A catalog without any 1-connector def is allowed: branches still end, because any
    /// connector left unconnected gets a closed door. Such a catalog just never ends a
    /// branch with a dedicated dead-end piece.
    pub fn validate(&self) -> Result<(), CatalogError> {
        if self.rooms.is_empty() {
            return Err(CatalogError::Empty);
        }
        for (index, def) in self.rooms.iter().enumerate() {
            let invalid = |problem| CatalogError::InvalidRoom {
                index,
                name: def.name.clone(),
                problem,
            };
            if def.size.cmpeq(UVec3::ZERO).any() {
                return Err(invalid(RoomProblem::ZeroSize));
            }
            if !def.weight.is_finite() || def.weight < 0.0 {
                return Err(invalid(RoomProblem::BadWeight(def.weight)));
            }
            if def.connectors.is_empty() {
                return Err(invalid(RoomProblem::NoConnectors));
            }
            for (connector, c) in def.connectors.iter().enumerate() {
                if c.cell.cmpge(def.size).any() {
                    return Err(invalid(RoomProblem::ConnectorOutside { connector }));
                }
                if !c.facing.is_boundary(c.cell, def.size) {
                    return Err(invalid(RoomProblem::ConnectorNotOnBoundary { connector }));
                }
                if def.connectors[..connector].contains(c) {
                    return Err(invalid(RoomProblem::DuplicateConnector { connector }));
                }
            }
        }
        Ok(())
    }
}

/// Why a catalog failed to load.
#[derive(Debug)]
pub enum CatalogError {
    /// The RON did not parse into a catalog.
    Parse(ron::error::SpannedError),
    /// The catalog has no defs.
    Empty,
    /// Def `index` (named `name`) is unusable.
    InvalidRoom {
        index: usize,
        name: String,
        problem: RoomProblem,
    },
}

/// What is wrong with one [`RoomDef`]. `connector` indexes [`RoomDef::connectors`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RoomProblem {
    ZeroSize,
    BadWeight(f32),
    NoConnectors,
    ConnectorOutside { connector: usize },
    ConnectorNotOnBoundary { connector: usize },
    DuplicateConnector { connector: usize },
}

impl fmt::Display for RoomProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroSize => write!(f, "size has a zero axis"),
            Self::BadWeight(w) => write!(f, "weight {w} is negative or not finite"),
            Self::NoConnectors => write!(f, "has no connectors"),
            Self::ConnectorOutside { connector } => {
                write!(f, "connector {connector}'s cell is outside the size")
            }
            Self::ConnectorNotOnBoundary { connector } => write!(
                f,
                "connector {connector}'s facing is not on the room's outer boundary"
            ),
            Self::DuplicateConnector { connector } => {
                write!(f, "connector {connector} is listed twice")
            }
        }
    }
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "room catalog RON error: {e}"),
            Self::Empty => write!(f, "room catalog has no rooms"),
            Self::InvalidRoom {
                index,
                name,
                problem,
            } => write!(f, "room catalog def {index} ({name:?}): {problem}"),
        }
    }
}

impl std::error::Error for CatalogError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Parse(e) => Some(e),
            _ => None,
        }
    }
}
