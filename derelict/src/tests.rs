//! Tests of the run loop: banking, the death wipe, the profile file, the kit, and the
//! state machine in a headless `App` (no window, renderer or physics).

use std::path::PathBuf;
use std::time::Duration;

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use planetes_inventory::{Bag, Loadout, Stash};
use planetes_items::{ItemCatalog, ItemInstance, ItemUidSource};
use planetes_market::MarketSettings;
use planetes_props::WorldItem;
use planetes_vitals::{Damage, DamageKind, Health, VitalsPlugin};

use crate::loadout::{KIT_OXYGEN, KIT_SCANNER, KIT_SCANNER_SLOT, PlayerLoadout, basic_kit};
use crate::profile::{
    ItemFate, Loaded, Profile, ProfileStore, RunOutcome, RunReport, backup_path, load_profile,
    save_profile, store_path, summarize, temp_path,
};
use crate::run::{RequestLeave, RunPlayer, RunState};
use crate::ship::ShipLayout;

fn catalog() -> ItemCatalog {
    ItemCatalog::default_catalog()
}

fn item(catalog: &ItemCatalog, uids: &mut ItemUidSource, id: &str, count: u16) -> ItemInstance {
    catalog
        .instance(id, uids.next_uid(), count)
        .unwrap_or_else(|| panic!("no {id} in the default catalog"))
}

/// A loadout with a backpack holding wire, the kit, and a cutter in the hands.
fn full_loadout(catalog: &ItemCatalog, uids: &mut ItemUidSource) -> Loadout {
    let mut loadout = basic_kit(catalog, 7);
    let mut bag = Bag::new(catalog, item(catalog, uids, "backpack", 1)).expect("a bag");
    bag.grid_mut()
        .auto_place(catalog, item(catalog, uids, "copper_wire", 4))
        .expect("room");
    loadout.equip_back(bag).expect("an empty back");
    loadout
        .equip_hands(catalog, item(catalog, uids, "cutter", 1))
        .expect("a tool");
    loadout
}

fn total(items: impl IntoIterator<Item = (String, u32)>) -> Vec<(String, u32)> {
    let mut items: Vec<_> = items.into_iter().collect();
    items.sort();
    items
}

#[test]
fn banking_moves_loadout_and_hold_into_stash_and_bulk() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(1);
    let mut loadout = full_loadout(&catalog, &mut uids);
    let hold = vec![
        item(&catalog, &mut uids, "server_rack", 1),
        item(&catalog, &mut uids, "data_chip", 2),
    ];
    let mut items = hold.clone();
    items.extend(loadout.take_all());
    let carried: u32 = items.iter().map(|i| u32::from(i.count)).sum();

    let mut profile = Profile::default();
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Extracted,
        42,
        12.0,
        items,
    );

    // Everything is banked: the rack (hand-carry) in bulk, the rest in the stash.
    let banked: u32 = report.lines.iter().map(|l| u32::from(l.item.count)).sum();
    assert_eq!(banked, carried);
    assert!(report.lines.iter().all(|l| l.fate != ItemFate::Lost));
    assert_eq!(profile.bulk.len(), 1);
    assert_eq!(profile.bulk[0].def, "server_rack");
    let stashed = summarize(&catalog, profile.stash.grid.items());
    let stashed = total(stashed.into_iter().map(|s| (s.def.to_string(), s.count)));
    assert_eq!(
        stashed,
        total([
            ("backpack".to_owned(), 1),
            ("copper_wire".to_owned(), 4),
            ("cutter".to_owned(), 1),
            ("data_chip".to_owned(), 2),
        ])
    );
    // The free kit (loaners) went back to the ship instead.
    let returned: Vec<&str> = report
        .lines
        .iter()
        .filter(|l| l.fate == ItemFate::Returned)
        .map(|l| l.item.def.as_str())
        .collect();
    assert_eq!(
        total(returned.iter().map(|id| (id.to_string(), 1))),
        total([(KIT_OXYGEN.to_owned(), 1), (KIT_SCANNER.to_owned(), 1)])
    );
    assert_eq!(profile.runs_completed, 1);
    assert_eq!(profile.deaths, 0);
    assert_eq!(profile.market.ticks, 1);
    assert!(loadout.items().next().is_none());
}

