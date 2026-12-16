//! Pure rule tests, then headless `App` tests that bypass physics by writing avian's
//! `CollidingEntities` directly (what the narrow phase would do for overlapping sensors).

use core::time::Duration;

use avian3d::prelude::CollidingEntities;
use bevy_app::App;
use bevy_ecs::{entity::Entity, observer::On, resource::Resource, world::World};
use bevy_time::Time;

use crate::*;

const EPS: f32 = 1e-4;

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < EPS
}

// --- Pure rules ---------------------------------------------------------------------------

#[test]
fn best_atmosphere_prefers_breathable_and_defaults_to_vacuum() {
    assert_eq!(best_atmosphere([]), Atmosphere::Vacuum);
    assert_eq!(
        best_atmosphere([Atmosphere::Vacuum, Atmosphere::Pressurized]),
        Atmosphere::Pressurized
    );
    assert_eq!(
        best_atmosphere([Atmosphere::Vacuum, Atmosphere::Thin]),
        Atmosphere::Thin
    );
}

#[test]
fn leak_curve_is_linear_and_clamped() {
    assert!(close(leak_multiplier(1.0, 2.0), 1.0));
    assert!(close(leak_multiplier(0.5, 2.0), 2.0));
    assert!(close(leak_multiplier(0.0, 2.0), 3.0));
    // Out of range integrity and a negative factor never make the suit "anti-leak".
    assert!(close(leak_multiplier(-1.0, 2.0), 3.0));
    assert!(close(leak_multiplier(2.0, 2.0), 1.0));
    assert!(close(leak_multiplier(0.0, -5.0), 1.0));
}

#[test]
fn drain_per_atmosphere() {
    let s = VitalsSettings::default();
    assert!(close(oxygen_rate(Atmosphere::Vacuum, 1.0, 1.0, &s), 1.0));
    assert!(close(oxygen_rate(Atmosphere::Thin, 1.0, 1.0, &s), 0.5));
    assert!(close(
        oxygen_rate(Atmosphere::Pressurized, 1.0, 1.0, &s),
        -10.0
    ));
    // Exertion and leak multiply a drain...
    assert!(close(
        oxygen_rate(Atmosphere::Vacuum, 1.5, 0.5, &s),
        1.5 * 2.0
    ));
    assert!(close(
        oxygen_rate(Atmosphere::Thin, 2.0, 0.0, &s),
        0.5 * 2.0 * 3.0
    ));
    // ...but not a refill.
    assert!(close(
        oxygen_rate(Atmosphere::Pressurized, 2.0, 0.0, &s),
        -10.0
    ));
    // Negative exertion counts as none.
    assert!(close(oxygen_rate(Atmosphere::Vacuum, -1.0, 1.0, &s), 0.0));
}

#[test]
fn step_clamps_to_tank() {
    assert!(close(step_oxygen(10.0, 100.0, 1.0, 2.0), 8.0));
    assert!(close(step_oxygen(1.0, 100.0, 1.0, 2.0), 0.0));
    assert!(close(step_oxygen(95.0, 100.0, -10.0, 1.0), 100.0));
}

#[test]
fn suffocation_only_when_empty() {
    assert!(close(suffocation_damage(0.0, 10.0, 0.5), 5.0));
    assert!(close(suffocation_damage(0.01, 10.0, 0.5), 0.0));
    assert!(close(suffocation_damage(0.0, -10.0, 0.5), 0.0));
}

#[test]
fn oxygen_level_worsens_immediately_and_improves_with_hysteresis() {
    let t = OxygenThresholds::default();
    use OxygenLevel::*;
    assert_eq!(oxygen_level(0.5, Normal, &t), Normal);
    assert_eq!(oxygen_level(0.29, Normal, &t), Low);
    assert_eq!(oxygen_level(0.05, Normal, &t), Critical);
    assert_eq!(oxygen_level(0.0, Low, &t), Depleted);
    // Back above the low threshold, but not by the hysteresis: still Low.
    assert_eq!(oxygen_level(0.31, Low, &t), Low);
    assert_eq!(oxygen_level(0.33, Low, &t), Normal);
    // A canister from empty jumps straight to the level it earns.
    assert_eq!(oxygen_level(0.5, Depleted, &t), Normal);
    assert_eq!(oxygen_level(0.01, Depleted, &t), Depleted);
    assert_eq!(oxygen_level(0.05, Depleted, &t), Critical);
}

#[test]
fn settings_ron_round_trip_and_partial() {
    let s = VitalsSettings::default();
    let text = ron::to_string(&s).expect("serialize");
    assert_eq!(ron::from_str::<VitalsSettings>(&text).expect("parse"), s);
    let partial: VitalsSettings =
        ron::from_str("(leak_factor: 4.0, rates: (thin: 0.25))").expect("parse partial");
    assert!(close(partial.leak_factor, 4.0));
    assert!(close(partial.rates.thin, 0.25));
    assert!(close(partial.rates.vacuum, 1.0));
}

