//! Headless tests of D4/D5: oxygen in the ship and in vacuum (with avian's real overlaps),
//! canisters, suffocation, live wires, breaches, lockers, sealed doors and the tools, all
//! through `planetes_equipment`'s real use pipeline (ray casts included).
//!
//! The player here is a kinematic capsule with `planetes_character::player`'s collider and
//! layers, without the ahoy controller or a camera: the use ray then starts at the player
//! itself, looking down its -Z.

use std::time::Duration;

use avian3d::prelude::*;
use bevy::asset::AssetPlugin;
use bevy::input::InputPlugin;
use bevy::mesh::MeshPlugin;
use bevy::prelude::*;
use bevy::scene::ScenePlugin;
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use bevy_ahoy::pickup::prelude::Holding;
use bevy_enhanced_input::prelude::{EnhancedInputPlugin, InputContextAppExt};
use planetes_character::{PLAYER_LAYER, PlayerInput};
use planetes_equipment::{EquipmentPlugin, Equipped, EquippedItem, UseRequest, UseSlot};
use planetes_items::{ItemCatalog, ItemUid};
use planetes_props::{PropShapes, Revealed, WorldItem};
use planetes_station::{
    CurrentStation, CurrentStationEnv, Hazard, HazardArea, LootUidSalt, OpenSealedDoor, SealedDoor,
    StationPiece, StationSettings, trigger_layers,
};
use planetes_station_env::{EnvSettings, HazardSpawn, StationEnv, plan_env};
use planetes_station_gen::{RoomCatalog, RoomKind, StationLayout};
use planetes_vitals::{
    Atmosphere, AtmosphereVolume, DamageKind, DamageVolume, Health, InAtmosphere, Oxygen,
    SuitIntegrity, VitalsPlugin,
};

use crate::hazards::{
    CUT_DOOR_SECS, CUT_LOCK_SECS, CUT_WIRE_SECS, Neutralized, REPRESSURIZE_SECS, Repressurizing,
    THIN_AFTER_SECS, WIRE_DAMAGE, hazard_index, locker_loot, vented_hallways,
};
use crate::loadout::{PlayerLoadout, basic_kit};
use crate::profile::{ProfileStore, RunOutcome, RunReport};
use crate::run::{CurrentRun, HudNotice, RunPlayer, RunState};
use crate::ship::ShipLayout;
use crate::survival::{ConsumablePick, PLAYER_OXYGEN, UseConsumable};
use crate::tools::scanner::{SCAN_RADIUS, SCAN_SECS, ScanLabel};
use crate::tools::{CutterProgress, ScanPulse};

const DT: f32 = 1.0 / 60.0;

fn catalog() -> ItemCatalog {
    ItemCatalog::default_catalog()
}

/// The whole D4/D5 game logic on avian, in InRun.
fn app() -> App {
    app_with(|_| {})
}

/// [`app`], with `setup` adding to it before it is finished.
fn app_with(setup: impl FnOnce(&mut App)) -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        StatesPlugin,
        TransformPlugin,
        InputPlugin,
        AssetPlugin::default(),
        MeshPlugin,
        ScenePlugin,
        PhysicsPlugins::default(),
        EnhancedInputPlugin,
        VitalsPlugin::default(),
    ))
    .init_asset::<StandardMaterial>()
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f32(
        DT,
    )))
    .insert_resource(ProfileStore { path: None })
    .init_resource::<PropShapes>()
    .init_resource::<CurrentStation>()
    .init_resource::<CurrentStationEnv>();
    app.add_input_context::<PlayerInput>();
    app.add_plugins(EquipmentPlugin);
    app.add_plugins((
        crate::profile::plugin,
        crate::run::plugin,
        crate::survival::plugin,
        crate::hazards::plugin,
        crate::tools::plugin,
    ))
    .add_systems(Update, planetes_props::tick_revealed);
    setup(&mut app);
    app.finish();
    app.cleanup();
    app.update();
    app.world_mut()
        .resource_mut::<NextState<RunState>>()
        .set(RunState::InRun);
    app.update();
    assert_eq!(state_of(&app), RunState::InRun);
    app
}

fn state_of(app: &App) -> RunState {
    *app.world().resource::<State<RunState>>().get()
}

fn run_for(app: &mut App, secs: f32) {
    for _ in 0..(secs / DT).ceil() as usize {
        app.update();
    }
}

/// A run player at `at`, looking down -Z, with the kit and `tool` (a catalog id) in hand.
fn player(app: &mut App, at: Vec3, tool: Option<&str>) -> Entity {
    let catalog = catalog();
    let equipped = tool.map(|id| {
        let def = catalog.get(id).expect("tool def");
        EquippedItem::from_def(def, def.instance(ItemUid(77), 1)).expect("a tool")
    });
    let player = app
        .world_mut()
        .spawn((
            RunPlayer,
            PlayerLoadout(basic_kit(&catalog, 5)),
            Health::full(100.0),
            Equipped(equipped),
            RigidBody::Kinematic,
            Collider::capsule(1.0, 2.0),
            CollisionLayers::new(PLAYER_LAYER, LayerMask::ALL),
            Transform::from_translation(at),
        ))
        .id();
    app.update();
    player
}

