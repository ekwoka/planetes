//! The player's persistent progress: [`Profile`] (credits, stash, bulk storage, market,
//! run counts), what a finished run does to it ([`Profile::finish_run`]), and saving it.
//!
//! # Banking
//!
//! An extraction banks every item it brings home ([`Profile::bank`]), loaners aside (see
//! "Loaners" below):
//! - items with a grid footprint go into the [`Stash`], largest first (as [`Stash::bank`]).
//!   A stack first tops up the stash's stacks of the same kind ([`Grid::top_up`]), then
//!   what's left takes a free spot ([`Grid::auto_place`]); only if there is none does that
//!   rest go to bulk. So a stack can be split: part topped up in the stash, part in bulk
//!   (two report lines). [`Grid::auto_place`] alone is all or nothing, which would send
//!   the whole stack to bulk;
//! - **bulk storage** takes the rest: hand-carry-only items (no `size`, such as the server
//!   rack or reactor core) can never go in a grid, and grid items the stash has no room for
//!   overflow there too, so an extraction never loses anything. Bulk is an unlimited list
//!   for now; the hub tells overflowed grid items apart (they have a `size`), and the
//!   player can make room and move them into the stash ([`Profile::bulk_to_stash`]).
//!
//! Items whose def the catalog doesn't know (an old save, a removed item) can't be placed
//! in a grid either, so they also land in bulk rather than vanishing.
//!
//! # Death
//!
//! A death loses the loadout and everything in the ship's hold (`PLAN.md`, open question
//! 1: the hold is staging, not a bank). Nothing reaches the profile; the [`RunReport`]
//! lists what was lost.
//!
//! # Loaners
//!
//! Loaners (the free kit, and in dev builds the F1–F3 tools: see "The kit is a loaner" in
//! [`loadout`](crate::loadout)) belong to the ship. [`Profile::finish_run`] takes them out
//! of the run's items before anything else, on an extraction and a death alike, and
//! reports them as [`ItemFate::Returned`] ("returned to ship"): they are never banked (so
//! they can't take stash space from the player's own items and push those into bulk),
//! never lost, and count in neither total. They never reach the saved profile.
//! [`Profile::reclaim_loaners`] still sweeps the profile for them, as a safety net for
//! saves from before this rule.
//!
//! Either way the run counts ([`Profile::runs_completed`], plus [`Profile::deaths`] for a
//! death) and the market ticks once, seeded from the run seed salted with
//! [`MARKET_TICK_SALT`].
//!
//! # Deploy loadout
//!
//! In the hub the player moves stash items (bags, cutters, consumables) into
//! [`Profile::next_loadout`], a loadout of the same shape as the one carried in a run.
//! Moving an item there takes it out of the stash right away: it is reserved, saved with
//! the profile, and can be moved back until the next deploy. Deploying takes the whole
//! loadout ([`Profile::take_deploy_loadout`]), adds the free kit, and from then on the
//! items are at risk: lost on death, banked back on extraction.
//!
//! # Uids
//!
//! Kit and loot uids are derived from the run seed, and a seed can repeat (a fixed
//! `PLANETES_SEED`, or chance). Items from an earlier run with the same seed would then
//! share uids with the new run's, and a grid rejects a duplicate uid. So every deploy
//! draws a **run salt** from the profile's own uid stream ([`Profile::fresh_uid`], a
//! saved counter under [`PROFILE_UID_SEED`]) and mixes it into both the kit's uid seed
//! and the station loot's (`planetes_station::LootUidSalt`). As a safety net, banking
//! gives any item whose uid is already in the profile a fresh one from the same stream.
//!
//! # Persistence
//!
//! The profile is a RON file at [`profile_path`]: `$PLANETES_PROFILE` if set (tests,
//! agents, several profiles side by side), else `derelict/profile.ron` under the platform's
//! data directory ([`data_dir`]). It is loaded once when the plugin is built and saved
//! whenever the [`Profile`] resource changes (which today is once per finished run, as
//! [`RunState::Results`](crate::run::RunState::Results) is entered, and later on every
//! stash edit in the hub). Saves go through a temporary file next to the profile (named
//! uniquely per process and save, so two processes never share one), which is flushed to
//! disk (`sync_all`) and then renamed over the profile, so a crash or power loss mid-write
//! leaves the previous save intact.
//!
//! Loading tells three failures apart:
//! - **missing**: a fresh profile;
//! - **corrupt** (it was read, but isn't a profile: not UTF-8, or not RON that parses as a
//!   [`Profile`]): it is renamed to `profile.ron.bak.<unix seconds>` ([`backup_path`];
//!   never over an existing backup), a warning is logged and a fresh profile is started.
//!   If that rename fails, the corrupt file is the only copy: an error is logged and the
//!   session plays in memory with saving off, as for an unreadable file;
//! - **unreadable** (any other I/O error: permissions, a directory in its place, ...): the
//!   file may be perfectly good, so it is left alone. An error is logged, a fresh profile
//!   is kept **in memory only** and saving is off for the session ([`ProfileStore::load`]
//!   clears the path), so the fresh profile can't overwrite the real one.
//!
//! # Captures
//!
//! When `planetes_capture` is running a capture (its `CaptureRunner` exists when the
//! plugin is built) and `$PLANETES_PROFILE` isn't set, the profile is in memory only
//! ([`ProfileStore::for_app`]): a capture never reads or writes the player's real save.
//! Set `PLANETES_PROFILE` to capture with a particular profile.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bevy::prelude::*;
use planetes_inventory::{Grid, Loadout, Stash};
use planetes_items::{ItemCatalog, ItemId, ItemInstance, ItemUid, ItemUidSource};
use planetes_market::{MarketSettings, MarketState};
use planetes_vitals::DamageKind;
use serde::{Deserialize, Serialize};

