//! The tools' behaviors (milestone D5): what the [`cutter`], the [`scanner`] and the
//! [`patch`] kit do when used.
//!
//! `planetes_equipment` owns the hands: the [`Equipped`] slot, the use pipeline (input,
//! the camera ray, charge, depletion) and the hands rule (no tool use while holding a
//! prop). Each tool here is an observer of its [`EquipmentUse`], and pays for a use with
//! [`EquipmentUse::consume`] only when it did something: the cutter only while it hits
//! something it cuts, the patch kit only when it patched.
//!
//! | Tool      | Use (left mouse)                                    | Alt use (right mouse) |
//! |-----------|-----------------------------------------------------|-----------------------|
//! | Cutter    | hold on a live wire, locker or sealed door: cuts it | (nothing)             |
//! | Scanner   | press: a pulse revealing what is near (1 charge)    | (nothing)             |
//! | Patch kit | press on a hull breach: seals it (1 patch)          | patches your suit     |
//!
//! Tools work only while [`RunState::InRun`]: the game plugin gates
//! `planetes_equipment`'s `EquipmentSystems::Use` on it (see `DerelictPlugin`). During the
//! launch countdown ([`RunState::Extracting`]) the player is aboard and leaving, so a tool
//! use there could only spend charge (or, with the cutter, change the station) after the
//! run is as good as banked; the vitals, unlike the tools, keep running then.
//!
//! # Reach
//!
//! The use ray reaches [`TOOL_RANGE`] (4 m, the look reach, so anything whose label shows
//! can be used), and the cutter and patch kit [`LONG_TOOL_RANGE`]: ahoy's capsule is 4 m
//! tall, so its eyes are ~3.5 m up, and a live wire's junction box on the floor (whose
//! sensor the player must stay out of) is more than 3 m away from them.
//!
//! # Dev equip keys
//!
//! Which tool is in the hands is the inventory's job: `Loadout.hands` of the player's
//! [`PlayerLoadout`](crate::loadout::PlayerLoadout) is the single owner, and [`Equipped`]
//! mirrors it (see [`inventory::equip`](crate::inventory::equip)). Dev builds only (the
//! `dev` feature, on by default) also have **F1** (cutter), **F2** (scanner) and **F3**
//! (patch kit), which put a fresh, full-charge catalog instance into `Loadout.hands`, as a
//! [loaner](crate::loadout::loaner) (like the free kit: it works for the run, but is
//! returned to the ship at extraction and can't be sold, so the keys are no free tool or
//! credit source), and **F4**, which puts the hands' tool away (to the belt slot it came
//! from, else the first free one, else the pockets or bag). A tool already in the hands is
//! put away the same way; with no room anywhere it is dropped in front of the player.
//! Nothing writes [`Equipped`] directly: the hands sync mirrors the loadout, so the tool's
//! charge is tracked and it goes home (returned, as a loaner) or is lost with the rest of
//! the loadout. See `dev_equip`.
//!
//! # HUD
//!
//! Under the survival lines: the tool in hand and its charge, and the scan's time left.
//! Over the crosshair, while cutting: what is being cut and a progress bar.
//! [`UseBlocked`] and [`EquipmentDepleted`] become [`HudNotice`]s ("Hands full", "Out of
//! charge", "Patch kit used up").

pub mod cutter;
pub mod patch;
pub mod scanner;

#[cfg(test)]
mod tests;

use std::collections::HashMap;

use bevy::prelude::*;
use planetes_equipment::{
    BlockReason, EquipmentDepleted, EquipmentSettings, Equipped, ToolUseConfig, UseBlocked, UseMode,
};
use planetes_items::ToolKind;

use crate::catalog::Catalog;
use crate::hud::{HudRoot, HudStats};
use crate::run::{HudNotice, RunState};
use crate::ui;
#[cfg(feature = "dev")]
use crate::{
    inventory::equip::HandsOrigin,
    inventory::moves::{MoveError, Taken, put_away_hands},
    inventory::stow::{drop_transform, item_name, spawn_taken},
    loadout::PlayerLoadout,
};

pub use cutter::CutterProgress;
pub use planetes_equipment::EquipmentUse;
pub use scanner::{ScanActive, ScanPulse};

