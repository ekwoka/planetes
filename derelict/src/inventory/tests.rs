//! Tests of the inventory in play: pure moves, stowing on a headless world, the hands
//! sync, encumbrance, and the hub's deploy loadout through a whole run.

use std::time::Duration;

use bevy::prelude::*;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use planetes_equipment::{EquipmentDepleted, Equipped};
use planetes_inventory::{Bag, InventoryError, Loadout, Stash};
use planetes_items::{ItemCatalog, ItemInstance, ItemUid, ItemUidSource, ToolKind};
use planetes_market::MarketSettings;
use planetes_props::{ItemLabel, LookTarget, PickupTarget, WorldItem};
use planetes_vitals::{DamageKind, Health, VitalsPlugin};

use super::encumbrance::{EncumbranceSettings, EncumbranceStatus};
use super::equip::{cycle_hands, select_slot, sync_hands};
use super::moves::{
    Area, Containers, Dest, MoveError, Taken, drop_cell, move_item, quick_equip, split_half,
    take_out,
};
use super::screen::{InventoryAction, apply_action};
use super::stow::{StowOutcome, StowRequest, WorldBag, stow_notice, stow_world_item};
use super::view::abbreviate;
use crate::loadout::{KIT_OXYGEN, KIT_SCANNER, PlayerLoadout, basic_kit, deploy_loadout};
use crate::profile::{ItemFate, Profile, ProfileStore, RunOutcome, RunReport};
use crate::run::{HudNotice, RequestLeave, RunPlayer, RunState};
use crate::ship::ShipLayout;

fn catalog() -> ItemCatalog {
    ItemCatalog::default_catalog()
}

fn item(catalog: &ItemCatalog, uids: &mut ItemUidSource, id: &str, count: u16) -> ItemInstance {
    catalog
        .instance(id, uids.next_uid(), count)
        .unwrap_or_else(|| panic!("no {id} in the default catalog"))
}

fn bag(catalog: &ItemCatalog, uids: &mut ItemUidSource, id: &str) -> Bag {
    Bag::new(catalog, item(catalog, uids, id, 1)).expect("a bag")
}

/// Runs `f` on run containers (no stash) over `loadout`.
fn with_run<T>(loadout: &mut Loadout, f: impl FnOnce(&mut Containers) -> T) -> T {
    let mut uids = ItemUidSource::new(99);
    let mut containers = Containers {
        loadout,
        stash: None,
        uids: &mut uids,
    };
    f(&mut containers)
}

// ------------------------------------------------------------------------------ moves

#[test]
fn moving_within_a_grid_moves_and_turns() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(1);
    let mut loadout = Loadout::new();
    let servo = item(&catalog, &mut uids, "servo", 1); // 1x2
    let uid = servo.uid;
    loadout
        .pockets
        .place(&catalog, servo, UVec2::ZERO, false)
        .unwrap();

    with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            uid,
            None,
            Dest::cell(Area::Pockets, UVec2::new(2, 1), true),
        )
    })
    .expect("turned to 2x1 at (2, 1)");
    let placement = loadout.pockets.get(uid).expect("still there");
    assert_eq!((placement.pos, placement.rotated), (UVec2::new(2, 1), true));

    // Turned back it would stick out of the 2-row pockets: refused, nothing changed.
    let before = loadout.clone();
    let error = with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            uid,
            None,
            Dest::cell(Area::Pockets, UVec2::new(3, 1), false),
        )
    })
    .unwrap_err();
    assert_eq!(error, MoveError::Inventory(InventoryError::OutOfBounds));
    assert_eq!(loadout, before);
}

#[test]
fn moving_between_grids_and_onto_stacks() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(2);
    let mut loadout = Loadout::new();
    loadout
        .equip_back(bag(&catalog, &mut uids, "backpack"))
        .unwrap();
    let wire = item(&catalog, &mut uids, "copper_wire", 6);
    let wire_uid = wire.uid;
    loadout
        .pockets
        .place(&catalog, wire, UVec2::ZERO, false)
        .unwrap();
    let more = item(&catalog, &mut uids, "copper_wire", 7);
    let more_uid = more.uid;
    loadout
        .back
        .as_mut()
        .unwrap()
        .grid_mut()
        .place(&catalog, more, UVec2::ZERO, false)
        .unwrap();

    // Onto the bag's stack of 7: 3 fit (stack 10), 3 stay in the pockets.
    with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            wire_uid,
            None,
            Dest::cell(Area::Bag, UVec2::ZERO, false),
        )
    })
    .unwrap();
    assert_eq!(
        loadout
            .back
            .as_ref()
            .unwrap()
            .grid()
            .get(more_uid)
            .unwrap()
            .item
            .count,
        10
    );
    assert_eq!(loadout.pockets.get(wire_uid).unwrap().item.count, 3);

    // To a free cell of the bag: moves whole.
    with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            wire_uid,
            None,
            Dest::cell(Area::Bag, UVec2::new(5, 4), false),
        )
    })
    .unwrap();
    assert!(loadout.pockets.is_empty());
    assert_eq!(
        loadout
            .back
            .as_ref()
            .unwrap()
            .grid()
            .get(wire_uid)
            .unwrap()
            .pos,
        UVec2::new(5, 4)
    );

    // A stack that's full refuses more.
    let error = with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Bag,
            wire_uid,
            None,
            Dest::cell(Area::Bag, UVec2::ZERO, false),
        )
    })
    .unwrap_err();
    assert_eq!(error, MoveError::Inventory(InventoryError::StackFull));
}

