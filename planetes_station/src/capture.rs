//! Making the station capturable without a player: a fixed seed, generating the station at
//! startup, holding `planetes_capture` shots until it has settled, and debug switches for
//! posed shots.
//!
//! # Startup settings
//!
//! [`apply_startup_settings`] runs in [`PreStartup`] and adjusts [`StationSettings`]:
//!
//! - `CaptureOverrides::seed` (`PLANETES_SEED`) becomes `GenSettings::seed`, so every
//!   generation (the startup one and every button press) builds that station.
//! - [`StationSettings::generate_on_start`] is switched on when a seed is set, when a
//!   capture is running (`CaptureRunner` exists: `PLANETES_CAPTURE` or
//!   `PLANETES_CAPTURE_SCRIPT`), or when [`ENV_GENERATE`] is truthy, unless the game opted
//!   out with [`NoStartupStation`].
//! - [`StationSettings::hide_ceilings`] is switched on when [`ENV_NO_CEILINGS`] is truthy.
//!
//! The resources are optional: without `planetes_capture::CapturePlugin` only the
//! environment variables count.
//!
//! # Generating at startup
//!
//! With `generate_on_start`, a [`StartupStation`] entity is spawned together with a
//! `CaptureHold`, which pauses the countdown of every capture shot. It goes through two
//! steps:
//!
//! 1. [`StartupStation::WaitingForCatalogs`]: once the room and item catalogs have finished
//!    loading (or failed to, the embedded fallbacks are used then), [`RegenerateStation`]
//!    is triggered, exactly as if the button had been pressed. Only if no station has been
//!    generated yet ([`CurrentStation`] is still `None`), though: a game that generated
//!    one itself in the meantime (derelict deploying a run) keeps it, with its loot and
//!    whatever the player carries, which regenerating would despawn.
//! 2. [`StartupStation::Settling`]: the loot props drop and tumble onto the floors. The
//!    hold is released once every dynamic [`StationLoot`] body is asleep (whoever generated
//!    the station: a skipped generation still settles before the shots), but never before
//!    [`MIN_SETTLE_SECS`] (the props only exist from the next frame on, and need a moment
//!    to fall asleep) and at the latest after [`MAX_SETTLE_SECS`] (a prop that keeps
//!    rocking doesn't stall the capture).
//!
//! A shot's `wait` starts counting only after that, so a capture script's first `wait` is
//! measured from a settled station.
//!
//! ## Opting out
//!
//! A game that generates the station itself (derelict, on Deploy) can insert the
//! [`NoStartupStation`] resource before [`Startup`] (e.g. while building its plugins).
//! `planetes_station` then never generates at startup: `generate_on_start` isn't switched
//! on, and no [`StartupStation`] (nor its `CaptureHold`) is spawned, even if
//! `generate_on_start` was set by hand. The capture seed still becomes
//! `GenSettings::seed`, and [`ENV_NO_CEILINGS`] still applies. Holding capture shots until
//! the game's own station has settled is then up to the game (with its own `CaptureHold`);
//! [`catalogs_finished_loading`], [`loot_asleep`] and [`loot_settled`] are the rules used
//! here, for it to reuse.
//!
//! Without the opt-out, the "only if nothing was generated yet" rule above already keeps
//! the startup generation from replacing a station the game generated first; the opt-out
//! also covers a game that generates only after the catalogs have loaded (or never, as
//! derelict's hub until Deploy).
//!
//! # Labels in posed shots
//!
//! Floating labels are projected through, and drawn on, the camera marked
//! `planetes_props::UICamera`: the player's. A posed capture shot switches that camera off,
//! so its labels wouldn't be drawn. While a `CaptureCamera` exists, [`lend_ui_camera`]
//! moves the `UICamera` marker onto it, and [`return_ui_camera`] gives it back when the
//! capture camera is despawned, so labels show in posed shots too (even with
//! `hide_ui: true`, which bevy_ui_anchor overrides for anchored nodes every frame). Which
//! labels are shown is still up to `planetes_props`: only the aimed-at item's, unless
//! `PLANETES_SHOW_ALL_LABELS=1`.
//!
//! A camera that gets the marker while a `CaptureCamera` holds it (the player rig
//! respawned mid-shot, say) would make two `UICamera`s, which breaks the `planetes_props`
//! labels (they expect exactly one), and it would be active during the shot.
//! [`guard_ui_camera`] moves the marker off the newcomer, switches the newcomer off, and
//! lists it with the cameras [`return_ui_camera`] gives the marker back to (switching it
//! back on then, too).

