//! Oxygen and atmosphere for the run's player (milestone D4): the player's vitals, the
//! ship's cabin air, O2 canisters and the survival HUD.
//!
//! `planetes_vitals` owns the rules (drain, refill, suffocation, the level events); this
//! module only decides the game's numbers and wiring:
//!
//! - **Vitals.** Every [`RunPlayer`] gets [`Oxygen`] ([`PLAYER_OXYGEN`] s), an intact
//!   [`SuitIntegrity`] and [`Exertion`] `1.0` when the component is added. A deploy spawns a
//!   fresh player, so every run starts with a full tank. ahoy has no sprint, so exertion
//!   stays at 1 (the hook is there for when it gets one).
//! - **Overlaps.** Vitals find the volumes a breather is in through avian's
//!   `CollidingEntities` on the entity with [`Oxygen`]. The player's capsule
//!   (`planetes_character::player`) is on `PLAYER_LAYER` and collides with every layer
//!   (`LayerMask::ALL`), which includes `SENSOR_LAYER`, the station volumes' layer
//!   ([`trigger_layers`]): no change was needed there. `tests` checks it with real physics.
//! - **Ship air.** The ship brings its own pressurized [`AtmosphereVolume`]
//!   ([`ShipAtmosphere`]) over its cabin ([`ShipLayout::cabin`]), so standing aboard
//!   refills the tank. Unlike the hold's sensor (on no layer, see [`ship`](crate::ship)),
//!   it is on [`trigger_layers`]: it must overlap the player, and every ray aimed into the
//!   world (pickup, console, tools) already leaves that layer out.
//! - **Canisters.** [`CANISTER_KEY`] (C) triggers [`UseConsumable`] with
//!   [`ConsumablePick::Oxygen`]: the first consumable that restores oxygen is taken from
//!   the loadout (pockets, then the bag, then the tool belt: [`take_consumable`]) and its
//!   [`ConsumableParams`] applied through `planetes_vitals`' [`VitalsCommandsExt`]. A full
//!   tank refuses, so a canister is never wasted. The inventory screen (D2) can trigger the
//!   same event with [`ConsumablePick::Item`] for a "use" action.
//! - **Death.** Suffocation is `planetes_vitals`' damage of kind `Suffocation`; it reaches
//!   `Died` → Dead → Results like any other death, and Results names the cause
//!   ("Suffocated").
//!
//! # The oxygen budget
//!
//! [`PLAYER_OXYGEN`] is 180 s: three minutes of vacuum at rest with the default
//! `planetes_vitals` rates (vacuum 1/s, thin 0.5/s, pressurized refills 10/s). A station
//! has a pressurized core around the entrance (depth ≤ 1 is always safe) and vented pieces
//! deeper in, so a run is a chain of dives from breathable air. 180 s takes the player
//! through a vented wing (a deep room can be a minute or more of walking from the last
//! air) and back with a little to spare, but not two of them; the kit's O2 canister
//! (90 s) is the "one more room" margin, and a torn suit (×1.5 drain at 75 %) eats it fast.
//! Over a 5–10 minute run that is two or three real decisions about how deep to push,
//! which is the budget the plan asks for. The vitals docs' example tank (300 s) would
//! cover most vented wings with room to spare, so vacuum would rarely force a choice; much
//! less than 180 s would put the far rooms out of reach without a canister. It is a first
//! tuning value, to revisit with playtesting.
//!
//! # HUD
//!
//! Under the health bar ([`HudStats`]): an O2 bar and "O2 142 s | 2:22 left" (seconds at
//! the current drain rate, or "refilling"), the air you are in (PRESSURIZED / THIN / VACUUM,
//! white / amber / red, like the station's lamps) and the suit's integrity. Over the
//! middle of the screen a warning flashes while the tank is low, critical or empty, with
//! the canister key when you carry one. [`OxygenLow`] and [`OxygenDepleted`] start the
//! [`O2Alarm`]: a faster flash for a few seconds and an "audio" log line (a stub until the
//! game has sound).

