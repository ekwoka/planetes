//! Scenes for the building blocks of the game's screens.
//!
//! Each widget is a function returning a [`Scene`]: include it in a [`bsn!`] with `@`,
//! then patch it and give it children. A patch changes only the fields it names, so a
//! widget's layout is tweaked in place:
//!
//! ```ignore
//! commands.spawn_scene(bsn! {
//!     @ui::card()
//!     Node { margin: {UiRect::top(px(8))} }
//!     Children [
//!         @ui::text("Copper Wire", ui::font::LIST, ui::TEXT)
//!         --
//!         @ui::small_button("+", ui::GOOD)
//!         on(ui::write_on_click(Action::Add))
//!     ]
//! });
//! ```
//!
//! Text is never pickable: it would take the pointer from the button or line under it
//! (and hovering it would un-hover that).

use bevy::prelude::*;

use crate::fit::FitToWindow;
use crate::interaction::HoverTint;
use crate::theme::{self, font, z};

// Text.

/// A text node: `value` in `size` (see [`font`]) and `color`.
pub fn text(value: impl Into<String>, size: f32, color: Color) -> impl Scene {
    let text = Text::new(value);
    bsn! {
        text
        TextFont { font_size: FontSize::Px(size) }
        TextColor(color)
        ~{Pickable::IGNORE}
    }
}

/// Sets `text` to `value` if it differs, so change detection only fires on a change.
pub fn set_text(text: &mut Text, value: &str) {
    if text.0 != value {
        value.clone_into(&mut text.0);
    }
}

// Screens and overlays.

/// A full-screen panel over everything in-world. Give it one [`screen_content`] child for
/// its contents, which keeps them inside the window.
pub fn screen(name: &'static str, background: Color) -> impl Scene {
    bsn! {
        Name(name)
        Node {
            width: {percent(100)},
            height: {percent(100)},
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            padding: {UiRect::all(px(32))},
        }
        BackgroundColor(background)
        GlobalZIndex({z::SCREEN})
    }
}

/// A [`screen`]'s (or [`modal_backdrop`]'s) contents: a centered column, scaled down to fit
/// the window ([`FitToWindow`]).
pub fn screen_content() -> impl Scene {
    bsn! {
        Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: {px(14)},
            flex_shrink: 0.0,
        }
        FitToWindow
    }
}

/// A modal: a [`screen`] dimming the world behind it. Like a screen's, its contents go in
/// one [`screen_content`] (a [`modal_panel`] and anything under it), which keeps them
/// inside the window.
pub fn modal_backdrop(name: &'static str) -> impl Scene {
    bsn! {
        @screen(name, theme::SCRIM)
        Node { padding: {UiRect::axes(px(24), px(32))} }
    }
}

/// The bordered panel of a modal.
pub fn modal_panel() -> impl Scene {
    bsn! {
        @column(10.0)
        Node {
            padding: {UiRect::all(px(20))},
            border: {UiRect::all(px(1))},
        }
        BackgroundColor({theme::MODAL_BACKGROUND})
        ~{BorderColor::all(theme::MODAL_BORDER)}
    }
}

/// The in-play HUD's root: the whole screen, its children spread from top to bottom,
/// letting the pointer through.
pub fn hud_overlay(name: &'static str) -> impl Scene {
    bsn! {
        Name(name)
        Node {
            width: {percent(100)},
            height: {percent(100)},
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            padding: {UiRect::all(px(18))},
        }
        GlobalZIndex({z::HUD})
        ~{Pickable::IGNORE}
    }
}

/// A centered column across the screen, `top` from its top: HUD callouts over the
/// crosshair (the O2 warning, cut progress). Lets the pointer through.
pub fn banner(name: &'static str, top: Val) -> impl Scene {
    bsn! {
        Name(name)
        Node {
            position_type: PositionType::Absolute,
            top: top,
            left: {px(0)},
            right: {px(0)},
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            row_gap: {px(4)},
        }
        ~{Pickable::IGNORE}
    }
}

/// A dark rounded pill, for text floating over the world.
pub fn pill() -> impl Scene {
    bsn! {
        Node {
            padding: {UiRect::axes(px(10), px(4))},
            border_radius: {BorderRadius::all(px(8))},
        }
        BackgroundColor({theme::PILL_BACKGROUND})
    }
}

// Containers.

/// Children stacked, `gap` px apart.
pub fn column(gap: f32) -> impl Scene {
    bsn! {
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: {px(gap)},
        }
    }
}

/// Children side by side, `gap` px apart, centered vertically: a value and its button.
pub fn cluster(gap: f32) -> impl Scene {
    bsn! {
        Node {
            flex_direction: FlexDirection::Row,
            column_gap: {px(gap)},
            align_items: AlignItems::Center,
        }
    }
}

/// A row with its children spread to both ends: a name and a value.
pub fn row() -> impl Scene {
    bsn! {
        Node {
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            column_gap: {px(24)},
        }
    }
}