use avian3d::prelude::*;
use bevy::asset::UntypedAssetId;
use bevy::prelude::*;
use planetes_capture::{CaptureCamera, CaptureHold, CaptureOverrides, CaptureRunner};
use planetes_props::UICamera;

use crate::{
    CurrentStation, RegenerateStation, StationCatalog, StationItems, StationLoot, StationSettings,
};

/// Truthy (`1`, `true`, `yes`, `on`) to generate the station at startup without pressing
/// the button, as [`StationSettings::generate_on_start`].
pub const ENV_GENERATE: &str = "PLANETES_GENERATE";

/// Truthy (`1`, `true`, `yes`, `on`) to draw no ceiling slabs, so overhead capture shots
/// can see into the rooms. See [`StationSettings::hide_ceilings`]. A debug switch.
pub const ENV_NO_CEILINGS: &str = "PLANETES_NO_CEILINGS";

/// Seconds after the startup station is generated before its loot counts as settled,
/// however asleep it looks.
pub const MIN_SETTLE_SECS: f32 = 0.75;

/// Seconds after the startup station is generated after which its loot counts as settled,
/// whether or not every prop has fallen asleep.
pub const MAX_SETTLE_SECS: f32 = 4.0;

/// Registers the startup settings, the startup generation and the [`UICamera`] handoff.
pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<UiCameraLoan>()
        .add_systems(PreStartup, apply_startup_settings)
        .add_systems(Startup, begin_startup_station)
        .add_systems(
            Update,
            (generate_when_catalogs_ready, release_when_loot_settled).chain(),
        )
        .add_observer(lend_ui_camera)
        .add_observer(guard_ui_camera)
        .add_observer(return_ui_camera);
}

/// Insert to keep `planetes_station` from ever generating a station at startup, for games
/// that generate it themselves. Belongs in place before [`Startup`]; inserted later, it
/// still cancels a startup generation that hasn't happened yet (releasing its hold). See
/// ["Opting out"](self#opting-out).
#[derive(Resource, Debug, Default, Clone, Copy)]
pub struct NoStartupStation;

/// Progress of the station generated at startup ([`StationSettings::generate_on_start`]).
/// Lives on an entity that also holds the capture (`CaptureHold`); despawned when done.
#[derive(Component, Debug, Clone, PartialEq)]
pub enum StartupStation {
    /// Waiting for the room and item catalogs to load before generating.
    WaitingForCatalogs,
    /// Generated; waiting for the loot to settle. Seconds since generation.
    Settling(f32),
}

/// The cameras [`lend_ui_camera`] and [`guard_ui_camera`] took the [`UICamera`] marker
/// from.
#[derive(Resource, Debug, Default)]
struct UiCameraLoan(Vec<LoanedCamera>);

/// A camera on [`UiCameraLoan`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LoanedCamera {
    /// The camera.
    entity: Entity,
    /// Whether [`return_ui_camera`] switches it back on: set for a camera
    /// [`guard_ui_camera`] switched off. The cameras the capture runner switched off
    /// itself it switches back on itself.
    reactivate: bool,
}