#[test]
fn stash_overflow_goes_to_bulk() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(2);
    // A 2x2 stash: one black box (2x2) fills it.
    let mut profile = Profile {
        stash: Stash::with_size(UVec2::new(2, 2)),
        ..default()
    };
    let items = vec![
        item(&catalog, &mut uids, "black_box", 1),
        item(&catalog, &mut uids, "black_box", 1),
        item(&catalog, &mut uids, "reactor_core", 1),
    ];
    let lines = profile.bank(&catalog, items);

    let fates: Vec<_> = lines
        .iter()
        .map(|l| (l.item.def.to_string(), l.fate))
        .collect();
    assert_eq!(
        fates,
        vec![
            ("black_box".to_owned(), ItemFate::Stash),
            ("black_box".to_owned(), ItemFate::Bulk),
            ("reactor_core".to_owned(), ItemFate::Bulk),
        ]
    );
    assert_eq!(profile.stash.grid.len(), 1);
    assert_eq!(profile.stash_fill(&catalog), (4, 4));
    let bulk = summarize(&catalog, &profile.bulk);
    assert!(bulk.iter().any(|s| s.def == "black_box" && s.fits_grid));
    assert!(bulk.iter().any(|s| s.def == "reactor_core" && !s.fits_grid));
}

#[test]
fn partly_overflowing_stacks_split_between_stash_and_bulk() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(3);
    // A 1x1 stash holding 1 copper wire: the next stack tops it up, the rest overflows.
    let stack = catalog.get("copper_wire").expect("wire").stack;
    assert!(stack > 2);
    let mut profile = Profile {
        stash: Stash::with_size(UVec2::ONE),
        ..default()
    };
    profile.bank(&catalog, [item(&catalog, &mut uids, "copper_wire", 1)]);
    let banked = item(&catalog, &mut uids, "copper_wire", stack);
    let lines = profile.bank(&catalog, [banked.clone()]);

    // A real split: `stack - 1` top up the stash's stack to full, 1 goes to bulk.
    let fates: Vec<_> = lines.iter().map(|l| (l.fate, l.item.count)).collect();
    assert_eq!(
        fates,
        vec![(ItemFate::Stash, stack - 1), (ItemFate::Bulk, 1)]
    );
    let stashed: Vec<u16> = profile.stash.grid.items().map(|i| i.count).collect();
    assert_eq!(stashed, vec![stack]);
    assert_eq!(profile.bulk.len(), 1);
    assert_eq!(profile.bulk[0].count, 1);
    assert_eq!(profile.bulk[0].uid, banked.uid);
}

/// A stack that tops up the stash's stacks and then still finds a free spot for the rest
/// goes entirely to the stash; with no free spot only the rest goes to bulk.
#[test]
fn stacks_top_up_before_taking_a_spot() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(31);
    let stack = catalog.get("copper_wire").expect("wire").stack;
    let mut profile = Profile {
        stash: Stash::with_size(UVec2::new(2, 1)),
        ..default()
    };
    profile.bank(
        &catalog,
        [item(&catalog, &mut uids, "copper_wire", stack - 1)],
    );
    let lines = profile.bank(&catalog, [item(&catalog, &mut uids, "copper_wire", 3)]);
    assert!(lines.iter().all(|l| l.fate == ItemFate::Stash));
    let mut stashed: Vec<u16> = profile.stash.grid.items().map(|i| i.count).collect();
    stashed.sort_unstable();
    assert_eq!(stashed, vec![2, stack]);
    assert!(profile.bulk.is_empty());
}

