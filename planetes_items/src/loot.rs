//! Loot tables: weighted drops, nested tables and depth-scaled rarity.

use std::collections::BTreeSet;
use std::fmt;

use rand::{Rng, RngExt};
use serde::{Deserialize, Serialize};

use crate::catalog::{ItemCatalog, Rarity};
use crate::id::{ItemId, ItemUidSource};
use crate::instance::ItemInstance;

/// An inclusive range `(min, max)`, written `(1, 4)` in RON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CountRange(pub u16, pub u16);

impl CountRange {
    pub const ONE: Self = Self(1, 1);

    pub fn min(self) -> u16 {
        self.0
    }

    pub fn max(self) -> u16 {
        self.1
    }

    /// A uniform pick in `min..=max`. Draws from `rng` only when `min < max`.
    pub fn sample<R: Rng + ?Sized>(self, rng: &mut R) -> u16 {
        if self.0 >= self.1 {
            self.0
        } else {
            rng.random_range(self.0..=self.1)
        }
    }
}

impl Default for CountRange {
    fn default() -> Self {
        Self::ONE
    }
}

fn is_one_range(r: &CountRange) -> bool {
    *r == CountRange::ONE
}

/// A weight multiplier that changes with depth:
/// `clamp(base + per_depth * depth, min, max)`.
///
/// `depth` is the depth of the room the loot spawns in, as `planetes_station_gen` reports
/// it: steps from the entrance along the shortest open path, where every room *and every
/// hallway piece* is a step. That makes it much larger than a count of rooms: in the
/// default station generator, loot spawns sit at depths of roughly 2 to 33, with a median
/// around 12 and 90% at 20 or less. Tune `per_depth` so the curve is still moving across
/// that whole range rather than saturating after a handful of steps.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthCurve {
    /// The multiplier at depth 0. Default `1`.
    #[serde(default = "one_f32")]
    pub base: f32,
    /// Added per depth step; negative to fade out. Default `0`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub per_depth: f32,
    /// Lower clamp, not negative. Default `0`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min: f32,
    /// Upper clamp. Default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f32>,
}

fn one_f32() -> f32 {
    1.0
}

fn is_zero(x: &f32) -> bool {
    *x == 0.0
}

impl DepthCurve {
    /// A constant multiplier.
    pub const fn flat(value: f32) -> Self {
        Self {
            base: value,
            per_depth: 0.0,
            min: 0.0,
            max: None,
        }
    }

    /// The multiplier at `depth`, never negative.
    pub fn at(&self, depth: u32) -> f32 {
        let v = (self.base + self.per_depth * depth as f32).max(self.min);
        self.max.map_or(v, |max| v.min(max)).max(0.0)
    }

    fn is_valid(&self) -> bool {
        self.base.is_finite()
            && self.per_depth.is_finite()
            && self.min.is_finite()
            && self.min >= 0.0
            && self.max.is_none_or(|m| m.is_finite() && m >= self.min)
    }
}

impl Default for DepthCurve {
    fn default() -> Self {
        Self::flat(1.0)
    }
}

/// One [`DepthCurve`] per [`Rarity`]: how strongly a table favors each rarity at a depth.
/// Missing rarities default to a flat `1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RarityCurve {
    #[serde(default)]
    pub common: DepthCurve,
    #[serde(default)]
    pub uncommon: DepthCurve,
    #[serde(default)]
    pub rare: DepthCurve,
    #[serde(default)]
    pub exotic: DepthCurve,
}

impl RarityCurve {
    /// The curve for `rarity`.
    pub fn curve(&self, rarity: Rarity) -> &DepthCurve {
        match rarity {
            Rarity::Common => &self.common,
            Rarity::Uncommon => &self.uncommon,
            Rarity::Rare => &self.rare,
            Rarity::Exotic => &self.exotic,
        }
    }

    /// The weight multiplier for `rarity` at `depth`.
    pub fn at(&self, rarity: Rarity, depth: u32) -> f32 {
        self.curve(rarity).at(depth)
    }
}