/// Whether an environment variable's value turns a switch on: `1`, `true`, `yes` or `on`
/// (any case, surrounding whitespace ignored).
pub fn env_flag(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Applies the capture seed and the debug environment variables to [`StationSettings`].
/// See the [module docs](self).
pub fn apply_startup_settings(
    overrides: Option<Res<CaptureOverrides>>,
    runner: Option<Res<CaptureRunner>>,
    opt_out: Option<Res<NoStartupStation>>,
    mut settings: ResMut<StationSettings>,
) {
    let seed = overrides.and_then(|overrides| overrides.seed);
    if let Some(seed) = seed {
        info!("Station: seed {seed} from the capture overrides");
        settings.generator.seed = Some(seed);
    }
    let generate = env_flag(std::env::var(ENV_GENERATE).ok().as_deref());
    if opt_out.is_none() && (seed.is_some() || runner.is_some() || generate) {
        settings.generate_on_start = true;
    }
    if env_flag(std::env::var(ENV_NO_CEILINGS).ok().as_deref()) {
        info!("Station: {ENV_NO_CEILINGS} set, ceilings aren't drawn");
        settings.hide_ceilings = true;
    }
}

/// Spawns the [`StartupStation`] (and its `CaptureHold`) if
/// [`StationSettings::generate_on_start`] is on and the game hasn't opted out
/// ([`NoStartupStation`]).
fn begin_startup_station(
    settings: Res<StationSettings>,
    opt_out: Option<Res<NoStartupStation>>,
    mut commands: Commands,
) {
    if opt_out.is_some() {
        return;
    }
    if settings.generate_on_start {
        commands.spawn_scene(bsn! {
            Name("Generating station")
            ~{StartupStation::WaitingForCatalogs}
            CaptureHold
        });
    }
}

/// Whether the asset behind `id` is done loading, successfully or not.
pub fn finished_loading(assets: &AssetServer, id: impl Into<UntypedAssetId>) -> bool {
    let state = assets.load_state(id);
    state.is_loaded() || state.is_failed()
}

/// Whether both the room catalog and the item catalog are done loading, successfully or
/// not (a failed one means its embedded fallback is used). What
/// [`StartupStation::WaitingForCatalogs`] waits for; a game generating the station itself
/// can wait for the same.
pub fn catalogs_finished_loading(
    assets: &AssetServer,
    catalog: &StationCatalog,
    items: &StationItems,
) -> bool {
    finished_loading(assets, &catalog.handle) && finished_loading(assets, &items.handle)
}

/// Whether every dynamic body of `loot` (each a body and whether it is [`Sleeping`]) is
/// asleep. Kinematic and static bodies don't count; no loot at all is asleep.
pub fn loot_asleep<'a>(loot: impl IntoIterator<Item = (&'a RigidBody, bool)>) -> bool {
    loot.into_iter()
        .all(|(body, sleeping)| !body.is_dynamic() || sleeping)
}

/// Whether loot that has been settling for `elapsed` seconds counts as settled: not before
/// [`MIN_SETTLE_SECS`], then once it is `asleep` (see [`loot_asleep`]), and at the latest
/// after [`MAX_SETTLE_SECS`]. The rule [`StartupStation::Settling`] releases its hold by.
pub fn loot_settled(elapsed: f32, asleep: bool) -> bool {
    elapsed >= MIN_SETTLE_SECS && (asleep || elapsed >= MAX_SETTLE_SECS)
}

/// Triggers [`RegenerateStation`] for a [`StartupStation`] once both catalogs have loaded,
/// unless a station has been generated already. Either way it then waits for the loot to
/// settle. See the [module docs](self).
fn generate_when_catalogs_ready(
    mut pending: Query<(Entity, &mut StartupStation)>,
    assets: Res<AssetServer>,
    catalog: Res<StationCatalog>,
    items: Res<StationItems>,
    current: Res<CurrentStation>,
    opt_out: Option<Res<NoStartupStation>>,
    mut commands: Commands,
) {
    for (entity, mut step) in &mut pending {
        if *step != StartupStation::WaitingForCatalogs {
            continue;
        }
        if opt_out.is_some() {
            // Opted out after `Startup`: drop the generation, and its hold with it.
            commands.entity(entity).despawn();
            continue;
        }
        if catalogs_finished_loading(&assets, &catalog, &items) {
            if current.0.is_some() {
                info!("Station: already generated, skipping the startup generation");
            } else {
                commands.trigger(RegenerateStation);
            }
            *step = StartupStation::Settling(0.0);
        }
    }
}

