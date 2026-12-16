//! The run loop: [`RunState`] and everything that moves between its states.
//!
//! ```text
//!            Deploy (button / Enter)
//!   Hub ─────────────────────────────► Deploying ─(catalogs in)──► InRun ◄─────┐
//!    ▲                                                              │  │       │ cancel: F again,
//!    │ Continue (button / Enter)                     F at console,  │  │       │ or step off the ship
//!    │                                               aboard         │  ▼       │
//! Results ◄──── countdown done (banked) ─────────────────────── Extracting ────┘
//!    ▲                                                              │
//!    └──────────── after DEATH_SCREEN_SECS ◄──── Dead ◄──── Died ───┘ (InRun only)
//! ```
//!
//! - **Hub**: the stash screen ([`hub`](crate::hub)). The world keeps running behind it
//!   (the last run's player stands wherever they ended); the hub covers it.
//! - **Deploying**: picks the run seed (`PLANETES_SEED` through
//!   [`CaptureOverrides`] if set, else random), regenerates the station with it, clears
//!   leftover world items, and replaces the player with a fresh one on the pad: full
//!   health, the deploy loadout (the hub's chosen items plus the
//!   [free kit](crate::loadout::deploy_loadout)). Lasts until the station's room catalog
//!   and item catalog have finished loading ([`catalogs_ready`]; usually no wait at
//!   all, except for a deploy right at startup, as with [`AUTODEPLOY_ENV`]), so the
//!   station, its loot and the kit come from the RON assets rather than the embedded
//!   fallbacks. A catalog that failed to load counts as finished: the deploy goes ahead
//!   with its fallback, with a warning.
//! - **InRun**: playing. Vitals run here and in Extracting ([`VitalsSystems`] is gated on
//!   [`RunState::is_playing`]), so the hub and results are safe, but the launch countdown
//!   is not: starting it must not pause suffocation (the ship's cabin air refills you
//!   anyway, so only a player gasping in the doorway notices).
//! - **Extracting**: the launch countdown ([`LeaveCountdown`], [`LEAVE_SECS`]). Leaving the
//!   cabin or pressing F at the console again cancels back to InRun. When it runs out,
//!   everything in the hold, the whole loadout and a prop held aboard are banked
//!   ([`Profile::finish_run`]) and the [`RunReport`](crate::profile::RunReport) goes to Results.
//!   **Death wins**: the countdown runs after the vitals and never banks for a player
//!   whose health reached 0, even in the frame it did (the [`Dead`] marker is still a
//!   deferred insert then), so dying on the last frame of the countdown is a death.
//! - **Dead**: entered when the player's [`Died`] fires. The loadout and the hold are lost
//!   at once; after a short "signal lost" screen, Results.
//! - **Results**: what was banked or lost ([`results`](crate::results)); Continue goes
//!   back to the hub.
//!
//! # Loadout changes and banking
//!
//! The countdown banks by emptying the loadout ([`Loadout::take_all`]) and despawning
//! what is in the hold, in [`Update`]. Anything that changes the loadout in the same
//! frame must not straddle that: an inventory-screen drop that took an item out of the
//! loadout *before* the banking, but only spawns its prop with a deferred command, would
//! be in neither the loadout nor the world the banking sees, and would be lost. So every
//! [`Update`] system that changes the run player's loadout (the inventory screen's
//! actions, the number keys, the O2 canister key, the hands sync, the dev equip keys)
//! runs **after** [`BankRun`]: in the banking frame they find the loadout already empty
//! and change nothing ("not found"), and the next frame is Results. Stowing (G) and
//! cycling the hands are observers of input, which runs in [`PreUpdate`], so they are
//! done before the banking and their items are banked with the rest.
//!
//! [`Loadout::take_all`]: planetes_inventory::Loadout::take_all
//!
//! The cursor is captured only while playing (InRun, Extracting): the hub and results
//! need the mouse. That goes through `planetes_character`'s [`CaptureAllowed`], which also
//! switches player input off.
//!
//! # Captures
//!
//! The game generates the station itself, so `planetes_station`'s startup generation is
//! switched off (`NoStartupStation`, in [`DerelictPlugin`](crate::DerelictPlugin)), and
//! with it the `CaptureHold` that kept capture shots waiting for that station. A deploy
//! brings its own: entering Deploying spawns a [`DeployHold`] with a `CaptureHold`, which
//! is released once the deployed station's loot has settled (the same rule as the
//! station's: `planetes_station::capture::loot_settled`). A capture script's `wait` then
//! counts from a settled station, as it did with the startup generation; with
//! [`AUTODEPLOY_ENV`] that is the first run's station.
//!
//! # Headless
//!
//! [`plugin`] is the state machine itself (states, death, the countdown and banking) and
//! runs without a renderer, which the tests use. [`world_plugin`] adds what needs the real
//! world: deploying (station, player rig; [`deploy_plugin`], which runs headless too), the
//! cursor gate and, in `dev` builds, the debug kill key (K).