/// What a [`LootEntry`] drops.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LootDrop {
    /// `count` of this item, split into stacks of at most its `stack`.
    Item(ItemId),
    /// Rolls the named table of the same catalog `count` times.
    Table(String),
    /// Nothing: weight here is the chance a roll comes up empty.
    Nothing,
}

/// One weighted option of a [`LootTable`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootEntry {
    pub drop: LootDrop,
    /// Relative chance among the table's entries, before rarity scaling. `0` disables the
    /// entry. Default `1`.
    #[serde(default = "one_f32")]
    pub weight: f32,
    /// How many items (for `Item`) or nested rolls (for `Table`), picked uniformly. Ignored
    /// for `Nothing`. Default `(1, 1)`.
    #[serde(default, skip_serializing_if = "is_one_range")]
    pub count: CountRange,
    /// The rarity whose curve scales this entry's weight. Defaults to the item's own rarity
    /// for `Item` entries; `Table` and `Nothing` entries are unscaled unless this is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<Rarity>,
    /// Only eligible at this depth or deeper. Default `0`.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub min_depth: u32,
    /// Only eligible at this depth or shallower. Default none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_depth: Option<u32>,
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

impl LootEntry {
    /// Whether the entry can be picked at `depth`.
    pub fn eligible(&self, depth: u32) -> bool {
        depth >= self.min_depth && self.max_depth.is_none_or(|max| depth <= max)
    }
}

/// A weighted loot table, stored by name in an [`ItemCatalog`].
///
/// Rolling it ([`roll`]) draws `rolls` times; each draw picks one eligible entry by weight.
/// An entry's weight at a depth is `weight * curve(rarity).at(depth)`, where the curve is
/// this table's `rarity` (or, if `None`, the one inherited from the table that rolled this
/// one; flat at the top). That is how deeper rooms shift drops toward rarer items.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LootTable {
    /// Draws per roll. Default `(1, 1)`.
    #[serde(default, skip_serializing_if = "is_one_range")]
    pub rolls: CountRange,
    /// Rarity weighting by depth. `None` inherits the rolling table's curve (flat for a
    /// table rolled directly).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rarity: Option<RarityCurve>,
    pub entries: Vec<LootEntry>,
}

/// Nested tables deeper than this are not rolled. Validated catalogs have no cycles, so
/// this only guards tables built by hand.
const MAX_NESTING: usize = 32;

/// Rolls `table` (of `catalog`) once for a loot spawn at `depth`.
///
/// Every item gets a fresh uid from `uids`, in drop order, so the same catalog, table,
/// depth, rng state and uid source always give the same items. Counts above an item's
/// `stack` come out as several full stacks plus the rest.
///
/// Unknown items and tables are skipped (a [validated](ItemCatalog::validate) catalog has
/// none), and so is a draw where no entry has weight at this depth.
///
/// ```
/// use planetes_items::{DEFAULT_LOOT_TABLE, ItemCatalog, ItemUidSource, roll};
/// use rand::SeedableRng;
/// use rand::rngs::StdRng;
///
/// let catalog = ItemCatalog::default_catalog();
/// let table = catalog.loot_table(DEFAULT_LOOT_TABLE).unwrap();
/// let mut uids = ItemUidSource::new(42);
/// let items = roll(&catalog, table, 3, &mut StdRng::seed_from_u64(42), &mut uids);
/// for item in &items {
///     assert!(catalog.contains(item.def.as_str()));
/// }
/// ```
pub fn roll<R: Rng + ?Sized>(
    catalog: &ItemCatalog,
    table: &LootTable,
    depth: u32,
    rng: &mut R,
    uids: &mut ItemUidSource,
) -> Vec<ItemInstance> {
    let mut out = Vec::new();
    roll_into(
        catalog,
        table,
        depth,
        &RarityCurve::default(),
        rng,
        uids,
        &mut out,
        0,
    );
    out
}

