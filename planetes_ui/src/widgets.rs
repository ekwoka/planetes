//! Bundles for the building blocks of the game's screens.
//!
//! Each widget is a function returning a bundle: spawn it, add a marker or children.
//! Layout-only containers ([`row`], [`column`], [`cluster`]) and the `*_node()` functions
//! return a [`Node`], to spread into one that changes a field or two:
//! `ui::card(Node { margin: .., ..ui::card_node() })`.
//!
//! Text is never pickable: it would take the pointer from the button or line under it
//! (and hovering it would un-hover that).

use bevy::prelude::*;

use crate::interaction::HoverTint;
use crate::theme::{self, font, z};

// Text.

/// A text node: `value` in `size` (see [`font`]) and `color`.
pub fn text(value: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (
        Text::new(value),
        TextFont::from_font_size(size),
        TextColor(color),
        Pickable::IGNORE,
    )
}

/// Sets `text` to `value` if it differs, so change detection only fires on a change.
pub fn set_text(text: &mut Text, value: &str) {
    if text.0 != value {
        value.clone_into(&mut text.0);
    }
}

/// A node `top` px below the previous sibling, to put with a widget that has no
/// [`Node`] of its own (text): `(ui::text(..), ui::gap_above(8.0))`.
pub fn gap_above(top: f32) -> Node {
    Node {
        margin: UiRect::top(px(top)),
        ..default()
    }
}

// Screens and overlays.

/// A full-screen panel, its contents in a centered column, over everything in-world.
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
        GlobalZIndex(z::SCREEN),
    )
}

/// A modal: a [`screen`] dimming the world behind a [`modal_panel`].
pub fn modal_backdrop(name: &'static str) -> impl Bundle {
    (
        Name::new(name),
        Node {
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            row_gap: px(10),
            ..default()
        },
        BackgroundColor(theme::SCRIM),
        GlobalZIndex(z::SCREEN),
    )
}

/// The bordered panel of a modal.
pub fn modal_panel() -> impl Bundle {
    (
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(10),
            padding: UiRect::all(px(20)),
            border: UiRect::all(px(1)),
            ..default()
        },
        BackgroundColor(theme::MODAL_BACKGROUND),
        BorderColor::all(theme::MODAL_BORDER),
    )
}

/// The in-play HUD's root: the whole screen, its children spread from top to bottom,
/// letting the pointer through.
pub fn hud_overlay(name: &'static str) -> impl Bundle {
    (
        Name::new(name),
        Node {
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            padding: UiRect::all(px(18)),
            ..default()
        },
        GlobalZIndex(z::HUD),
        Pickable::IGNORE,
    )
}

/// A centered column across the screen, `top` from its top: HUD callouts over the
/// crosshair (the O2 warning, cut progress). Lets the pointer through.
pub fn banner(name: &'static str, top: Val) -> impl Bundle {
    (
        Name::new(name),
        Node {
            position_type: PositionType::Absolute,
            top,
            left: px(0),
            right: px(0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: px(4),
            ..default()
        },
        Pickable::IGNORE,
    )
}

/// A dark rounded pill, for text floating over the world.
pub fn pill_node() -> Node {
    Node {
        padding: UiRect::axes(px(10), px(4)),
        border_radius: BorderRadius::all(px(8)),
        ..default()
    }
}

// Containers.

/// A section box's layout: a padded column.
pub fn section_node() -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(4),
        padding: UiRect::all(px(14)),
        ..default()
    }
}

/// A section box `min_width` px wide or more, for a part of a panel.
pub fn section(min_width: f32) -> impl Bundle {
    surface(
        Node {
            min_width: px(min_width),
            ..section_node()
        },
        theme::SECTION_BACKGROUND,
    )
}

/// A card's layout: a row with its ends apart, a little padding and space above.
pub fn card_node() -> Node {
    Node {
        margin: UiRect::top(px(4)),
        padding: UiRect::axes(px(6), px(3)),
        ..row()
    }
}