/// Environment variable overriding where the profile is saved.
pub const PROFILE_ENV: &str = "PLANETES_PROFILE";
/// File name of the profile under the data directory.
pub const PROFILE_FILE: &str = "profile.ron";
/// Mixed into the run seed to seed the market tick after the run.
pub const MARKET_TICK_SALT: u64 = 0x00D3_0A2C_E771_C400;
/// Seed of the profile's own uid stream ([`Profile::fresh_uid`]).
pub const PROFILE_UID_SEED: u64 = 0x00D2_0F11_E000_D5EE;

/// Loads the profile ([`ProfileStore::for_app`]) unless the app already inserted one, and
/// saves it whenever it changes.
pub fn plugin(app: &mut App) {
    if !app.world().contains_resource::<ProfileStore>() {
        let capturing = app
            .world()
            .contains_resource::<planetes_capture::CaptureRunner>();
        app.insert_resource(ProfileStore::for_app(capturing));
    }
    if !app.world().contains_resource::<Profile>() {
        let mut store = app.world().resource::<ProfileStore>().clone();
        let profile = store.load();
        // Loading may have switched saving off (an unreadable file).
        app.insert_resource(store).insert_resource(profile);
    }
    app.init_resource::<MarketTuning>()
        .add_systems(Last, save_on_change.run_if(resource_changed::<Profile>));
}

/// Everything DERELICT keeps between launches.
#[derive(Resource, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    /// Money, for the quick-sell market and vendor (D6).
    pub credits: u64,
    /// The hub's grid storage.
    pub stash: Stash,
    /// Items that can't go in the stash grid: hand-carry-only items, and grid items that
    /// overflowed it. See "Banking" in the [module docs](self).
    pub bulk: Vec<ItemInstance>,
    /// Quick-sell prices; ticks once per finished run.
    pub market: MarketState,
    /// Finished runs, extracted or not (the runs the market has ticked for).
    pub runs_completed: u32,
    /// Runs that ended in death; `runs_completed - deaths` extracted.
    pub deaths: u32,
    /// What the next deploy takes along besides the free kit: items the player moved out
    /// of the stash in the hub. They are out of the stash already (so they can't be banked
    /// twice) and safe here until a deploy starts; then they are at risk like any other
    /// carried item. See "Deploy loadout" in the [module docs](self).
    pub next_loadout: Loadout,
    /// How many uids the profile has handed out from its own stream ([`Self::fresh_uid`]).
    /// Saved, so a stream never repeats across launches.
    pub uid_counter: u64,
    /// The last few market states, for the hub's market view (see
    /// [`market::MarketHistory`](crate::market::MarketHistory)).
    #[serde(default)]
    pub market_history: crate::market::MarketHistory,
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunOutcome {
    /// The ship left with the player aboard.
    Extracted,
    /// The player died, of this.
    Died(DamageKind),
}