#[test]
fn splitting_takes_part_of_a_stack_with_a_new_uid() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(3);
    let mut loadout = Loadout::new();
    let chips = item(&catalog, &mut uids, "data_chip", 5);
    let uid = chips.uid;
    loadout
        .pockets
        .place(&catalog, chips, UVec2::ZERO, false)
        .unwrap();

    // Shift-drag: 2 of them to another cell.
    with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            uid,
            Some(2),
            Dest::cell(Area::Pockets, UVec2::new(3, 1), false),
        )
    })
    .unwrap();
    assert_eq!(loadout.pockets.get(uid).unwrap().item.count, 3);
    let split = loadout.pockets.at(&catalog, UVec2::new(3, 1)).unwrap();
    assert_eq!(split.item.count, 2);
    assert_ne!(split.item.uid, uid);

    // H: half of the 3 (1) into the first free spot.
    let new = with_run(&mut loadout, |c| {
        split_half(c, &catalog, Area::Pockets, uid)
    })
    .unwrap();
    assert_eq!(loadout.pockets.get(uid).unwrap().item.count, 2);
    assert_eq!(loadout.pockets.get(new).unwrap().item.count, 1);
    let total: u16 = loadout.pockets.items().map(|i| i.count).sum();
    assert_eq!(total, 5);
    let distinct: std::collections::HashSet<_> = loadout.items().map(|i| i.uid).collect();
    assert_eq!(distinct.len(), loadout.items().count());

    // A single item can't be split.
    let one = loadout.pockets.get(new).unwrap().item.uid;
    assert_eq!(
        with_run(&mut loadout, |c| split_half(
            c,
            &catalog,
            Area::Pockets,
            one
        )),
        Err(MoveError::BadSplit)
    );
}

#[test]
fn slots_check_what_goes_in_and_swap() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(4);
    let mut loadout = basic_kit(&catalog, 4); // scanner on belt 1, canister at (0, 0)
    let cutter = item(&catalog, &mut uids, "cutter", 1);
    let cutter_uid = cutter.uid;
    loadout
        .pockets
        .place(&catalog, cutter, UVec2::new(1, 0), false)
        .unwrap();
    let scanner_uid = loadout.tool_belt[0].as_ref().unwrap().uid;

    // The scanner to the hands; then dragging the cutter to the hands swaps the scanner
    // back to where the cutter was.
    with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Belt(0),
            scanner_uid,
            None,
            Dest::slot(Area::Hands),
        )
    })
    .unwrap();
    assert_eq!(loadout.hands.as_ref().unwrap().uid, scanner_uid);
    with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            cutter_uid,
            None,
            Dest::slot(Area::Hands),
        )
    })
    .unwrap();
    assert_eq!(loadout.hands.as_ref().unwrap().uid, cutter_uid);
    assert!(loadout.pockets.contains(scanner_uid));

    // Wire can't be held or go on the belt; a canister can go on the belt.
    let wire = item(&catalog, &mut uids, "copper_wire", 2);
    let wire_uid = wire.uid;
    loadout.pockets.auto_place(&catalog, wire).unwrap();
    let error = with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            wire_uid,
            None,
            Dest::slot(Area::Belt(2)),
        )
    })
    .unwrap_err();
    assert!(matches!(
        error,
        MoveError::Inventory(InventoryError::NotEquippable(_))
    ));
    let o2 = loadout
        .pockets
        .items()
        .find(|i| i.def == KIT_OXYGEN)
        .unwrap()
        .uid;
    with_run(&mut loadout, |c| {
        quick_equip(c, &catalog, Area::Pockets, o2)
    })
    .unwrap();
    assert!(loadout.tool_belt.iter().flatten().any(|i| i.uid == o2));

    // E on the hands puts the cutter on the first free belt slot.
    with_run(&mut loadout, |c| {
        quick_equip(c, &catalog, Area::Hands, cutter_uid)
    })
    .unwrap();
    assert!(loadout.hands.is_none());
    assert!(
        loadout
            .tool_belt
            .iter()
            .flatten()
            .any(|i| i.uid == cutter_uid)
    );
}

