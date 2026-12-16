//! The RON item catalog: item defs, their loot tables, and validation.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use bevy_math::UVec2;
use serde::{Deserialize, Serialize};

use crate::id::{ItemId, ItemUid};
use crate::instance::{ItemInstance, ItemState};
use crate::loot::{LootProblem, LootTable, validate_tables};

/// What kind of thing an item is. Drives where it can go (only `Container`s carry a bag
/// grid, only `Tool`s go in the hands) and which market bucket it falls into.
///
/// Serialized by name, so new variants (`Weapon`, `Ammo`) can be added later without
/// breaking existing catalogs or saves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ItemCategory {
    /// Raw salvage sold by weight: scrap, wire, sheets.
    Material,
    /// Working parts: boards, servos, cells, and large machinery.
    Component,
    /// Information: chips, recorders.
    Data,
    /// Used up from the inventory or tool belt: needs [`ItemDef::consumable`].
    Consumable,
    /// Equipped in the hands and used: needs [`ItemDef::tool`].
    Tool,
    /// A bag with its own grid: needs [`ItemDef::container`].
    Container,
    /// Worn equipment (suit parts, armor). No typed params yet.
    Gear,
    /// Everyday objects found lying around: worth little.
    Junk,
}

/// How rare an item is. Loot tables scale weights per rarity by depth, see
/// [`RarityCurve`](crate::RarityCurve). Ordered from most to least common.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Rarity {
    #[default]
    Common,
    Uncommon,
    Rare,
    Exotic,
}

impl Rarity {
    pub const ALL: [Rarity; 4] = [Self::Common, Self::Uncommon, Self::Rare, Self::Exotic];
}

/// What a [`ToolParams`] tool does. The behavior itself is up to the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolKind {
    /// Cuts sealed doors, locks and wires; `charge` is fuel.
    Cutter,
    /// Reveals items and hazards nearby; `charge` is battery.
    Scanner,
    /// Seals breaches and patches the suit; `charge` is patches left.
    PatchKit,
}

/// Params of a [`ItemCategory::Tool`] item.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolParams {
    pub kind: ToolKind,
    /// Charge (fuel, battery, patches) of a fresh instance; [`ItemState::charge`] starts
    /// here. Must be positive.
    pub max_charge: f32,
    /// Charge spent per use (or per second, for tools the game uses continuously). Must not
    /// be negative.
    pub use_cost: f32,
    /// The instance is used up (removed) when its charge runs out, instead of staying as an
    /// empty tool to recharge. Default `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub consumed_when_empty: bool,
}

/// Params of a [`ItemCategory::Consumable`] item: what one use restores. Units are the
/// survival stats' own (e.g. seconds of oxygen, fractions of suit integrity); all default
/// to `0` and must not be negative.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConsumableParams {
    #[serde(default, skip_serializing_if = "is_zero")]
    pub oxygen: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub suit_repair: f32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub health: f32,
    /// Uses per item (at least 1). With more than 1, each instance tracks the uses left in
    /// [`ItemState::charge`], and the def must not stack. Default `1`.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub charges: u16,
}

/// One item template, as written in the RON catalog.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemDef {
    /// Stable id, unique in the catalog. See [`ItemId`].
    pub id: ItemId,
    /// Display name.
    pub name: String,
    /// Flavor text for the UI. Default empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub category: ItemCategory,
    /// Default [`Rarity::Common`].
    #[serde(default)]
    pub rarity: Rarity,
    /// Value in credits of one item, before the market's price index.
    pub base_value: u32,
    /// Mass of one item, in kilograms. Finite and not negative.
    pub mass: f32,
    /// Grid footprint in cells (width, height), unrotated. `None` means the item never goes
    /// in a grid: it is carried by hand (or pushed) as a physical prop. Default `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<UVec2>,
    /// Max items in one stack, at least 1. Default `1` (doesn't stack).
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub stack: u16,
    /// Key of the prop shape the world renders this item as. Opaque here: the prop crate
    /// owns the shape registry.
    pub prop: String,
    /// Free-form buckets for the market, crafting and loot (e.g. `"metal"`, `"electronics"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// The bag grid (width, height) of a [`ItemCategory::Container`]. Required on
    /// containers, rejected on anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<UVec2>,
    /// Required on [`ItemCategory::Tool`], rejected on anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolParams>,
    /// Required on [`ItemCategory::Consumable`], rejected on anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumable: Option<ConsumableParams>,
}