use avian3d::prelude::*;
use bevy::prelude::*;
use planetes_inventory::{Grid, Loadout};
use planetes_items::{ConsumableParams, ItemCatalog, ItemCategory, ItemId, ItemInstance, ItemUid};
use planetes_station::trigger_layers;
use planetes_vitals::{
    Atmosphere, AtmosphereVolume, Dead, Exertion, Health, InAtmosphere, Oxygen, OxygenDepleted,
    OxygenLevel, OxygenLow, SuitIntegrity, VitalsCommandsExt, VitalsSettings, oxygen_rate,
};

use crate::catalog::Catalog;
use crate::hud::{HudRoot, HudStats};
use crate::loadout::PlayerLoadout;
use crate::run::{HudNotice, RunPlayer, RunState};
use crate::ship::ShipLayout;
use crate::ui;

/// The player's tank, in seconds of vacuum at rest. See "The oxygen budget" in the
/// [module docs](self).
pub const PLAYER_OXYGEN: f32 = 180.0;
/// Uses an O2 canister from the loadout.
pub const CANISTER_KEY: KeyCode = KeyCode::KeyC;
/// How long (in s) the [`O2Alarm`] flashes after a warning event.
pub const ALARM_SECS: f32 = 3.0;
/// A tank within this many seconds of full refuses a canister.
const FULL_TANK_SLACK: f32 = 1.0;

const BAR_WIDTH: f32 = 220.0;
const BAR_HEIGHT: f32 = 10.0;
/// O2 bar colors: normal, low, critical.
const O2_COLOR: Color = Color::srgb(0.35, 0.75, 1.0);

pub fn plugin(app: &mut App) {
    app.init_resource::<O2Alarm>()
        .add_observer(give_vitals)
        .add_observer(use_consumable)
        .add_observer(alarm_low)
        .add_observer(alarm_depleted)
        .add_systems(Startup, spawn_ship_atmosphere)
        .add_systems(PostStartup, spawn_survival_hud)
        .add_systems(
            Update,
            (
                canister_key
                    // See "Loadout changes and banking" in `run`.
                    .after(crate::run::BankRun)
                    .run_if(resource_exists::<ButtonInput<KeyCode>>)
                    .run_if(|state: Res<State<RunState>>| state.is_playing()),
                tick_alarm,
                update_survival_hud,
            ),
        );
}

/// Gives a newly added [`RunPlayer`] its vitals (see the [module docs](self)), unless it
/// already has oxygen.
fn give_vitals(
    add: On<Add<RunPlayer>>,
    breathers: Query<(), With<Oxygen>>,
    mut commands: Commands,
) {
    if breathers.contains(add.entity) {
        return;
    }
    commands.entity(add.entity).insert((
        Oxygen::full(PLAYER_OXYGEN),
        SuitIntegrity::default(),
        Exertion::default(),
    ));
}

// ---------------------------------------------------------------------------------------
// Ship air
// ---------------------------------------------------------------------------------------

/// The ship's cabin air: a pressurized [`AtmosphereVolume`] over [`ShipLayout::cabin`].
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct ShipAtmosphere;

/// The ship's cabin air, as spawned by [`spawn_ship_atmosphere`]: on the trigger layers so
/// it overlaps the player and no ray (see the [module docs](self)).
pub fn ship_atmosphere(layout: &ShipLayout) -> impl Bundle {
    let cabin = layout.cabin;
    let size = cabin.size();
    (
        Name::new("Ship Cabin Air"),
        ShipAtmosphere,
        AtmosphereVolume(Atmosphere::Pressurized),
        RigidBody::Static,
        Sensor,
        Collider::cuboid(size.x, size.y, size.z),
        trigger_layers(),
        layout.world_transform(cabin.center()),
    )
}