#[test]
fn bags_on_the_back_follow_the_bag_rules() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(5);
    let mut loadout = Loadout::new();
    let sling = item(&catalog, &mut uids, "sling_bag", 1);
    let sling_uid = sling.uid;
    loadout
        .pockets
        .place(&catalog, sling, UVec2::ZERO, false)
        .unwrap();

    // E on a bag in the pockets: on the back.
    with_run(&mut loadout, |c| {
        quick_equip(c, &catalog, Area::Pockets, sling_uid)
    })
    .unwrap();
    assert_eq!(loadout.back.as_ref().unwrap().item().uid, sling_uid);

    // Fill it, then try to put it in the pockets: refused, it holds items.
    let chip = item(&catalog, &mut uids, "data_chip", 1);
    let _ = loadout.stow(&catalog, chip).unwrap();
    let error = with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Back,
            sling_uid,
            None,
            Dest::cell(Area::Pockets, UVec2::ZERO, false),
        )
    })
    .unwrap_err();
    assert_eq!(error, MoveError::Inventory(InventoryError::BagNotEmpty));
    assert!(loadout.back.is_some());

    // Not a bag: refused on the back.
    let wire = item(&catalog, &mut uids, "copper_wire", 1);
    let wire_uid = wire.uid;
    loadout.pockets.auto_place(&catalog, wire).unwrap();
    let error = with_run(&mut loadout, |c| {
        move_item(
            c,
            &catalog,
            Area::Pockets,
            wire_uid,
            None,
            Dest::slot(Area::Back),
        )
    })
    .unwrap_err();
    assert!(matches!(
        error,
        MoveError::Inventory(InventoryError::NotABag(_))
    ));
}

#[test]
fn dropping_takes_items_and_whole_bags_out() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(6);
    let mut loadout = Loadout::new();
    let mut backpack = bag(&catalog, &mut uids, "backpack");
    backpack
        .grid_mut()
        .auto_place(&catalog, item(&catalog, &mut uids, "black_box", 1))
        .unwrap();
    let pack_uid = backpack.item().uid;
    loadout.equip_back(backpack).unwrap();
    let wire = item(&catalog, &mut uids, "copper_wire", 4);
    let wire_uid = wire.uid;
    loadout.pockets.auto_place(&catalog, wire).unwrap();

    // Half the wire to the world.
    let taken = with_run(&mut loadout, |c| {
        take_out(c, &catalog, Area::Pockets, wire_uid, Some(2))
    })
    .unwrap();
    let Taken::Item(dropped) = taken else {
        panic!("an item")
    };
    assert_eq!(dropped.count, 2);
    assert_ne!(dropped.uid, wire_uid);
    assert_eq!(loadout.pockets.get(wire_uid).unwrap().item.count, 2);

    // The full backpack comes out whole.
    let taken = with_run(&mut loadout, |c| {
        take_out(c, &catalog, Area::Back, pack_uid, None)
    })
    .unwrap();
    let Taken::Bag(dropped) = taken else {
        panic!("a bag")
    };
    assert_eq!(dropped.grid().len(), 1);
    assert!(loadout.back.is_none());

    // The same through an action, as the screen sends it.
    let action = InventoryAction::Drop {
        from: Area::Pockets,
        uid: wire_uid,
        count: None,
    };
    let taken = with_run(&mut loadout, |c| apply_action(c, &catalog, &action)).unwrap();
    assert!(matches!(taken, Some(Taken::Item(_))));
    assert!(loadout.pockets.is_empty());
}

#[test]
fn drop_cells_and_abbreviations() {
    assert_eq!(
        drop_cell(UVec2::new(3, 2), UVec2::new(1, 1)),
        Some(UVec2::new(2, 1))
    );
    assert_eq!(drop_cell(UVec2::new(0, 2), UVec2::new(1, 0)), None);
    assert_eq!(abbreviate("Copper Wire", 20), "Copper Wire");
    assert_eq!(abbreviate("Copper Wire", 6), "CopWir");
    assert_eq!(abbreviate("Copper Wire", 2), "CW");
    assert_eq!(abbreviate("Scanner", 4), "Scan");
    assert_eq!(abbreviate("Plasma Cutter", 1), "P");
}

// ------------------------------------------------------------------------------ stow (pure)

#[test]
fn stow_outcomes() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(7);
    let mut loadout = Loadout::new();

    let wire = item(&catalog, &mut uids, "copper_wire", 4);
    assert_eq!(
        stow_world_item(&mut loadout, &catalog, wire, None),
        Ok(StowOutcome::All)
    );

    let rack = item(&catalog, &mut uids, "server_rack", 1);
    let error = stow_world_item(&mut loadout, &catalog, rack, None).unwrap_err();
    assert_eq!(stow_notice(&error), "Too big to stow: carry it");

    // Fill the pockets: 4x2 = the wire stack + 7 more cells of chips.
    for _ in 0..7 {
        let chips = item(&catalog, &mut uids, "data_chip", 5);
        assert_eq!(
            stow_world_item(&mut loadout, &catalog, chips, None),
            Ok(StowOutcome::All)
        );
    }
    let before = loadout.clone();
    let black_box = item(&catalog, &mut uids, "black_box", 1);
    let error = stow_world_item(&mut loadout, &catalog, black_box, None).unwrap_err();
    assert_eq!(stow_notice(&error), "No room");
    assert_eq!(loadout, before);

    // 10 wire: 6 top up the stack of 4, the rest stays out.
    let wire = item(&catalog, &mut uids, "copper_wire", 10);
    let outcome = stow_world_item(&mut loadout, &catalog, wire, None).unwrap();
    let StowOutcome::Partial(rest) = outcome else {
        panic!("partial")
    };
    assert_eq!(rest.count, 4);
}