/// Reach (in m) of the scanner (and any tool without its own).
pub const TOOL_RANGE: f32 = 4.0;
/// Reach (in m) of the cutter and patch kit. See "Reach" in the [module docs](self).
pub const LONG_TOOL_RANGE: f32 = 4.5;

/// The game's [`EquipmentSettings`]: the cutter is a hold tool, every tool reaches
/// [`TOOL_RANGE`] and the cutter and patch kit [`LONG_TOOL_RANGE`].
pub fn tool_settings() -> EquipmentSettings {
    EquipmentSettings {
        range: TOOL_RANGE,
        default_mode: UseMode::Press,
        tools: HashMap::from([
            (
                ToolKind::Cutter,
                ToolUseConfig {
                    mode: UseMode::Hold,
                    range: Some(LONG_TOOL_RANGE),
                },
            ),
            (
                ToolKind::PatchKit,
                ToolUseConfig {
                    mode: UseMode::Press,
                    range: Some(LONG_TOOL_RANGE),
                },
            ),
        ]),
    }
}

/// The tools. Needs `planetes_equipment::EquipmentPlugin` (added by the game plugin) and
/// [`hazards`](crate::hazards) for what the cutter and patch kit act on.
pub fn plugin(app: &mut App) {
    app.insert_resource(tool_settings())
        .register_required_components::<Equipped, CutterProgress>()
        .init_resource::<ScanActive>()
        .add_observer(cutter::cut)
        .add_observer(scanner::scan)
        .add_observer(scanner::pulse)
        .add_observer(patch::patch)
        .add_observer(blocked_notice)
        .add_observer(depleted_notice)
        .add_systems(
            PostStartup,
            spawn_tool_hud.after(crate::survival::spawn_survival_hud),
        )
        .add_systems(
            Update,
            (cutter::tick_progress, scanner::tick_scan, update_tool_hud),
        );
    #[cfg(feature = "dev")]
    app.add_systems(
        Update,
        dev_equip_keys
            .before(crate::inventory::equip::sync_equipment)
            // A change after the countdown banked the loadout would be lost: see
            // "Loadout changes and banking" in `run`.
            .after(crate::run::BankRun)
            .run_if(resource_exists::<ButtonInput<KeyCode>>)
            .run_if(|state: Res<State<RunState>>| state.is_playing()),
    );
}

fn blocked_notice(blocked: On<UseBlocked>, mut notice: ResMut<HudNotice>) {
    notice.show(match blocked.reason {
        BlockReason::HandsFull => "Hands full: drop the prop to use your tool",
        BlockReason::NoCharge => "Out of charge",
    });
}

fn depleted_notice(
    depleted: On<EquipmentDepleted>,
    catalog: Catalog,
    mut notice: ResMut<HudNotice>,
) {
    let name = catalog
        .get()
        .def_of(&depleted.item)
        .map_or_else(|| depleted.item.def.to_string(), |def| def.name.clone());
    notice.show(if depleted.removed {
        format!("{name} used up")
    } else {
        format!("{name} is empty")
    });
}

/// Dev builds: the tool F1, F2 and F3 put in the hands (F4 puts the hands' tool away).
#[cfg(feature = "dev")]
pub const DEV_EQUIP_KEYS: [(KeyCode, Option<&str>); 4] = [
    (KeyCode::F1, Some("cutter")),
    (KeyCode::F2, Some("scanner")),
    (KeyCode::F3, Some("patch_kit")),
    (KeyCode::F4, None),
];