fn move_to(app: &mut App, entity: Entity, at: Vec3) {
    let mut entity = app.world_mut().entity_mut(entity);
    entity
        .get_mut::<Transform>()
        .expect("transform")
        .translation = at;
    if let Some(mut position) = entity.get_mut::<Position>() {
        position.0 = at;
    }
}

fn oxygen(app: &App, player: Entity) -> Oxygen {
    *app.world().get::<Oxygen>(player).expect("oxygen")
}

fn set_oxygen(app: &mut App, player: Entity, current: f32) {
    app.world_mut()
        .get_mut::<Oxygen>(player)
        .expect("oxygen")
        .current = current;
}

fn charge(app: &App, player: Entity) -> Option<f32> {
    app.world()
        .get::<Equipped>(player)
        .and_then(Equipped::charge)
}

/// Uses the equipped tool for one press (a press tool) or `secs` of holding (a hold tool).
fn use_tool(app: &mut App, player: Entity, slot: UseSlot, secs: f32) {
    let frames = ((secs / DT).ceil() as usize).max(1);
    for frame in 0..frames {
        app.world_mut().write_message(UseRequest {
            user: player,
            slot,
            pressed: frame == 0,
        });
        app.update();
    }
}

/// A static "station" body for markers to hang off, like `StationRoot`.
fn station_body(app: &mut App) -> Entity {
    app.world_mut()
        .spawn((RigidBody::Static, Transform::default()))
        .id()
}

/// A hazard marker (a solid collider, like `planetes_station`'s) at `at`.
fn hazard(app: &mut App, body: Entity, hazard: Hazard, at: Vec3) -> Entity {
    app.world_mut()
        .spawn((
            hazard,
            Collider::cuboid(1.0, 1.0, 1.0),
            Transform::from_translation(at),
            ChildOf(body),
        ))
        .id()
}

fn notice(app: &App) -> String {
    app.world()
        .resource::<HudNotice>()
        .current()
        .unwrap_or_default()
        .to_owned()
}

/// A generated station (busy environment) with its plan, for tests that need real indices.
fn station(seed: u64) -> (StationLayout, StationEnv) {
    let catalog = RoomCatalog::default_catalog();
    let mut settings = StationSettings::default();
    settings.generator.seed = Some(seed);
    let layout = planetes_station_gen::generate(&catalog, &settings.generator, settings.entrance);
    let env_settings = EnvSettings {
        hazard_chance: 0.6,
        hallway_hazard_scale: 1.0,
        seal_chance: 0.6,
        leak_chance: 0.3,
        ..default()
    };
    let env = plan_env(&layout, &catalog, &env_settings, layout.seed);
    (layout, env)
}

// --- D4: oxygen -------------------------------------------------------------------------

#[test]
fn players_get_vitals_and_the_ship_refills_while_vacuum_drains() {
    let mut app = app();
    let layout = app.world().resource::<ShipLayout>().clone();
    let aboard = layout.to_world(Vec3::new(0.0, 2.0, 4.5));
    let player = player(&mut app, aboard, None);
    assert_eq!(oxygen(&app, player).capacity, PLAYER_OXYGEN);
    assert_eq!(
        app.world().get::<SuitIntegrity>(player),
        Some(&SuitIntegrity::default())
    );

    // Aboard: avian reports the overlap with the cabin's air, and the tank refills.
    set_oxygen(&mut app, player, 50.0);
    run_for(&mut app, 1.0);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Pressurized))
    );
    assert!(oxygen(&app, player).current > 55.0);

    // Out on the pad (no volume): vacuum, 1 s of O2 per second.
    move_to(&mut app, player, layout.to_world(Vec3::new(0.0, 2.0, 13.0)));
    run_for(&mut app, 0.5);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Vacuum))
    );
    let before = oxygen(&app, player).current;
    run_for(&mut app, 2.0);
    let drained = before - oxygen(&app, player).current;
    assert!((drained - 2.0).abs() < 0.1, "drained {drained}");

    // A thin station piece on the station's trigger layers: half the rate.
    let thin = app
        .world_mut()
        .spawn((
            AtmosphereVolume(Atmosphere::Thin),
            RigidBody::Static,
            Sensor,
            Collider::cuboid(10.0, 10.0, 10.0),
            trigger_layers(),
            Transform::from_xyz(200.0, 0.0, 0.0),
        ))
        .id();
    move_to(&mut app, player, Vec3::new(200.0, 0.0, 0.0));
    run_for(&mut app, 0.5);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Thin))
    );
    let colliding = app.world().get::<CollidingEntities>(player).unwrap();
    assert!(colliding.contains(&thin));
    let before = oxygen(&app, player).current;
    run_for(&mut app, 2.0);
    let drained = before - oxygen(&app, player).current;
    assert!((drained - 1.0).abs() < 0.1, "drained {drained}");
}