/// A section box: a padded column for a part of a panel. Patch its `Node` for a size.
pub fn section() -> impl Scene {
    bsn! {
        @column(4.0)
        Node { padding: {UiRect::all(px(14))} }
        BackgroundColor({theme::SECTION_BACKGROUND})
    }
}

/// A card: one line item (an offer, a quote line) in a section, a [`row`] with a little
/// padding and space above.
pub fn card() -> impl Scene {
    bsn! {
        @row()
        Node {
            margin: {UiRect::top(px(4))},
            padding: {UiRect::axes(px(6), px(3))},
        }
        BackgroundColor({theme::CARD_BACKGROUND})
    }
}

/// An outline over the whole of its parent (which must be a node), with a `fill`: marks a
/// selected thing. Its children sit at the bottom left.
pub fn outline_overlay(fill: Color, border: Color) -> impl Scene {
    bsn! {
        Node {
            position_type: PositionType::Absolute,
            left: {px(0)},
            top: {px(0)},
            width: {percent(100)},
            height: {percent(100)},
            border: {UiRect::all(px(2))},
            justify_content: JustifyContent::FlexStart,
            align_items: AlignItems::FlexEnd,
        }
        BackgroundColor(fill)
        ~{BorderColor::all(border)}
        ~{Pickable::IGNORE}
    }
}

/// A box that follows the pointer while dragging: hidden (`Display::None`) until the
/// caller positions and shows it, with one text child for what is dragged.
pub fn drag_ghost(name: &'static str) -> impl Scene {
    bsn! {
        Name(name)
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            border: {UiRect::all(px(2))},
            padding: {UiRect::all(px(3))},
        }
        BackgroundColor({theme::DRAG_FILL})
        ~{BorderColor::all(theme::ACCENT)}
        GlobalZIndex({z::DRAG})
        ~{Pickable::IGNORE}
        Children [ @text("", font::SMALL, theme::TEXT) ]
    }
}

// Controls. Each lights up on hover by itself (`HoverTint`); add `on(...)` for what a
// click does (or `on(write_on_click(..))`).

/// A primary button: a screen's main action (DEPLOY, CONTINUE, SELL).
pub fn button(label: impl Into<String>) -> impl Scene {
    let label = label.into();
    let name = Name::new(format!("Button: {label}"));
    bsn! {
        name
        Node {
            padding: {UiRect::axes(px(28), px(10))},
            border: {UiRect::all(px(2))},
            margin: {UiRect::top(px(10))},
        }
        ~{BorderColor::all(theme::BUTTON_BORDER)}
        ~{HoverTint::new(theme::BUTTON_IDLE, theme::BUTTON_HOVER)}
        Children [ @text(label, font::BUTTON, theme::TEXT) ]
    }
}

/// A small inline text button (`+`, `clear`, `BUY`), its label in `color`.
pub fn small_button(label: impl Into<String>, color: Color) -> impl Scene {
    let label = label.into();
    let name = Name::new(format!("Button: {label}"));
    bsn! {
        name
        Node { padding: {UiRect::axes(px(6), px(1))} }
        ~{HoverTint::new(theme::SMALL_BUTTON_IDLE, theme::SMALL_BUTTON_HOVER)}
        Children [ @text(label, font::SMALL, color) ]
    }
}

/// A tab of a tab row ([`cluster`]): underlined while `active`, lit on hover while not.
pub fn tab(label: impl Into<String>, active: bool) -> impl Scene {
    let label = label.into();
    let name = Name::new(format!("Tab: {label}"));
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
    bsn! {
        name
        Node {
            padding: {UiRect::axes(px(14), px(4))},
            border: {UiRect::bottom(px(2))},
        }
        ~{BorderColor::all(underline)}
        tint
        Children [ @text(label, font::BODY, color) ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_patch_changes_only_the_fields_it_names() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::scene::ScenePlugin,
        ));
        let card = app
            .world_mut()
            .spawn_scene(bsn! {
                @card()
                Node { width: {px(120)} }
                Children [ @text("hi", font::LIST, theme::TEXT) ]
            })
            .expect("card")
            .id();
        let node = app.world().get::<Node>(card).unwrap();
        assert_eq!(node.width, px(120));
        assert_eq!(node.padding, UiRect::axes(px(6), px(3)));
        assert_eq!(node.justify_content, JustifyContent::SpaceBetween);
        assert_eq!(
            app.world().get::<BackgroundColor>(card).unwrap().0,
            theme::CARD_BACKGROUND
        );
        let label = app.world().get::<Children>(card).unwrap()[0];
        assert_eq!(app.world().get::<Text>(label).unwrap().0, "hi");
        assert_eq!(
            app.world().get::<TextFont>(label).unwrap().font_size,
            FontSize::Px(font::LIST)
        );
        assert_eq!(app.world().get::<Pickable>(label), Some(&Pickable::IGNORE));
    }
}