// --- Headless App -------------------------------------------------------------------------

fn app() -> App {
    let mut app = App::new();
    app.init_resource::<Time>()
        .add_plugins(VitalsPlugin::default());
    app
}

/// Advances time by `dt` and runs one frame.
fn step(app: &mut App, dt: f32) {
    app.world_mut()
        .resource_mut::<Time>()
        .advance_by(Duration::from_secs_f32(dt));
    app.update();
}

fn volume(world: &mut World, atmosphere: Atmosphere) -> Entity {
    world.spawn(AtmosphereVolume(atmosphere)).id()
}

/// Puts `entity` inside exactly `volumes`, as avian would for overlapping sensors.
fn place(world: &mut World, entity: Entity, volumes: &[Entity]) {
    let mut colliding = world
        .get_mut::<CollidingEntities>(entity)
        .expect("Oxygen requires CollidingEntities");
    colliding.0.clear();
    colliding.0.extend(volumes.iter().copied());
}

fn oxygen(app: &App, e: Entity) -> f32 {
    app.world().get::<Oxygen>(e).expect("oxygen").current
}

fn health(app: &App, e: Entity) -> f32 {
    app.world().get::<Health>(e).expect("health").current
}

#[test]
fn drains_in_vacuum_and_refills_when_pressurized() {
    let mut app = app();
    let world = app.world_mut();
    let player = world.spawn((Oxygen::full(100.0), Health::full(100.0))).id();
    let room = volume(world, Atmosphere::Pressurized);

    // No volume: vacuum.
    step(&mut app, 2.0);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Vacuum))
    );
    assert!(close(oxygen(&app, player), 98.0));

    // Sprinting with a half-broken suit drains 1 × 1.5 × 2 = 3/s.
    app.world_mut()
        .entity_mut(player)
        .insert((Exertion(1.5), SuitIntegrity { current: 0.5 }));
    step(&mut app, 2.0);
    assert!(close(oxygen(&app, player), 92.0));

    // Into the room: refills at 10/s, capped at the tank.
    place(app.world_mut(), player, &[room]);
    step(&mut app, 0.5);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Pressurized))
    );
    assert!(close(oxygen(&app, player), 97.0));
    step(&mut app, 5.0);
    assert!(close(oxygen(&app, player), 100.0));
}

#[test]
fn doorway_gets_the_better_volume_and_breach_vents_it() {
    let mut app = app();
    let world = app.world_mut();
    let player = world.spawn(Oxygen::full(100.0)).id();
    let room = volume(world, Atmosphere::Pressurized);
    let hall = volume(world, Atmosphere::Vacuum);
    place(world, player, &[room, hall]);

    step(&mut app, 1.0);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Pressurized))
    );

    // A breach vents the room: changing the component is the whole hook.
    app.world_mut()
        .entity_mut(room)
        .insert(AtmosphereVolume(Atmosphere::Thin));
    step(&mut app, 2.0);
    assert_eq!(
        app.world().get::<InAtmosphere>(player),
        Some(&InAtmosphere(Atmosphere::Thin))
    );
    assert!(close(oxygen(&app, player), 99.0));
}

#[derive(Resource, Default)]
struct Deaths(Vec<(Entity, DamageKind)>);

#[test]
fn suffocation_kills_and_died_fires_exactly_once() {
    let mut app = app();
    app.init_resource::<Deaths>().add_observer(
        |died: On<Died>, mut deaths: bevy_ecs::system::ResMut<Deaths>| {
            deaths.0.push((died.entity, died.cause));
        },
    );
    let player = app
        .world_mut()
        .spawn((
            Oxygen {
                current: 1.0,
                capacity: 100.0,
            },
            Health::full(20.0),
        ))
        .id();

    // 1 s empties the tank, and that step already hurts: 10 HP.
    step(&mut app, 1.0);
    assert!(close(oxygen(&app, player), 0.0));
    assert!(close(health(&app, player), 10.0));
    assert!(app.world().resource::<Deaths>().0.is_empty());

    // Overkill in one frame, plus extra damage messages in the same batch.
    app.world_mut().write_message(Damage {
        target: player,
        amount: 50.0,
        kind: DamageKind::Electrical,
    });
    step(&mut app, 5.0);
    for _ in 0..5 {
        step(&mut app, 1.0);
    }
    assert!(close(health(&app, player), 0.0));
    assert!(app.world().get::<Dead>(player).is_some());
    // The electrical message was written before the frame, so it is read first and is the
    // killing blow; that frame's suffocation damage finds the entity already at 0.
    assert_eq!(
        app.world().resource::<Deaths>().0,
        vec![(player, DamageKind::Electrical)]
    );
}