fn spawn_ship_atmosphere(layout: Res<ShipLayout>, mut commands: Commands) {
    commands.spawn(ship_atmosphere(&layout));
}

// ---------------------------------------------------------------------------------------
// Consumables
// ---------------------------------------------------------------------------------------

/// Which consumable [`UseConsumable`] (and [`take_consumable`]) uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ConsumablePick {
    /// The first one that restores oxygen (an O2 canister).
    Oxygen,
    /// The first one that repairs the suit.
    SuitRepair,
    /// The first one that heals.
    Health,
    /// That exact item (an inventory UI's "use").
    Item(ItemUid),
}

impl ConsumablePick {
    /// Whether `item`, with consumable `params`, is one this pick takes.
    pub fn matches(self, item: &ItemInstance, params: &ConsumableParams) -> bool {
        match self {
            Self::Oxygen => params.oxygen > 0.0,
            Self::SuitRepair => params.suit_repair > 0.0,
            Self::Health => params.health > 0.0,
            Self::Item(uid) => item.uid == uid,
        }
    }

    /// What to call it when there is none.
    fn missing(self) -> &'static str {
        match self {
            Self::Oxygen => "No O2 canister in your pockets, bag or belt",
            Self::SuitRepair => "Nothing to repair the suit with",
            Self::Health => "Nothing to heal with",
            Self::Item(_) => "That item isn't in your loadout",
        }
    }
}

/// One use of a consumable, taken out of a loadout by [`take_consumable`].
#[derive(Clone, Debug, PartialEq)]
pub struct TakenConsumable {
    /// The instance it came from (which may still be in the loadout, one use lighter).
    pub uid: ItemUid,
    pub def: ItemId,
    /// The def's display name.
    pub name: String,
    /// What one use restores.
    pub params: ConsumableParams,
}

/// The consumable params of `item`, if its def is a consumable.
fn consumable_params(catalog: &ItemCatalog, item: &ItemInstance) -> Option<ConsumableParams> {
    catalog
        .def_of(item)
        .filter(|def| def.category == ItemCategory::Consumable)
        .and_then(|def| def.consumable)
}

/// Uses up one use of `item` (with `params`): a charge of a multi-use consumable, else one
/// of the stack. Returns whether nothing is left, so the caller removes it.
fn spend_one(item: &mut ItemInstance, params: &ConsumableParams) -> bool {
    if params.charges > 1 {
        let left = item.state.charge.unwrap_or(f32::from(params.charges)) - 1.0;
        item.state.charge = Some(left.max(0.0));
        return left < 0.5;
    }
    if item.count > 1 {
        item.count -= 1;
        false
    } else {
        true
    }
}

/// The first item in `grid` that `pick` takes.
fn find_in(grid: &Grid, catalog: &ItemCatalog, pick: ConsumablePick) -> Option<ItemUid> {
    grid.items()
        .find(|item| consumable_params(catalog, item).is_some_and(|p| pick.matches(item, &p)))
        .map(|item| item.uid)
}

/// Takes one use from `grid`'s item `uid`, removing it when that was the last.
fn take_from(grid: &mut Grid, catalog: &ItemCatalog, uid: ItemUid) -> Option<TakenConsumable> {
    let item = grid.item_mut(uid)?;
    let params = consumable_params(catalog, item)?;
    let taken = taken(catalog, item, params);
    if spend_one(item, &params) {
        grid.remove(uid);
    }
    Some(taken)
}

fn taken(catalog: &ItemCatalog, item: &ItemInstance, params: ConsumableParams) -> TakenConsumable {
    TakenConsumable {
        uid: item.uid,
        def: item.def.clone(),
        name: catalog
            .def_of(item)
            .map_or_else(|| item.def.to_string(), |def| def.name.clone()),
        params,
    }
}