use avian3d::prelude::{RigidBody, Sleeping};
use bevy::prelude::*;
use bevy_ahoy::camera::{CharacterControllerCamera, CharacterControllerCameraOf};
use bevy_ahoy::pickup::prelude::Holding;
use planetes_capture::{CaptureHold, CaptureOverrides};
use planetes_character::cursor::{CaptureAllowed, CursorSystems};
use planetes_items::ItemInstance;
use planetes_props::WorldItem;
use planetes_station::capture::{catalogs_finished_loading, loot_asleep, loot_settled};
use planetes_station::{
    LootUidSalt, RegenerateStation, StationCatalog, StationItems, StationLoot, StationSettings,
    player_spawn,
};
use planetes_vitals::{DamageKind, Dead, Died, Health, VitalsSystems};

use crate::catalog::Catalog;
use crate::inventory::stow::world_item_contents;
use crate::inventory::{InventoryOpen, WorldBag};
use crate::loadout::PlayerLoadout;
use crate::profile::{MarketTuning, Profile, RunOutcome};
use crate::ship::ShipLayout;

/// How long (in s) the launch countdown lasts.
pub const LEAVE_SECS: f32 = 5.0;
/// How long (in s) the death screen shows before the results.
pub const DEATH_SCREEN_SECS: f32 = 2.0;
/// The player's health at the start of a run.
pub const PLAYER_HEALTH: f32 = 100.0;
/// How long (in s) a [`HudNotice`] stays up.
pub const NOTICE_SECS: f32 = 3.0;
/// Set (to anything but `0`) to deploy straight away at startup instead of showing the hub:
/// for captures and quick testing.
pub const AUTODEPLOY_ENV: &str = "DERELICT_AUTODEPLOY";

/// Where the game is in the run loop. See the [module docs](self).
#[derive(States, Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RunState {
    #[default]
    Hub,
    Deploying,
    InRun,
    Extracting,
    Dead,
    Results,
}

impl RunState {
    /// Whether the player is in the station: the cursor is captured and the HUD shows.
    pub fn is_playing(self) -> bool {
        matches!(self, Self::InRun | Self::Extracting)
    }
}

/// The run in progress (or the last one, between runs).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct CurrentRun {
    /// The seed the station, its loot, the kit and the market tick come from.
    pub seed: u64,
    /// Seconds played (InRun and Extracting).
    pub elapsed: f32,
}

/// Marks the player character of the run loop: the entity with the [`PlayerLoadout`] and
/// [`Health`].
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct RunPlayer;

/// Asks the ship to leave (in InRun, when the player is aboard) or not to (in Extracting).
/// Triggered by the console ([`ship`](crate::ship)).
#[derive(Event, Clone, Copy, Debug, Default)]
pub struct RequestLeave;

/// The launch countdown, while [`RunState::Extracting`].
#[derive(Resource, Clone, Debug)]
pub struct LeaveCountdown(pub Timer);

impl Default for LeaveCountdown {
    fn default() -> Self {
        Self(Timer::from_seconds(LEAVE_SECS, TimerMode::Once))
    }
}

impl LeaveCountdown {
    /// Seconds left.
    pub fn remaining(&self) -> f32 {
        self.0.remaining_secs()
    }
}

/// The system that banks the run when the launch countdown runs out (in [`Update`]).
/// Every [`Update`] system that changes the run player's
/// [`PlayerLoadout`] runs after it. See "Loadout changes and banking" in the
/// [module docs](self).
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BankRun;

/// A short message for the HUD ("Launch aborted", ...), with how long it has left.
#[derive(Resource, Clone, Debug, Default)]
pub struct HudNotice {
    pub text: String,
    pub timer: Timer,
}