#[test]
fn bags_go_on_an_empty_back_and_round_trip_through_the_world() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(8);
    let mut loadout = Loadout::new();

    // A plain bag item: on the back, not in a grid.
    let pack = item(&catalog, &mut uids, "backpack", 1);
    let pack_uid = pack.uid;
    assert_eq!(
        stow_world_item(&mut loadout, &catalog, pack, None),
        Ok(StowOutcome::EquippedBag)
    );
    for id in ["black_box", "power_cell", "copper_wire"] {
        let loot = item(
            &catalog,
            &mut uids,
            id,
            2.min(catalog.get(id).unwrap().stack),
        );
        let _ = loadout.stow(&catalog, loot).unwrap();
    }
    let contents: Vec<_> = loadout.back.as_ref().unwrap().items().cloned().collect();

    // Out to the world whole...
    let taken = with_run(&mut loadout, |c| {
        take_out(c, &catalog, Area::Back, pack_uid, None)
    })
    .unwrap();
    let Taken::Bag(world_bag) = taken else {
        panic!("a bag")
    };
    assert!(loadout.back.is_none());

    // ...a second bag goes on the back meanwhile, so the full one can't be stowed...
    let sling = item(&catalog, &mut uids, "sling_bag", 1);
    stow_world_item(&mut loadout, &catalog, sling, None).unwrap();
    let before = loadout.clone();
    let error = stow_world_item(
        &mut loadout,
        &catalog,
        world_bag.item().clone(),
        Some(world_bag.clone()),
    )
    .unwrap_err();
    assert_eq!(error, InventoryError::BagNotEmpty);
    assert_eq!(loadout, before);

    // ...until the back is free again: it comes back with everything in it.
    loadout.take_back();
    let outcome = stow_world_item(
        &mut loadout,
        &catalog,
        world_bag.item().clone(),
        Some(world_bag),
    )
    .unwrap();
    assert_eq!(outcome, StowOutcome::EquippedBag);
    let back: Vec<_> = loadout.back.as_ref().unwrap().items().cloned().collect();
    assert_eq!(back, contents);
}

// ------------------------------------------------------------------------------ hands

#[test]
fn number_keys_and_cycling_move_belt_tools_through_the_hands() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(9);
    let mut loadout = basic_kit(&catalog, 9);
    let scanner = loadout.tool_belt[0].as_ref().unwrap().uid;
    let cutter = item(&catalog, &mut uids, "cutter", 1);
    let cutter_uid = cutter.uid;
    loadout.equip_belt(&catalog, 2, cutter).unwrap();
    let o2 = item(&catalog, &mut uids, "o2_canister", 1);
    loadout.equip_belt(&catalog, 1, o2).unwrap();
    let mut origin = None;

    // 1: the scanner out; 3: the cutter out, the scanner back on 1; 3 again: put away.
    select_slot(&mut loadout, &catalog, &mut origin, Some(0)).unwrap();
    assert_eq!(
        (loadout.hands.as_ref().unwrap().uid, origin),
        (scanner, Some(0))
    );
    select_slot(&mut loadout, &catalog, &mut origin, Some(2)).unwrap();
    assert_eq!(loadout.hands.as_ref().unwrap().uid, cutter_uid);
    assert_eq!(loadout.tool_belt[0].as_ref().unwrap().uid, scanner);
    select_slot(&mut loadout, &catalog, &mut origin, Some(2)).unwrap();
    assert!(loadout.hands.is_none());
    assert_eq!(loadout.tool_belt[2].as_ref().unwrap().uid, cutter_uid);
    // 2 holds a canister: not a tool.
    assert!(select_slot(&mut loadout, &catalog, &mut origin, Some(1)).is_err());

    // Cycling: empty -> scanner -> cutter (the canister skipped) -> empty; and back.
    let mut seen = Vec::new();
    for _ in 0..3 {
        cycle_hands(&mut loadout, &catalog, &mut origin, 1.0).unwrap();
        seen.push(loadout.hands.as_ref().map(|i| i.uid));
    }
    assert_eq!(seen, vec![Some(scanner), Some(cutter_uid), None]);
    cycle_hands(&mut loadout, &catalog, &mut origin, -1.0).unwrap();
    assert_eq!(loadout.hands.as_ref().map(|i| i.uid), Some(cutter_uid));
    // Every tool is still carried exactly once.
    assert_eq!(loadout.items().filter(|i| i.uid == scanner).count(), 1);
    assert_eq!(loadout.items().filter(|i| i.uid == cutter_uid).count(), 1);
}