/// Where an item from a finished run went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemFate {
    /// Into the stash grid.
    Stash,
    /// Into bulk storage.
    Bulk,
    /// Lost with the run.
    Lost,
    /// A loaner (the free kit, a dev tool), returned to the ship: it was never the
    /// player's, so it is neither banked nor lost. See "Loaners" in the
    /// [module docs](self).
    Returned,
}

/// One item (stack) of a finished run and where it went. A stack split between the stash
/// and bulk is two lines.
#[derive(Clone, Debug, PartialEq)]
pub struct ReportLine {
    pub item: ItemInstance,
    pub fate: ItemFate,
}

/// What happened in a run, for the results screen.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct RunReport {
    pub outcome: RunOutcome,
    pub seed: u64,
    /// How long the run lasted, in seconds of game time.
    pub duration_secs: f32,
    pub lines: Vec<ReportLine>,
}

impl RunReport {
    /// Total base value of the lines with `fate`.
    pub fn value(&self, catalog: &ItemCatalog, fate: ItemFate) -> u64 {
        self.lines
            .iter()
            .filter(|line| line.fate == fate)
            .map(|line| catalog.value_of(&line.item))
            .sum()
    }
}

/// The market tuning [`Profile::finish_run`] ticks with. The defaults, until D6 makes it
/// a RON asset.
#[derive(Resource, Clone, Debug, Default)]
pub struct MarketTuning(pub MarketSettings);

impl Profile {
    /// Banks `items` into the stash, and whatever can't go there into bulk. Returns where
    /// each went. See "Banking" in the [module docs](self).
    pub fn bank(
        &mut self,
        catalog: &ItemCatalog,
        items: impl IntoIterator<Item = ItemInstance>,
    ) -> Vec<ReportLine> {
        let items = self.unique_uids(items);
        let (grid, carry): (Vec<_>, Vec<_>) = items
            .into_iter()
            .partition(|item| catalog.def_of(item).is_some_and(|def| def.size.is_some()));

        let overflow = bank_into_grid(&mut self.stash.grid, catalog, grid.iter().cloned());
        let mut lines = Vec::with_capacity(grid.len() + carry.len());
        for item in &grid {
            let overflowed: u16 = overflow
                .iter()
                .filter(|o| o.uid == item.uid)
                .map(|o| o.count)
                .sum();
            let stashed = item.count.saturating_sub(overflowed);
            if stashed > 0 {
                lines.push(ReportLine {
                    item: ItemInstance {
                        count: stashed,
                        ..item.clone()
                    },
                    fate: ItemFate::Stash,
                });
            }
            if overflowed > 0 {
                lines.push(ReportLine {
                    item: ItemInstance {
                        count: overflowed,
                        ..item.clone()
                    },
                    fate: ItemFate::Bulk,
                });
            }
        }
        for item in carry {
            lines.push(ReportLine {
                item: item.clone(),
                fate: ItemFate::Bulk,
            });
            self.bulk.push(item);
        }
        self.bulk.extend(overflow);
        lines
    }