impl ItemCatalog {
    /// Rolls the loot table named `table` (see [`roll`]), or `None` if there is none.
    pub fn roll_loot<R: Rng + ?Sized>(
        &self,
        table: &str,
        depth: u32,
        rng: &mut R,
        uids: &mut ItemUidSource,
    ) -> Option<Vec<ItemInstance>> {
        self.loot_table(table)
            .map(|t| roll(self, t, depth, rng, uids))
    }
}

impl LootTable {
    /// Each entry's weight at `depth` under `curve` (0 for ineligible entries and unknown
    /// items), in entry order.
    pub fn weights(&self, catalog: &ItemCatalog, depth: u32, curve: &RarityCurve) -> Vec<f32> {
        let curve = self.rarity.as_ref().unwrap_or(curve);
        self.entries
            .iter()
            .map(|entry| {
                if !entry.eligible(depth) || entry.weight <= 0.0 {
                    return 0.0;
                }
                let rarity = match (&entry.drop, entry.rarity) {
                    (_, Some(r)) => Some(r),
                    (LootDrop::Item(id), None) => match catalog.get(id.as_str()) {
                        Some(def) => Some(def.rarity),
                        None => return 0.0,
                    },
                    _ => None,
                };
                entry.weight * rarity.map_or(1.0, |r| curve.at(r, depth))
            })
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
fn roll_into<R: Rng + ?Sized>(
    catalog: &ItemCatalog,
    table: &LootTable,
    depth: u32,
    inherited: &RarityCurve,
    rng: &mut R,
    uids: &mut ItemUidSource,
    out: &mut Vec<ItemInstance>,
    nesting: usize,
) {
    if nesting > MAX_NESTING {
        return;
    }
    let curve = table.rarity.as_ref().unwrap_or(inherited);
    let weights = table.weights(catalog, depth, curve);
    let total: f32 = weights.iter().sum();
    let rolls = table.rolls.sample(rng);
    if total <= 0.0 {
        return;
    }
    for _ in 0..rolls {
        let Some(entry) = pick(&table.entries, &weights, total, rng) else {
            continue;
        };
        match &entry.drop {
            LootDrop::Item(id) => {
                let Some(def) = catalog.get(id.as_str()) else {
                    continue;
                };
                let mut left = entry.count.sample(rng);
                while left > 0 {
                    let count = left.min(def.stack.max(1));
                    out.push(def.instance(uids.next_uid(), count));
                    left -= count;
                }
            }
            LootDrop::Table(name) => {
                let Some(nested) = catalog.loot_table(name) else {
                    continue;
                };
                for _ in 0..entry.count.sample(rng) {
                    roll_into(catalog, nested, depth, curve, rng, uids, out, nesting + 1);
                }
            }
            LootDrop::Nothing => {}
        }
    }
}

/// Picks an entry by weight. Draws one `f32` from `rng`.
fn pick<'a, R: Rng + ?Sized>(
    entries: &'a [LootEntry],
    weights: &[f32],
    total: f32,
    rng: &mut R,
) -> Option<&'a LootEntry> {
    let mut r = rng.random::<f32>() * total;
    let mut last = None;
    for (entry, &w) in entries.iter().zip(weights) {
        if w <= 0.0 {
            continue;
        }
        if r < w {
            return Some(entry);
        }
        r -= w;
        last = Some(entry);
    }
    // Float rounding can leave `r` just past the last weight.
    last
}

/// What is wrong with one [`LootTable`]. `entry` indexes [`LootTable::entries`].
#[derive(Clone, Debug, PartialEq)]
pub enum LootProblem {
    UnknownItem {
        entry: usize,
        item: ItemId,
    },
    UnknownTable {
        entry: usize,
        table: String,
    },
    /// Nested tables loop back: the table names along the loop, starting and ending here.
    Cycle(Vec<String>),
    BadWeight {
        entry: usize,
        weight: f32,
    },
    /// A count range with `min > max`.
    BadCount {
        entry: usize,
    },
    BadRolls,
    BadDepthRange {
        entry: usize,
    },
    /// The table's rarity curve has a non-finite or negative value.
    BadCurve,
}