fn one() -> u16 {
    1
}

fn is_one(n: &u16) -> bool {
    *n == 1
}

fn is_zero(x: &f32) -> bool {
    *x == 0.0
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl ItemDef {
    /// The footprint in a grid, swapped when `rotated`. `None` for hand-carry items.
    pub fn footprint(&self, rotated: bool) -> Option<UVec2> {
        self.size
            .map(|s| if rotated { UVec2::new(s.y, s.x) } else { s })
    }

    /// Whether this item can go in a grid at all (it has a `size`).
    pub fn is_stowable(&self) -> bool {
        self.size.is_some()
    }

    /// Whether more than one fits in a stack.
    pub fn is_stackable(&self) -> bool {
        self.stack > 1
    }

    /// Whether `tag` is one of [`ItemDef::tags`].
    pub fn has_tag(&self, tag: &str) -> bool {
        self.tags.iter().any(|t| t == tag)
    }

    /// The charge a fresh instance starts with: the tool's `max_charge`, or the consumable's
    /// `charges` when it has more than one. `None` when instances don't track charge.
    pub fn initial_charge(&self) -> Option<f32> {
        if let Some(tool) = self.tool {
            return Some(tool.max_charge);
        }
        match self.consumable {
            Some(c) if c.charges > 1 => Some(f32::from(c.charges)),
            _ => None,
        }
    }

    /// The [`ItemState`] of a fresh instance.
    pub fn initial_state(&self) -> ItemState {
        ItemState {
            charge: self.initial_charge(),
            loaner: false,
        }
    }

    /// A fresh instance of this def. `count` is not checked against [`ItemDef::stack`].
    pub fn instance(&self, uid: ItemUid, count: u16) -> ItemInstance {
        ItemInstance {
            uid,
            def: self.id.clone(),
            count,
            state: self.initial_state(),
        }
    }

    fn problem(&self) -> Option<ItemProblem> {
        use ItemCategory as C;
        if self.id.0.is_empty() {
            return Some(ItemProblem::EmptyId);
        }
        if self.id.0.chars().any(char::is_whitespace) {
            return Some(ItemProblem::IdWhitespace);
        }
        if self.name.trim().is_empty() {
            return Some(ItemProblem::EmptyName);
        }
        if self.prop.trim().is_empty() {
            return Some(ItemProblem::EmptyProp);
        }
        if !self.mass.is_finite() || self.mass < 0.0 {
            return Some(ItemProblem::BadMass(self.mass));
        }
        if self.size.is_some_and(|s| s.cmpeq(UVec2::ZERO).any()) {
            return Some(ItemProblem::ZeroSize);
        }
        if self.stack == 0 {
            return Some(ItemProblem::ZeroStack);
        }
        match (self.category, self.container) {
            (C::Container, None) => return Some(ItemProblem::MissingParams("container")),
            (C::Container, Some(grid)) if grid.cmpeq(UVec2::ZERO).any() => {
                return Some(ItemProblem::ZeroContainer);
            }
            (C::Container, Some(_)) if self.stack > 1 => {
                return Some(ItemProblem::StackedContainer);
            }
            // A bag must hold more cells than it takes up, or stowing it gains nothing (and
            // a bag as large as its own grid could otherwise hold an empty copy of itself).
            (C::Container, Some(grid))
                if self
                    .size
                    .is_some_and(|size| size.element_product() >= grid.element_product()) =>
            {
                return Some(ItemProblem::ContainerNotLarger {
                    size: self.size.unwrap_or_default(),
                    grid,
                });
            }
            (C::Container, Some(_)) | (_, None) => {}
            (_, Some(_)) => return Some(ItemProblem::UnexpectedParams("container")),
        }
        match (self.category, self.tool) {
            (C::Tool, None) => return Some(ItemProblem::MissingParams("tool")),
            (C::Tool, Some(t)) => {
                if !t.max_charge.is_finite() || t.max_charge <= 0.0 {
                    return Some(ItemProblem::BadParam("tool.max_charge must be positive"));
                }
                if !t.use_cost.is_finite() || t.use_cost < 0.0 {
                    return Some(ItemProblem::BadParam("tool.use_cost must not be negative"));
                }
            }
            (_, None) => {}
            (_, Some(_)) => return Some(ItemProblem::UnexpectedParams("tool")),
        }
        match (self.category, self.consumable) {
            (C::Consumable, None) => return Some(ItemProblem::MissingParams("consumable")),
            (C::Consumable, Some(c)) => {
                if [c.oxygen, c.suit_repair, c.health]
                    .iter()
                    .any(|x| !x.is_finite() || *x < 0.0)
                {
                    return Some(ItemProblem::BadParam(
                        "consumable effects must be finite and not negative",
                    ));
                }
                if c.charges == 0 {
                    return Some(ItemProblem::BadParam(
                        "consumable.charges must be at least 1",
                    ));
                }
            }
            (_, None) => {}
            (_, Some(_)) => return Some(ItemProblem::UnexpectedParams("consumable")),
        }
        if self.stack > 1 && self.initial_charge().is_some() {
            return Some(ItemProblem::ChargedStack);
        }
        None
    }
}

/// The plain data of an [`ItemCatalog`], as written in RON. `ItemCatalog` (de)serializes
/// through this and builds its id index on the way in.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogData {
    items: Vec<ItemDef>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    loot_tables: BTreeMap<String, LootTable>,
}