    /// Ends a run: banks `items` on an extraction or loses them on a death, counts the run
    /// (and the death), and ticks the market once. Returns the report.
    ///
    /// Loaners (the free kit, dev tools: see [`loadout::loaner`](crate::loadout::loaner))
    /// are taken out first, whatever the outcome: they go back to the ship
    /// ([`ItemFate::Returned`]), never touch the stash or bulk (so they can't take an owned
    /// item's stash space and push it into bulk) and count in neither the banked nor the
    /// lost total. See "Loaners" in the [module docs](self).
    pub fn finish_run(
        &mut self,
        catalog: &ItemCatalog,
        market: &MarketSettings,
        outcome: RunOutcome,
        seed: u64,
        duration_secs: f32,
        items: Vec<ItemInstance>,
    ) -> RunReport {
        let (loaners, owned): (Vec<_>, Vec<_>) =
            items.into_iter().partition(|item| item.state.loaner);
        let mut lines = match outcome {
            RunOutcome::Extracted => self.bank(catalog, owned),
            RunOutcome::Died(_) => {
                self.deaths += 1;
                owned
                    .into_iter()
                    .map(|item| ReportLine {
                        item,
                        fate: ItemFate::Lost,
                    })
                    .collect()
            }
        };
        lines.extend(loaners.into_iter().map(|item| ReportLine {
            item,
            fate: ItemFate::Returned,
        }));
        self.runs_completed += 1;
        planetes_market::tick(&mut self.market, market, seed ^ MARKET_TICK_SALT);
        RunReport {
            outcome,
            seed,
            duration_secs,
            lines,
        }
    }

    /// A uid from the profile's own stream, which no run seed reaches: for the per-run
    /// uid salts (see "Uids" in the [module docs](self)) and for re-uiding a banked item
    /// that collides. Advances (and so changes) the profile.
    pub fn fresh_uid(&mut self) -> ItemUid {
        let mut source = ItemUidSource::starting_at(PROFILE_UID_SEED, self.uid_counter);
        let uid = source.next_uid();
        self.uid_counter = source.next_index();
        uid
    }

    /// Starts a deploy with run seed `seed`: draws the run salt, takes
    /// [`next_loadout`](Self::next_loadout) (leaving it empty) and adds the free kit
    /// ([`deploy_loadout`](crate::loadout::deploy_loadout)). Returns the loadout and the
    /// run salt, which the station's loot uids are salted with too.
    pub fn take_deploy_loadout(&mut self, catalog: &ItemCatalog, seed: u64) -> (Loadout, u64) {
        let salt = self.fresh_uid().0;
        let chosen = std::mem::take(&mut self.next_loadout);
        let loadout = crate::loadout::deploy_loadout(catalog, seed, salt, chosen, |uid| {
            self.contains_uid(uid)
        });
        (loadout, salt)
    }

    /// Whether item `uid` is anywhere in the profile: the stash, bulk storage or the next
    /// deploy's loadout.
    pub fn contains_uid(&self, uid: ItemUid) -> bool {
        self.stash.grid.contains(uid)
            || self.bulk.iter().any(|item| item.uid == uid)
            || self.next_loadout.contains(uid)
    }

    /// `items`, with every item whose uid is already in the profile (or earlier in
    /// `items`) given a [`fresh_uid`](Self::fresh_uid). The safety net under banking: a
    /// stash grid rejects a duplicate uid, which would wrongly send the item to bulk.
    fn unique_uids(&mut self, items: impl IntoIterator<Item = ItemInstance>) -> Vec<ItemInstance> {
        let mut seen = std::collections::HashSet::new();
        let mut out = Vec::new();
        for mut item in items {
            while self.contains_uid(item.uid) || !seen.insert(item.uid) {
                item.uid = self.fresh_uid();
            }
            out.push(item);
        }
        out
    }

    /// Moves bulk item `uid` into the stash: it tops up the stash's stacks of its kind and
    /// the rest takes a free spot ([`Grid::auto_place`]), all or nothing. Returns the item
    /// as it was in bulk. On error nothing changed. See "Banking" in the
    /// [module docs](self): this is the way back for stash overflow (and for purchases
    /// made with a full stash).
    pub fn bulk_to_stash(
        &mut self,
        catalog: &ItemCatalog,
        uid: ItemUid,
    ) -> Result<ItemInstance, ToStashError> {
        let index = self
            .bulk
            .iter()
            .position(|item| item.uid == uid)
            .ok_or(ToStashError::NotInBulk)?;
        let item = self.bulk[index].clone();
        if !catalog.def_of(&item).is_some_and(|def| def.size.is_some()) {
            return Err(ToStashError::HandCarry);
        }
        self.stash
            .grid
            .auto_place(catalog, item.clone())
            .map_err(|_| ToStashError::NoRoom)?;
        self.bulk.remove(index);
        Ok(item)
    }