#[test]
fn death_wipes_the_run_and_keeps_the_stash() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(4);
    let mut profile = Profile::default();
    profile.bank(&catalog, [item(&catalog, &mut uids, "data_chip", 3)]);
    let before = profile.stash.clone();

    let mut loadout = full_loadout(&catalog, &mut uids);
    let mut items = vec![item(&catalog, &mut uids, "servo", 1)];
    items.extend(loadout.take_all());
    let count = items.len();
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Died(DamageKind::Generic),
        9,
        30.0,
        items,
    );

    assert_eq!(report.lines.len(), count);
    // All lost, but the free kit, which is returned to the ship.
    assert!(report.lines.iter().all(|l| if l.item.state.loaner {
        l.fate == ItemFate::Returned
    } else {
        l.fate == ItemFate::Lost
    }));
    assert!(report.value(&catalog, ItemFate::Lost) > 0);
    assert_eq!(profile.stash, before);
    assert!(profile.bulk.is_empty());
    assert_eq!((profile.runs_completed, profile.deaths), (1, 1));
    assert_eq!(profile.market.ticks, 1);
}

#[test]
fn market_ticks_are_seeded_by_the_run() {
    let catalog = catalog();
    let run = |seed| {
        let mut profile = Profile::default();
        profile.market.items.insert("copper_wire".to_owned(), 0.6);
        let outcome = RunOutcome::Extracted;
        profile.finish_run(
            &catalog,
            &MarketSettings::default(),
            outcome,
            seed,
            1.0,
            vec![],
        );
        profile.market
    };
    assert_eq!(run(5), run(5));
    assert_ne!(run(5), run(6));
}

/// A fresh, empty temporary directory for one test.
fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "derelict-test-{name}-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
    ));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn profile_round_trips_through_ron() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(5);
    let mut profile = Profile {
        credits: 1234,
        ..default()
    };
    let mut loadout = full_loadout(&catalog, &mut uids);
    let mut items = vec![item(&catalog, &mut uids, "server_rack", 1)];
    items.extend(loadout.take_all());
    profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Extracted,
        77,
        5.0,
        items,
    );

    let dir = temp_dir("round-trip");
    let path = dir.join("nested").join("profile.ron");
    save_profile(&path, &profile).expect("saved");
    match load_profile(&path) {
        Loaded::Profile(loaded) => assert_eq!(*loaded, profile),
        other => panic!("expected a profile, got {other:?}"),
    }
    // And through the store, as the app loads it.
    let mut store = ProfileStore {
        path: Some(path.clone()),
    };
    assert_eq!(store.load(), profile);
    assert_eq!(store.path, Some(path.clone()));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn missing_profile_is_fresh() {
    let dir = temp_dir("missing");
    assert!(matches!(
        load_profile(&dir.join("profile.ron")),
        Loaded::Fresh
    ));
    let _ = std::fs::remove_dir_all(dir);
}

/// The backups of `path` in `dir`, sorted by name.
fn backups(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("dir")
        .map(|entry| entry.expect("entry").path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("profile.ron.bak."))
        })
        .collect();
    found.sort();
    found
}