/// A card: one line item (an offer, a quote line) in a section, laid out by `node`.
pub fn card(node: Node) -> impl Bundle {
    surface(node, theme::CARD_BACKGROUND)
}

/// `node` filled with `color`.
pub fn surface(node: Node, color: Color) -> impl Bundle {
    (node, BackgroundColor(color))
}

/// A row with its children spread to both ends: a name and a value.
pub fn row() -> Node {
    Node {
        flex_direction: FlexDirection::Row,
        justify_content: JustifyContent::SpaceBetween,
        column_gap: px(24),
        ..default()
    }
}

/// Children side by side, `gap` px apart, centered vertically: a value and its button.
pub fn cluster(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Row,
        column_gap: px(gap),
        align_items: AlignItems::Center,
        ..default()
    }
}

/// Children stacked, `gap` px apart.
pub fn column(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(gap),
        ..default()
    }
}

/// An outline over the whole of its parent (which must be a node), with a `fill`: marks a
/// selected thing. Its children sit at the bottom left.
pub fn outline_overlay(fill: Color, border: Color) -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            top: px(0),
            width: percent(100),
            height: percent(100),
            border: UiRect::all(px(2)),
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::FlexEnd,
            ..default()
        },
        BackgroundColor(fill),
        BorderColor::all(border),
        Pickable::IGNORE,
    )
}

/// A box that follows the pointer while dragging: hidden (`Display::None`) until the
/// caller positions and shows it, with one text child for what is dragged.
pub fn drag_ghost(name: &'static str) -> impl Bundle {
    (
        Name::new(name),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            border: UiRect::all(px(2)),
            padding: UiRect::all(px(3)),
            ..default()
        },
        BackgroundColor(theme::DRAG_FILL),
        BorderColor::all(theme::ACCENT),
        GlobalZIndex(z::DRAG),
        Pickable::IGNORE,
        children![text("", font::SMALL, theme::TEXT)],
    )
}

// Controls. Each lights up on hover by itself (`HoverTint`); observe `PointerClick` on it
// (or use `write_on_click`) for what it does.

/// A primary button: a screen's main action (DEPLOY, CONTINUE, SELL).
pub fn button(label: impl Into<String>) -> impl Bundle {
    let label = label.into();
    (
        Name::new(format!("Button: {label}")),
        Node {
            padding: UiRect::axes(px(28), px(10)),
            border: UiRect::all(px(2)),
            margin: UiRect::top(px(10)),
            ..default()
        },
        BorderColor::all(theme::BUTTON_BORDER),
        HoverTint::new(theme::BUTTON_IDLE, theme::BUTTON_HOVER),
        children![text(label, font::BUTTON, theme::TEXT)],
    )
}

/// A small inline text button (`+`, `clear`, `BUY`), its label in `color`.
pub fn small_button(label: impl Into<String>, color: Color) -> impl Bundle {
    let label = label.into();
    (
        Name::new(format!("Button: {label}")),
        Node {
            padding: UiRect::axes(px(6), px(1)),
            ..default()
        },
        HoverTint::new(theme::SMALL_BUTTON_IDLE, theme::SMALL_BUTTON_HOVER),
        children![text(label, font::SMALL, color)],
    )
}

/// A tab of a tab row ([`cluster`]): underlined while `active`, lit on hover while not.
pub fn tab(label: impl Into<String>, active: bool) -> impl Bundle {
    let label = label.into();
    let (tint, underline, color) = if active {
        (
            HoverTint::new(theme::TAB_ACTIVE, theme::TAB_ACTIVE),
            theme::GOOD,
            theme::TEXT,
        )
    } else {
        (
            HoverTint::new(theme::TAB_IDLE, theme::SMALL_BUTTON_HOVER),
            Color::NONE,
            theme::DIM,
        )
    };
    (
        Name::new(format!("Tab: {label}")),
        Node {
            padding: UiRect::axes(px(14), px(4)),
            border: UiRect::bottom(px(2)),
            ..default()
        },
        BorderColor::all(underline),
        tint,
        children![text(label, font::BODY, color)],
    )
}