    /// Grid cells the stash's items cover, and the stash's total cells.
    pub fn stash_fill(&self, catalog: &ItemCatalog) -> (u32, u32) {
        let used = self
            .stash
            .grid
            .iter()
            .map(|placement| {
                let size = placement.footprint(catalog);
                size.x * size.y
            })
            .sum();
        let size = self.stash.grid.size();
        (used, size.x * size.y)
    }
}

/// Why [`Profile::bulk_to_stash`] refused. It changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToStashError {
    /// No bulk item has that uid (sold or moved already).
    NotInBulk,
    /// A hand-carry-only item (no grid footprint, or a def the catalog doesn't know): it
    /// can only ever be in bulk.
    HandCarry,
    /// The stash has no room for all of it.
    NoRoom,
}

impl std::fmt::Display for ToStashError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NotInBulk => "That isn't in bulk storage any more",
            Self::HandCarry => "Too big for the stash: it stays in bulk",
            Self::NoRoom => "No room in the stash: make room first",
        })
    }
}

impl std::error::Error for ToStashError {}

/// Banks `items` into `grid`, largest footprint first (ties in the given order), as
/// [`Stash::bank`] does, but splitting stacks: each tops up the grid's stacks of the same
/// kind ([`Grid::top_up`]) before the rest looks for a free spot ([`Grid::auto_place`]).
/// Returns what didn't fit (each with its item's uid, in the given order): a stack that
/// topped up only partly comes back with the count that is left. See "Banking" in the
/// [module docs](self).
pub fn bank_into_grid(
    grid: &mut Grid,
    catalog: &ItemCatalog,
    items: impl IntoIterator<Item = ItemInstance>,
) -> Vec<ItemInstance> {
    let area = |item: &ItemInstance| {
        catalog
            .def_of(item)
            .and_then(|def| def.size)
            .map_or(0, |size| size.x * size.y)
    };
    let mut items: Vec<(usize, ItemInstance)> = items.into_iter().enumerate().collect();
    items.sort_by_key(|(_, item)| std::cmp::Reverse(area(item)));
    let mut overflow = Vec::new();
    for (i, mut item) in items {
        grid.top_up(catalog, &mut item);
        if item.count == 0 {
            continue;
        }
        if let Err(rejected) = grid.auto_place(catalog, item) {
            overflow.push((i, rejected.item));
        }
    }
    overflow.sort_by_key(|(i, _)| *i);
    overflow.into_iter().map(|(_, item)| item).collect()
}

/// Items of one def, added up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemSummary {
    pub def: ItemId,
    /// The def's name, or its id if the catalog doesn't know it.
    pub name: String,
    pub count: u32,
    /// Base value of all of them, in credits.
    pub value: u64,
    /// Whether the def has a grid footprint (a bulk item that has one overflowed the stash).
    pub fits_grid: bool,
}

/// `items` grouped by def, sorted by total value (highest first), then name.
pub fn summarize<'a>(
    catalog: &ItemCatalog,
    items: impl IntoIterator<Item = &'a ItemInstance>,
) -> Vec<ItemSummary> {
    let mut by_def: BTreeMap<&ItemId, ItemSummary> = BTreeMap::new();
    for item in items {
        let def = catalog.def_of(item);
        let entry = by_def.entry(&item.def).or_insert_with(|| ItemSummary {
            def: item.def.clone(),
            name: def.map_or_else(|| item.def.to_string(), |def| def.name.clone()),
            count: 0,
            value: 0,
            fits_grid: def.is_some_and(|def| def.size.is_some()),
        });
        entry.count += u32::from(item.count);
        entry.value += catalog.value_of(item);
    }
    let mut summary: Vec<ItemSummary> = by_def.into_values().collect();
    summary.sort_by(|a, b| b.value.cmp(&a.value).then_with(|| a.name.cmp(&b.name)));
    summary
}