/// Despawns a [`StartupStation`] (releasing its `CaptureHold`) once its loot has settled.
/// See the [module docs](self).
fn release_when_loot_settled(
    time: Res<Time>,
    mut pending: Query<(Entity, &mut StartupStation)>,
    loot: Query<(&RigidBody, Has<Sleeping>), With<StationLoot>>,
    mut commands: Commands,
) {
    for (entity, mut step) in &mut pending {
        let StartupStation::Settling(elapsed) = &mut *step else {
            continue;
        };
        *elapsed += time.delta_secs();
        if *elapsed < MIN_SETTLE_SECS {
            continue;
        }
        let asleep = loot_asleep(loot.iter());
        if loot_settled(*elapsed, asleep) {
            info!(
                "Station: loot settled after {elapsed:.2} s{}",
                if asleep { "" } else { " (timed out)" }
            );
            commands.entity(entity).despawn();
        }
    }
}

/// Moves the [`UICamera`] marker onto a newly spawned `CaptureCamera`, remembering where
/// it came from. See the [module docs](self).
fn lend_ui_camera(
    add: On<Add<CaptureCamera>>,
    holders: Query<Entity, (With<UICamera>, Without<CaptureCamera>)>,
    mut loan: ResMut<UiCameraLoan>,
    mut commands: Commands,
) {
    for holder in &holders {
        commands.entity(holder).remove::<UICamera>();
        loan.0.push(LoanedCamera {
            entity: holder,
            reactivate: false,
        });
    }
    commands.entity(add.entity).insert(UICamera);
}

/// Takes the [`UICamera`] marker back off a camera that got it while a `CaptureCamera`
/// holds it, and switches that camera off until the capture camera goes. See the
/// [module docs](self#labels-in-posed-shots).
fn guard_ui_camera(
    add: On<Add<UICamera>>,
    capture_cameras: Query<(), With<CaptureCamera>>,
    mut commands: Commands,
) {
    let newcomer = add.entity;
    if capture_cameras.is_empty() || capture_cameras.contains(newcomer) {
        return;
    }
    commands.queue(move |world: &mut World| {
        // The capture camera may have gone by the time this runs: then the newcomer keeps
        // the marker, and nothing has to be undone.
        let mut capture_cameras = world.query_filtered::<(), With<CaptureCamera>>();
        if capture_cameras.iter(world).next().is_none() {
            return;
        }
        let Ok(mut entity) = world.get_entity_mut(newcomer) else {
            return;
        };
        entity.remove::<UICamera>();
        let reactivate = entity
            .get_mut::<Camera>()
            .is_some_and(|mut camera| std::mem::replace(&mut camera.is_active, false));
        world.resource_mut::<UiCameraLoan>().0.push(LoanedCamera {
            entity: newcomer,
            reactivate,
        });
    });
}