#[test]
fn corrupt_profile_is_backed_up_and_replaced() {
    let dir = temp_dir("corrupt");
    let path = dir.join("profile.ron");
    std::fs::write(&path, "(credits: \"lots\", oops").expect("written");

    let mut store = ProfileStore {
        path: Some(path.clone()),
    };
    assert_eq!(store.load(), Profile::default());
    // Saving stays on: the next save replaces the moved-away file.
    assert_eq!(store.path, Some(path.clone()));
    let found = backups(&dir);
    assert_eq!(found.len(), 1);
    assert_eq!(
        std::fs::read_to_string(&found[0]).expect("backup"),
        "(credits: \"lots\", oops"
    );
    assert!(!path.exists());

    // The next save writes a good file again.
    save_profile(&path, &Profile::default()).expect("saved");
    assert!(matches!(load_profile(&path), Loaded::Profile(_)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_file_that_is_not_utf8_is_corrupt() {
    let dir = temp_dir("not-utf8");
    let path = dir.join("profile.ron");
    std::fs::write(&path, [0xFF, 0xFE, 0x00, 0x80]).expect("written");
    assert!(matches!(
        load_profile(&path),
        Loaded::Corrupt {
            backup: Some(_),
            ..
        }
    ));
    assert_eq!(backups(&dir).len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// A second corrupt profile (in the same second, even) gets its own backup: backups are
/// never overwritten.
#[test]
fn corrupt_backups_never_overwrite_each_other() {
    let dir = temp_dir("corrupt-twice");
    let path = dir.join("profile.ron");
    for text in ["first (", "second ("] {
        std::fs::write(&path, text).expect("written");
        assert!(matches!(
            load_profile(&path),
            Loaded::Corrupt {
                backup: Some(_),
                ..
            }
        ));
    }
    let found = backups(&dir);
    assert_eq!(found.len(), 2);
    let mut texts: Vec<String> = found
        .iter()
        .map(|path| std::fs::read_to_string(path).expect("backup"))
        .collect();
    texts.sort();
    assert_eq!(texts, ["first (", "second ("]);

    // The naming: `.bak.<secs>`, then `-1`, `-2`, ... while taken.
    std::fs::write(dir.join("profile.ron.bak.7"), "").expect("written");
    assert_eq!(backup_path(&path, 7), dir.join("profile.ron.bak.7-1"));
    assert_eq!(backup_path(&path, 8), dir.join("profile.ron.bak.8"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A profile that can't be read (here a directory where the file should be) is left
/// alone, and the session doesn't save: a fresh profile mustn't replace it.
#[test]
fn an_unreadable_profile_is_kept_and_saving_is_off() {
    let dir = temp_dir("unreadable");
    let path = dir.join("profile.ron");
    std::fs::create_dir(&path).expect("a directory in the way");
    std::fs::write(path.join("inside"), "keep me").expect("written");

    assert!(matches!(load_profile(&path), Loaded::Unreadable { .. }));
    let mut store = ProfileStore {
        path: Some(path.clone()),
    };
    assert_eq!(store.load(), Profile::default());
    assert_eq!(store.path, None);
    assert!(path.is_dir());
    assert!(backups(&dir).is_empty());

    // Through the app: the profile changes, nothing is written.
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .insert_resource(ProfileStore {
            path: Some(path.clone()),
        })
        .add_plugins(crate::profile::plugin);
    app.update();
    assert_eq!(app.world().resource::<ProfileStore>().path, None);
    app.world_mut().resource_mut::<Profile>().credits = 50;
    app.update();
    assert_eq!(
        std::fs::read_to_string(path.join("inside")).expect("kept"),
        "keep me"
    );
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// Unix: a profile without read permission is unreadable, not corrupt.
#[cfg(unix)]
#[test]
fn a_profile_without_permission_is_unreadable() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_dir("no-permission");
    let path = dir.join("profile.ron");
    save_profile(&path, &Profile::default()).expect("saved");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    // Root reads anything: nothing to test then.
    if std::fs::read(&path).is_err() {
        assert!(matches!(load_profile(&path), Loaded::Unreadable { .. }));
        assert!(path.exists());
        assert!(backups(&dir).is_empty());
    }
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644));
    let _ = std::fs::remove_dir_all(dir);
}

/// Unix: a corrupt profile that can't be moved to a backup (its directory is read-only)
/// is the only copy, so the session doesn't save over it.
#[cfg(unix)]
#[test]
fn a_corrupt_profile_that_cant_be_backed_up_is_kept_and_saving_is_off() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = temp_dir("corrupt-no-backup");
    let path = dir.join("profile.ron");
    std::fs::write(&path, "not a profile {").expect("written");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    // Root renames anything: nothing to test then.
    let probe = dir.join("probe");
    let read_only = std::fs::write(&probe, "").is_err();
    let _ = std::fs::remove_file(&probe);
    if read_only {
        let mut store = ProfileStore {
            path: Some(path.clone()),
        };
        assert_eq!(store.load(), Profile::default());
        assert_eq!(store.path, None, "saving is off");
        assert_eq!(
            std::fs::read_to_string(&path).expect("kept"),
            "not a profile {"
        );
        assert!(backups(&dir).is_empty());

        // Through the app: the profile changes, nothing is written.
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(ProfileStore {
                path: Some(path.clone()),
            })
            .add_plugins(crate::profile::plugin);
        app.update();
        assert_eq!(app.world().resource::<ProfileStore>().path, None);
        app.world_mut().resource_mut::<Profile>().credits = 50;
        app.update();
        assert_eq!(
            std::fs::read_to_string(&path).expect("kept"),
            "not a profile {"
        );
    }
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn saves_leave_no_temporary_files() {
    let dir = temp_dir("temp-files");
    let path = dir.join("profile.ron");
    for credits in 0..3 {
        let profile = Profile {
            credits,
            ..default()
        };
        save_profile(&path, &profile).expect("saved");
    }
    let names: Vec<_> = std::fs::read_dir(&dir)
        .expect("dir")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(names, ["profile.ron"]);
    match load_profile(&path) {
        Loaded::Profile(profile) => assert_eq!(profile.credits, 2),
        other => panic!("expected a profile, got {other:?}"),
    }

    // Temporary names are unique per save and carry the process id.
    let (a, b) = (temp_path(&path), temp_path(&path));
    assert_ne!(a, b);
    let pid = std::process::id().to_string();
    assert!(a.to_string_lossy().contains(&format!(".tmp.{pid}.")));
    assert_eq!(a.parent(), path.parent());
    let _ = std::fs::remove_dir_all(dir);
}

/// A capture without `PLANETES_PROFILE` keeps the profile in memory; with it, that file.
#[test]
fn captures_never_touch_the_real_profile() {
    let real = || Some(PathBuf::from("/real/profile.ron"));
    assert_eq!(store_path(None, true, real), None);
    assert_eq!(store_path(Some("".as_ref()), true, real), None);
    assert_eq!(
        store_path(Some("/tmp/p.ron".as_ref()), true, real),
        Some(PathBuf::from("/tmp/p.ron"))
    );
    assert_eq!(store_path(None, false, real), real());
    assert_eq!(
        store_path(Some("/tmp/p.ron".as_ref()), false, real),
        Some(PathBuf::from("/tmp/p.ron"))
    );
}

#[test]
fn old_profiles_with_missing_fields_still_load() {
    let profile: Profile = ron::from_str("(credits: 5)").expect("parses");
    assert_eq!(profile.credits, 5);
    assert_eq!(profile.stash, Stash::new());
}

#[test]
fn kit_is_deterministic_per_seed() {
    let catalog = catalog();
    let a = basic_kit(&catalog, 1234);
    assert_eq!(a, basic_kit(&catalog, 1234));
    let b = basic_kit(&catalog, 1235);
    let uids = |l: &Loadout| l.items().map(|i| i.uid).collect::<Vec<_>>();
    assert_ne!(uids(&a), uids(&b));

    // Scanner on the belt, one O2 canister in the pockets, hands and back empty.
    let scanner = a.tool_belt[KIT_SCANNER_SLOT].as_ref().expect("scanner");
    assert_eq!(scanner.def, KIT_SCANNER);
    let pockets: Vec<_> = a.pockets.items().collect();
    assert_eq!(pockets.len(), 1);
    assert_eq!((pockets[0].def.as_str(), pockets[0].count), (KIT_OXYGEN, 1));
    assert!(a.hands.is_none() && a.back.is_none());
    assert_eq!(a.items().count(), 2);

    // A different uid stream than the station's loot for the same seed.
    let loot_uid = ItemUidSource::new(1234).next_uid();
    assert!(uids(&a).iter().all(|&uid| uid != loot_uid));
}

/// A headless app with the run loop on a player standing aboard the ship.
fn app() -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, VitalsPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            250,
        )))
        .insert_resource(ProfileStore { path: None })
        .add_plugins((crate::profile::plugin, crate::run::plugin));
    let layout = app.world().resource::<ShipLayout>().clone();
    let aboard = layout.to_world(Vec3::new(0.0, 2.0, 4.5));
    let kit = basic_kit(&catalog(), 99);
    let player = app
        .world_mut()
        .spawn((
            RunPlayer,
            PlayerLoadout(kit),
            Health::full(100.0),
            Transform::from_translation(aboard),
        ))
        .id();
    app.update();
    set_state(&mut app, RunState::InRun);
    (app, player)
}

fn set_state(app: &mut App, state: RunState) {
    app.world_mut()
        .resource_mut::<NextState<RunState>>()
        .set(state);
    app.update();
    assert_eq!(state_of(app), state);
}

fn state_of(app: &App) -> RunState {
    *app.world().resource::<State<RunState>>().get()
}

fn run_for(app: &mut App, secs: f32) {
    for _ in 0..(secs / 0.25).ceil() as usize {
        app.update();
    }
}

#[test]
fn leaving_banks_the_hold_and_loadout() {
    let (mut app, _) = app();
    let catalog = catalog();
    let layout = app.world().resource::<ShipLayout>().clone();
    let mut uids = ItemUidSource::new(11);
    let in_hold = app
        .world_mut()
        .spawn((
            WorldItem(item(&catalog, &mut uids, "black_box", 1)),
            Transform::from_translation(layout.to_world(layout.hold.center())),
        ))
        .id();
    let outside = app
        .world_mut()
        .spawn((
            WorldItem(item(&catalog, &mut uids, "servo", 1)),
            Transform::from_translation(layout.to_world(Vec3::new(0.0, 1.0, 20.0))),
        ))
        .id();

    app.world_mut().trigger(RequestLeave);
    app.update();
    assert_eq!(state_of(&app), RunState::Extracting);
    run_for(&mut app, crate::run::LEAVE_SECS + 1.0);
    assert_eq!(state_of(&app), RunState::Results);

    let report = app.world().resource::<RunReport>();
    assert_eq!(report.outcome, RunOutcome::Extracted);
    let banked: Vec<_> = report.lines.iter().map(|l| l.item.def.as_str()).collect();
    assert!(banked.contains(&"black_box"));
    assert!(banked.contains(&KIT_SCANNER));
    assert!(banked.contains(&KIT_OXYGEN));
    assert!(!banked.contains(&"servo"));
    assert!(app.world().get_entity(in_hold).is_err());
    assert!(app.world().get_entity(outside).is_ok());
    let profile = app.world().resource::<Profile>();
    // The black box; the kit went back to the ship.
    assert_eq!(profile.stash.grid.len(), 1);
    assert!(!profile.has_loaners());
    assert_eq!((profile.runs_completed, profile.deaths), (1, 0));

    set_state(&mut app, RunState::Hub);
}

#[test]
fn stepping_off_the_ship_cancels_the_launch() {
    let (mut app, player) = app();
    let layout = app.world().resource::<ShipLayout>().clone();
    app.world_mut().trigger(RequestLeave);
    app.update();
    assert_eq!(state_of(&app), RunState::Extracting);

    app.world_mut()
        .entity_mut(player)
        .insert(Transform::from_translation(
            layout.to_world(Vec3::new(0.0, 2.0, 12.0)),
        ));
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::InRun);
    assert_eq!(app.world().resource::<Profile>().runs_completed, 0);

    // Off the ship, the console refuses.
    app.world_mut().trigger(RequestLeave);
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::InRun);
}