#[test]
fn canisters_come_out_of_the_loadout_and_refill() {
    let mut app = app();
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), None);
    // A full tank refuses: no canister wasted.
    app.world_mut().trigger(UseConsumable {
        entity: player,
        pick: ConsumablePick::Oxygen,
    });
    app.update();
    assert_eq!(notice(&app), "O2 tank already full");
    let canisters = |app: &App| {
        app.world()
            .get::<PlayerLoadout>(player)
            .unwrap()
            .items()
            .filter(|item| item.def.as_str() == "o2_canister")
            .count()
    };
    assert_eq!(canisters(&app), 1);

    set_oxygen(&mut app, player, 20.0);
    app.world_mut().trigger(UseConsumable {
        entity: player,
        pick: ConsumablePick::Oxygen,
    });
    app.update();
    // 90 s from the canister, less a frame or two of vacuum.
    let current = oxygen(&app, player).current;
    assert!((current - 110.0).abs() < 0.2, "{current}");
    assert_eq!(canisters(&app), 0);
    assert!(notice(&app).starts_with("O2 Canister"), "{}", notice(&app));

    app.world_mut().trigger(UseConsumable {
        entity: player,
        pick: ConsumablePick::Oxygen,
    });
    app.update();
    assert!(notice(&app).starts_with("No O2 canister"));
}

#[test]
fn suffocation_reaches_results_with_its_cause() {
    let mut app = app();
    // In vacuum, a second of air left.
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), None);
    set_oxygen(&mut app, player, 1.0);
    run_for(&mut app, 12.0);
    assert_eq!(state_of(&app), RunState::Dead);
    run_for(&mut app, crate::run::DEATH_SCREEN_SECS + 0.5);
    assert_eq!(state_of(&app), RunState::Results);
    let report = app.world().resource::<RunReport>();
    assert_eq!(report.outcome, RunOutcome::Died(DamageKind::Suffocation));
    assert_eq!(
        crate::results::cause_text(DamageKind::Suffocation),
        "Suffocated"
    );
}

// --- D5: hazards and tools ----------------------------------------------------------------

#[test]
fn live_wires_hurt_until_the_cutter_cuts_them() {
    let mut app = app();
    let body = station_body(&mut app);
    let wire = hazard(
        &mut app,
        body,
        Hazard {
            piece: 0,
            kind: HazardSpawn::LiveWire { cell: IVec3::ZERO },
        },
        Vec3::new(500.0, 0.0, -3.0),
    );
    // Its area reaches back over where the player stands.
    let area = app
        .world_mut()
        .spawn((
            HazardArea,
            Sensor,
            Collider::cuboid(3.0, 3.0, 3.0),
            trigger_layers(),
            Transform::from_xyz(0.0, 0.0, 3.0),
            ChildOf(wire),
        ))
        .id();
    assert_eq!(app.world().get::<DamageVolume>(area), Some(&WIRE_DAMAGE));
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("cutter"));
    app.world_mut()
        .get_mut::<Health>(player)
        .expect("health")
        .current = 100.0;
    run_for(&mut app, 1.0);
    let health = app.world().get::<Health>(player).unwrap().current;
    assert!(health < 90.0 && health > 80.0, "{health}");
    assert!(app.world().get::<SuitIntegrity>(player).unwrap().current < 1.0);

    // Not long enough: still live.
    use_tool(&mut app, player, UseSlot::Primary, CUT_WIRE_SECS * 0.5);
    assert!(app.world().get::<Neutralized>(wire).is_none());
    let spent = 100.0 - charge(&app, player).unwrap();
    assert!(spent > 0.0);
    // Through.
    use_tool(&mut app, player, UseSlot::Primary, CUT_WIRE_SECS * 0.6);
    app.update();
    assert!(app.world().get::<Neutralized>(wire).is_some());
    assert!(app.world().get::<DamageVolume>(area).is_none());
    let fuel = charge(&app, player).unwrap();
    // ~5 fuel/s for ~2 s of cutting.
    assert!((100.0 - fuel - 5.0 * CUT_WIRE_SECS).abs() < 1.0, "{fuel}");
    // No more damage, and the cut wire costs no fuel.
    let health = app.world().get::<Health>(player).unwrap().current;
    run_for(&mut app, 1.0);
    assert_eq!(app.world().get::<Health>(player).unwrap().current, health);
    use_tool(&mut app, player, UseSlot::Primary, 0.5);
    assert_eq!(charge(&app, player), Some(fuel));
}

#[test]
fn cutter_progress_resets_on_another_target_and_is_free_on_walls() {
    let mut app = app();
    let body = station_body(&mut app);
    let wire = |cell| Hazard {
        piece: 0,
        kind: HazardSpawn::LiveWire { cell },
    };
    let a = hazard(
        &mut app,
        body,
        wire(IVec3::ZERO),
        Vec3::new(500.0, 0.0, -3.0),
    );
    let b = hazard(&mut app, body, wire(IVec3::X), Vec3::new(503.0, 0.0, 0.0));
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("cutter"));
    let face = |app: &mut App, yaw: f32| {
        app.world_mut()
            .get_mut::<Transform>(player)
            .unwrap()
            .rotation = Quat::from_rotation_y(yaw);
        app.update();
    };

    use_tool(&mut app, player, UseSlot::Primary, CUT_WIRE_SECS * 0.75);
    let progress = *app.world().get::<CutterProgress>(player).unwrap();
    assert_eq!(progress.target.map(|(e, _)| e), Some(a));
    // Turn to B (-90° yaw looks down +X) and cut a little: A's progress is gone.
    face(&mut app, -std::f32::consts::FRAC_PI_2);
    use_tool(&mut app, player, UseSlot::Primary, 0.5);
    let progress = *app.world().get::<CutterProgress>(player).unwrap();
    assert_eq!(progress.target.map(|(e, _)| e), Some(b));
    assert!(progress.done < 0.6);
    // Back to A: another 3/4 isn't enough, since it started over.
    face(&mut app, 0.0);
    use_tool(&mut app, player, UseSlot::Primary, CUT_WIRE_SECS * 0.75);
    assert!(app.world().get::<Neutralized>(a).is_none());
    assert!(app.world().get::<Neutralized>(b).is_none());

    // A wall burns nothing.
    face(&mut app, std::f32::consts::PI);
    app.world_mut().spawn((
        Collider::cuboid(4.0, 4.0, 0.2),
        Transform::from_xyz(500.0, 0.0, 2.0),
        ChildOf(body),
    ));
    app.update();
    let fuel = charge(&app, player);
    use_tool(&mut app, player, UseSlot::Primary, 0.5);
    assert_eq!(charge(&app, player), fuel);
}