#[test]
fn equipped_mirrors_the_hands_and_writes_charge_back() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(10);
    let mut loadout = Loadout::new();
    let cutter = item(&catalog, &mut uids, "cutter", 1);
    let uid = cutter.uid;
    loadout.equip_hands(&catalog, cutter).unwrap();
    let mut equipped = Equipped::default();

    sync_hands(&mut loadout, &mut equipped, &catalog);
    assert_eq!(equipped.item().unwrap().instance.uid, uid);

    // A use spends charge on the mirror; the sync writes it back.
    equipped.0.as_mut().unwrap().instance.state.charge = Some(42.0);
    assert!(sync_hands(&mut loadout, &mut equipped, &catalog));
    assert_eq!(loadout.hands.as_ref().unwrap().state.charge, Some(42.0));

    // The tool moved to the belt (inventory screen) after a use the same frame: the
    // charge still lands on it, and the mirror empties.
    equipped.0.as_mut().unwrap().instance.state.charge = Some(30.0);
    let tool = loadout.take_hands().unwrap();
    loadout.equip_belt(&catalog, 1, tool).unwrap();
    sync_hands(&mut loadout, &mut equipped, &catalog);
    assert_eq!(
        loadout.tool_belt[1].as_ref().unwrap().state.charge,
        Some(30.0)
    );
    assert!(equipped.is_empty());
}

// ------------------------------------------------------------------------------ encumbrance

#[test]
fn encumbrance_math() {
    let settings = EncumbranceSettings::default();
    assert_eq!(settings.factor(0.0), 1.0);
    assert_eq!(settings.factor(15.0), 1.0);
    assert!((settings.factor(27.5) - 0.75).abs() < 1e-5);
    assert!((settings.factor(40.0) - 0.5).abs() < 1e-5);
    assert!((settings.factor(42.5) - 0.45).abs() < 1e-5);
    assert!((settings.factor(45.0) - 0.4).abs() < 1e-5);
    assert_eq!(settings.factor(500.0), 0.4);
    assert_eq!(settings.factor(f32::NAN), 0.4);
    assert_eq!(settings.status(10.0), EncumbranceStatus::Light);
    assert_eq!(settings.status(20.0), EncumbranceStatus::Burdened);
    assert_eq!(settings.status(41.0), EncumbranceStatus::Heavy);
    assert_eq!(settings.status(90.0), EncumbranceStatus::Overloaded);
    // Monotone.
    let mut last = 1.0;
    for kg in 0..100 {
        let f = settings.factor(kg as f32);
        assert!(f <= last);
        last = f;
    }
}

// ------------------------------------------------------------------------------ headless world

/// A headless app with the run loop and the inventory on a player aboard the ship, in a
/// run, with `loadout`.
fn app(loadout: Loadout) -> (App, Entity) {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, StatesPlugin, VitalsPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_millis(
            250,
        )))
        .insert_resource(ProfileStore { path: None })
        .init_resource::<PickupTarget>()
        .init_resource::<LookTarget>()
        .add_plugins((crate::profile::plugin, crate::run::plugin, super::plugin));
    let layout = app.world().resource::<ShipLayout>().clone();
    let aboard = layout.to_world(Vec3::new(0.0, 2.0, 4.5));
    let player = app
        .world_mut()
        .spawn((
            RunPlayer,
            PlayerLoadout(loadout),
            Equipped::default(),
            Health::full(100.0),
            Transform::from_translation(aboard),
        ))
        .id();
    app.update();
    app.world_mut()
        .resource_mut::<NextState<RunState>>()
        .set(RunState::InRun);
    app.update();
    (app, player)
}

fn loadout_of(app: &App, player: Entity) -> Loadout {
    app.world().get::<PlayerLoadout>(player).unwrap().0.clone()
}

fn notice(app: &App) -> String {
    app.world()
        .resource::<HudNotice>()
        .current()
        .unwrap_or_default()
        .to_owned()
}

fn stow_target(app: &mut App, player: Entity, target: Entity) {
    app.insert_resource(PickupTarget(Some(target)));
    app.world_mut().trigger(StowRequest { entity: player });
    app.update();
}