/// Where the profile lives, or `None` to keep it in memory only (tests, captures, an
/// unreadable save, platforms without a file system).
#[derive(Resource, Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileStore {
    pub path: Option<PathBuf>,
}

impl ProfileStore {
    /// [`profile_path`], or in-memory if there is none.
    pub fn from_env() -> Self {
        Self {
            path: profile_path(),
        }
    }

    /// The store for the app: [`Self::from_env`], except in memory while `capturing` (a
    /// `planetes_capture` capture is running) and `$PLANETES_PROFILE` isn't set. See
    /// "Captures" in the [module docs](self).
    pub fn for_app(capturing: bool) -> Self {
        Self {
            path: store_path(
                std::env::var_os(PROFILE_ENV).as_deref(),
                capturing,
                profile_path,
            ),
        }
    }

    /// Loads the profile from [`Self::path`] (see [`load_profile`]), logging what happened.
    /// In memory, a fresh profile.
    ///
    /// If the file exists but can't be read ([`Loaded::Unreadable`]), or is corrupt and
    /// couldn't be moved to a backup ([`Loaded::Corrupt`] without one), the path is cleared:
    /// the session runs on a fresh in-memory profile and never saves over the file. See
    /// "Persistence" in the [module docs](self).
    pub fn load(&mut self) -> Profile {
        let Some(path) = &self.path else {
            return Profile::default();
        };
        match load_profile(path) {
            Loaded::Fresh => {
                info!("No profile at {}; starting a new one", path.display());
                Profile::default()
            }
            Loaded::Profile(profile) => {
                info!("Loaded profile from {}", path.display());
                *profile
            }
            Loaded::Corrupt { error, backup } => {
                match backup {
                    Some(backup) => warn!(
                        "Profile {} is corrupt ({error}); moved it to {} and started a new one",
                        path.display(),
                        backup.display()
                    ),
                    None => {
                        // The first save would overwrite the only copy: keep it, and play
                        // in memory, as for an unreadable file.
                        error!(
                            "Profile {} is corrupt ({error}) and couldn't be backed up; \
                             playing on a new profile in memory, and NOT saving this \
                             session so the file is left as it is",
                            path.display()
                        );
                        self.path = None;
                    }
                }
                Profile::default()
            }
            Loaded::Unreadable { error } => {
                error!(
                    "Couldn't read the profile {} ({error}); playing on a new profile in \
                     memory, and NOT saving this session so the file is left as it is",
                    path.display()
                );
                self.path = None;
                Profile::default()
            }
        }
    }
}

/// Where a [`ProfileStore`] keeps the profile: `profile_env` (`$PLANETES_PROFILE`) if set
/// and not empty, else nothing while `capturing`, else `default()` ([`profile_path`]).
pub fn store_path(
    profile_env: Option<&std::ffi::OsStr>,
    capturing: bool,
    default: impl FnOnce() -> Option<PathBuf>,
) -> Option<PathBuf> {
    match profile_env.filter(|path| !path.is_empty()) {
        Some(path) => Some(PathBuf::from(path)),
        None if capturing => None,
        None => default(),
    }
}

/// The result of [`load_profile`].
#[derive(Debug)]
pub enum Loaded {
    /// No file yet.
    Fresh,
    /// The saved profile.
    Profile(Box<Profile>),
    /// The file was read but isn't a profile (not UTF-8, or doesn't parse). It was moved
    /// to `backup` (`None` if that failed).
    Corrupt {
        error: String,
        backup: Option<PathBuf>,
    },
    /// The file couldn't be read (permissions, a directory, ...). It was left alone.
    Unreadable { error: io::Error },
}

