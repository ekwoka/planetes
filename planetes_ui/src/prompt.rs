//! The on-screen interaction prompt: `Leave station [F]` and the like.
//!
//! Things the player uses with `Interact` (a console, a button) carry an [`InteractPrompt`]
//! instead of a [`FloatingLabel`](crate::FloatingLabel): what using them does. The prompt
//! of the [`PromptFocus`] entity is drawn in a fixed spot on screen, a little below and
//! right of the crosshair, so it can't drift off screen however close the player stands.
//! With no focus (or a focus without a prompt), nothing is drawn.
//!
//! This module only draws. Which entity has the focus is the game's interaction targeting
//! (`planetes_props::interact_target`), which writes [`PromptFocus`] before
//! [`InteractPromptSystems::Apply`] in [`PostUpdate`]. An owner changes what its prompt
//! says (a console saying "Cancel launch" during a countdown) by writing its
//! [`InteractPrompt`].

use bevy::prelude::*;
use bevy::ui::UiSystems;

use crate::UICamera;
use crate::theme::{PILL_TEXT, font, z};
use crate::widgets::{pill, text};
/// How far (in px) right of and below the screen's center the prompt's top-left corner is.
const PROMPT_OFFSET: Vec2 = Vec2::new(36.0, 28.0);

/// What using this entity does, key included (`Leave station [F]`): shown on screen while
/// it is the [`PromptFocus`].
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct InteractPrompt(pub String);

impl InteractPrompt {
    /// Says `text`, writing only if it changed.
    pub fn set(&mut self, text: &str) {
        if self.0 != text {
            text.clone_into(&mut self.0);
        }
    }
}

/// The entity whose [`InteractPrompt`] is on screen, if any.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PromptFocus(pub Option<Entity>);

/// System sets of the interaction prompt, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InteractPromptSystems {
    /// Draws the [`PromptFocus`]'s [`InteractPrompt`]. Runs before UI layout.
    Apply,
}

/// The prompt's root node.
#[derive(Component, Default, Clone)]
struct InteractPromptUi;

/// The prompt's text.
#[derive(Component, Default, Clone)]
struct InteractPromptText;

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<PromptFocus>();
    app.configure_sets(
        PostUpdate,
        InteractPromptSystems::Apply.before(UiSystems::Prepare),
    );
    app.add_systems(Startup, spawn_prompt_ui).add_systems(
        PostUpdate,
        (target_prompt_camera, show_prompt).in_set(InteractPromptSystems::Apply),
    );
}

fn spawn_prompt_ui(mut commands: Commands) {
    commands.spawn_scene(bsn! {
        #InteractPrompt
        InteractPromptUi
        @pill()
        Node {
            position_type: PositionType::Absolute,
            left: {percent(50)},
            top: {percent(50)},
            margin: {UiRect {
                left: px(PROMPT_OFFSET.x),
                top: px(PROMPT_OFFSET.y),
                ..default()
            }},
        }
        GlobalZIndex({z::PROMPT})
        Visibility::Hidden
        ~{Pickable::IGNORE}
        Children [
            InteractPromptText
            @text("", font::EMPHASIS, PILL_TEXT)
        ]
    });
}

/// Renders the prompt on the [`UICamera`], like the floating labels (see
/// `labels::target_label_camera` for why this runs every frame).
fn target_prompt_camera(
    camera: Option<Single<Entity, With<UICamera>>>,
    roots: Query<(Entity, Option<&UiTargetCamera>), With<InteractPromptUi>>,
    mut commands: Commands,
) {
    let Some(camera) = camera else {
        return;
    };
    let camera = *camera;
    for (root, target) in &roots {
        if target.is_none_or(|target| target.0 != camera) {
            commands.entity(root).insert(UiTargetCamera(camera));
        }
    }
}

/// Shows the [`PromptFocus`]'s [`InteractPrompt`], or hides the prompt.
fn show_prompt(
    focus: Res<PromptFocus>,
    prompts: Query<&InteractPrompt>,
    mut roots: Query<&mut Visibility, With<InteractPromptUi>>,
    mut texts: Query<&mut Text, With<InteractPromptText>>,
) {
    let active = focus.0.and_then(|entity| prompts.get(entity).ok());
    for mut visibility in &mut roots {
        visibility.set_if_neq(if active.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
    if let Some(prompt) = active {
        for mut text in &mut texts {
            if text.0 != prompt.0 {
                text.0.clone_from(&prompt.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::scene::ScenePlugin,
        ));
        app.init_resource::<PromptFocus>();
        app.add_systems(Startup, spawn_prompt_ui)
            .add_systems(PostUpdate, show_prompt);
        app.update();
        app
    }

    fn shown(app: &mut App) -> Option<String> {
        let world = app.world_mut();
        let visibility = *world
            .query_filtered::<&Visibility, With<InteractPromptUi>>()
            .single(world)
            .unwrap();
        let text = world
            .query_filtered::<&Text, With<InteractPromptText>>()
            .single(world)
            .unwrap()
            .0
            .clone();
        (visibility != Visibility::Hidden).then_some(text)
    }

    fn focus(app: &mut App, entity: Option<Entity>) {
        app.world_mut().resource_mut::<PromptFocus>().0 = entity;
        app.update();
    }

    #[test]
    fn shows_the_focused_prompt_only() {
        let mut app = app();
        let entity = app.world_mut().spawn(InteractPrompt("Use [F]".into())).id();
        let silent = app.world_mut().spawn_empty().id();
        app.update();
        assert_eq!(shown(&mut app), None);

        focus(&mut app, Some(entity));
        assert_eq!(shown(&mut app).as_deref(), Some("Use [F]"));

        app.world_mut()
            .get_mut::<InteractPrompt>(entity)
            .unwrap()
            .set("Cancel [F]");
        app.update();
        assert_eq!(shown(&mut app).as_deref(), Some("Cancel [F]"));

        // A focus without a prompt, a despawned focus, no focus: nothing.
        focus(&mut app, Some(silent));
        assert_eq!(shown(&mut app), None);
        focus(&mut app, Some(entity));
        app.world_mut().entity_mut(entity).despawn();
        app.update();
        assert_eq!(shown(&mut app), None);
        focus(&mut app, None);
        assert_eq!(shown(&mut app), None);
    }
}