#[test]
fn stowing_on_a_headless_world() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(11);
    let (mut app, player) = app(Loadout::new());

    // All of it: the prop goes.
    let wire = app
        .world_mut()
        .spawn(WorldItem(item(&catalog, &mut uids, "copper_wire", 6)))
        .id();
    stow_target(&mut app, player, wire);
    assert!(app.world().get_entity(wire).is_err());
    assert_eq!(
        loadout_of(&app, player)
            .items()
            .map(|i| i.count)
            .sum::<u16>(),
        6
    );

    // Too big: the prop stays, the HUD says so.
    let rack = app
        .world_mut()
        .spawn(WorldItem(item(&catalog, &mut uids, "server_rack", 1)))
        .id();
    app.insert_resource(PickupTarget(None))
        .insert_resource(LookTarget(Some(rack)));
    app.world_mut().trigger(StowRequest { entity: player });
    app.update();
    assert!(app.world().get_entity(rack).is_ok());
    assert_eq!(notice(&app), "Too big to stow: carry it");
    app.insert_resource(LookTarget(None));

    // Fill the pockets (7 more cells), then a partial: 10 wire, 4 top up the stack.
    for _ in 0..7 {
        let chips = app
            .world_mut()
            .spawn(WorldItem(item(&catalog, &mut uids, "data_chip", 5)))
            .id();
        stow_target(&mut app, player, chips);
    }
    let more = item(&catalog, &mut uids, "copper_wire", 10);
    let more_uid = more.uid;
    let pile = app.world_mut().spawn(WorldItem(more)).id();
    stow_target(&mut app, player, pile);
    let rest = app.world().get::<WorldItem>(pile).expect("the rest stays");
    assert_eq!((rest.0.uid, rest.0.count), (more_uid, 6));
    let label = app.world().get::<ItemLabel>(pile).unwrap();
    assert!(label.0.starts_with("Copper Wire x6"), "{}", label.0);
    let mass = app.world().get::<avian3d::prelude::Mass>(pile).unwrap();
    assert!((mass.0 - 6.0 * catalog.get("copper_wire").unwrap().mass).abs() < 1e-5);

    // Full: nothing changes, "No room".
    let before = loadout_of(&app, player);
    let chip = app
        .world_mut()
        .spawn(WorldItem(item(&catalog, &mut uids, "black_box", 1)))
        .id();
    stow_target(&mut app, player, chip);
    assert!(app.world().get_entity(chip).is_ok());
    assert_eq!(notice(&app), "No room");
    assert_eq!(loadout_of(&app, player), before);
}

#[test]
fn a_full_bag_round_trips_through_the_world_on_a_headless_world() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(12);
    let mut full = bag(&catalog, &mut uids, "backpack");
    full.grid_mut()
        .auto_place(&catalog, item(&catalog, &mut uids, "black_box", 1))
        .unwrap();
    let (mut app, player) = app(Loadout::new());
    let prop = app
        .world_mut()
        .spawn((WorldItem(full.item().clone()), WorldBag(full.clone())))
        .id();
    stow_target(&mut app, player, prop);
    assert!(app.world().get_entity(prop).is_err());
    assert_eq!(loadout_of(&app, player).back, Some(full));
}

#[test]
fn stowing_the_held_prop_lets_go_of_it() {
    use bevy_ahoy::camera::CharacterControllerCameraOf;
    use bevy_ahoy::pickup::prelude::Holding;
    let catalog = catalog();
    let mut uids = ItemUidSource::new(13);
    let (mut app, player) = app(Loadout::new());
    let held = app
        .world_mut()
        .spawn(WorldItem(item(&catalog, &mut uids, "toaster", 1)))
        .id();
    let other = app
        .world_mut()
        .spawn(WorldItem(item(&catalog, &mut uids, "phone", 1)))
        .id();
    let camera = app
        .world_mut()
        .spawn(CharacterControllerCameraOf::new(player))
        .id();
    app.world_mut().entity_mut(camera).insert(Holding(held));

    // The pickup target is something else: the held prop wins.
    stow_target(&mut app, player, other);
    assert!(app.world().get_entity(held).is_err());
    assert!(app.world().get_entity(other).is_ok());
    assert!(app.world().get::<Holding>(camera).is_none());
    assert!(loadout_of(&app, player).items().any(|i| i.def == "toaster"));
}

fn report(app: &App) -> RunReport {
    app.world().resource::<RunReport>().clone()
}

fn extract(app: &mut App) {
    app.world_mut().trigger(RequestLeave);
    app.update();
    for _ in 0..((crate::run::LEAVE_SECS + 1.0) / 0.25) as usize {
        app.update();
    }
    assert_eq!(
        *app.world().resource::<State<RunState>>().get(),
        RunState::Results
    );
}

#[test]
fn extraction_right_after_a_use_banks_the_spent_charge() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(14);
    let mut loadout = Loadout::new();
    let cutter = item(&catalog, &mut uids, "cutter", 1);
    let cutter_uid = cutter.uid;
    loadout.equip_hands(&catalog, cutter).unwrap();
    let kit = item(&catalog, &mut uids, "patch_kit", 1);
    let kit_uid = kit.uid;
    loadout.equip_belt(&catalog, 0, kit).unwrap();
    let (mut app, player) = app(loadout);
    let mirror = app
        .world()
        .get::<Equipped>(player)
        .unwrap()
        .item()
        .unwrap()
        .instance
        .uid;
    assert_eq!(mirror, cutter_uid);

    // A use spends charge on the mirror (as `planetes_equipment` does)...
    app.world_mut()
        .get_mut::<Equipped>(player)
        .unwrap()
        .0
        .as_mut()
        .unwrap()
        .instance
        .state
        .charge = Some(55.0);
    app.update();

    // ...then the patch kit comes out and is used up (`consumed_when_empty`).
    {
        let mut player_loadout = app.world_mut().get_mut::<PlayerLoadout>(player).unwrap();
        let cutter = player_loadout.take_hands().unwrap();
        let kit = player_loadout.take_belt(0).unwrap();
        player_loadout.equip_belt(&catalog, 0, cutter).unwrap();
        player_loadout.equip_hands(&catalog, kit).unwrap();
    }
    app.update();
    let mut dry = app
        .world()
        .get::<Equipped>(player)
        .unwrap()
        .item()
        .unwrap()
        .instance
        .clone();
    assert_eq!(dry.uid, kit_uid);
    dry.state.charge = Some(0.0);
    app.world_mut().get_mut::<Equipped>(player).unwrap().0 = None;
    app.world_mut().trigger(EquipmentDepleted {
        user: player,
        item: dry,
        tool: ToolKind::PatchKit,
        removed: true,
    });
    app.update();

    extract(&mut app);
    let report = report(&app);
    let banked_cutter = report
        .lines
        .iter()
        .find(|l| l.item.uid == cutter_uid)
        .expect("cutter");
    assert_eq!(banked_cutter.item.state.charge, Some(55.0));
    assert!(
        report.lines.iter().all(|l| l.item.uid != kit_uid),
        "a used-up kit isn't banked"
    );
    let profile = app.world().resource::<Profile>();
    let stashed = profile.stash.grid.get(cutter_uid).expect("in the stash");
    assert_eq!(stashed.item.state.charge, Some(55.0));
}