/// Finds the first consumable `pick` takes in `loadout` (the pockets, then the bag on the
/// back, then the tool belt in slot order) and takes one use of it: one from its stack, or
/// one charge of a multi-use consumable. The item leaves the loadout when that was its last
/// use. `None` (and nothing changed) if there is none.
///
/// Pure, so the inventory UI (D2) can reuse it, and the caller applies
/// [`TakenConsumable::params`]. Doesn't look in the hands: only tools go there.
pub fn take_consumable(
    loadout: &mut Loadout,
    catalog: &ItemCatalog,
    pick: ConsumablePick,
) -> Option<TakenConsumable> {
    if let Some(uid) = find_in(&loadout.pockets, catalog, pick) {
        return take_from(&mut loadout.pockets, catalog, uid);
    }
    if let Some(bag) = loadout.back.as_mut()
        && let Some(uid) = find_in(bag.grid(), catalog, pick)
    {
        return take_from(bag.grid_mut(), catalog, uid);
    }
    for slot in &mut loadout.tool_belt {
        let Some(item) = slot.as_mut() else {
            continue;
        };
        let Some(params) = consumable_params(catalog, item) else {
            continue;
        };
        if !pick.matches(item, &params) {
            continue;
        }
        let taken = taken(catalog, item, params);
        if spend_one(item, &params) {
            *slot = None;
        }
        return Some(taken);
    }
    None
}

/// How many uses of consumables `pick` takes are in `loadout`, for the HUD.
pub fn count_consumables(loadout: &Loadout, catalog: &ItemCatalog, pick: ConsumablePick) -> u32 {
    loadout
        .items()
        .filter_map(|item| {
            let params = consumable_params(catalog, item)?;
            pick.matches(item, &params).then(|| {
                if params.charges > 1 {
                    item.state
                        .charge
                        .unwrap_or(f32::from(params.charges))
                        .round() as u32
                } else {
                    u32::from(item.count)
                }
            })
        })
        .sum()
}

/// Uses a consumable from `entity`'s [`PlayerLoadout`]: see "Canisters" in the
/// [module docs](self). Shows what happened as a [`HudNotice`].
#[derive(EntityEvent, Clone, Copy, Debug, PartialEq, Eq)]
pub struct UseConsumable {
    pub entity: Entity,
    pub pick: ConsumablePick,
}

fn use_consumable(
    use_: On<UseConsumable>,
    catalog: Catalog,
    mut players: Query<(&mut PlayerLoadout, Option<&Oxygen>), Without<Dead>>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    let Ok((mut loadout, oxygen)) = players.get_mut(use_.entity) else {
        return;
    };
    if use_.pick == ConsumablePick::Oxygen
        && oxygen.is_some_and(|o| o.current >= o.capacity - FULL_TANK_SLACK)
    {
        notice.show("O2 tank already full");
        return;
    }
    let catalog = catalog.get();
    let Some(taken) = take_consumable(&mut loadout, catalog, use_.pick) else {
        notice.show(use_.pick.missing());
        return;
    };
    let params = taken.params;
    let mut entity = commands.entity(use_.entity);
    let mut effects = Vec::new();
    if params.oxygen > 0.0 {
        entity.restore_oxygen(params.oxygen);
        effects.push(format!("+{:.0} s O2", params.oxygen));
    }
    if params.suit_repair > 0.0 {
        entity.repair_suit(params.suit_repair);
        effects.push(format!("+{:.0}% suit", params.suit_repair * 100.0));
    }
    if params.health > 0.0 {
        entity.heal(params.health);
        effects.push(format!("+{:.0} health", params.health));
    }
    let left = count_consumables(&loadout, catalog, use_.pick);
    info!("Used {} ({})", taken.name, effects.join(", "));
    notice.show(format!(
        "{}: {}  ({left} left)",
        taken.name,
        effects.join(", ")
    ));
}