impl HudNotice {
    /// Shows `text` for [`NOTICE_SECS`].
    pub fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.timer = Timer::from_seconds(NOTICE_SECS, TimerMode::Once);
    }

    /// The message, while it is up.
    pub fn current(&self) -> Option<&str> {
        (!self.text.is_empty() && !self.timer.is_finished()).then_some(self.text.as_str())
    }
}

/// How long the death screen has left, while [`RunState::Dead`].
#[derive(Resource, Clone, Debug)]
struct DeathScreen(Timer);

/// What killed the player, between [`Died`] and entering [`RunState::Dead`].
#[derive(Resource, Clone, Copy, Debug)]
struct DeathCause(DamageKind);

/// The state machine. Needs bevy_state's `StatesPlugin`, `planetes_vitals`' `VitalsPlugin`
/// and the [`Profile`] (from [`profile::plugin`](crate::profile::plugin) or inserted).
pub fn plugin(app: &mut App) {
    app.init_state::<RunState>()
        .init_resource::<CurrentRun>()
        .init_resource::<HudNotice>()
        .init_resource::<ShipLayout>()
        .init_resource::<MarketTuning>()
        .configure_sets(
            Update,
            VitalsSystems.run_if(|state: Res<State<RunState>>| state.is_playing()),
        )
        .add_observer(player_died)
        .add_observer(request_leave)
        .add_systems(OnEnter(RunState::Extracting), start_countdown)
        .add_systems(OnExit(RunState::Extracting), stop_countdown)
        .add_systems(OnEnter(RunState::Dead), lose_run)
        .add_systems(
            Update,
            (
                tick_run_clock.run_if(|state: Res<State<RunState>>| state.is_playing()),
                tick_countdown
                    .in_set(BankRun)
                    .after(VitalsSystems)
                    .run_if(in_state(RunState::Extracting)),
                tick_death_screen.run_if(in_state(RunState::Dead)),
                tick_notice,
            ),
        );
}

/// Deploying, the cursor gate and the debug kill key. See the [module docs](self).
pub fn world_plugin(app: &mut App) {
    app.add_plugins(deploy_plugin)
        .add_systems(Startup, spawn_hub_player)
        .add_systems(PreUpdate, gate_cursor.in_set(CursorSystems::Gate));
    if std::env::var(AUTODEPLOY_ENV).is_ok_and(|value| !value.is_empty() && value != "0") {
        app.add_systems(Startup, |mut next: ResMut<NextState<RunState>>| {
            next.set(RunState::Deploying);
        });
    }
    #[cfg(feature = "dev")]
    app.add_systems(Update, debug_kill.run_if(in_state(RunState::InRun)));
}

/// Deploying itself, without the rest of [`world_plugin`]: the [`DeployHold`], and the
/// deploy once the catalogs are in ([`catalogs_ready`]). Needs [`plugin`] and
/// [`StationSettings`]; the catalogs and the asset server are optional (without them
/// there is nothing to wait for).
///
/// The deploy runs in [`PreUpdate`], at the start of a frame, like the `OnEnter` it used to
/// be: it despawns the old player, and a system later in the frame (in [`Update`], say)
/// that queued a command on that player in the same frame would find it gone.
pub fn deploy_plugin(app: &mut App) {
    app.add_systems(OnEnter(RunState::Deploying), begin_deploy_hold)
        .add_systems(
            PreUpdate,
            deploy
                .run_if(in_state(RunState::Deploying))
                .run_if(catalogs_ready),
        )
        .add_systems(Update, release_deploy_hold);
}

/// Holds `planetes_capture` shots from the start of a deploy until its station's loot has
/// settled. See "Captures" in the [module docs](self). Lives on an entity with a
/// [`CaptureHold`]; despawned when done.
#[derive(Component, Clone, Copy, Debug, PartialEq)]
pub enum DeployHold {
    /// Waiting for the catalogs ([`catalogs_ready`]) and the deploy.
    Deploying,
    /// Deployed; waiting for the loot to settle. Seconds since the deploy.
    Settling(f32),
}