/// Reads the profile at `path`. A file that was read but doesn't parse is moved to a
/// [`backup_path`] so the next save can't overwrite it; one that can't be read at all is
/// left alone ([`Loaded::Unreadable`]).
pub fn load_profile(path: &Path) -> Loaded {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Loaded::Fresh,
        Err(error) => return Loaded::Unreadable { error },
    };
    let source = match String::from_utf8(bytes) {
        Ok(source) => source,
        Err(error) => return corrupt(path, error.to_string()),
    };
    match ron::from_str::<Profile>(&source) {
        Ok(profile) => Loaded::Profile(Box::new(profile)),
        Err(error) => corrupt(path, error.to_string()),
    }
}

fn corrupt(path: &Path, error: String) -> Loaded {
    let backup = backup_path(path, unix_secs());
    let backup = fs::rename(path, &backup).ok().map(|()| backup);
    Loaded::Corrupt { error, backup }
}

/// Seconds since the Unix epoch (0 if the clock is before it).
fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Where a corrupt profile at `path` is moved: `path` with `.bak.<secs>` appended (`secs`:
/// seconds since the Unix epoch), or `.bak.<secs>-<n>` with the first `n` from 1 that
/// isn't taken, so an existing backup is never replaced.
pub fn backup_path(path: &Path, secs: u64) -> PathBuf {
    let with_suffix = |suffix: String| {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    let first = with_suffix(format!(".bak.{secs}"));
    if !first.exists() {
        return first;
    }
    (1u32..)
        .map(|n| with_suffix(format!(".bak.{secs}-{n}")))
        .find(|candidate| !candidate.exists())
        .unwrap_or(first)
}

/// A temporary file name next to `path` for one save: `path` with
/// `.tmp.<pid>.<nanoseconds>.<n>` appended, unique per process and save.
pub fn temp_path(path: &Path) -> PathBuf {
    static SAVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let n = SAVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".tmp.{}.{nanos}.{n}", std::process::id()));
    PathBuf::from(name)
}

/// Writes `profile` to `path` as pretty RON, creating the parent directory. Writes a
/// uniquely named temporary file next to it first ([`temp_path`]), flushes it to disk and
/// renames it over, so a failed write (or a crash) keeps the old save. The temporary file
/// is removed if anything fails.
pub fn save_profile(path: &Path, profile: &Profile) -> io::Result<()> {
    use std::io::Write as _;

    let text = ron::ser::to_string_pretty(profile, ron::ser::PrettyConfig::default())
        .map_err(io::Error::other)?;
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty());
    if let Some(dir) = dir {
        fs::create_dir_all(dir)?;
    }
    let temp = temp_path(path);
    let written = (|| {
        let mut file = fs::File::create_new(&temp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
        return written;
    }
    // Best effort: make the rename itself durable (Unix; directories can't be opened
    // like this on Windows).
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(dir.unwrap_or(Path::new("."))) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// `$PLANETES_PROFILE`, else [`PROFILE_FILE`] under `derelict/` in [`data_dir`].
pub fn profile_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(PROFILE_ENV).filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    data_dir().map(|dir| dir.join("derelict").join(PROFILE_FILE))
}

/// The platform's per-user data directory, from the environment (no extra dependency):
/// - macOS: `$HOME/Library/Application Support/planetes`;
/// - Windows: `%APPDATA%\planetes`;
/// - elsewhere: `$XDG_DATA_HOME/planetes`, else `$HOME/.local/share/planetes`.
///
/// `None` where none of those is set (and always on the web, which has no file system).
pub fn data_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let base = if cfg!(target_arch = "wasm32") {
        None
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else if cfg!(windows) {
        var("APPDATA").map(PathBuf::from)
    } else {
        var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    };
    base.map(|base| base.join("planetes"))
}

/// Saves the profile when it changed, except right after it was loaded.
fn save_on_change(profile: Res<Profile>, store: Res<ProfileStore>) {
    if profile.is_added() {
        return;
    }
    let Some(path) = &store.path else {
        return;
    };
    match save_profile(path, &profile) {
        Ok(()) => debug!("Saved profile to {}", path.display()),
        Err(error) => error!("Couldn't save the profile to {}: {error}", path.display()),
    }
}