#[test]
fn using_the_console_launches_and_cancels_and_its_prompt_follows() {
    use crate::ship::{CONSOLE_LABEL_CANCEL, CONSOLE_LABEL_LEAVE, ShipConsole};
    use planetes_props::{Interactable, Interacted};
    use planetes_ui::InteractPrompt;

    let (mut app, _) = app();
    app.add_observer(crate::ship::use_console)
        .add_systems(PostUpdate, crate::ship::update_console);
    let console = app
        .world_mut()
        .spawn((
            ShipConsole,
            Interactable {
                reach: crate::ship::CONSOLE_REACH,
                enabled: false,
            },
            InteractPrompt(String::new()),
        ))
        .id();
    let prompt = |app: &App| {
        app.world()
            .get::<InteractPrompt>(console)
            .unwrap()
            .0
            .clone()
    };
    let enabled = |app: &App| app.world().get::<Interactable>(console).unwrap().enabled;
    app.update();
    assert!(enabled(&app));
    assert_eq!(prompt(&app), CONSOLE_LABEL_LEAVE);

    app.world_mut().trigger(Interacted { entity: console });
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::Extracting);
    assert_eq!(prompt(&app), CONSOLE_LABEL_CANCEL);

    app.world_mut().trigger(Interacted { entity: console });
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::InRun);
    assert_eq!(prompt(&app), CONSOLE_LABEL_LEAVE);

    // Not usable outside a run.
    set_state(&mut app, RunState::Hub);
    app.update();
    assert!(!enabled(&app));
}

