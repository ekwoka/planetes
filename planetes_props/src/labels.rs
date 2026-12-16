//! World-anchored floating name labels.
//!
//! Add [`FloatingLabel`] to any entity with a [`Transform`] and a small text pill will float
//! above it on screen, following it as it moves. The label is a UI node anchored to the
//! entity with [`bevy_ui_anchor`], projected through the camera marked with [`UICamera`].
//!
//! - The vertical offset defaults to [`DEFAULT_LABEL_OFFSET`] and can be overridden per entity
//!   with [`LabelOffset`].
//! - Whether the label is drawn is controlled by [`LabelShown`] on the entity (shown by
//!   default). Write it before [`FloatingLabelSystems::ApplyVisibility`] to take effect the
//!   same frame.
//! - The label is also hidden while the entity is behind the camera.
//! - The label is despawned when [`FloatingLabel`] is removed or the entity is despawned.
//!
//! # Visibility
//!
//! Two systems write the visibility of a label, each on its own node, so they never fight:
//! - [`bevy_ui_anchor`] (`hide_outside_camera`) toggles the root's [`Visibility`] between
//!   `Visible` and `Hidden` when the anchor point leaves or enters the view.
//! - [`apply_label_visibility`] toggles the pill's [`Visibility`] between `Inherited` and
//!   `Hidden` from [`LabelShown`]. `Inherited` keeps the root's off-camera hiding in effect,
//!   so a label is drawn only when both allow it.
//!
//! Hiding uses [`Visibility`], never [`Display::None`]: a hidden label stays in the layout,
//! so its root keeps a real [`ComputedNode`] size and keeps being repositioned every frame.
//! bevy_ui_anchor centres the root using the previous frame's computed size (and skips
//! `Display::None` roots entirely), so with `Display` a label would appear for one frame
//! at a stale position, offset by half its width, before snapping into place.

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy::ui::UiSystems;
use bevy_ui_anchor::prelude::*;
use bevy_ui_html::html;

use crate::rig::UICamera;

/// Default height (in meters) above the entity origin at which the label is anchored.
pub const DEFAULT_LABEL_OFFSET: f32 = 0.5;

const LABEL_BACKGROUND: Color = Color::srgba(0.05, 0.05, 0.08, 0.65);
const LABEL_TEXT: Color = Color::srgba(0.95, 0.95, 0.95, 1.0);

/// Shows a floating text label above this entity.
///
/// Changing the string updates the label text. Whether it is drawn is controlled by
/// [`LabelShown`], which is added (shown) if missing.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
#[require(LabelShown)]
pub struct FloatingLabel(pub String);

/// Whether this entity's [`FloatingLabel`] is drawn. Defaults to shown.
///
/// Insert `LabelShown(false)` together with the [`FloatingLabel`] for a label that starts
/// hidden. Changes are applied in [`FloatingLabelSystems::ApplyVisibility`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct LabelShown(pub bool);

impl Default for LabelShown {
    fn default() -> Self {
        Self(true)
    }
}

/// System sets of the floating label plugin, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FloatingLabelSystems {
    /// Applies [`LabelShown`] to the label UI. Runs before visibility propagation, so
    /// writes to [`LabelShown`] ordered before this set show up the same frame.
    ApplyVisibility,
}

/// Overrides the height (in meters, world space) above the entity origin at which its
/// [`FloatingLabel`] is anchored. Defaults to [`DEFAULT_LABEL_OFFSET`] when absent.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct LabelOffset(pub f32);

/// Root UI node of a floating label, anchored to the labelled entity via [`AnchorUiNode`].
#[derive(Component, Default, Clone)]
struct FloatingLabelUi;

/// The background pill of a floating label. Its [`Visibility`] follows [`LabelShown`].
#[derive(Component, Default, Clone)]
struct FloatingLabelPill;

/// The text of a floating label.
#[derive(Component, Default, Clone)]
struct FloatingLabelText;

/// Doesn't block picking of anything below, and can't be hovered itself.
const IGNORE_PICKING: Pickable = Pickable {
    should_block_lower: false,
    is_hoverable: false,
};

pub fn plugin(app: &mut App) {
    app.add_plugins(AnchorUiPlugin::<UICamera>::new());
    app.add_observer(spawn_label);
    app.add_observer(despawn_label);
    app.configure_sets(
        PostUpdate,
        FloatingLabelSystems::ApplyVisibility.before(VisibilitySystems::VisibilityPropagate),
    );
    app.add_systems(Update, sync_labels);
    app.add_systems(
        PostUpdate,
        (
            target_label_camera.before(UiSystems::Prepare),
            apply_label_visibility.in_set(FloatingLabelSystems::ApplyVisibility),
        ),
    );
}

/// Renders every label root on the [`UICamera`] via [`UiTargetCamera`].
///
/// [`AnchorUiPlugin`] only uses [`UICamera`] to project positions; which camera renders the
/// UI comes from Bevy's default-UI-camera logic, and that can be some other camera (the
/// editor's `IsDefaultUiCamera` 2D camera, for example). This runs every frame rather than
/// in [`spawn_label`] because the camera may not exist yet when a label spawns (props and
/// the camera both spawn in unordered `Startup` systems), and so a respawned camera is
/// picked up too. It only writes when the target is missing or stale.
fn target_label_camera(
    camera: Single<Entity, With<UICamera>>,
    roots: Query<(Entity, Option<&UiTargetCamera>), With<FloatingLabelUi>>,
    mut commands: Commands,
) {
    let camera = *camera;
    for (root, target) in &roots {
        if target.is_none_or(|target| target.0 != camera) {
            commands.entity(root).insert(UiTargetCamera(camera));
        }
    }
}