/// The whole RON catalog: every [`ItemDef`], plus named [`LootTable`]s over them.
///
/// Loot tables live in the catalog file (`loot_tables: { "station": (...) }`) rather than in
/// their own asset, so one validation pass checks every item and nested table they name,
/// and a loaded catalog can always roll its tables. A game that wants different loot over
/// the same items ships another catalog file.
///
/// Fields are private so the id index can't go stale: build one with
/// [`ItemCatalog::new`] or [`ItemCatalog::from_ron`].
///
/// With the `bevy` feature this is an `Asset`, loaded from `*.items.ron` files by
/// [`ItemCatalogLoader`](crate::ItemCatalogLoader).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[cfg_attr(feature = "bevy", derive(bevy_asset::Asset, bevy_reflect::TypePath))]
#[serde(from = "CatalogData", into = "CatalogData")]
pub struct ItemCatalog {
    items: Vec<ItemDef>,
    loot_tables: BTreeMap<String, LootTable>,
    index: HashMap<ItemId, usize>,
}

impl From<CatalogData> for ItemCatalog {
    fn from(data: CatalogData) -> Self {
        let mut index = HashMap::with_capacity(data.items.len());
        for (i, def) in data.items.iter().enumerate() {
            index.entry(def.id.clone()).or_insert(i);
        }
        Self {
            items: data.items,
            loot_tables: data.loot_tables,
            index,
        }
    }
}

impl From<ItemCatalog> for CatalogData {
    fn from(catalog: ItemCatalog) -> Self {
        Self {
            items: catalog.items,
            loot_tables: catalog.loot_tables,
        }
    }
}

impl PartialEq for ItemCatalog {
    fn eq(&self, other: &Self) -> bool {
        self.items == other.items && self.loot_tables == other.loot_tables
    }
}

/// The source of [`ItemCatalog::default_catalog`], `assets/items/default.items.ron`.
pub const DEFAULT_CATALOG_RON: &str = include_str!("../../assets/items/default.items.ron");

/// The loot table in the default catalog that rolls one station loot spawn.
pub const DEFAULT_LOOT_TABLE: &str = "station";

