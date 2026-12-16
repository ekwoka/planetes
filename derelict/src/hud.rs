//! The in-run HUD, and the death screen.
//!
//! While playing ([`RunState::is_playing`]): health (a bar and a number) at the top left,
//! the launch countdown at the bottom when the ship is leaving, a short notice line
//! ([`HudNotice`]: "Launch cancelled", ...) and a hint for how to get out. Oxygen, air and
//! suit ([`survival`](crate::survival)) and the tool in hand ([`tools`](crate::tools)) add
//! their lines to the [`HudStats`] column; the carried load (mass, a
//! status word and the speed it leaves) is the line under health.
//!
//! The HUD is spawned once and shown or hidden by state, so its nodes don't churn every
//! run; the death screen is spawned when [`RunState::Dead`] is entered and goes with it.

use bevy::prelude::*;
use planetes_vitals::Health;

use crate::inventory::encumbrance::{Encumbrance, EncumbranceSettings, EncumbranceStatus};
use crate::run::{HudNotice, LeaveCountdown, RunPlayer, RunState};
use crate::ui;

const BAR_WIDTH: f32 = 220.0;
const BAR_HEIGHT: f32 = 12.0;
/// Below this fraction of max health, the bar turns red.
const LOW_HEALTH: f32 = 0.3;

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, spawn_hud)
        .add_systems(OnEnter(RunState::Dead), spawn_death_screen)
        .add_systems(
            Update,
            (
                show_hud,
                update_health,
                update_countdown,
                update_notice,
                update_encumbrance,
            ),
        );
}

/// The HUD's root node.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct HudRoot;

/// The column of stat readouts at the top left. Add new stats (O2, suit) as children.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct HudStats;

#[derive(Component)]
struct HealthText;

#[derive(Component)]
struct HealthBar;

#[derive(Component)]
struct CountdownText;

#[derive(Component)]
struct EncumbranceText;

#[derive(Component)]
struct NoticeText;

fn spawn_hud(mut commands: Commands) {
    let hint = if cfg!(feature = "dev") {
        "[G] stow  |  [Tab] inventory  |  Drop loot in the CARGO HOLD  |  [F] at the console to leave  \
         |  [C] O2 canister  |  [K] debug kill"
    } else {
        "[G] stow  |  [Tab] inventory  |  Drop loot in the CARGO HOLD  |  [F] at the console to leave  |  [C] O2 canister"
    };
    commands
        .spawn((
            Name::new("HUD"),
            HudRoot,
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                justify_content: JustifyContent::SpaceBetween,
                padding: UiRect::all(px(18)),
                display: Display::None,
                ..default()
            },
            Pickable::IGNORE,
        ))
        .with_children(|hud| {
            hud.spawn((
                HudStats,
                Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: px(4),
                    ..default()
                },
            ))
            .with_children(|stats| {
                stats.spawn((HealthText, ui::text("HEALTH", 16.0, ui::TEXT)));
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
                        HealthBar,
                        Node {
                            width: percent(100),
                            height: percent(100),
                            ..default()
                        },
                        BackgroundColor(ui::GOOD),
                    ));
                stats.spawn((EncumbranceText, ui::text("", 16.0, ui::TEXT)));
            });
            hud.spawn(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(6),
                ..default()
            })
            .with_children(|bottom| {
                bottom.spawn((NoticeText, ui::text("", 20.0, ui::ACCENT)));
                bottom.spawn((CountdownText, ui::text("", 30.0, ui::GOOD)));
                bottom.spawn(ui::text(hint, 14.0, ui::DIM));
            });
        });
}

/// Shows the HUD while playing. Switches its `Display` rather than its `Visibility`, which
/// stays free for others (`planetes_capture` hides root UI nodes for `hide_ui` shots).
fn show_hud(state: Res<State<RunState>>, mut huds: Query<&mut Node, With<HudRoot>>) {
    let display = if state.is_playing() {
        Display::Flex
    } else {
        Display::None
    };
    for mut hud in &mut huds {
        if hud.display != display {
            hud.display = display;
        }
    }
}

fn update_health(
    players: Query<&Health, With<RunPlayer>>,
    mut texts: Query<&mut Text, With<HealthText>>,
    mut bars: Query<(&mut Node, &mut BackgroundColor), With<HealthBar>>,
) {
    let Some(health) = players.iter().next() else {
        return;
    };
    let fraction = if health.max > 0.0 {
        (health.current / health.max).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let value = format!("HEALTH  {:.0} / {:.0}", health.current.ceil(), health.max);
    for mut text in &mut texts {
        if text.0 != value {
            text.0 = value.clone();
        }
    }
    for (mut node, mut color) in &mut bars {
        let width = percent(fraction * 100.0);
        if node.width != width {
            node.width = width;
        }
        let tint = if fraction < LOW_HEALTH {
            ui::BAD
        } else {
            ui::GOOD
        };
        color.set_if_neq(BackgroundColor(tint));
    }
}

fn update_countdown(
    countdown: Option<Res<LeaveCountdown>>,
    mut texts: Query<&mut Text, With<CountdownText>>,
) {
    let value = countdown.map_or_else(String::new, |countdown| {
        format!(
            "LAUNCHING IN {:.1} s  |  stay aboard  |  [F] cancel",
            countdown.remaining()
        )
    });
    for mut text in &mut texts {
        if text.0 != value {
            text.0 = value.clone();
        }
    }
}

fn update_notice(notice: Res<HudNotice>, mut texts: Query<&mut Text, With<NoticeText>>) {
    let value = notice.current().unwrap_or_default();
    for mut text in &mut texts {
        if text.0 != value {
            text.0 = value.to_owned();
        }
    }
}

fn spawn_death_screen(mut commands: Commands) {
    commands
        .spawn((
            DespawnOnExit(RunState::Dead),
            ui::screen("Death Screen", Color::srgba(0.35, 0.0, 0.0, 0.55)),
        ))
        .with_children(|screen| {
            screen.spawn(ui::text("SIGNAL LOST", 56.0, ui::BAD));
            screen.spawn(ui::text(
                "Everything you carried stays here.",
                18.0,
                ui::TEXT,
            ));
        });
}

/// The carried mass and how it slows the player (see [`inventory::encumbrance`]).
///
/// [`inventory::encumbrance`]: crate::inventory::encumbrance
fn update_encumbrance(
    settings: Res<EncumbranceSettings>,
    players: Query<&Encumbrance, With<RunPlayer>>,
    mut texts: Query<(&mut Text, &mut TextColor), With<EncumbranceText>>,
) {
    let Some(encumbrance) = players.iter().next() else {
        return;
    };
    let status = settings.status(encumbrance.mass);
    let value = format!(
        "LOAD  {}  {}  ({:.0}% speed)",
        ui::kg(encumbrance.mass),
        status.word(),
        encumbrance.factor * 100.0
    );
    let color = match status {
        EncumbranceStatus::Light => ui::TEXT,
        EncumbranceStatus::Burdened => ui::ACCENT,
        EncumbranceStatus::Heavy | EncumbranceStatus::Overloaded => ui::BAD,
    };
    for (mut text, mut text_color) in &mut texts {
        if text.0 != value {
            text.0.clone_from(&value);
        }
        text_color.set_if_neq(TextColor(color));
    }
}