#[test]
fn the_console_cancels_a_launch_too() {
    let (mut app, _) = app();
    app.world_mut().trigger(RequestLeave);
    app.update();
    assert_eq!(state_of(&app), RunState::Extracting);
    app.world_mut().trigger(RequestLeave);
    app.update();
    assert_eq!(state_of(&app), RunState::InRun);
}

#[test]
fn dying_loses_the_run() {
    let (mut app, player) = app();
    let catalog = catalog();
    let layout = app.world().resource::<ShipLayout>().clone();
    let mut uids = ItemUidSource::new(12);
    app.world_mut().spawn((
        WorldItem(item(&catalog, &mut uids, "data_chip", 1)),
        Transform::from_translation(layout.to_world(layout.hold.center())),
    ));

    app.world_mut().write_message(Damage {
        target: player,
        amount: 1000.0,
        kind: DamageKind::Electrical,
    });
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::Dead);
    run_for(&mut app, crate::run::DEATH_SCREEN_SECS + 0.5);
    assert_eq!(state_of(&app), RunState::Results);

    let report = app.world().resource::<RunReport>();
    assert_eq!(report.outcome, RunOutcome::Died(DamageKind::Electrical));
    assert_eq!(report.lines.len(), 3); // scanner, canister, the chip in the hold
    // The chip is lost; the kit (loaners) is returned to the ship, not lost.
    for line in &report.lines {
        let fate = if line.item.state.loaner {
            ItemFate::Returned
        } else {
            ItemFate::Lost
        };
        assert_eq!(line.fate, fate, "{line:?}");
    }
    assert_eq!(
        report.value(&catalog, ItemFate::Lost),
        catalog.value_of(
            &report
                .lines
                .iter()
                .find(|l| l.item.def == "data_chip")
                .unwrap()
                .item
        )
    );
    let profile = app.world().resource::<Profile>();
    assert_eq!((profile.runs_completed, profile.deaths), (1, 1));
    assert!(profile.stash.grid.is_empty());
    let loadout = app.world().get::<PlayerLoadout>(player).expect("loadout");
    assert!(loadout.items().next().is_none());
}