#[test]
fn damage_messages_apply_and_ignore_bad_targets() {
    let mut app = app();
    let world = app.world_mut();
    let target = world.spawn(Health::full(100.0)).id();
    let no_health = world.spawn_empty().id();
    world.write_message(Damage {
        target,
        amount: 30.0,
        kind: DamageKind::Impact,
    });
    world.write_message(Damage {
        target,
        amount: -30.0,
        kind: DamageKind::Generic,
    });
    world.write_message(Damage {
        target: no_health,
        amount: 30.0,
        kind: DamageKind::Generic,
    });
    step(&mut app, 0.1);
    assert!(close(health(&app, target), 70.0));
    // Messages are applied once, not again next frame.
    step(&mut app, 0.1);
    assert!(close(health(&app, target), 70.0));
}

#[test]
fn damage_volume_hurts_and_wears_suit() {
    let mut app = app();
    let world = app.world_mut();
    let player = world
        .spawn((
            Health::full(100.0),
            SuitIntegrity::default(),
            CollidingEntities::default(),
        ))
        .id();
    let wire = world
        .spawn(DamageVolume {
            per_second: 20.0,
            kind: DamageKind::Electrical,
            suit_damage_per_second: 0.1,
        })
        .id();
    world
        .get_mut::<CollidingEntities>(player)
        .expect("colliding")
        .0
        .insert(wire);
    step(&mut app, 2.0);
    assert!(close(health(&app, player), 60.0));
    let suit = app.world().get::<SuitIntegrity>(player).expect("suit");
    assert!(close(suit.current, 0.8));
}

#[derive(Resource, Default)]
struct LevelEvents {
    low: Vec<OxygenLevel>,
    depleted: usize,
    changed: usize,
}

#[test]
fn oxygen_warnings_fire_once_per_crossing() {
    let mut app = app();
    app.init_resource::<LevelEvents>()
        .add_observer(
            |e: On<OxygenLow>, mut r: bevy_ecs::system::ResMut<LevelEvents>| {
                r.low.push(e.level);
            },
        )
        .add_observer(
            |_: On<OxygenDepleted>, mut r: bevy_ecs::system::ResMut<LevelEvents>| {
                r.depleted += 1;
            },
        )
        .add_observer(
            |_: On<OxygenLevelChanged>, mut r: bevy_ecs::system::ResMut<LevelEvents>| {
                r.changed += 1;
            },
        );
    let player = app.world_mut().spawn(Oxygen::full(100.0)).id();

    // Drain 1/s from 100 to 0 in 0.5 s steps: crosses 30 (Low), 10 (Critical), 0.
    for _ in 0..220 {
        step(&mut app, 0.5);
    }
    let events = app.world().resource::<LevelEvents>();
    assert_eq!(events.low, vec![OxygenLevel::Low, OxygenLevel::Critical]);
    assert_eq!(events.depleted, 1);
    assert_eq!(events.changed, 3);

    // A canister back to Normal, then down through Low again: one more warning.
    app.world_mut()
        .commands()
        .entity(player)
        .restore_oxygen(40.0);
    step(&mut app, 0.0001);
    assert_eq!(
        app.world().get::<OxygenLevel>(player),
        Some(&OxygenLevel::Normal)
    );
    for _ in 0..30 {
        step(&mut app, 0.5);
    }
    let events = app.world().resource::<LevelEvents>();
    assert_eq!(
        events.low,
        vec![OxygenLevel::Low, OxygenLevel::Critical, OxygenLevel::Low]
    );
    assert_eq!(events.changed, 5);
}

#[test]
fn paused_stops_vitals() {
    let mut app = app();
    let player = app.world_mut().spawn(Oxygen::full(100.0)).id();
    app.insert_resource(VitalsPaused);
    step(&mut app, 5.0);
    assert!(close(oxygen(&app, player), 100.0));
    app.world_mut().remove_resource::<VitalsPaused>();
    step(&mut app, 5.0);
    assert!(close(oxygen(&app, player), 95.0));
}

#[test]
fn consumable_commands() {
    let mut app = app();
    let world = app.world_mut();
    let player = world
        .spawn((
            Oxygen {
                current: 10.0,
                capacity: 100.0,
            },
            Health {
                current: 50.0,
                max: 100.0,
            },
            SuitIntegrity { current: 0.25 },
        ))
        .id();
    world
        .commands()
        .entity(player)
        .restore_oxygen(500.0)
        .repair_suit(0.5)
        .heal(10.0);
    world.flush();
    assert!(close(oxygen(&app, player), 100.0));
    assert!(close(health(&app, player), 60.0));
    let suit = app.world().get::<SuitIntegrity>(player).expect("suit");
    assert!(close(suit.current, 0.75));
}