#[test]
fn sealing_the_last_breach_repressurizes_its_room() {
    let mut app = app();
    let body = station_body(&mut app);
    let breach = |cell| Hazard {
        piece: 4,
        kind: HazardSpawn::Breach {
            cell,
            facing: planetes_station_gen::Facing::NegZ,
        },
    };
    let first = hazard(
        &mut app,
        body,
        breach(IVec3::ZERO),
        Vec3::new(500.0, 0.0, -3.0),
    );
    let second = hazard(&mut app, body, breach(IVec3::X), Vec3::new(503.0, 0.0, 0.0));
    let volume = app
        .world_mut()
        .spawn((
            StationPiece(4),
            AtmosphereVolume(Atmosphere::Vacuum),
            Transform::from_xyz(600.0, 0.0, 0.0),
        ))
        .id();
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("patch_kit"));
    let air = |app: &App| app.world().get::<AtmosphereVolume>(volume).unwrap().0;

    // Patching one of two breaches: still venting.
    use_tool(&mut app, player, UseSlot::Primary, DT);
    assert!(app.world().get::<Neutralized>(first).is_some());
    assert_eq!(charge(&app, player), Some(2.0));
    assert!(app.world().get::<Repressurizing>(volume).is_none());
    run_for(&mut app, 1.0);
    assert_eq!(air(&app), Atmosphere::Vacuum);
    // A second press on the patched one does nothing and costs nothing.
    use_tool(&mut app, player, UseSlot::Primary, DT);
    assert_eq!(charge(&app, player), Some(2.0));

    // The last one: Vacuum -> Thin -> Pressurized.
    app.world_mut()
        .get_mut::<Transform>(player)
        .unwrap()
        .rotation = Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2);
    app.update();
    use_tool(&mut app, player, UseSlot::Primary, DT);
    assert!(app.world().get::<Neutralized>(second).is_some());
    assert!(app.world().get::<Repressurizing>(volume).is_some());
    run_for(&mut app, THIN_AFTER_SECS - 0.5);
    assert_eq!(air(&app), Atmosphere::Vacuum);
    run_for(&mut app, 1.0);
    assert_eq!(air(&app), Atmosphere::Thin);
    run_for(&mut app, REPRESSURIZE_SECS - THIN_AFTER_SECS);
    assert_eq!(air(&app), Atmosphere::Pressurized);
    assert!(app.world().get::<Repressurizing>(volume).is_none());
}

#[test]
fn vented_hallways_seep_back_unless_another_breach_feeds_them() {
    let mut checked = 0;
    for seed in 0..40 {
        let (layout, env) = station(seed);
        let atmospheres: Vec<Atmosphere> = env.rooms.iter().map(|r| r.atmosphere).collect();
        let breached: Vec<bool> = env
            .rooms
            .iter()
            .map(|r| {
                r.hazards
                    .iter()
                    .any(|h| matches!(h, HazardSpawn::Breach { .. }))
            })
            .collect();
        for piece in (0..layout.rooms.len()).filter(|&p| breached[p]) {
            let mut sealed = breached.clone();
            sealed[piece] = false;
            let thin = vented_hallways(&layout, &env, &atmospheres, &sealed, piece);
            for &h in &thin {
                assert_eq!(layout.rooms[h].kind, RoomKind::Hallway);
                assert_eq!(atmospheres[h], Atmosphere::Vacuum);
                assert!(!sealed[h]);
            }
            checked += usize::from(!thin.is_empty());
            // With every other piece breached, nothing seeps back.
            let mut all = vec![true; layout.rooms.len()];
            all[piece] = false;
            let fed = vented_hallways(&layout, &env, &atmospheres, &all, piece);
            if !thin.is_empty() {
                assert!(fed.is_empty(), "seed {seed}: {fed:?}");
            }
        }
    }
    assert!(
        checked > 3,
        "too few breaches with flooded hallways: {checked}"
    );
}

