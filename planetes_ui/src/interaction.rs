//! Pointer behaviors for widgets: hover tints and click handlers.
//!
//! A widget gets its hover look from [`HoverTint`]: the plugin wires the pointer observers
//! when it's added, so building a button is spawning a bundle. What a click does is the
//! caller's: observe `PointerClick` on the entity, or use [`write_on_click`].

use bevy::prelude::*;

/// Tints this node's [`BackgroundColor`] while the pointer is over it.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
#[require(BackgroundColor)]
pub struct HoverTint {
    /// The background at rest.
    pub idle: Color,
    /// The background while hovered.
    pub hover: Color,
}

impl HoverTint {
    pub const fn new(idle: Color, hover: Color) -> Self {
        Self { idle, hover }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(wire_hover);
}

/// Sets the idle tint and observes the pointer on a new [`HoverTint`].
fn wire_hover(add: On<Add<HoverTint>>, tints: Query<&HoverTint>, mut commands: Commands) {
    let Ok(tint) = tints.get(add.entity) else {
        return;
    };
    commands
        .entity(add.entity)
        .insert(BackgroundColor(tint.idle))
        .observe(tint_on::<PointerOver>(|tint| tint.hover))
        .observe(tint_on::<PointerOut>(|tint| tint.idle));
}

fn tint_on<E: EntityEvent>(
    pick: fn(&HoverTint) -> Color,
) -> impl Fn(On<E>, Query<(&HoverTint, &mut BackgroundColor)>) {
    move |event: On<E>, mut tints: Query<(&HoverTint, &mut BackgroundColor)>| {
        if let Ok((tint, mut background)) = tints.get_mut(event.event_target()) {
            background.set_if_neq(BackgroundColor(pick(tint)));
        }
    }
}

/// An observer writing `message` on a primary click: `.observe(write_on_click(Action::Sell))`.
pub fn write_on_click<M: Message + Clone>(
    message: M,
) -> impl Fn(On<PointerClick>, MessageWriter<M>) + Clone + Send + Sync + 'static {
    move |click: On<PointerClick>, mut writer: MessageWriter<M>| {
        if click.button == PointerButton::Primary {
            writer.write(message.clone());
        }
    }
}