impl fmt::Display for LootProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownItem { entry, item } => {
                write!(f, "entry {entry} names unknown item {:?}", item.as_str())
            }
            Self::UnknownTable { entry, table } => {
                write!(f, "entry {entry} names unknown table {table:?}")
            }
            Self::Cycle(path) => write!(f, "nested tables loop: {}", path.join(" -> ")),
            Self::BadWeight { entry, weight } => {
                write!(
                    f,
                    "entry {entry}'s weight {weight} is negative or not finite"
                )
            }
            Self::BadCount { entry } => write!(f, "entry {entry}'s count has min > max"),
            Self::BadRolls => write!(f, "rolls has min > max"),
            Self::BadDepthRange { entry } => {
                write!(f, "entry {entry}'s max_depth is below its min_depth")
            }
            Self::BadCurve => write!(
                f,
                "rarity curve has a non-finite value, a negative min, or max below min"
            ),
        }
    }
}

/// Checks every loot table of `catalog`; on failure, the table name and the problem.
pub(crate) fn validate_tables(catalog: &ItemCatalog) -> Result<(), (String, LootProblem)> {
    for (name, table) in catalog.loot_tables() {
        let invalid = |problem| (name.clone(), problem);
        if table.rolls.0 > table.rolls.1 {
            return Err(invalid(LootProblem::BadRolls));
        }
        if let Some(curve) = &table.rarity
            && !Rarity::ALL.iter().all(|&r| curve.curve(r).is_valid())
        {
            return Err(invalid(LootProblem::BadCurve));
        }
        for (entry, e) in table.entries.iter().enumerate() {
            if !e.weight.is_finite() || e.weight < 0.0 {
                return Err(invalid(LootProblem::BadWeight {
                    entry,
                    weight: e.weight,
                }));
            }
            if e.count.0 > e.count.1 {
                return Err(invalid(LootProblem::BadCount { entry }));
            }
            if e.max_depth.is_some_and(|max| max < e.min_depth) {
                return Err(invalid(LootProblem::BadDepthRange { entry }));
            }
            match &e.drop {
                LootDrop::Item(item) if !catalog.contains(item.as_str()) => {
                    return Err(invalid(LootProblem::UnknownItem {
                        entry,
                        item: item.clone(),
                    }));
                }
                LootDrop::Table(t) if catalog.loot_table(t).is_none() => {
                    return Err(invalid(LootProblem::UnknownTable {
                        entry,
                        table: t.clone(),
                    }));
                }
                _ => {}
            }
        }
    }
    // Cycles: depth-first from every table, over `Table` entries.
    let mut done = BTreeSet::new();
    for name in catalog.loot_tables().keys() {
        let mut path = Vec::new();
        if let Some(cycle) = find_cycle(catalog, name, &mut path, &mut done) {
            let start = cycle[0].clone();
            return Err((start, LootProblem::Cycle(cycle)));
        }
    }
    Ok(())
}

fn find_cycle<'a>(
    catalog: &'a ItemCatalog,
    name: &'a str,
    path: &mut Vec<&'a str>,
    done: &mut BTreeSet<&'a str>,
) -> Option<Vec<String>> {
    if let Some(at) = path.iter().position(|&p| p == name) {
        let mut cycle: Vec<String> = path[at..].iter().map(|s| (*s).to_owned()).collect();
        cycle.push(name.to_owned());
        return Some(cycle);
    }
    if done.contains(name) {
        return None;
    }
    let (key, table) = catalog.loot_tables().get_key_value(name)?;
    path.push(key);
    for entry in &table.entries {
        if let LootDrop::Table(nested) = &entry.drop
            && let Some(cycle) = find_cycle(catalog, nested, path, done)
        {
            return Some(cycle);
        }
    }
    path.pop();
    done.insert(key);
    None
}
