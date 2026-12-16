//! Shared game UI for Planetes: one place for how the game's UI looks and behaves.
//!
//! Gameplay code builds its UI from these pieces rather than from raw `bevy_ui` nodes and
//! colors, so a style change lands everywhere at once:
//! - [`theme`]: the palette, font sizes and stacking order;
//! - [`widgets`]: BSN scenes for screens, panels, sections, rows, text, buttons and tabs,
//!   included with `@ui::button(..)` in a `bsn!` and patched in place;
//! - [`interaction`]: hover tints and click handlers for those widgets;
//! - [`fit`]: [`FitToWindow`], which shrinks a menu that doesn't fit the window;
//! - [`meter`]: bars (health, oxygen, progress) driven by a [`Meter`] value;
//! - [`labels`]: [`FloatingLabel`]s anchored to things in the world;
//! - [`prompt`]: the on-screen [`InteractPrompt`] (`Leave station [F]`);
//! - [`format`]: shared number formats (`12.3 kg`, `1:05`).
//!
//! The common items are re-exported at the root, so `use planetes_ui as ui;` reads as
//! `@ui::text(..)`, `ui::ACCENT`, `@ui::button(..) on(..)`.
//!
//! Add [`UiPlugin`] once (`planetes_props::plugin` adds it if it's missing). World-anchored
//! UI (labels) is projected through the camera marked [`UICamera`].

use bevy::prelude::*;

pub mod fit;
pub mod format;
pub mod interaction;
pub mod labels;
pub mod meter;
pub mod prompt;
pub mod theme;
pub mod widgets;

pub use fit::{FitSystems, FitToWindow};
pub use format::{clock, kg};
pub use interaction::{HoverTint, write_on_click};
pub use labels::{FloatingLabel, FloatingLabelSystems, LabelOffset, LabelShown};
pub use meter::{Meter, MeterSystems, meter};
pub use prompt::{InteractPrompt, InteractPromptSystems, PromptFocus};
pub use theme::*;
pub use widgets::*;

/// Identifies the camera that world-anchored UI (the [floating labels](labels), the
/// [interaction prompt](prompt)) is drawn through. `planetes_props::player_rig` puts it on
/// the player's camera.
#[derive(Component, Default, Clone)]
pub struct UICamera;

/// The shared UI's systems and behaviors: labels, the prompt, meters, hover tints.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            labels::plugin,
            fit::plugin,
            prompt::plugin,
            meter::plugin,
            interaction::plugin,
        ));
    }
}