/// [`CANISTER_KEY`] uses an O2 canister.
fn canister_key(
    keys: Res<ButtonInput<KeyCode>>,
    players: Query<Entity, With<RunPlayer>>,
    mut commands: Commands,
) {
    if !keys.just_pressed(CANISTER_KEY) {
        return;
    }
    for player in &players {
        commands.trigger(UseConsumable {
            entity: player,
            pick: ConsumablePick::Oxygen,
        });
    }
}

// ---------------------------------------------------------------------------------------
// Alarm
// ---------------------------------------------------------------------------------------

/// The oxygen alarm, started by [`OxygenLow`] and [`OxygenDepleted`] on the run's player:
/// the HUD warning flashes faster while its timer runs. Sound is a stub (a log line).
#[derive(Resource, Debug, Clone, Default)]
pub struct O2Alarm {
    /// Runs for [`ALARM_SECS`] after the last warning; `None` when it never went off.
    pub timer: Option<Timer>,
    /// The level that set it off.
    pub level: Option<OxygenLevel>,
}

impl O2Alarm {
    fn sound(&mut self, level: OxygenLevel) {
        // Audio stub: the game has no sound yet. This is where the alarm would play.
        info!("[audio] O2 alarm: {level:?}");
        self.timer = Some(Timer::from_seconds(ALARM_SECS, TimerMode::Once));
        self.level = Some(level);
    }

    /// Whether the alarm is going off now.
    pub fn ringing(&self) -> bool {
        self.timer
            .as_ref()
            .is_some_and(|timer| !timer.is_finished())
    }
}

fn alarm_low(low: On<OxygenLow>, players: Query<(), With<RunPlayer>>, mut alarm: ResMut<O2Alarm>) {
    if players.contains(low.entity) {
        alarm.sound(low.level);
    }
}

fn alarm_depleted(
    depleted: On<OxygenDepleted>,
    players: Query<(), With<RunPlayer>>,
    mut alarm: ResMut<O2Alarm>,
    mut notice: ResMut<HudNotice>,
) {
    if players.contains(depleted.entity) {
        alarm.sound(OxygenLevel::Depleted);
        notice.show("OUT OF OXYGEN: get to air or use a canister");
    }
}

fn tick_alarm(time: Res<Time>, mut alarm: ResMut<O2Alarm>) {
    if let Some(timer) = alarm.timer.as_mut() {
        timer.tick(time.delta());
    }
}

// ---------------------------------------------------------------------------------------
// HUD
// ---------------------------------------------------------------------------------------

/// The air's name and color on the HUD, matching the station's lamps.
pub fn atmosphere_readout(atmosphere: Atmosphere) -> (&'static str, Color) {
    match atmosphere {
        Atmosphere::Pressurized => ("PRESSURIZED", ui::TEXT),
        Atmosphere::Thin => ("THIN", ui::ACCENT),
        Atmosphere::Vacuum => ("VACUUM", ui::BAD),
    }
}

/// The O2 line: the tank in seconds, then how long it lasts at `rate` (s of O2 per s,
/// positive drains), "refilling", "steady" or "SUFFOCATING".
pub fn oxygen_readout(oxygen: &Oxygen, rate: f32) -> String {
    let tank = format!("O2  {:.0} s", oxygen.current.ceil());
    if oxygen.current <= 0.0 && rate >= 0.0 {
        format!("{tank}  |  SUFFOCATING")
    } else if rate > 0.0 {
        format!("{tank}  |  {} left", ui::clock(oxygen.current / rate))
    } else if rate < 0.0 && oxygen.current < oxygen.capacity {
        format!("{tank}  |  refilling")
    } else {
        format!("{tank}  |  full")
    }
}

/// The warning over the screen for `level`, if any.
pub fn oxygen_warning(level: OxygenLevel) -> Option<&'static str> {
    match level {
        OxygenLevel::Normal => None,
        OxygenLevel::Low => Some("O2 LOW"),
        OxygenLevel::Critical => Some("O2 CRITICAL"),
        OxygenLevel::Depleted => Some("OUT OF OXYGEN - SUFFOCATING"),
    }
}