/// Dev builds: what an F-key does to `loadout` (see "Dev equip keys" in the
/// [module docs](self)). `tool: Some` puts that (fresh) tool in the hands, after putting
/// the tool that was there away ([`put_away_hands`]: to belt slot `origin`, else the first
/// free belt slot, else the pockets or bag); with no room for it, it is taken out and
/// returned, for the caller to drop. `tool: None` (F4) only puts the hands' tool away, and
/// fails (changing nothing) if there's no room for it.
///
/// `origin` is the [`HandsOrigin`] of the hands' tool; it is `None` afterwards (a dev tool
/// comes from nowhere in particular). On error nothing changed.
#[cfg(feature = "dev")]
pub fn dev_equip(
    loadout: &mut planetes_inventory::Loadout,
    catalog: &planetes_items::ItemCatalog,
    origin: &mut Option<usize>,
    tool: Option<planetes_items::ItemInstance>,
) -> Result<Option<planetes_items::ItemInstance>, MoveError> {
    let mut work = loadout.clone();
    let dropped = match tool {
        None => {
            put_away_hands(&mut work, catalog, *origin)?;
            None
        }
        Some(tool) => {
            let dropped = match put_away_hands(&mut work, catalog, *origin) {
                Ok(()) => None,
                Err(_) => work.take_hands(),
            };
            work.equip_hands(catalog, tool)
                .map_err(|rejected| rejected.error)?;
            dropped
        }
    };
    *loadout = work;
    *origin = None;
    Ok(dropped)
}

/// Dev builds: F1-F3 put a fresh, full-charge cutter, scanner or patch kit in the hands of
/// the run player's loadout, F4 puts the hands' tool away ([`dev_equip`]). The loadout owns
/// the hands; the hands sync mirrors them into [`Equipped`] (see
/// [`inventory::equip`](crate::inventory::equip)). See "Dev equip keys" in the
/// [module docs](self).
#[cfg(feature = "dev")]
fn dev_equip_keys(
    keys: Res<ButtonInput<KeyCode>>,
    catalog: Catalog,
    mut players: Query<
        (
            Entity,
            &mut PlayerLoadout,
            Option<&mut HandsOrigin>,
            Option<&bevy_ahoy::camera::CharacterControllerCamera>,
            Option<&GlobalTransform>,
        ),
        With<crate::run::RunPlayer>,
    >,
    cameras: Query<&GlobalTransform>,
    shapes: Option<Res<planetes_props::PropShapes>>,
    mut uids: Local<Option<planetes_items::ItemUidSource>>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    let Some(&(_, id)) = DEV_EQUIP_KEYS
        .iter()
        .find(|(key, _)| keys.just_pressed(*key))
    else {
        return;
    };
    let catalog = catalog.get();
    let def = match id {
        Some(id) => match catalog.get(id) {
            Some(def) => Some(def),
            None => {
                notice.show(format!("[dev] No \"{id}\" in the item catalog"));
                return;
            }
        },
        None => None,
    };
    let uids = uids.get_or_insert_with(|| planetes_items::ItemUidSource::new(rand::random()));
    for (player, mut loadout, origin, camera, transform) in &mut players {
        let tool = def.map(|def| {
            let uid = loop {
                let uid = uids.next_uid();
                if !loadout.contains(uid) {
                    break uid;
                }
            };
            // A loaner: see "Dev equip keys" in the module docs.
            crate::loadout::loaner(def.instance(uid, 1))
        });
        let mut slot = origin.as_deref().and_then(|origin| origin.0);
        let mut work = loadout.0.clone();
        match dev_equip(&mut work, catalog, &mut slot, tool) {
            Ok(dropped) => {
                loadout.0 = work;
                match origin {
                    Some(mut origin) => {
                        origin.set_if_neq(HandsOrigin(slot));
                    }
                    None => {
                        commands.entity(player).insert(HandsOrigin(slot));
                    }
                }
                notice.show(match def {
                    Some(def) => format!("[dev] Equipped {}", def.name),
                    None => "[dev] Hands empty".to_owned(),
                });
                let Some(dropped) = dropped else {
                    continue;
                };
                let at = camera
                    .and_then(|camera| cameras.get(camera.get()).ok())
                    .or(transform);
                match (shapes.as_deref(), at) {
                    (Some(shapes), Some(at)) => {
                        let name = item_name(catalog, &dropped);
                        spawn_taken(
                            &mut commands,
                            shapes,
                            catalog,
                            Taken::Item(dropped),
                            drop_transform(at),
                        );
                        notice.show(format!("[dev] No room: dropped {name}"));
                    }
                    _ => warn!("[dev] No room for {} and nowhere to drop it", dropped.def),
                }
            }
            Err(error) => notice.show(error.notice()),
        }
    }
}

#[derive(Component)]
struct ToolText;

#[derive(Component)]
struct ScanText;

#[derive(Component)]
struct CutPanel;

#[derive(Component)]
struct CutText;

