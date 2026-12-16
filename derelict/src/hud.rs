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
use planetes_ui as ui;

/// Size (in px) of the HUD's meters (health, O2).
pub const BAR_SIZE: Vec2 = Vec2::new(220.0, 12.0);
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

#[derive(Component, Default, Clone)]
struct HealthText;

#[derive(Component, Default, Clone)]
struct HealthBar;

#[derive(Component, Default, Clone)]
struct CountdownText;

#[derive(Component, Default, Clone)]
struct EncumbranceText;

#[derive(Component, Default, Clone)]
struct NoticeText;

fn spawn_hud(mut commands: Commands) {
    let hint = if cfg!(feature = "dev") {
        "[G] stow  |  [Tab] inventory  |  Drop loot in the CARGO HOLD  |  [F] at the console to leave  \
         |  [C] O2 canister  |  [K] debug kill"
    } else {
        "[G] stow  |  [Tab] inventory  |  Drop loot in the CARGO HOLD  |  [F] at the console to leave  |  [C] O2 canister"
    };
    commands.spawn_scene(bsn! {
        HudRoot
        @ui::hud_overlay("HUD")
        // Hidden until playing (see `show_hud`).
        Node { display: Display::None }
        Children [
            HudStats
            @ui::column(4.0)
            Children [
                HealthText
                @ui::text("HEALTH", ui::font::BODY, ui::TEXT)
                --
                HealthBar
                @ui::meter(BAR_SIZE, ui::Meter::new(1.0, ui::GOOD))
                --
                EncumbranceText
                @ui::text("", ui::font::BODY, ui::TEXT)
            ]
            --
            @ui::column(6.0)
            Node { align_items: AlignItems::Center }
            Children [
                NoticeText
                @ui::text("", ui::font::HEADING, ui::ACCENT)
                --
                CountdownText
                @ui::text("", ui::font::CALLOUT, ui::GOOD)
                --
                @ui::text(hint, ui::font::LIST, ui::DIM)
            ]
        ]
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
    mut bars: Query<&mut ui::Meter, With<HealthBar>>,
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
        ui::set_text(&mut text, &value);
    }
    let tint = if fraction < LOW_HEALTH {
        ui::BAD
    } else {
        ui::GOOD
    };
    for mut bar in &mut bars {
        bar.set_if_neq(ui::Meter::new(fraction, tint));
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
        ui::set_text(&mut text, &value);
    }
}

fn update_notice(notice: Res<HudNotice>, mut texts: Query<&mut Text, With<NoticeText>>) {
    let value = notice.current().unwrap_or_default();
    for mut text in &mut texts {
        ui::set_text(&mut text, value);
    }
}

fn spawn_death_screen(mut commands: Commands) {
    commands.spawn_scene(bsn! {
        DespawnOnExit::<RunState>(RunState::Dead)
        @ui::screen("Death Screen", Color::srgba(0.35, 0.0, 0.0, 0.55))
        Children [
            @ui::screen_content()
            Children [
                @ui::text("SIGNAL LOST", ui::font::HEADLINE, ui::BAD)
                --
                @ui::text("Everything you carried stays here.", ui::font::EMPHASIS, ui::TEXT)
            ]
        ]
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
        ui::set_text(&mut text, &value);
        text_color.set_if_neq(TextColor(color));
    }
}