impl ItemCatalog {
    /// Builds and [validates](ItemCatalog::validate) a catalog.
    pub fn new(
        items: Vec<ItemDef>,
        loot_tables: BTreeMap<String, LootTable>,
    ) -> Result<Self, CatalogError> {
        let catalog = Self::from(CatalogData { items, loot_tables });
        catalog.validate()?;
        Ok(catalog)
    }

    /// Parses a RON catalog and [validates](ItemCatalog::validate) it.
    pub fn from_ron(source: &str) -> Result<Self, CatalogError> {
        let catalog: Self = ron::from_str(source).map_err(CatalogError::Parse)?;
        catalog.validate()?;
        Ok(catalog)
    }

    /// Writes the catalog as pretty RON, which [`from_ron`](Self::from_ron) reads back.
    pub fn to_ron(&self) -> Result<String, ron::Error> {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())
    }

    /// The catalog shipped at `assets/items/default.items.ron`, embedded at compile time.
    pub fn default_catalog() -> Self {
        // Checked by the `default_catalog_loads` unit test.
        Self::from_ron(DEFAULT_CATALOG_RON).expect("the embedded default catalog is valid")
    }

    /// Every def, in file order.
    pub fn items(&self) -> &[ItemDef] {
        &self.items
    }

    /// The def with this id.
    pub fn get(&self, id: &str) -> Option<&ItemDef> {
        self.index.get(id).map(|&i| &self.items[i])
    }

    /// Whether a def has this id.
    pub fn contains(&self, id: &str) -> bool {
        self.index.contains_key(id)
    }

    /// Every loot table, by name.
    pub fn loot_tables(&self) -> &BTreeMap<String, LootTable> {
        &self.loot_tables
    }

    /// The loot table named `name`.
    pub fn loot_table(&self, name: &str) -> Option<&LootTable> {
        self.loot_tables.get(name)
    }

    /// A fresh instance of item `id` (see [`ItemDef::instance`]), or `None` if no def has
    /// that id.
    pub fn instance(&self, id: &str, uid: ItemUid, count: u16) -> Option<ItemInstance> {
        self.get(id).map(|def| def.instance(uid, count))
    }

    /// The def of `item`.
    pub fn def_of(&self, item: &ItemInstance) -> Option<&ItemDef> {
        self.get(item.def.as_str())
    }

    /// Mass of `item` (its whole stack), in kilograms. `0` for unknown defs.
    pub fn mass_of(&self, item: &ItemInstance) -> f32 {
        self.def_of(item)
            .map_or(0.0, |def| def.mass * f32::from(item.count))
    }

    /// Base value of `item` (its whole stack), in credits. `0` for unknown defs.
    pub fn value_of(&self, item: &ItemInstance) -> u64 {
        self.def_of(item)
            .map_or(0, |def| u64::from(def.base_value) * u64::from(item.count))
    }

    /// Checks every def and loot table. Rejects:
    /// - a catalog with no items;
    /// - an empty id, an id with whitespace, or an id used twice;
    /// - an empty `name` or `prop`;
    /// - a negative or non-finite `mass`;
    /// - a `size` with a zero axis, or a `stack` of 0;
    /// - `container`, `tool` or `consumable` params missing on the category that needs
    ///   them (`Container`, `Tool`, `Consumable`), or present on any other category;
    /// - a `container` grid with a zero axis, or a stackable container;
    /// - a container whose own footprint (`size`) covers as many cells as its grid or more:
    ///   a bag must add capacity. (A hand-carry container, with no `size`, is not checked.)
    ///   Whether a bag fits a particular grid (pockets, another bag, the stash) depends on
    ///   that grid, so it's checked when placing, not here;
    /// - a tool with a non-positive `max_charge` or a negative `use_cost`; a consumable with
    ///   a negative effect or 0 `charges`;
    /// - a stackable def whose instances track charge (a tool, or a consumable with more
    ///   than one charge): stacks only merge items in the same state;
    /// - in a loot table: an unknown item or table, a cycle of nested tables, a negative or
    ///   non-finite weight or curve, a count range with `min > max`, or a `max_depth` below
    ///   `min_depth`. See [`LootProblem`].
    pub fn validate(&self) -> Result<(), CatalogError> {
        if self.items.is_empty() {
            return Err(CatalogError::Empty);
        }
        for (index, def) in self.items.iter().enumerate() {
            let invalid = |problem| CatalogError::InvalidItem {
                index,
                id: def.id.clone(),
                problem,
            };
            if let Some(first) = self.items[..index].iter().position(|d| d.id == def.id) {
                return Err(invalid(ItemProblem::DuplicateId { first }));
            }
            if let Some(problem) = def.problem() {
                return Err(invalid(problem));
            }
        }
        validate_tables(self)
            .map_err(|(table, problem)| CatalogError::InvalidLootTable { table, problem })
    }
}