#[test]
fn the_patch_kit_patches_the_suit_on_alt_use() {
    let mut app = app();
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("patch_kit"));
    // Intact: nothing spent.
    use_tool(&mut app, player, UseSlot::Alt, DT);
    assert_eq!(charge(&app, player), Some(3.0));
    app.world_mut()
        .get_mut::<SuitIntegrity>(player)
        .unwrap()
        .current = 0.5;
    use_tool(&mut app, player, UseSlot::Alt, DT);
    app.update();
    let suit = app.world().get::<SuitIntegrity>(player).unwrap().current;
    assert!((suit - 0.85).abs() < 1e-4, "{suit}");
    assert_eq!(charge(&app, player), Some(2.0));
}

#[test]
fn lockers_open_into_deterministic_loot() {
    let catalog = catalog();
    // Same locker, same items; another locker or run, (almost always) others.
    assert_eq!(
        locker_loot(&catalog, 9, 0, 3, 12),
        locker_loot(&catalog, 9, 0, 3, 12)
    );
    let differs =
        (0..8).any(|i| locker_loot(&catalog, 9, 0, i, 12) != locker_loot(&catalog, 9, 0, 3, 12));
    assert!(differs);
    for index in 0..30 {
        let loot = locker_loot(&catalog, 77, 0, index, 15);
        assert!((1..=4).contains(&loot.len()), "{loot:?}");
        // Only things that fit a locker: no hand-carry-only items.
        for item in &loot {
            assert!(
                catalog.def_of(item).is_some_and(|def| def.size.is_some()),
                "{item:?}"
            );
        }
    }

    // A real locker in a real plan, cut open in the world.
    let (seed, layout, env, piece, kind) = (0..50)
        .find_map(|seed| {
            let (layout, env) = station(seed);
            let (piece, kind) = env.rooms.iter().enumerate().find_map(|(piece, room)| {
                room.hazards
                    .iter()
                    .find(|h| matches!(h, HazardSpawn::LockedLocker { .. }))
                    .map(|&h| (piece, h))
            })?;
            Some((seed, layout, env, piece, kind))
        })
        .expect("a station with a locker");
    let mut app = app();
    app.insert_resource(CurrentRun {
        seed: 1234 + seed,
        elapsed: 0.0,
    });
    // The run's uid salt reaches the locker's uids.
    app.insert_resource(LootUidSalt(0xABCD));
    let depth = layout.rooms[piece].depth;
    let index = hazard_index(&env, piece, kind).unwrap();
    app.insert_resource(CurrentStation(Some(layout)));
    app.insert_resource(CurrentStationEnv(Some(env)));
    let body = station_body(&mut app);
    let locker = hazard(
        &mut app,
        body,
        Hazard { piece, kind },
        Vec3::new(500.0, 0.0, -3.0),
    );
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("cutter"));
    use_tool(&mut app, player, UseSlot::Primary, CUT_LOCK_SECS + 0.1);
    app.update();
    assert!(app.world().get::<Neutralized>(locker).is_some());
    let mut spawned: Vec<_> = app
        .world_mut()
        .query::<&WorldItem>()
        .iter(app.world())
        .map(|item| item.0.clone())
        .collect();
    spawned.sort_by_key(|item| item.uid);
    let mut expected = locker_loot(&catalog, 1234 + seed, 0xABCD, index, depth);
    expected.sort_by_key(|item| item.uid);
    assert!(!expected.is_empty());
    assert_eq!(spawned, expected);
}

#[test]
fn locker_uids_follow_the_run_salt_but_the_items_do_not() {
    let catalog = catalog();
    // Find a locker roll with something in it, at a fixed seed.
    let (index, plain) = (0..20)
        .map(|index| (index, locker_loot(&catalog, 31, 0, index, 10)))
        .find(|(_, loot)| !loot.is_empty())
        .expect("a locker with loot");
    let salted = locker_loot(&catalog, 31, 0x5A17, index, 10);
    let other = locker_loot(&catalog, 31, 0x0BAD, index, 10);
    // Same seed: the same items, in the same counts...
    let ids = |loot: &[planetes_items::ItemInstance]| {
        loot.iter()
            .map(|item| (item.def.to_string(), item.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&salted), ids(&plain));
    assert_eq!(ids(&other), ids(&plain));
    // ...but different salts give different uids.
    for (a, b) in plain.iter().zip(&salted) {
        assert_ne!(a.uid, b.uid);
    }
    for (a, b) in salted.iter().zip(&other) {
        assert_ne!(a.uid, b.uid);
    }
    // And one salt is still deterministic.
    assert_eq!(salted, locker_loot(&catalog, 31, 0x5A17, index, 10));
}

#[test]
fn cutting_a_sealed_door_opens_it() {
    #[derive(Resource, Default)]
    struct Opened(Vec<usize>);
    let mut app = app();
    app.init_resource::<Opened>().add_observer(
        |open: On<OpenSealedDoor>, mut opened: ResMut<Opened>| {
            opened.0.push(open.door);
        },
    );
    let body = station_body(&mut app);
    app.world_mut().spawn((
        SealedDoor { door: 3 },
        Collider::cuboid(3.0, 4.0, 0.2),
        Transform::from_xyz(500.0, 0.0, -2.5),
        ChildOf(body),
    ));
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("cutter"));
    use_tool(&mut app, player, UseSlot::Primary, CUT_DOOR_SECS - 0.5);
    assert!(app.world().resource::<Opened>().0.is_empty());
    use_tool(&mut app, player, UseSlot::Primary, 0.6);
    assert_eq!(app.world().resource::<Opened>().0, [3]);
}

