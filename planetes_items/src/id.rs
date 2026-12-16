//! Item identifiers: [`ItemId`] names a def, [`ItemUid`] names one instance.

use std::borrow::Borrow;
use std::fmt;

use serde::{Deserialize, Serialize};

/// The id of an [`ItemDef`](crate::ItemDef), e.g. `"scrap_metal"`.
///
/// Ids are stable across saves and catalog edits: saves, market prices and loot tables
/// refer to items by id, so renaming one is a breaking change. Write them in `snake_case`;
/// [`ItemCatalog::validate`](crate::ItemCatalog::validate) only rejects empty ids and ids
/// with whitespace.
///
/// Serialized as a plain string. `ItemId` borrows as `str`, so maps keyed by `ItemId` can be
/// queried with a `&str`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemId(pub String);

impl ItemId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for ItemId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

impl From<String> for ItemId {
    fn from(id: String) -> Self {
        Self(id)
    }
}

impl Borrow<str> for ItemId {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for ItemId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl PartialEq<str> for ItemId {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for ItemId {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl fmt::Display for ItemId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The unique id of one [`ItemInstance`](crate::ItemInstance).
///
/// Uids are deterministic: [`ItemUid::new`] derives one from a seed (e.g. the run seed,
/// salted per spawn source) and a spawn index, so the same run spawns the same uids on every
/// machine. That is what lets a client and a server agree on which item is which without
/// sending ids around. Use an [`ItemUidSource`] to hand out consecutive indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ItemUid(pub u64);

/// SplitMix64's increment (2^64 / golden ratio, rounded to odd).
const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// SplitMix64's finalizer (Stafford's "Mix13"), a bijection on `u64`.
const fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

impl ItemUid {
    /// The uid of spawn `index` under `seed`.
    ///
    /// The seed is first scrambled through SplitMix64's finalizer, then used as the base of a
    /// SplitMix64 stream: the state `mix(seed) + (index + 1) * GAMMA` (wrapping, with
    /// `GAMMA = 0x9E3779B97F4A7C15`) is run through the finalizer again:
    ///
    /// ```text
    /// mix(z):
    ///   z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9
    ///   z = (z ^ (z >> 27)) * 0x94D049BB133111EB
    ///   z =  z ^ (z >> 31)
    ///
    /// uid = mix(mix(seed) + (index + 1) * GAMMA)
    /// ```
    ///
    /// Within one seed, distinct indices never collide: `GAMMA` is odd, so the states are
    /// distinct for all 2^64 indices, and the finalizer is a bijection.
    ///
    /// Across seeds, scrambling the seed first matters. Without it, the state of
    /// `(seed + GAMMA, index - 1)` equals that of `(seed, index)`, so seeds a multiple of
    /// `GAMMA` apart would share whole runs of uids. With it, two seeds' streams only overlap
    /// if `mix(a) - mix(b)` happens to be a small multiple of `GAMMA`, which for unrelated
    /// seeds has the odds of any two random 64-bit numbers colliding: negligible, but not
    /// impossible. Give unrelated spawn sources distinct seeds (salt the run seed), not
    /// overlapping index ranges.
    ///
    /// The formula is part of the save format: changing it changes every uid.
    pub const fn new(seed: u64, index: u64) -> Self {
        Self(mix(
            mix(seed).wrapping_add(index.wrapping_add(1).wrapping_mul(GAMMA))
        ))
    }
}

impl fmt::Display for ItemUid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

/// Hands out [`ItemUid`]s for consecutive spawn indices under one seed.
///
/// ```
/// use planetes_items::{ItemUid, ItemUidSource};
///
/// let mut uids = ItemUidSource::new(7);
/// assert_eq!(uids.next_uid(), ItemUid::new(7, 0));
/// assert_eq!(uids.next_uid(), ItemUid::new(7, 1));
/// assert_eq!(uids.next_index(), 2);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemUidSource {
    pub seed: u64,
    /// The index the next uid is made from.
    pub next: u64,
}

impl ItemUidSource {
    /// A source starting at index 0.
    pub const fn new(seed: u64) -> Self {
        Self { seed, next: 0 }
    }

    /// A source resuming at `next` (e.g. from a save).
    pub const fn starting_at(seed: u64, next: u64) -> Self {
        Self { seed, next }
    }

    /// The uid for the next index, and advances.
    pub fn next_uid(&mut self) -> ItemUid {
        let uid = ItemUid::new(self.seed, self.next);
        self.next = self.next.wrapping_add(1);
        uid
    }

    /// The index the next [`next_uid`](Self::next_uid) uses.
    pub const fn next_index(&self) -> u64 {
        self.next
    }
}