#[test]
fn vitals_only_run_in_a_run() {
    let (mut app, player) = app();
    set_state(&mut app, RunState::Hub);
    app.world_mut().write_message(Damage {
        target: player,
        amount: 1000.0,
        kind: DamageKind::Generic,
    });
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::Hub);
    let health = app.world().get::<Health>(player).expect("health");
    assert_eq!(health.current, 100.0);
}

#[test]
fn vitals_run_during_the_countdown_and_death_beats_banking() {
    let (mut app, player) = app();
    app.world_mut().trigger(RequestLeave);
    app.update();
    assert_eq!(state_of(&app), RunState::Extracting);
    // Run the countdown down to its last frame.
    while app
        .world()
        .get_resource::<crate::run::LeaveCountdown>()
        .is_some_and(|countdown| countdown.remaining() > 0.3)
    {
        app.update();
    }
    assert_eq!(state_of(&app), RunState::Extracting);
    // The killing blow lands in the frame the countdown runs out.
    app.world_mut().write_message(Damage {
        target: player,
        amount: 1000.0,
        kind: DamageKind::Suffocation,
    });
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::Dead);
    run_for(&mut app, crate::run::DEATH_SCREEN_SECS + 0.5);
    let report = app.world().resource::<RunReport>();
    assert_eq!(report.outcome, RunOutcome::Died(DamageKind::Suffocation));
    assert!(
        report
            .lines
            .iter()
            .all(|l| l.fate != ItemFate::Stash && l.fate != ItemFate::Bulk)
    );
    let profile = app.world().resource::<Profile>();
    assert_eq!((profile.runs_completed, profile.deaths), (1, 1));
}