/// Why a catalog failed to load.
#[derive(Debug)]
pub enum CatalogError {
    /// The RON did not parse into a catalog.
    Parse(ron::error::SpannedError),
    /// The catalog has no items.
    Empty,
    /// Item `index` (with id `id`) is unusable.
    InvalidItem {
        index: usize,
        id: ItemId,
        problem: ItemProblem,
    },
    /// Loot table `table` is unusable.
    InvalidLootTable { table: String, problem: LootProblem },
}

/// What is wrong with one [`ItemDef`].
#[derive(Clone, Debug, PartialEq)]
pub enum ItemProblem {
    EmptyId,
    IdWhitespace,
    /// The id is already used by item `first`.
    DuplicateId {
        first: usize,
    },
    EmptyName,
    EmptyProp,
    BadMass(f32),
    ZeroSize,
    ZeroStack,
    /// The category needs these params (`"container"`, `"tool"`, `"consumable"`).
    MissingParams(&'static str),
    /// These params are only allowed on their own category.
    UnexpectedParams(&'static str),
    ZeroContainer,
    StackedContainer,
    /// A bag whose footprint `size` has at least as many cells as its `grid`.
    ContainerNotLarger {
        size: UVec2,
        grid: UVec2,
    },
    /// A tool or consumable param is out of range.
    BadParam(&'static str),
    ChargedStack,
}

impl fmt::Display for ItemProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyId => write!(f, "id is empty"),
            Self::IdWhitespace => write!(f, "id contains whitespace"),
            Self::DuplicateId { first } => write!(f, "id is already used by item {first}"),
            Self::EmptyName => write!(f, "name is empty"),
            Self::EmptyProp => write!(f, "prop is empty"),
            Self::BadMass(m) => write!(f, "mass {m} is negative or not finite"),
            Self::ZeroSize => write!(f, "size has a zero axis"),
            Self::ZeroStack => write!(f, "stack is 0 (use 1 for items that don't stack)"),
            Self::MissingParams(p) => write!(f, "its category needs `{p}` params"),
            Self::UnexpectedParams(p) => write!(f, "`{p}` params on the wrong category"),
            Self::ZeroContainer => write!(f, "container grid has a zero axis"),
            Self::StackedContainer => write!(f, "containers can't stack (stack must be 1)"),
            Self::ContainerNotLarger { size, grid } => write!(
                f,
                "container size {}x{} ({} cells) is not smaller than its {}x{} grid ({} cells)",
                size.x,
                size.y,
                size.element_product(),
                grid.x,
                grid.y,
                grid.element_product()
            ),
            Self::BadParam(msg) => write!(f, "{msg}"),
            Self::ChargedStack => write!(
                f,
                "instances track charge, so it can't stack (stack must be 1)"
            ),
        }
    }
}

impl fmt::Display for CatalogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(e) => write!(f, "item catalog RON error: {e}"),
            Self::Empty => write!(f, "item catalog has no items"),
            Self::InvalidItem { index, id, problem } => {
                write!(f, "item catalog def {index} ({:?}): {problem}", id.as_str())
            }
            Self::InvalidLootTable { table, problem } => {
                write!(f, "item catalog loot table {table:?}: {problem}")
            }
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