#[test]
fn the_scanner_pulse_costs_a_charge_and_its_reveal_runs_out() {
    let mut app = app();
    let (layout, _) = station(3);
    let room = layout
        .rooms
        .iter()
        .position(|room| room.kind == RoomKind::Room)
        .unwrap();
    app.insert_resource(CurrentStation(Some(layout)));
    let catalog = catalog();
    let near = app
        .world_mut()
        .spawn((
            WorldItem(catalog.instance("data_chip", ItemUid(1), 1).unwrap()),
            Transform::from_xyz(510.0, 0.0, 0.0),
        ))
        .id();
    let far = app
        .world_mut()
        .spawn((
            WorldItem(catalog.instance("data_chip", ItemUid(2), 1).unwrap()),
            Transform::from_xyz(500.0 + SCAN_RADIUS + 5.0, 0.0, 0.0),
        ))
        .id();
    let body = station_body(&mut app);
    let wire = hazard(
        &mut app,
        body,
        Hazard {
            piece: 0,
            kind: HazardSpawn::LiveWire { cell: IVec3::ZERO },
        },
        Vec3::new(500.0, 0.0, 15.0),
    );
    app.world_mut().spawn((
        StationPiece(room),
        AtmosphereVolume(Atmosphere::Thin),
        Transform::from_xyz(495.0, 2.0, 0.0),
    ));
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("scanner"));

    use_tool(&mut app, player, UseSlot::Primary, DT);
    app.update();
    assert_eq!(charge(&app, player), Some(4.0));
    assert!(app.world().get::<Revealed>(near).is_some());
    assert!(app.world().get::<Revealed>(wire).is_some());
    assert!(app.world().get::<Revealed>(far).is_none());
    let labels = |app: &mut App| {
        app.world_mut()
            .query_filtered::<(), With<ScanLabel>>()
            .iter(app.world())
            .count()
    };
    assert_eq!(labels(&mut app), 1);

    run_for(&mut app, SCAN_SECS + 0.2);
    assert!(app.world().get::<Revealed>(near).is_none());
    assert!(app.world().get::<Revealed>(wire).is_none());
    assert_eq!(labels(&mut app), 0);

    // A pulse from anywhere else (the debug variable's) is free.
    app.world_mut().trigger(ScanPulse {
        origin: Vec3::new(500.0, 0.0, 0.0),
    });
    app.update();
    assert_eq!(charge(&app, player), Some(4.0));
}

#[test]
fn tools_do_nothing_while_holding_a_prop() {
    let mut app = app();
    let player = player(&mut app, Vec3::new(500.0, 0.0, 0.0), Some("scanner"));
    let prop = app.world_mut().spawn_empty().id();
    app.world_mut().entity_mut(player).insert(Holding(prop));
    use_tool(&mut app, player, UseSlot::Primary, DT);
    app.update();
    assert_eq!(charge(&app, player), Some(5.0));
    assert!(notice(&app).starts_with("Hands full"));
    assert_eq!(
        app.world()
            .resource::<crate::tools::ScanActive>()
            .remaining(),
        None
    );
}

/// A fresh instance of catalog item `id` with uid `uid`.
#[cfg(feature = "dev")]
fn fresh(id: &str, uid: u64) -> planetes_items::ItemInstance {
    catalog()
        .instance(id, ItemUid(uid), 1)
        .expect("in the catalog")
}

/// F1-F3 put a full-charge tool in `Loadout.hands`, putting the tool that was there back
/// on its belt slot; F4 puts it away.
#[cfg(feature = "dev")]
#[test]
fn dev_keys_equip_through_the_loadout() {
    use crate::tools::dev_equip;

    let catalog = catalog();
    let mut loadout = basic_kit(&catalog, 5);
    let scanner_uid = loadout.tool_belt[0].as_ref().expect("kit scanner").uid;

    // F1 with empty hands: a full cutter in the hands, nothing else moves.
    let mut origin = None;
    let cutter = fresh("cutter", 900);
    let dropped = dev_equip(&mut loadout, &catalog, &mut origin, Some(cutter.clone()));
    assert_eq!(dropped, Ok(None));
    let hands = loadout.hands.as_ref().expect("a cutter in the hands");
    assert_eq!(hands.uid, cutter.uid);
    assert_eq!(hands.state.charge, Some(100.0));
    assert_eq!(
        loadout.tool_belt[0].as_ref().map(|i| i.uid),
        Some(scanner_uid)
    );

    // The kit scanner comes out of slot 0 (as key 1 would), then F3: the scanner goes
    // back to slot 0, the patch kit is in the hands, and the cutter went to a free slot.
    let mut origin = Some(0);
    let scanner = loadout.tool_belt[0].take().expect("scanner");
    let cutter_back = loadout.hands.replace(scanner);
    let patch = fresh("patch_kit", 901);
    // (The cutter is put on the belt by hand here, as cycling would.)
    loadout.tool_belt[1] = cutter_back;
    let dropped = dev_equip(&mut loadout, &catalog, &mut origin, Some(patch.clone()));
    assert_eq!(dropped, Ok(None));
    assert_eq!(origin, None);
    assert_eq!(loadout.hands.as_ref().map(|i| i.uid), Some(patch.uid));
    assert_eq!(
        loadout.tool_belt[0].as_ref().map(|i| i.uid),
        Some(scanner_uid)
    );
    assert_eq!(
        loadout.tool_belt[1].as_ref().map(|i| i.uid),
        Some(cutter.uid)
    );

    // F4: the patch kit goes to the free belt slot, the hands are empty.
    let dropped = dev_equip(&mut loadout, &catalog, &mut origin, None);
    assert_eq!(dropped, Ok(None));
    assert!(loadout.hands.is_none());
    assert_eq!(
        loadout.tool_belt[2].as_ref().map(|i| i.uid),
        Some(patch.uid)
    );
    // F4 again with empty hands: nothing to do.
    let before = loadout.clone();
    assert_eq!(
        dev_equip(&mut loadout, &catalog, &mut origin, None),
        Ok(None)
    );
    assert_eq!(loadout, before);
}