fn label_offset(offset: Option<&LabelOffset>) -> Vec3 {
    Vec3::Y * offset.map_or(DEFAULT_LABEL_OFFSET, |offset| offset.0)
}

/// Spawns the label UI when a [`FloatingLabel`] is first added to an entity.
///
/// Uses `Add` rather than `Insert`, so re-inserting the component doesn't spawn a duplicate;
/// [`sync_labels`] picks up the new text instead.
fn spawn_label(
    add: On<Add<FloatingLabel>>,
    labels: Query<(&FloatingLabel, Option<&LabelOffset>)>,
    mut commands: Commands,
) {
    let target = add.entity;
    let Ok((label, offset)) = labels.get(target) else {
        return;
    };
    let text = label.0.clone();
    let config = AnchorUiConfig {
        anchorpoint: AnchorPoint::bottommid(),
        offset: Some(label_offset(offset)),
        // Not following the target's visibility: entities without `InheritedVisibility`
        // would otherwise keep the label hidden forever.
        follow_visibility: false,
        hide_outside_camera: true,
    };
    commands.spawn_scene(html! {
        <div
            name="Floating Label"
            components={(
                FloatingLabelUi,
                template(move |_| Ok(AnchorUiNode::to_entity(target))),
                template(move |_| Ok(config.clone())),
                template(|_| Ok(IGNORE_PICKING))
            )}>
            <div
                padding-top="2px"
                padding-bottom="2px"
                padding-left="8px"
                padding-right="8px"
                border-radius="10px"
                background-color={LABEL_BACKGROUND}
                components={(
                    FloatingLabelPill,
                    // Starts hidden so a label never flashes before
                    // `apply_label_visibility` has seen its `LabelShown`.
                    template(|_| Ok(Visibility::Hidden)),
                    template(|_| Ok(IGNORE_PICKING))
                )}>
                // A `<div>` holding `Text` rather than a `<span>`: `<span>` ignores
                // `components`, and the text needs its marker and `Pickable`.
                <div
                    font-size="14"
                    components={(
                        FloatingLabelText,
                        template(move |_| Ok(Text::new(text.clone()))),
                        // Not `text-color`: with `propagate` that adds `Propagate<TextColor>`
                        // to the whole label.
                        template(|_| Ok(TextColor(LABEL_TEXT))),
                        template(|_| Ok(IGNORE_PICKING))
                    )} />
            </div>
        </div>
    });
}

/// Despawns the label UI when [`FloatingLabel`] is removed.
///
/// Despawning the target is covered too: the anchor relationship is `linked_spawn`, so the
/// label is already being despawned with it, hence `try_despawn`.
fn despawn_label(
    remove: On<Remove<FloatingLabel>>,
    anchored: Query<&AnchoredUiNodes>,
    label_roots: Query<(), With<FloatingLabelUi>>,
    mut commands: Commands,
) {
    let Ok(nodes) = anchored.get(remove.entity) else {
        return;
    };
    for node in nodes.iter() {
        // Other UI may be anchored to the same entity; only remove our labels.
        if label_roots.contains(node) {
            commands.entity(node).try_despawn();
        }
    }
}

/// Keeps label text and anchor offset in sync with [`FloatingLabel`] and [`LabelOffset`].
fn sync_labels(
    mut roots: Query<(&AnchorUiNode, &mut AnchorUiConfig, &Children), With<FloatingLabelUi>>,
    targets: Query<(Ref<FloatingLabel>, Option<&LabelOffset>)>,
    pills: Query<&Children, With<FloatingLabelPill>>,
    mut texts: Query<&mut Text, With<FloatingLabelText>>,
) {
    for (anchor, mut config, children) in &mut roots {
        let Ok((label, offset)) = targets.get(anchor.target) else {
            continue;
        };
        let offset = Some(label_offset(offset));
        if config.offset != offset {
            config.offset = offset;
        }
        if !label.is_changed() {
            continue;
        }
        for &pill in children {
            let Ok(pill_children) = pills.get(pill) else {
                continue;
            };
            for &text_entity in pill_children {
                if let Ok(mut text) = texts.get_mut(text_entity)
                    && text.0 != label.0
                {
                    text.0.clone_from(&label.0);
                }
            }
        }
    }
}

/// Shows or hides each label's pill according to [`LabelShown`] on the labelled entity.
///
/// This is the only writer of the pill's [`Visibility`]. The root's belongs to
/// bevy_ui_anchor; see the module docs for how the two compose.
fn apply_label_visibility(
    roots: Query<(&AnchorUiNode, &Children), With<FloatingLabelUi>>,
    targets: Query<&LabelShown>,
    mut pills: Query<&mut Visibility, With<FloatingLabelPill>>,
) {
    for (anchor, children) in &roots {
        // A target whose `LabelShown` was removed falls back to the default (shown).
        let shown = targets.get(anchor.target).ok().is_none_or(|shown| shown.0);
        let visibility = if shown {
            // `Inherited` keeps the anchor plugin's off-camera hiding of the root in effect.
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        for &pill in children {
            if let Ok(mut pill_visibility) = pills.get_mut(pill) {
                pill_visibility.set_if_neq(visibility);
            }
        }
    }
}