// ------------------------------------------------------------------------------ hub & uids

/// Moves the first stash item of def `id` into the profile's next loadout at `dest`.
fn choose(profile: &mut Profile, catalog: &ItemCatalog, id: &str, dest: Dest) {
    let uid = profile
        .stash
        .grid
        .items()
        .find(|i| i.def == id)
        .expect(id)
        .uid;
    let mut uids = ItemUidSource::new(77);
    let mut containers = Containers {
        loadout: &mut profile.next_loadout,
        stash: Some(&mut profile.stash),
        uids: &mut uids,
    };
    move_item(&mut containers, catalog, Area::Stash, uid, None, dest).expect("chosen");
}

fn stocked_profile(catalog: &ItemCatalog) -> Profile {
    let mut uids = ItemUidSource::new(15);
    let mut profile = Profile::default();
    let items =
        ["sling_bag", "cutter", "patch_kit", "data_chip"].map(|id| item(catalog, &mut uids, id, 1));
    profile.bank(catalog, items);
    profile
}

#[test]
fn the_deploy_loadout_leaves_the_stash_and_is_banked_back_on_extraction() {
    let catalog = catalog();
    let mut profile = stocked_profile(&catalog);
    choose(&mut profile, &catalog, "sling_bag", Dest::slot(Area::Back));
    choose(&mut profile, &catalog, "cutter", Dest::slot(Area::Belt(0)));
    choose(
        &mut profile,
        &catalog,
        "patch_kit",
        Dest::cell(Area::Bag, UVec2::ZERO, false),
    );
    assert_eq!(
        profile.stash.grid.len(),
        1,
        "only the chip is left in the stash"
    );

    let (loadout, _) = profile.take_deploy_loadout(&catalog, 5);
    assert_eq!(profile.next_loadout, Loadout::new());
    let ids: Vec<&str> = loadout.items().map(|i| i.def.as_str()).collect();
    for id in ["sling_bag", "cutter", "patch_kit", KIT_SCANNER, KIT_OXYGEN] {
        assert!(ids.contains(&id), "{id} in {ids:?}");
    }
    // The cutter kept belt slot 1, so the kit's scanner took the next one.
    assert_eq!(loadout.tool_belt[0].as_ref().unwrap().def, "cutter");
    assert_eq!(loadout.tool_belt[1].as_ref().unwrap().def, KIT_SCANNER);

    // Extracted: everything comes home; the free kit goes back to the ship.
    let mut carried = loadout.clone();
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Extracted,
        5,
        1.0,
        carried.take_all(),
    );
    let stashed: Vec<&str> = profile.stash.grid.items().map(|i| i.def.as_str()).collect();
    for id in ["sling_bag", "cutter", "patch_kit", "data_chip"] {
        assert!(stashed.contains(&id), "{id} in {stashed:?}");
    }
    for id in [KIT_SCANNER, KIT_OXYGEN] {
        assert!(!stashed.contains(&id), "{id} is returned, not stashed");
        assert!(
            report
                .lines
                .iter()
                .any(|l| l.item.def == id && l.fate == ItemFate::Returned)
        );
    }
    assert!(profile.bulk.is_empty());
}

#[test]
fn the_deploy_loadout_is_lost_on_death() {
    let catalog = catalog();
    let mut profile = stocked_profile(&catalog);
    choose(&mut profile, &catalog, "cutter", Dest::slot(Area::Hands));
    let (mut loadout, _) = profile.take_deploy_loadout(&catalog, 6);
    let report = profile.finish_run(
        &catalog,
        &MarketSettings::default(),
        RunOutcome::Died(DamageKind::Generic),
        6,
        1.0,
        loadout.take_all(),
    );
    assert!(
        report
            .lines
            .iter()
            .any(|l| l.item.def == "cutter" && l.fate == ItemFate::Lost)
    );
    assert!(profile.stash.grid.items().all(|i| i.def != "cutter"));
    assert!(profile.bulk.iter().all(|i| i.def != "cutter"));
}