/// With no room anywhere for the tool in the hands, F1-F3 hand it back to be dropped, and
/// F4 refuses without changing anything.
#[cfg(feature = "dev")]
#[test]
fn dev_keys_drop_a_tool_with_no_room() {
    use crate::tools::dev_equip;

    let catalog = catalog();
    let mut loadout = planetes_inventory::Loadout::new();
    for (slot, uid) in [(0, 10), (1, 11), (2, 12)] {
        loadout
            .equip_belt(&catalog, slot, fresh("patch_kit", uid))
            .expect("belt");
    }
    for uid in 20..28 {
        let rest = loadout
            .stow(&catalog, fresh("patch_kit", uid))
            .expect("room in the pockets");
        assert_eq!(rest, planetes_inventory::Stowed::All);
    }
    // Pockets and belt are full now.
    assert!(loadout.stow(&catalog, fresh("scrap_metal", 29)).is_err());
    let old = fresh("cutter", 30);
    loadout.equip_hands(&catalog, old.clone()).expect("hands");

    let mut origin = None;
    let before = loadout.clone();
    assert!(dev_equip(&mut loadout, &catalog, &mut origin, None).is_err());
    assert_eq!(loadout, before);

    let scanner = fresh("scanner", 31);
    let dropped = dev_equip(&mut loadout, &catalog, &mut origin, Some(scanner.clone()));
    assert_eq!(dropped, Ok(Some(old)));
    assert_eq!(loadout.hands.as_ref().map(|i| i.uid), Some(scanner.uid));
}

/// Through the app: F2 puts a scanner in the loadout's hands, and the hands sync mirrors
/// it into `Equipped` (rather than the key writing `Equipped`).
#[cfg(feature = "dev")]
#[test]
fn dev_keys_reach_equipped_through_the_sync() {
    let mut app = app_with(|app| {
        app.add_plugins(crate::inventory::plugin);
    });
    let player = player(&mut app, Vec3::new(0.0, 2.0, 0.0), None);
    // F2, held from this frame on. InputPlugin clears `just_pressed` in `PreUpdate`, so the
    // press comes after it.
    app.add_systems(
        PreUpdate,
        (|mut keys: ResMut<ButtonInput<KeyCode>>| keys.press(KeyCode::F2))
            .after(bevy::input::InputSystems),
    );
    app.update();
    let loadout = app.world().get::<PlayerLoadout>(player).expect("loadout");
    let hands = loadout.hands.clone().expect("a scanner in the hands");
    assert_eq!(hands.def, "scanner");
    assert_eq!(hands.state.charge, Some(5.0));
    let equipped = app.world().get::<Equipped>(player).expect("equipped");
    assert_eq!(
        equipped.item().map(|item| item.instance.uid),
        Some(hands.uid)
    );
    // The kit's scanner is still on the belt: the dev scanner is a separate item.
    assert!(
        loadout.tool_belt[0]
            .as_ref()
            .is_some_and(|i| i.uid != hands.uid)
    );
}

/// Dev tools are loaners (like the free kit): banked from no stash, they are returned to
/// the ship at extraction rather than becoming free owned tools to sell.
#[cfg(feature = "dev")]
#[test]
fn dev_key_tools_are_loaners_returned_at_extraction() {
    let mut app = app_with(|app| {
        app.add_plugins(crate::inventory::plugin);
    });
    let player = player(&mut app, Vec3::new(0.0, 2.0, 0.0), None);
    app.add_systems(
        PreUpdate,
        (|mut keys: ResMut<ButtonInput<KeyCode>>| keys.press(KeyCode::F1))
            .after(bevy::input::InputSystems),
    );
    app.update();
    let mut loadout = app.world().get::<PlayerLoadout>(player).unwrap().0.clone();
    let cutter = loadout.hands.clone().expect("a cutter in the hands");
    assert_eq!(cutter.def, "cutter");
    assert!(cutter.state.loaner, "a dev tool is a loaner");

    let catalog = catalog();
    let mut profile = crate::profile::Profile::default();
    let report = profile.finish_run(
        &catalog,
        &planetes_market::MarketSettings::default(),
        RunOutcome::Extracted,
        1,
        1.0,
        loadout.take_all(),
    );
    let line = report
        .lines
        .iter()
        .find(|line| line.item.uid == cutter.uid)
        .expect("the cutter is reported");
    assert_eq!(line.fate, crate::profile::ItemFate::Returned);
    assert!(!profile.contains_uid(cutter.uid));
    assert!(crate::market::sellable(&profile, &catalog).is_empty());
}