#[derive(Component)]
struct CutBar;

/// The tool lines under the survival lines, and the cut progress over the crosshair. In
/// [`PostStartup`], after the HUD and the survival lines. Nothing to do headless.
fn spawn_tool_hud(
    stats: Query<Entity, With<HudStats>>,
    roots: Query<Entity, With<HudRoot>>,
    mut commands: Commands,
) {
    for stats in &stats {
        commands.entity(stats).with_children(|stats| {
            stats.spawn((
                ToolText,
                ui::text("", 16.0, ui::TEXT),
                Node {
                    margin: UiRect::top(px(6)),
                    ..default()
                },
            ));
            stats.spawn((ScanText, ui::text("", 16.0, ui::GOOD)));
        });
    }
    for root in &roots {
        commands.entity(root).with_children(|hud| {
            hud.spawn((
                Name::new("Cut Progress"),
                CutPanel,
                Node {
                    position_type: PositionType::Absolute,
                    top: percent(58),
                    left: px(0),
                    right: px(0),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: px(4),
                    display: Display::None,
                    ..default()
                },
                Pickable::IGNORE,
            ))
            .with_children(|panel| {
                panel.spawn((CutText, ui::text("", 16.0, ui::ACCENT)));
                panel
                    .spawn((
                        Node {
                            width: px(200),
                            height: px(8),
                            border: UiRect::all(px(1)),
                            ..default()
                        },
                        BorderColor::all(ui::DIM),
                        BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
                    ))
                    .with_child((
                        CutBar,
                        Node {
                            width: percent(0),
                            height: percent(100),
                            ..default()
                        },
                        BackgroundColor(ui::ACCENT),
                    ));
            });
        });
    }
}

/// The tool line: what is in the hands and its charge.
pub fn tool_readout(catalog: &planetes_items::ItemCatalog, equipped: &Equipped) -> String {
    let Some(item) = equipped.item() else {
        return "HANDS  empty".to_owned();
    };
    let name = catalog
        .def_of(&item.instance)
        .map_or_else(|| item.instance.def.to_string(), |def| def.name.clone());
    let unit = match item.tool.kind {
        ToolKind::Cutter => "fuel",
        ToolKind::Scanner => "pulses",
        ToolKind::PatchKit => "patches",
    };
    format!(
        "HANDS  {name}  {:.0} / {:.0} {unit}",
        item.charge().ceil(),
        item.tool.max_charge
    )
}

fn update_tool_hud(
    catalog: Catalog,
    players: Query<(&Equipped, &CutterProgress), With<crate::run::RunPlayer>>,
    scan: Res<ScanActive>,
    mut texts: ParamSet<(
        Query<&mut Text, With<ToolText>>,
        Query<&mut Text, With<ScanText>>,
        Query<&mut Text, With<CutText>>,
    )>,
    mut panels: Query<&mut Node, (With<CutPanel>, Without<CutBar>)>,
    mut bars: Query<&mut Node, (With<CutBar>, Without<CutPanel>)>,
) {
    let Some((equipped, progress)) = players.iter().next() else {
        return;
    };
    let tool = tool_readout(catalog.get(), equipped);
    for mut text in &mut texts.p0() {
        if text.0 != tool {
            text.0.clone_from(&tool);
        }
    }
    let scan_line = scan
        .remaining()
        .map_or_else(String::new, |secs| format!("SCAN  {secs:.0} s"));
    for mut text in &mut texts.p1() {
        if text.0 != scan_line {
            text.0.clone_from(&scan_line);
        }
    }
    let cutting = progress.cutting();
    let cut_line = cutting.map_or_else(String::new, |kind| {
        format!("{}  {:.0}%", kind.name(), progress.fraction() * 100.0)
    });
    for mut text in &mut texts.p2() {
        if text.0 != cut_line {
            text.0.clone_from(&cut_line);
        }
    }
    let display = if cutting.is_some() {
        Display::Flex
    } else {
        Display::None
    };
    for mut panel in &mut panels {
        if panel.display != display {
            panel.display = display;
        }
    }
    let width = percent(progress.fraction() * 100.0);
    for mut bar in &mut bars {
        if bar.width != width {
            bar.width = width;
        }
    }
}