/// Deploying waits until the station's room and item catalogs have finished loading (here:
/// failed to, so the embedded fallbacks are used), and holds captures until the deployed
/// loot has settled.
#[test]
fn deploying_waits_for_the_catalogs() {
    use bevy::scene::ScenePlugin;
    use planetes_capture::CaptureHold;
    use planetes_station::{StationCatalog, StationItems, StationSettings};
    use planetes_station_gen::RoomCatalog;

    use crate::run::DeployHold;

    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        StatesPlugin,
        AssetPlugin::default(),
        ScenePlugin,
        VitalsPlugin::default(),
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
        250,
    )))
    .init_asset::<RoomCatalog>()
    .init_asset::<ItemCatalog>()
    .insert_resource(ProfileStore { path: None })
    .init_resource::<StationSettings>()
    // Catalogs whose loads haven't started: not loaded, and never will be.
    .insert_resource(StationCatalog {
        handle: Handle::default(),
        fallback: RoomCatalog::default_catalog(),
    })
    .insert_resource(StationItems {
        handle: Handle::default(),
        fallback: catalog(),
    })
    .add_plugins((
        crate::profile::plugin,
        crate::run::plugin,
        crate::run::deploy_plugin,
    ));
    app.update();
    let mut players = app
        .world_mut()
        .query_filtered::<&PlayerLoadout, With<RunPlayer>>();
    let mut holds = app.world_mut().query::<(&DeployHold, Has<CaptureHold>)>();

    app.world_mut()
        .resource_mut::<NextState<RunState>>()
        .set(RunState::Deploying);
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(state_of(&app), RunState::Deploying);
    assert_eq!(players.iter(app.world()).count(), 0);
    assert_eq!(
        holds.iter(app.world()).collect::<Vec<_>>(),
        vec![(&DeployHold::Deploying, true)]
    );
    // The deploy hasn't drawn its run salt either.
    assert_eq!(app.world().resource::<Profile>().uid_counter, 0);

    // The catalogs start loading, and fail (there is no such file): the deploy goes ahead.
    let assets = app.world().resource::<AssetServer>().clone();
    app.insert_resource(StationCatalog {
        handle: assets.load("no_such_catalog.rooms.ron"),
        fallback: RoomCatalog::default_catalog(),
    })
    .insert_resource(StationItems {
        handle: assets.load("no_such_catalog.items.ron"),
        fallback: catalog(),
    });
    let start = std::time::Instant::now();
    while state_of(&app) == RunState::Deploying {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the deploy never happened"
        );
        app.update();
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(state_of(&app), RunState::InRun);
    assert_eq!(app.world().resource::<Profile>().uid_counter, 1);
    let loadouts: Vec<_> = players.iter(app.world()).cloned().collect();
    assert_eq!(loadouts.len(), 1);
    assert!(loadouts[0].items().any(|item| item.def == KIT_SCANNER));

    // No loot here, so the hold goes once the minimum settle time has passed.
    assert!(matches!(
        holds.iter(app.world()).next(),
        Some((DeployHold::Settling(_), true))
    ));
    run_for(&mut app, planetes_station::capture::MIN_SETTLE_SECS + 0.5);
    assert_eq!(holds.iter(app.world()).count(), 0);
}

/// The readiness check: nothing to wait for without the station's catalogs.
#[test]
fn deploying_headless_needs_no_catalogs() {
    let mut app = App::new();
    app.add_plugins(MinimalPlugins);
    let ready = app
        .world_mut()
        .run_system_cached(crate::run::catalogs_ready)
        .expect("ran");
    assert!(ready);
}