/// Whether a deploy can go ahead: the station's room catalog and item catalog are done
/// loading, or failed to (their embedded fallbacks are used then). Without the asset
/// server or the catalogs (headless tests) there is nothing to wait for. A run condition.
pub fn catalogs_ready(
    assets: Option<Res<AssetServer>>,
    catalog: Option<Res<StationCatalog>>,
    items: Option<Res<StationItems>>,
) -> bool {
    match (assets, catalog, items) {
        (Some(assets), Some(catalog), Some(items)) => {
            catalogs_finished_loading(&assets, &catalog, &items)
        }
        _ => true,
    }
}

/// Spawns a [`DeployHold`] (with its `CaptureHold`) as Deploying is entered, replacing
/// one left from an earlier deploy.
fn begin_deploy_hold(holds: Query<Entity, With<DeployHold>>, mut commands: Commands) {
    for hold in &holds {
        commands.entity(hold).despawn();
    }
    commands.spawn_scene(bsn! {
        Name("Deploying")
        ~{DeployHold::Deploying}
        CaptureHold
    });
}

/// Despawns a settling [`DeployHold`] (releasing its `CaptureHold`) once the station's
/// loot has settled. See "Captures" in the [module docs](self).
fn release_deploy_hold(
    time: Res<Time>,
    mut holds: Query<(Entity, &mut DeployHold)>,
    loot: Query<(&RigidBody, Has<Sleeping>), With<StationLoot>>,
    mut commands: Commands,
) {
    for (entity, mut hold) in &mut holds {
        let DeployHold::Settling(elapsed) = &mut *hold else {
            continue;
        };
        *elapsed += time.delta_secs();
        let asleep = loot_asleep(loot.iter());
        if loot_settled(*elapsed, asleep) {
            info!(
                "Deployed: loot settled after {elapsed:.2} s{}",
                if asleep { "" } else { " (timed out)" }
            );
            commands.entity(entity).despawn();
        }
    }
}

/// Warns about a catalog that failed to load (the deploy then uses its embedded
/// fallback).
fn warn_failed_catalogs(
    assets: Option<&AssetServer>,
    catalog: Option<&StationCatalog>,
    items: Option<&StationItems>,
) {
    let Some(assets) = assets else {
        return;
    };
    let failed = |id: bevy::asset::UntypedAssetId| assets.load_state(id).is_failed();
    if catalog.is_some_and(|catalog| failed(catalog.handle.id().untyped())) {
        warn!("Deploying: the room catalog failed to load; using the embedded fallback");
    }
    if items.is_some_and(|items| failed(items.handle.id().untyped())) {
        warn!("Deploying: the item catalog failed to load; using the embedded fallback");
    }
}

/// Spawns a player with an empty loadout on the pad, so the world has a camera before the
/// first deploy (the hub UI is drawn through it).
fn spawn_hub_player(settings: Res<StationSettings>, mut commands: Commands) {
    spawn_run_player(&mut commands, &settings, PlayerLoadout::default());
}

fn spawn_run_player(commands: &mut Commands, settings: &StationSettings, loadout: PlayerLoadout) {
    commands
        .spawn_scene(planetes_props::player_rig(player_spawn(settings)))
        .insert((RunPlayer, loadout, Health::full(PLAYER_HEALTH)));
}