#[test]
fn kit_uids_never_collide_with_chosen_or_stashed_items() {
    let catalog = catalog();
    // A chosen item that has exactly the uid the kit would draw first.
    let first_kit_uid = ItemUidSource::new(8 ^ crate::loadout::KIT_UID_SALT).next_uid();
    let mut chosen = Loadout::new();
    let clash = catalog.instance("scanner", first_kit_uid, 1).unwrap();
    chosen.equip_belt(&catalog, 2, clash).unwrap();
    let loadout = deploy_loadout(&catalog, 8, 0, chosen, |_| false);
    assert_eq!(loadout.items().filter(|i| i.def == KIT_SCANNER).count(), 2);
    let uids: std::collections::HashSet<ItemUid> = loadout.items().map(|i| i.uid).collect();
    assert_eq!(uids.len(), loadout.items().count());

    // And one the profile says is taken.
    let second = deploy_loadout(&catalog, 8, 0, Loadout::new(), |uid| uid == first_kit_uid);
    assert!(second.items().all(|i| i.uid != first_kit_uid));
    assert_eq!(second.items().count(), 2);
}

#[test]
fn two_extractions_with_the_same_seed_all_go_to_the_stash() {
    let catalog = catalog();
    let mut profile = Profile::default();
    for _ in 0..2 {
        let (mut loadout, salt) = profile.take_deploy_loadout(&catalog, 22);
        // "Loot" from the same seed, as the station would roll it: same uids every run
        // unless salted.
        let mut loot_uids = ItemUidSource::new(22 ^ salt);
        let loot = item(&catalog, &mut loot_uids, "data_chip", 1);
        let mut items = loadout.take_all();
        items.push(loot);
        let report = profile.finish_run(
            &catalog,
            &MarketSettings::default(),
            RunOutcome::Extracted,
            22,
            1.0,
            items,
        );
        assert!(
            report
                .lines
                .iter()
                .all(|l| l.fate == ItemFate::Stash || l.fate == ItemFate::Returned),
            "{report:?}"
        );
        assert!(
            report
                .lines
                .iter()
                .any(|l| l.item.def == "data_chip" && l.fate == ItemFate::Stash)
        );
    }
    assert!(profile.bulk.is_empty());
    let uids: std::collections::HashSet<ItemUid> =
        profile.stash.grid.items().map(|i| i.uid).collect();
    assert_eq!(uids.len(), profile.stash.grid.len());

    // The safety net: the same uids banked twice (no salt at all) still all stash.
    let mut profile = Profile::default();
    for _ in 0..2 {
        let report = profile.bank(&catalog, basic_kit(&catalog, 22).take_all());
        assert!(report.iter().all(|l| l.fate == ItemFate::Stash));
    }
    assert!(profile.bulk.is_empty());
    assert_eq!(
        profile
            .stash
            .grid
            .items()
            .filter(|i| i.def == KIT_SCANNER)
            .count(),
        2
    );
}

#[test]
fn old_profiles_load_without_the_new_fields() {
    let profile: Profile =
        ron::from_str("(credits: 5, stash: (grid: (size: (10, 20), placements: [])))").unwrap();
    assert_eq!(profile.next_loadout, Loadout::new());
    assert_eq!(profile.uid_counter, 0);
    let _ = Stash::new();
}

/// A drop that can't spawn its prop is refused before anything is taken: in the hub
/// (no world to drop into), and in a run without prop shapes. The item stays put.
#[test]
fn drops_that_cant_spawn_are_refused_and_keep_the_item() {
    let catalog = catalog();
    let mut uids = ItemUidSource::new(0xD20);
    let mut loadout = Loadout::new();
    let chip = item(&catalog, &mut uids, "data_chip", 2);
    let _ = loadout.stow(&catalog, chip.clone()).unwrap();

    // A run without `PropShapes` (this headless app has none).
    let (mut app, player) = app(loadout.clone());
    assert!(
        app.world()
            .get_resource::<planetes_props::PropShapes>()
            .is_none()
    );
    app.world_mut().write_message(InventoryAction::Drop {
        from: Area::Pockets,
        uid: chip.uid,
        count: None,
    });
    app.update();
    assert!(loadout_of(&app, player).contains(chip.uid), "not taken");
    assert_eq!(notice(&app), "Can't drop that here");

    // The hub: the next run's loadout keeps it.
    app.world_mut().resource_mut::<Profile>().next_loadout = loadout;
    app.world_mut()
        .resource_mut::<NextState<RunState>>()
        .set(RunState::Hub);
    app.update();
    assert_eq!(
        *app.world().resource::<State<RunState>>().get(),
        RunState::Hub
    );
    app.world_mut().write_message(InventoryAction::Drop {
        from: Area::Pockets,
        uid: chip.uid,
        count: None,
    });
    app.update();
    let profile = app.world().resource::<Profile>();
    assert!(profile.next_loadout.contains(chip.uid), "not taken");
    assert_eq!(notice(&app), "Can't drop that here");
}