#[derive(Component)]
struct O2Text;

#[derive(Component)]
struct O2Bar;

#[derive(Component)]
struct AirText;

#[derive(Component)]
struct SuitText;

#[derive(Component)]
struct O2Warning;

#[derive(Component)]
struct O2WarningHint;

/// Adds the survival lines under the health bar, and the warning over the screen. In
/// [`PostStartup`], so the HUD (spawned in [`Startup`]) exists. Nothing to do without one
/// (headless).
pub(crate) fn spawn_survival_hud(
    stats: Query<Entity, With<HudStats>>,
    roots: Query<Entity, With<HudRoot>>,
    mut commands: Commands,
) {
    for stats in &stats {
        commands.entity(stats).with_children(|stats| {
            stats.spawn((
                O2Text,
                ui::text("O2", 16.0, ui::TEXT),
                Node {
                    margin: UiRect::top(px(6)),
                    ..default()
                },
            ));
            stats
                .spawn((
                    Node {
                        width: px(BAR_WIDTH),
                        height: px(BAR_HEIGHT),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BorderColor::all(ui::DIM),
                    BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
                ))
                .with_child((
                    O2Bar,
                    Node {
                        width: percent(100),
                        height: percent(100),
                        ..default()
                    },
                    BackgroundColor(O2_COLOR),
                ));
            stats.spawn((AirText, ui::text("AIR", 16.0, ui::TEXT)));
            stats.spawn((SuitText, ui::text("SUIT", 16.0, ui::TEXT)));
        });
    }
    for root in &roots {
        commands.entity(root).with_children(|hud| {
            hud.spawn((
                Name::new("O2 Warning"),
                Node {
                    position_type: PositionType::Absolute,
                    top: percent(18),
                    left: px(0),
                    right: px(0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(4),
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|warning| {
                warning.spawn((O2Warning, ui::text("", 34.0, ui::BAD)));
                warning.spawn((O2WarningHint, ui::text("", 16.0, ui::TEXT)));
            });
        });
    }
}

fn set_text(text: &mut Text, value: &str) {
    if text.0 != value {
        text.0 = value.to_owned();
    }
}

/// Keeps the survival HUD up to date from the run's player.
fn update_survival_hud(
    time: Res<Time>,
    settings: Option<Res<VitalsSettings>>,
    alarm: Res<O2Alarm>,
    catalog: Catalog,
    players: Query<
        (
            &Oxygen,
            &InAtmosphere,
            &OxygenLevel,
            Option<&SuitIntegrity>,
            Option<&Exertion>,
            Option<&PlayerLoadout>,
            Option<&Health>,
        ),
        With<RunPlayer>,
    >,
    mut texts: ParamSet<(
        Query<&mut Text, With<O2Text>>,
        Query<(&mut Text, &mut TextColor), With<AirText>>,
        Query<(&mut Text, &mut TextColor), With<SuitText>>,
        Query<(&mut Text, &mut TextColor), With<O2Warning>>,
        Query<&mut Text, With<O2WarningHint>>,
    )>,
    mut bars: Query<(&mut Node, &mut BackgroundColor), With<O2Bar>>,
) {
    let Some((oxygen, air, level, suit, exertion, loadout, health)) = players.iter().next() else {
        return;
    };
    let settings = settings.map(|s| s.clone()).unwrap_or_default();
    let integrity = suit.map_or(1.0, |suit| suit.current);
    let rate = oxygen_rate(air.0, exertion.map_or(1.0, |e| e.0), integrity, &settings);
    let o2 = oxygen_readout(oxygen, rate);
    for mut text in &mut texts.p0() {
        set_text(&mut text, &o2);
    }
    let (air_name, air_color) = atmosphere_readout(air.0);
    let air_line = format!("AIR  {air_name}");
    for (mut text, mut color) in &mut texts.p1() {
        set_text(&mut text, &air_line);
        color.set_if_neq(TextColor(air_color));
    }
    let suit_line = if integrity < 1.0 {
        format!(
            "SUIT  {:.0}%  (leaking x{:.1})",
            integrity * 100.0,
            planetes_vitals::leak_multiplier(integrity, settings.leak_factor)
        )
    } else {
        "SUIT  100%".to_owned()
    };
    let suit_color = if integrity < 0.5 {
        ui::BAD
    } else if integrity < 1.0 {
        ui::ACCENT
    } else {
        ui::TEXT
    };
    for (mut text, mut color) in &mut texts.p2() {
        set_text(&mut text, &suit_line);
        color.set_if_neq(TextColor(suit_color));
    }

    let bar_color = match level {
        OxygenLevel::Normal => O2_COLOR,
        OxygenLevel::Low => ui::ACCENT,
        OxygenLevel::Critical | OxygenLevel::Depleted => ui::BAD,
    };
    for (mut node, mut color) in &mut bars {
        let width = percent(oxygen.fraction().clamp(0.0, 1.0) * 100.0);
        if node.width != width {
            node.width = width;
        }
        color.set_if_neq(BackgroundColor(bar_color));
    }

    // The warning flashes: twice a second, four times while the alarm rings.
    let dead = health.is_some_and(|h| h.current <= 0.0);
    let warning = if dead { None } else { oxygen_warning(*level) };
    let rate_hz = if alarm.ringing() { 4.0 } else { 2.0 };
    let on = (time.elapsed_secs() * rate_hz).fract() < 0.6;
    let color = match level {
        OxygenLevel::Low => ui::ACCENT,
        _ => ui::BAD,
    };
    for (mut text, mut text_color) in &mut texts.p3() {
        set_text(&mut text, warning.unwrap_or_default());
        let alpha = if on { 1.0 } else { 0.25 };
        text_color.set_if_neq(TextColor(color.with_alpha(alpha)));
    }
    let canisters = loadout.map_or(0, |loadout| {
        count_consumables(loadout, catalog.get(), ConsumablePick::Oxygen)
    });
    let hint = match (warning, canisters) {
        (None, _) => String::new(),
        (Some(_), 0) => "Get back to pressurized air (the ship refills you)".to_owned(),
        (Some(_), n) => format!("[C] use an O2 canister ({n} carried)"),
    };
    for mut text in &mut texts.p4() {
        set_text(&mut text, &hint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use planetes_inventory::Bag;
    use planetes_items::ItemUidSource;

    fn catalog() -> ItemCatalog {
        ItemCatalog::default_catalog()
    }

    fn item(catalog: &ItemCatalog, uids: &mut ItemUidSource, id: &str, count: u16) -> ItemInstance {
        catalog
            .instance(id, uids.next_uid(), count)
            .unwrap_or_else(|| panic!("no {id}"))
    }

    #[test]
    fn takes_from_the_pockets_first_then_the_bag_then_the_belt() {
        let catalog = catalog();
        let mut uids = ItemUidSource::new(1);
        let mut loadout = Loadout::new();
        let mut bag = Bag::new(&catalog, item(&catalog, &mut uids, "backpack", 1)).unwrap();
        bag.grid_mut()
            .auto_place(&catalog, item(&catalog, &mut uids, "o2_canister", 2))
            .unwrap();
        loadout.equip_back(bag).unwrap();
        loadout
            .equip_belt(&catalog, 2, item(&catalog, &mut uids, "o2_canister", 1))
            .unwrap();
        let pocket = item(&catalog, &mut uids, "o2_canister", 1);
        let pocket_uid = pocket.uid;
        loadout.pockets.auto_place(&catalog, pocket).unwrap();
        assert_eq!(
            count_consumables(&loadout, &catalog, ConsumablePick::Oxygen),
            4
        );

        // Pockets: the last one, so it leaves.
        let taken = take_consumable(&mut loadout, &catalog, ConsumablePick::Oxygen).unwrap();
        assert_eq!(taken.uid, pocket_uid);
        assert_eq!(taken.params.oxygen, 90.0);
        assert!(loadout.pockets.is_empty());
        // Then the bag's stack of two, one at a time.
        for left in [1, 0] {
            take_consumable(&mut loadout, &catalog, ConsumablePick::Oxygen).unwrap();
            let in_bag: u16 = loadout
                .back
                .as_ref()
                .unwrap()
                .items()
                .skip(1)
                .map(|i| i.count)
                .sum();
            assert_eq!(in_bag, left);
        }
        // Then the belt.
        assert!(loadout.tool_belt[2].is_some());
        take_consumable(&mut loadout, &catalog, ConsumablePick::Oxygen).unwrap();
        assert!(loadout.tool_belt[2].is_none());
        assert_eq!(
            take_consumable(&mut loadout, &catalog, ConsumablePick::Oxygen),
            None
        );
        assert_eq!(
            count_consumables(&loadout, &catalog, ConsumablePick::Oxygen),
            0
        );
    }

    #[test]
    fn picks_only_matching_consumables() {
        let catalog = catalog();
        let mut uids = ItemUidSource::new(2);
        let mut loadout = Loadout::new();
        // Not consumables: a tool and a material.
        loadout
            .equip_belt(&catalog, 0, item(&catalog, &mut uids, "scanner", 1))
            .unwrap();
        loadout
            .pockets
            .auto_place(&catalog, item(&catalog, &mut uids, "copper_wire", 3))
            .unwrap();
        let before = loadout.clone();
        assert_eq!(
            take_consumable(&mut loadout, &catalog, ConsumablePick::Oxygen),
            None
        );
        assert_eq!(
            take_consumable(&mut loadout, &catalog, ConsumablePick::Health),
            None
        );
        assert_eq!(loadout, before);
        // By uid.
        let canister = item(&catalog, &mut uids, "o2_canister", 1);
        let uid = canister.uid;
        loadout.pockets.auto_place(&catalog, canister).unwrap();
        let taken = take_consumable(&mut loadout, &catalog, ConsumablePick::Item(uid)).unwrap();
        assert_eq!(taken.def.as_str(), "o2_canister");
        assert!(!loadout.contains(uid));
    }

    #[test]
    fn multi_use_consumables_spend_charges() {
        let params = ConsumableParams {
            oxygen: 30.0,
            suit_repair: 0.0,
            health: 0.0,
            charges: 3,
        };
        let catalog = catalog();
        let mut instance = item(&catalog, &mut ItemUidSource::new(3), "o2_canister", 1);
        instance.state.charge = None;
        assert!(!spend_one(&mut instance, &params));
        assert_eq!(instance.state.charge, Some(2.0));
        assert!(!spend_one(&mut instance, &params));
        assert!(spend_one(&mut instance, &params));
    }

    #[test]
    fn oxygen_readout_shows_time_left_at_the_current_rate() {
        let mut oxygen = Oxygen::full(180.0);
        assert_eq!(oxygen_readout(&oxygen, 1.0), "O2  180 s  |  3:00 left");
        assert_eq!(oxygen_readout(&oxygen, 2.0), "O2  180 s  |  1:30 left");
        assert_eq!(oxygen_readout(&oxygen, -10.0), "O2  180 s  |  full");
        oxygen.current = 40.0;
        assert_eq!(oxygen_readout(&oxygen, -10.0), "O2  40 s  |  refilling");
        oxygen.current = 0.0;
        assert_eq!(oxygen_readout(&oxygen, 1.0), "O2  0 s  |  SUFFOCATING");
        assert_eq!(oxygen_warning(OxygenLevel::Normal), None);
        assert!(oxygen_warning(OxygenLevel::Critical).is_some());
    }
}