/// Starts a run, once [`catalogs_ready`]: see "Deploying" in the [module docs](self).
fn deploy(
    overrides: Option<Res<CaptureOverrides>>,
    mut settings: ResMut<StationSettings>,
    catalog: Catalog,
    (assets, room_catalog, items): (
        Option<Res<AssetServer>>,
        Option<Res<StationCatalog>>,
        Option<Res<StationItems>>,
    ),
    players: Query<(Entity, Option<&CharacterControllerCamera>), With<RunPlayer>>,
    leftovers: Query<Entity, (With<WorldItem>, Without<StationLoot>)>,
    mut holds: Query<&mut DeployHold>,
    mut run: ResMut<CurrentRun>,
    mut profile: ResMut<Profile>,
    mut next: ResMut<NextState<RunState>>,
    mut commands: Commands,
) {
    warn_failed_catalogs(assets.as_deref(), room_catalog.as_deref(), items.as_deref());
    let seed = overrides
        .and_then(|overrides| overrides.seed)
        .unwrap_or_else(rand::random);
    info!("Deploying: run seed {seed}");
    *run = CurrentRun { seed, elapsed: 0.0 };

    // The deploy loadout leaves the profile now (at risk from here on), with the run salt
    // the kit's and the loot's uids are mixed with (see "Uids" in `profile`).
    let (kit, uid_salt) = profile.take_deploy_loadout(catalog.get(), seed);

    // The station's own loot goes with the old station; items it didn't spawn (dropped
    // from an inventory, say) are cleared here.
    settings.generator.seed = Some(seed);
    commands.insert_resource(LootUidSalt(uid_salt));
    commands.trigger(RegenerateStation);
    for item in &leftovers {
        commands.entity(item).despawn();
    }

    // A fresh player rather than a reset one: no `Dead`, no held prop, no velocity, and no
    // teleport to time against the physics easing (see `planetes_station::fall_reset`).
    // ahoy's camera isn't a child of the player, so it goes separately.
    for (player, camera) in &players {
        if let Some(camera) = camera {
            commands.entity(camera.get()).despawn();
        }
        commands.entity(player).despawn();
    }
    spawn_run_player(&mut commands, &settings, PlayerLoadout(kit));

    // The capture hold now waits for the new station's loot to settle.
    for mut hold in &mut holds {
        *hold = DeployHold::Settling(0.0);
    }
    next.set(RunState::InRun);
}

/// Captures the cursor only while playing, and not while the inventory screen is open.
fn gate_cursor(
    state: Res<State<RunState>>,
    inventory: Option<Res<InventoryOpen>>,
    mut allowed: ResMut<CaptureAllowed>,
) {
    let inventory_open = inventory.is_some_and(|open| open.0);
    allowed.set_if_neq(CaptureAllowed(state.is_playing() && !inventory_open));
}

fn tick_run_clock(time: Res<Time>, mut run: ResMut<CurrentRun>) {
    run.elapsed += time.delta_secs();
}

fn tick_notice(time: Res<Time>, mut notice: ResMut<HudNotice>) {
    notice.timer.tick(time.delta());
}

/// Goes to [`RunState::Dead`] when the run's player dies while playing.
fn player_died(
    died: On<Died>,
    players: Query<(), With<RunPlayer>>,
    state: Res<State<RunState>>,
    mut next: ResMut<NextState<RunState>>,
    mut commands: Commands,
) {
    if players.contains(died.entity) && state.is_playing() {
        commands.insert_resource(DeathCause(died.cause));
        next.set(RunState::Dead);
    }
}

/// Starts the countdown if the player is aboard, or cancels it.
fn request_leave(
    _request: On<RequestLeave>,
    state: Res<State<RunState>>,
    layout: Res<ShipLayout>,
    players: Query<&Transform, With<RunPlayer>>,
    mut notice: ResMut<HudNotice>,
    mut next: ResMut<NextState<RunState>>,
) {
    match state.get() {
        RunState::InRun => {
            if players
                .iter()
                .any(|player| layout.aboard(player.translation))
            {
                next.set(RunState::Extracting);
            } else {
                notice.show("Get aboard to launch");
            }
        }
        RunState::Extracting => {
            notice.show("Launch cancelled");
            next.set(RunState::InRun);
        }
        _ => {}
    }
}

fn start_countdown(mut commands: Commands) {
    commands.insert_resource(LeaveCountdown::default());
}

fn stop_countdown(mut commands: Commands) {
    commands.remove_resource::<LeaveCountdown>();
}

