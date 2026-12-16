//! Shared gray-box UI pieces for the hub, results, HUD and death screens: colors, text,
//! full-screen panels and buttons, in plain `bevy_ui`.
//!
//! Plain nodes rather than `bevy_ui_html`: these screens are mostly lists built from data
//! at runtime (stash contents, run reports), which is a loop over `spawn` either way, and
//! the macro's templates would add nothing but indirection. The full stash grid UI (D2)
//! may well want it.

use bevy::prelude::*;

/// Background of full-screen panels (hub, results): opaque space. The world keeps running
/// behind them (see the hub's docs) and would only distract.
pub const PANEL_BACKGROUND: Color = Color::srgb(0.008, 0.010, 0.022);
/// Background of a section box inside a panel.
pub const SECTION_BACKGROUND: Color = Color::srgba(1.0, 1.0, 1.0, 0.04);
/// Body text.
pub const TEXT: Color = Color::srgb(0.86, 0.89, 0.93);
/// Secondary text.
pub const DIM: Color = Color::srgb(0.52, 0.56, 0.62);
/// Good news: extraction, banked items, the hold.
pub const GOOD: Color = Color::srgb(0.35, 0.95, 0.55);
/// Bad news: death, lost items, low health.
pub const BAD: Color = Color::srgb(1.0, 0.35, 0.30);
/// Highlights: values, the countdown.
pub const ACCENT: Color = Color::srgb(1.0, 0.72, 0.25);

const BUTTON_IDLE: Color = Color::srgb(0.12, 0.30, 0.20);
const BUTTON_HOVER: Color = Color::srgb(0.18, 0.45, 0.28);
const BUTTON_BORDER: Color = Color::srgb(0.35, 0.95, 0.55);

/// Stacks above the world-anchored floating labels.
pub const SCREEN_Z: i32 = 100;

/// A text node.
pub fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (
        Text::new(value),
        TextFont::from_font_size(size),
        TextColor(color),
    )
}

/// A full-screen panel, its contents in a centered column.
pub fn screen(name: &'static str, background: Color) -> impl Bundle {
    (
        Name::new(name),
        Node {
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: px(14),
            padding: UiRect::all(px(32)),
            ..default()
        },
        BackgroundColor(background),
        GlobalZIndex(SCREEN_Z),
    )
}

/// A boxed column for a section of a panel.
pub fn section(min_width: f32) -> impl Bundle {
    (
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(4),
            padding: UiRect::all(px(14)),
            min_width: px(min_width),
            ..default()
        },
        BackgroundColor(SECTION_BACKGROUND),
    )
}

/// A row with its children spread to both ends: a name and a value.
pub fn row() -> impl Bundle {
    Node {
        flex_direction: FlexDirection::Row,
        justify_content: JustifyContent::SpaceBetween,
        column_gap: px(24),
        ..default()
    }
}

/// A button with `label`. Add a `PointerClick` observer for what it does; it lights up
/// on hover by itself.
pub fn spawn_button<'a>(parent: &'a mut ChildSpawnerCommands, label: &str) -> EntityCommands<'a> {
    let mut button = parent.spawn((
        Name::new(format!("Button: {label}")),
        Node {
            padding: UiRect::axes(px(28), px(10)),
            border: UiRect::all(px(2)),
            margin: UiRect::top(px(10)),
            ..default()
        },
        BorderColor::all(BUTTON_BORDER),
        BackgroundColor(BUTTON_IDLE),
        children![text(label.to_owned(), 22.0, TEXT)],
    ));
    button
        .observe(
            |over: On<PointerOver>, mut colors: Query<&mut BackgroundColor>| {
                if let Ok(mut color) = colors.get_mut(over.entity) {
                    color.0 = BUTTON_HOVER;
                }
            },
        )
        .observe(
            |out: On<PointerOut>, mut colors: Query<&mut BackgroundColor>| {
                if let Ok(mut color) = colors.get_mut(out.entity) {
                    color.0 = BUTTON_IDLE;
                }
            },
        );
    button
}

/// `mass` (kg) as `12.3 kg`, never `-0.0 kg`: an empty loadout's mass is an empty
/// float sum, which is negative zero, and anything under zero (rounding) shows as 0.
pub fn kg(mass: f32) -> String {
    // `+ 0.0` turns -0.0 into 0.0; `max` clamps the rest (and NaN) to 0.
    format!("{:.1} kg", (mass + 0.0).max(0.0))
}

/// `secs` as `m:ss`.
pub fn clock(secs: f32) -> String {
    let secs = secs.max(0.0).round() as u64;
    format!("{}:{:02}", secs / 60, secs % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kg_never_shows_negative_zero() {
        assert_eq!(kg(-0.0), "0.0 kg");
        assert_eq!(kg(std::iter::empty::<f32>().sum()), "0.0 kg");
        assert_eq!(kg(-0.01), "0.0 kg");
        assert_eq!(kg(12.34), "12.3 kg");
    }

    #[test]
    fn clock_formats_minutes_and_seconds() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(65.4), "1:05");
        assert_eq!(clock(-3.0), "0:00");
    }
}
