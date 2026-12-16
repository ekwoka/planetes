//! The palette, font sizes and stacking order of the game's UI.
//!
//! Gray-box styling: dark translucent panels, light text, and four meaning colors
//! ([`GOOD`], [`BAD`], [`ACCENT`], [`DIM`]) used the same way everywhere.

use bevy::prelude::*;

// Text.

/// Body text.
pub const TEXT: Color = Color::srgb(0.86, 0.89, 0.93);
/// Secondary text: hints, captions, idle tabs.
pub const DIM: Color = Color::srgb(0.52, 0.56, 0.62);
/// Good news: extraction, banked items, the hold, an active tab.
pub const GOOD: Color = Color::srgb(0.35, 0.95, 0.55);
/// Bad news: death, lost items, low health.
pub const BAD: Color = Color::srgb(1.0, 0.35, 0.30);
/// Highlights: values, prices, the countdown, selection.
pub const ACCENT: Color = Color::srgb(1.0, 0.72, 0.25);

// Surfaces.

/// Full-screen panels (hub, results): opaque space. The world keeps running behind them
/// and would only distract.
pub const PANEL_BACKGROUND: Color = Color::srgb(0.008, 0.010, 0.022);
/// A section box inside a panel.
pub const SECTION_BACKGROUND: Color = Color::srgba(1.0, 1.0, 1.0, 0.04);
/// A card (one line item: a vendor offer, a quote line) inside a section.
pub const CARD_BACKGROUND: Color = Color::srgba(1.0, 1.0, 1.0, 0.03);
/// The dimmed world behind a modal panel (the inventory).
pub const SCRIM: Color = Color::srgba(0.0, 0.01, 0.03, 0.6);
/// A modal panel over the [`SCRIM`].
pub const MODAL_BACKGROUND: Color = Color::srgba(0.008, 0.010, 0.022, 0.92);
/// A modal panel's border.
pub const MODAL_BORDER: Color = Color::srgba(0.52, 0.56, 0.62, 0.4);
/// Sunken wells: a meter's trough, inventory grids and slots.
pub const INSET_BACKGROUND: Color = Color::srgba(0.0, 0.0, 0.0, 0.55);
/// The lines between an inventory grid's cells.
pub const GRID_LINE: Color = Color::srgba(1.0, 1.0, 1.0, 0.07);
/// The outline of an equipment slot.
pub const SLOT_BORDER: Color = Color::srgba(1.0, 1.0, 1.0, 0.25);
/// Pills floating over the world: labels, the interaction prompt.
pub const PILL_BACKGROUND: Color = Color::srgba(0.05, 0.05, 0.08, 0.7);
/// Text on a pill.
pub const PILL_TEXT: Color = Color::srgba(0.95, 0.95, 0.95, 1.0);
/// A selected thing's fill (an item block picked to sell).
pub const SELECTED_FILL: Color = Color::srgba(1.0, 0.72, 0.25, 0.28);
/// A selected line's fill (a bulk line picked to sell).
pub const SELECTED_LINE: Color = Color::srgba(1.0, 0.72, 0.25, 0.16);
/// Something being dragged: a pale glass box, outlined in [`ACCENT`].
pub const DRAG_FILL: Color = Color::srgba(1.0, 1.0, 1.0, 0.18);

// Controls.

/// A primary [`button`](crate::button) at rest, hovered, and its border.
pub const BUTTON_IDLE: Color = Color::srgb(0.12, 0.30, 0.20);
pub const BUTTON_HOVER: Color = Color::srgb(0.18, 0.45, 0.28);
pub const BUTTON_BORDER: Color = GOOD;
/// A [`small_button`](crate::small_button) at rest and hovered.
pub const SMALL_BUTTON_IDLE: Color = Color::srgba(1.0, 1.0, 1.0, 0.10);
pub const SMALL_BUTTON_HOVER: Color = Color::srgba(1.0, 1.0, 1.0, 0.22);
/// A [`tab`](crate::tab) at rest and the active one.
pub const TAB_IDLE: Color = Color::srgba(1.0, 1.0, 1.0, 0.06);
pub const TAB_ACTIVE: Color = BUTTON_IDLE;

/// Font sizes, smallest to largest.
pub mod font {
    /// Tiny marks on item blocks.
    pub const TINY: f32 = 10.0;
    /// Captions over slots and grids, footnotes.
    pub const CAPTION: f32 = 12.0;
    /// Hints and help lines.
    pub const SMALL: f32 = 13.0;
    /// Dense list lines.
    pub const LIST: f32 = 14.0;
    /// HUD readouts and body text.
    pub const BODY: f32 = 16.0;
    /// Section titles, totals, the interaction prompt.
    pub const EMPHASIS: f32 = 18.0;
    /// Notices, list headings.
    pub const HEADING: f32 = 20.0;
    /// Button labels.
    pub const BUTTON: f32 = 22.0;
    /// Modal panel titles.
    pub const TITLE: f32 = 26.0;
    /// Big HUD callouts: the launch countdown, the O2 warning.
    pub const CALLOUT: f32 = 32.0;
    /// Screen titles.
    pub const DISPLAY: f32 = 40.0;
    /// Outcome headlines: EXTRACTED, SIGNAL LOST.
    pub const HEADLINE: f32 = 54.0;
}

/// Stacking order ([`GlobalZIndex`]) of the UI layers, bottom to top.
pub mod z {
    /// The in-run HUD and floating labels.
    pub const HUD: i32 = 0;
    /// The interaction prompt, over the HUD.
    pub const PROMPT: i32 = 10;
    /// Full-screen panels and modals.
    pub const SCREEN: i32 = 100;
    /// Things dragged across a screen.
    pub const DRAG: i32 = 150;
}