/// Runs the countdown: cancels it if the player stepped off the ship, banks the run when
/// it runs out.
fn tick_countdown(
    time: Res<Time>,
    countdown: Option<ResMut<LeaveCountdown>>,
    layout: Res<ShipLayout>,
    catalog: Catalog,
    tuning: Res<MarketTuning>,
    run: Res<CurrentRun>,
    mut profile: ResMut<Profile>,
    mut players: Query<
        (&Transform, &mut PlayerLoadout, Option<&Health>, Has<Dead>),
        With<RunPlayer>,
    >,
    world_items: Query<(Entity, &WorldItem, &Transform, Option<&WorldBag>)>,
    cameras: Query<&Holding, With<CharacterControllerCameraOf>>,
    mut notice: ResMut<HudNotice>,
    mut next: ResMut<NextState<RunState>>,
    mut commands: Commands,
) {
    let Some(mut countdown) = countdown else {
        return;
    };
    // Death wins (see "Extracting" in the module docs): `player_died` takes it from here.
    if players
        .iter()
        .any(|(_, _, health, dead)| dead || health.is_some_and(|health| health.current <= 0.0))
    {
        return;
    }
    if !players
        .iter()
        .any(|(player, ..)| layout.aboard(player.translation))
    {
        notice.show("Launch aborted: you left the ship");
        next.set(RunState::InRun);
        return;
    }
    countdown.0.tick(time.delta());
    if !countdown.0.is_finished() {
        return;
    }

    // Everything aboard: the hold, the loadout, and a prop held by a player aboard.
    let mut items = take_hold_items(&layout, &world_items, &mut commands);
    for (_, mut loadout, ..) in &mut players {
        items.extend(loadout.take_all());
    }
    for held in &cameras {
        let Ok((entity, item, transform, bag)) = world_items.get(held.0) else {
            continue;
        };
        // A held prop that is in the hold was already taken with it.
        if !layout.in_hold(transform.translation) {
            items.extend(world_item_contents(item, bag));
            commands.entity(entity).despawn();
        }
    }

    let report = profile.finish_run(
        catalog.get(),
        &tuning.0,
        RunOutcome::Extracted,
        run.seed,
        run.elapsed,
        items,
    );
    info!("Extracted: {} item stack(s) banked", report.lines.len());
    commands.insert_resource(report);
    next.set(RunState::Results);
}

/// Death: the loadout and the hold are lost. Shows the death screen, then the results.
fn lose_run(
    layout: Res<ShipLayout>,
    catalog: Catalog,
    tuning: Res<MarketTuning>,
    run: Res<CurrentRun>,
    cause: Option<Res<DeathCause>>,
    mut profile: ResMut<Profile>,
    mut players: Query<&mut PlayerLoadout, With<RunPlayer>>,
    world_items: Query<(Entity, &WorldItem, &Transform, Option<&WorldBag>)>,
    mut commands: Commands,
) {
    let mut items = take_hold_items(&layout, &world_items, &mut commands);
    for mut loadout in &mut players {
        items.extend(loadout.take_all());
    }
    let cause = cause.map_or(DamageKind::Generic, |cause| cause.0);
    let report = profile.finish_run(
        catalog.get(),
        &tuning.0,
        RunOutcome::Died(cause),
        run.seed,
        run.elapsed,
        items,
    );
    info!(
        "Died ({cause:?}): {} item stack(s) lost",
        report.lines.len()
    );
    commands.insert_resource(report);
    commands.remove_resource::<DeathCause>();
    commands.insert_resource(DeathScreen(Timer::from_seconds(
        DEATH_SCREEN_SECS,
        TimerMode::Once,
    )));
}

fn tick_death_screen(
    time: Res<Time>,
    mut screen: ResMut<DeathScreen>,
    mut next: ResMut<NextState<RunState>>,
) {
    if screen.0.tick(time.delta()).just_finished() {
        next.set(RunState::Results);
    }
}

/// Takes the items whose bodies are in the hold out of the world, in a stable order (by
/// uid, so the report doesn't depend on entity order).
fn take_hold_items(
    layout: &ShipLayout,
    world_items: &Query<(Entity, &WorldItem, &Transform, Option<&WorldBag>)>,
    commands: &mut Commands,
) -> Vec<ItemInstance> {
    let mut items: Vec<ItemInstance> = world_items
        .iter()
        .filter(|(_, _, transform, _)| layout.in_hold(transform.translation))
        .flat_map(|(entity, item, _, bag)| {
            commands.entity(entity).despawn();
            world_item_contents(item, bag)
        })
        .collect();
    items.sort_by_key(|item| item.uid);
    items
}

/// Dev builds: K kills the player, to test death without hazards.
#[cfg(feature = "dev")]
fn debug_kill(
    keys: Res<ButtonInput<KeyCode>>,
    players: Query<Entity, With<RunPlayer>>,
    mut damage: MessageWriter<planetes_vitals::Damage>,
) {
    if !keys.just_pressed(KeyCode::KeyK) {
        return;
    }
    for player in &players {
        info!("Debug kill");
        damage.write(planetes_vitals::Damage {
            target: player,
            amount: f32::MAX,
            kind: DamageKind::Generic,
        });
    }
}