/// A dropped bag is a heavy prop when the bag and its contents together reach the pickup
/// limit (so it is pushed, and labeled with the hint), and a light one below it.
#[test]
fn dropped_bags_pick_their_family_from_the_total_mass() {
    use bevy::ecs::system::RunSystemOnce;
    use planetes_inventory::Bag;
    use planetes_props::item::HEAVY_ITEM_MASS;
    use planetes_props::{HeavyProp, PickupItem};

    use crate::inventory::moves::Taken;
    use crate::inventory::stow::spawn_taken;

    let catalog = catalog();
    let mut uids = planetes_items::ItemUidSource::new(404);
    let mut instance = |id: &str, count: u16| {
        catalog
            .instance(id, uids.next_uid(), count)
            .expect("in the catalog")
    };
    let mut heavy = Bag::new(&catalog, instance("backpack", 1)).unwrap();
    for _ in 0..3 {
        heavy
            .grid_mut()
            .auto_place(&catalog, instance("black_box", 1))
            .unwrap();
    }
    for _ in 0..2 {
        heavy
            .grid_mut()
            .auto_place(&catalog, instance("scrap_metal", 10))
            .unwrap();
    }
    // The bag item alone is light; with its contents it is too heavy to pick up.
    assert!(catalog.mass_of(heavy.item()) < HEAVY_ITEM_MASS);
    assert!(heavy.mass(&catalog) >= HEAVY_ITEM_MASS);
    let mut light = Bag::new(&catalog, instance("sling_bag", 1)).unwrap();
    light
        .grid_mut()
        .auto_place(&catalog, instance("data_chip", 2))
        .unwrap();
    assert!(light.mass(&catalog) < HEAVY_ITEM_MASS);

    let mut app = app();
    let spawn = |app: &mut App, bag: Bag, x: f32| {
        let catalog = catalog.clone();
        app.world_mut()
            .run_system_once(move |mut commands: Commands, shapes: Res<PropShapes>| {
                spawn_taken(
                    &mut commands,
                    &shapes,
                    &catalog,
                    Taken::Bag(bag.clone()),
                    Transform::from_xyz(x, 50.0, 0.0),
                )
            })
            .unwrap()
    };
    let heavy_mass = heavy.mass(&catalog);
    let heavy_prop = spawn(&mut app, heavy, 600.0);
    let light_prop = spawn(&mut app, light, 610.0);
    app.update();

    let world = app.world();
    assert!(world.get::<HeavyProp>(heavy_prop).is_some());
    assert!(world.get::<PickupItem>(heavy_prop).is_none());
    assert!(
        world
            .get::<crate::inventory::WorldBag>(heavy_prop)
            .is_some()
    );
    let mass = world.get::<Mass>(heavy_prop).unwrap().0;
    assert!((mass - heavy_mass).abs() < 1e-4, "{mass}");
    assert!(world.get::<PickupItem>(light_prop).is_some());
    assert!(world.get::<HeavyProp>(light_prop).is_none());
}

/// A drop on the countdown's last frame can't lose the item: the inventory's actions run
/// after the banking (see "Loadout changes and banking" in `run`), so the item is either
/// banked or in the world, never neither.
#[test]
fn dropping_on_the_last_frame_of_the_countdown_keeps_the_item() {
    use crate::inventory::InventoryAction;
    use crate::inventory::moves::Area;

    let catalog = catalog();
    let mut app = app_with(|app| {
        app.add_plugins(crate::inventory::plugin);
    });
    let layout = app.world().resource::<ShipLayout>().clone();
    let aboard = layout.to_world(Vec3::new(0.0, 2.0, 4.5));
    let player = player(&mut app, aboard, None);
    let chip = catalog
        .instance("black_box", ItemUid(0xC41F), 1)
        .expect("a black box");
    let _ = app
        .world_mut()
        .get_mut::<PlayerLoadout>(player)
        .unwrap()
        .stow(&catalog, chip.clone())
        .unwrap();

    app.world_mut().trigger(crate::run::RequestLeave);
    app.update();
    assert_eq!(state_of(&app), RunState::Extracting);
    // Down to the countdown's last frame.
    while app
        .world()
        .get_resource::<crate::run::LeaveCountdown>()
        .is_some_and(|countdown| countdown.remaining() > DT * 1.5)
    {
        app.update();
    }
    assert_eq!(state_of(&app), RunState::Extracting);
    // The drop and the banking in the same frame.
    app.world_mut().write_message(InventoryAction::Drop {
        from: Area::Pockets,
        uid: chip.uid,
        count: None,
    });
    app.update();
    app.update();
    assert_eq!(state_of(&app), RunState::Results);

    let banked = app
        .world()
        .resource::<RunReport>()
        .lines
        .iter()
        .any(|line| line.item.uid == chip.uid);
    let in_world = app
        .world_mut()
        .query::<&WorldItem>()
        .iter(app.world())
        .any(|item| item.0.uid == chip.uid);
    assert!(banked || in_world, "the black box went nowhere");
    assert!(banked, "the banking came first, so it is banked");
}