/// Gives the [`UICamera`] marker back to the cameras [`lend_ui_camera`] and
/// [`guard_ui_camera`] took it from, when the `CaptureCamera` goes away, and switches back
/// on the ones [`guard_ui_camera`] switched off.
fn return_ui_camera(
    _remove: On<Remove<CaptureCamera>>,
    mut loan: ResMut<UiCameraLoan>,
    mut commands: Commands,
) {
    for LoanedCamera { entity, reactivate } in loan.0.drain(..) {
        commands.queue(move |world: &mut World| {
            let Ok(mut entity) = world.get_entity_mut(entity) else {
                // Despawned during the shot (the player rig respawned, say).
                return;
            };
            entity.insert(UICamera);
            if reactivate && let Some(mut camera) = entity.get_mut::<Camera>() {
                camera.is_active = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_flags() {
        for on in ["1", "true", "TRUE", " yes ", "on"] {
            assert!(env_flag(Some(on)), "{on}");
        }
        for off in ["", "0", "false", "no", "off", "2"] {
            assert!(!env_flag(Some(off)), "{off}");
        }
        assert!(!env_flag(None));
    }

    #[test]
    fn loot_settles_between_the_min_and_max() {
        assert!(!loot_settled(0.0, true));
        assert!(loot_settled(MIN_SETTLE_SECS, true));
        assert!(!loot_settled(MIN_SETTLE_SECS, false));
        assert!(loot_settled(MAX_SETTLE_SECS, false));
        assert!(loot_asleep([
            (&RigidBody::Dynamic, true),
            (&RigidBody::Static, false),
            (&RigidBody::Kinematic, false),
        ]));
        assert!(!loot_asleep([(&RigidBody::Dynamic, false)]));
        assert!(loot_asleep(std::iter::empty()));
    }

    #[test]
    fn capture_seed_turns_on_generation() {
        let mut app = App::new();
        app.init_resource::<StationSettings>()
            .insert_resource(CaptureOverrides { seed: Some(42) })
            .add_systems(Update, apply_startup_settings);
        app.update();
        let settings = app.world().resource::<StationSettings>();
        assert_eq!(settings.generator.seed, Some(42));
        assert!(settings.generate_on_start);
    }

    #[test]
    fn no_overrides_leaves_settings_alone() {
        let mut app = App::new();
        app.init_resource::<StationSettings>()
            .insert_resource(CaptureOverrides::default())
            .add_systems(Update, apply_startup_settings);
        app.update();
        let settings = app.world().resource::<StationSettings>();
        assert_eq!(settings.generator.seed, None);
        // Only if the environment of the test run doesn't ask for it.
        if !env_flag(std::env::var(ENV_GENERATE).ok().as_deref()) {
            assert!(!settings.generate_on_start);
        }
    }

    #[test]
    fn ui_camera_moves_to_the_capture_camera_and_back() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiCameraLoan>()
            .add_observer(lend_ui_camera)
            .add_observer(return_ui_camera);
        let player = app.world_mut().spawn(UICamera).id();
        let capture = app.world_mut().spawn(CaptureCamera).id();
        app.update();
        assert!(!app.world().entity(player).contains::<UICamera>());
        assert!(app.world().entity(capture).contains::<UICamera>());
        app.world_mut().entity_mut(capture).despawn();
        app.update();
        assert!(app.world().entity(player).contains::<UICamera>());
    }

    /// The [`UICamera`] handoff with a player camera that respawns mid-shot: the newcomer
    /// mustn't keep the marker (two would break the labels) or render during the shot.
    #[test]
    fn a_ui_camera_arriving_during_a_shot_waits_for_it() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<UiCameraLoan>()
            .add_observer(lend_ui_camera)
            .add_observer(guard_ui_camera)
            .add_observer(return_ui_camera);
        let old = app.world_mut().spawn((UICamera, Camera::default())).id();
        let capture = app.world_mut().spawn(CaptureCamera).id();
        app.update();

        // The rig respawns: the old camera goes, a new, active one comes with the marker.
        app.world_mut().entity_mut(old).despawn();
        let new = app.world_mut().spawn((UICamera, Camera::default())).id();
        app.update();
        assert_eq!(ui_cameras(&mut app), vec![capture]);
        assert!(!app.world().get::<Camera>(new).unwrap().is_active);

        // The shot ends: the newcomer gets the marker and is switched back on.
        app.world_mut().entity_mut(capture).despawn();
        app.update();
        assert_eq!(ui_cameras(&mut app), vec![new]);
        assert!(app.world().get::<Camera>(new).unwrap().is_active);
        assert!(app.world().resource::<UiCameraLoan>().0.is_empty());
    }

    /// Every camera with the [`UICamera`] marker.
    fn ui_cameras(app: &mut App) -> Vec<Entity> {
        let mut query = app.world_mut().query_filtered::<Entity, With<UICamera>>();
        query.iter(app.world()).collect()
    }

    /// Counts the [`RegenerateStation`] triggers.
    #[derive(Resource, Default)]
    struct Regenerations(usize);

    /// A headless app running the startup generation steps, with catalogs whose loads fail
    /// (so they count as loaded, and the embedded fallbacks would be used) and no
    /// [`StartupStation`] yet. Time advances by 0.1 s per update.
    fn startup_app() -> App {
        use planetes_items::ItemCatalog;
        use planetes_station_gen::RoomCatalog;

        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(100),
            ))
            .init_asset::<RoomCatalog>()
            .init_asset::<ItemCatalog>();
        let assets = app.world().resource::<AssetServer>().clone();
        app.insert_resource(StationCatalog {
            handle: assets.load("no_such_catalog.rooms.ron"),
            fallback: RoomCatalog::default_catalog(),
        })
        .insert_resource(StationItems {
            handle: assets.load("no_such_catalog.items.ron"),
            fallback: ItemCatalog::default_catalog(),
        })
        .init_resource::<StationSettings>()
        .init_resource::<CurrentStation>()
        .init_resource::<Regenerations>()
        .add_observer(
            |_: On<RegenerateStation>, mut count: ResMut<Regenerations>| {
                count.0 += 1;
            },
        )
        .add_systems(
            Update,
            (generate_when_catalogs_ready, release_when_loot_settled).chain(),
        );
        app
    }

    /// A station generated as a game would: [`CurrentStation`] set.
    fn generate_as_the_game(app: &mut App) {
        let settings = StationSettings::default();
        let layout = planetes_station_gen::generate(
            &planetes_station_gen::RoomCatalog::default_catalog(),
            &settings.generator,
            settings.entrance,
        );
        app.world_mut().resource_mut::<CurrentStation>().0 = Some(layout);
    }

    /// Updates until no `CaptureHold` is left (the startup station is done), at most 10 s
    /// of game time (100 updates) and as long as the failing catalog loads take.
    fn run_until_released(app: &mut App) {
        let start = std::time::Instant::now();
        let mut updates = 0;
        loop {
            app.update();
            let mut holds = app.world_mut().query_filtered::<(), With<CaptureHold>>();
            if holds.iter(app.world()).next().is_none() {
                return;
            }
            updates += 1;
            assert!(
                updates < 100 || start.elapsed().as_secs() < 10,
                "the startup station never released its hold"
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    fn spawn_startup_station(app: &mut App) -> Entity {
        app.world_mut()
            .spawn((StartupStation::WaitingForCatalogs, CaptureHold))
            .id()
    }

    #[test]
    fn startup_generation_generates_when_nothing_was_generated() {
        let mut app = startup_app();
        spawn_startup_station(&mut app);
        run_until_released(&mut app);
        assert_eq!(app.world().resource::<Regenerations>().0, 1);
    }

    /// A game (derelict deploying) generated the station before the catalogs loaded:
    /// regenerating would despawn its loot, held props included.
    #[test]
    fn startup_generation_keeps_a_station_the_game_generated() {
        let mut app = startup_app();
        spawn_startup_station(&mut app);
        generate_as_the_game(&mut app);
        run_until_released(&mut app);
        assert_eq!(app.world().resource::<Regenerations>().0, 0);
    }

    #[test]
    fn opting_out_skips_the_startup_station() {
        let mut app = App::new();
        app.init_resource::<StationSettings>()
            .insert_resource(CaptureOverrides { seed: Some(7) })
            .insert_resource(NoStartupStation)
            .add_systems(PreStartup, apply_startup_settings)
            .add_systems(Startup, begin_startup_station);
        app.update();
        let settings = app.world().resource::<StationSettings>();
        assert_eq!(settings.generator.seed, Some(7));
        assert!(!settings.generate_on_start);

        // Even when switched on by hand.
        app.world_mut()
            .resource_mut::<StationSettings>()
            .generate_on_start = true;
        app.world_mut()
            .run_system_cached(begin_startup_station)
            .unwrap();
        let mut pending = app.world_mut().query::<&StartupStation>();
        assert_eq!(pending.iter(app.world()).count(), 0);
    }

    /// Opting out after `Startup` cancels a pending startup generation and its hold.
    #[test]
    fn opting_out_late_releases_the_hold() {
        let mut app = startup_app();
        spawn_startup_station(&mut app);
        app.insert_resource(NoStartupStation);
        app.update();
        let mut holds = app.world_mut().query_filtered::<(), With<CaptureHold>>();
        assert_eq!(holds.iter(app.world()).count(), 0);
        assert_eq!(app.world().resource::<Regenerations>().0, 0);
    }
}
