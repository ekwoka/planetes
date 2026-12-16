//! # Planetes Props
//!
//! Physical props and how the player holds them.
//!
//! - [`shape`]: props as data. A [`PropShape`] (parts, mass, color, light or heavy) lives in
//!   the [`PropShapes`] registry under a string key, and spawn code names props by key
//!   ([`PropShapes::scene`], [`spawn_prop`]). Light props are [`PickupItem`]s, heavy ones
//!   [`HeavyProp`]s.
//! - [`pickup`]: tuning for the avian_pickup actor (reach, mass limit, hold distance) and
//!   the query filter that keeps it from seeing the player's own capsule.
//! - [`hold`]: how a held prop moves with the player and how it leaves the player's hands.
//! - [`push_limit`]: keeps the character from launching light props it walks into.
//! - [`pickup_target`]: which [`PickupItem`] a press of the pull button would grab now.
//! - [`look_target`]: what the player is looking at ([`LookTarget`]): the [`WorldItem`],
//!   [`HeavyProp`] or [`Lookable`] (a marker games add to consoles, hazards and the like)
//!   a ray from the camera hits first, within [`LookReach`].
//! - [`interact_target`]: the [`InteractTarget`], what `Interact` (F) would use: the
//!   [`Interactable`] a ray from the camera hits first, within its reach. It focuses the
//!   on-screen prompt and triggers [`Interacted`] on a press.
//! - [`item`]: props that are items. [`spawn_item`] draws an `ItemInstance` with its def's
//!   prop shape (or a generic box when that is missing) and tags it [`WorldItem`].
//! - [`rig`]: the player with the camera all of the above expects ([`player_rig`]), and the
//!   [`UICamera`] marker (from `planetes_ui`) labels are projected through.
//!
//! The labels themselves ([`FloatingLabel`]) are `planetes_ui`'s; [`plugin`] adds its
//! `UiPlugin` if the app hasn't. See [Labels](#labels) below for the ones this crate gives
//! its props.
//!
//! # Labels
//!
//! - Every [`PickupItem`] gets one, shown while it is the [`PickupTarget`]: its name, or for
//!   an item its [`ItemLabel`] (name, rarity and value).
//! - Every heavy item (a [`WorldItem`] that is a [`HeavyProp`], e.g. a server rack) gets
//!   its [`ItemLabel`] plus [`HEAVY_ITEM_HINT`] ([`heavy_item_label`]), shown while it is
//!   the [`LookTarget`]: it can't be picked up, but it is loot worth pushing to the ship.
//!   Plain heavy props (pillars, pallets) stay unlabeled.
//! - A [`Lookable`] with a [`FloatingLabel`] shows it while it is the [`LookTarget`].
//! - `PLANETES_SHOW_ALL_LABELS=1` ([`ShowAllLabels`]) shows all of the above at once, so a
//!   screenshot can show loot labels without aiming at each item.
//! - A [`Revealed`] entity shows its label until the reveal runs out, wherever the player
//!   aims: a game's scanner pulse inserts it on everything it uncovers.
//!
//! One system decides all of them ([`label_shown`] ORs the conditions), so no two systems
//! fight over a [`LabelShown`].
//!
//! [`plugin`] adds all of it. Add it after `planetes_character`'s plugin, which itself must
//! follow `EnhancedInputPlugin`, `PhysicsPlugins` and `AhoyPlugins`:
//!
//! ```ignore
//! app.add_plugins((EnhancedInputPlugin, PhysicsPlugins::default(), AhoyPlugins::default()))
//!     .add_plugins(planetes_character::plugin)
//!     .add_plugins(planetes_props::plugin);
//! app.add_systems(Startup, |mut commands: Commands| {
//!     commands.spawn_scene(planetes_props::player_rig(Transform::default()));
//! });
//! ```

pub mod hold;
pub mod interact_target;
pub mod item;
pub mod look_target;
pub mod pickup;
pub mod pickup_target;
pub mod push_limit;
pub mod rig;
pub mod shape;
mod smoothing;

use bevy::prelude::*;

pub use interact_target::{
    DEFAULT_INTERACT_REACH, InteractTarget, InteractTargetSystems, Interactable, Interacted,
};
pub use item::{ItemLabel, WorldItem, set_world_item, spawn_item};
// Labels moved to `planetes_ui`; props still label items, heavy props and lookables.
pub use look_target::{LookReach, LookTarget, LookTargetSystems, Lookable};
pub use pickup_target::{PickupTarget, PickupTargetSystems};
use planetes_ui::{FloatingLabel, FloatingLabelSystems, LabelShown};
pub use rig::{UICamera, player_rig};
pub use shape::{Part, PropShape, PropShapes, Shape, prop_scene, spawn_prop};

/// Adds everything in this crate (and `planetes_ui`'s plugin): holding, push limits, pickup and look
/// targeting, item labels, the camera smoothing fix and the [`PropShapes`] registry
/// (built-in shapes, unless the app inserted its own first).
pub fn plugin(app: &mut App) {
    app.add_plugins((
        hold::plugin,
        push_limit::plugin,
        pickup_target::plugin,
        interact_target::plugin,
        look_target::plugin,
    ));
    if !app.is_plugin_added::<planetes_ui::UiPlugin>() {
        app.add_plugins(planetes_ui::UiPlugin);
    }
    app.init_resource::<PropShapes>();
    app.insert_resource(ShowAllLabels::from_env());
    app.add_observer(label_pickup_items)
        .add_observer(label_heavy_items)
        .add_observer(label_item_props)
        .add_systems(Update, tick_revealed)
        .add_systems(
            PostUpdate,
            show_labels
                .after(PickupTargetSystems::Update)
                .after(LookTargetSystems::Update)
                .before(FloatingLabelSystems::ApplyVisibility),
        );
    app.add_plugins(smoothing::plugin);
}

/// Environment variable that sets [`ShowAllLabels`]: `1`, `true`, `yes` or `on` (any case)
/// shows every item label. A debug switch, for screenshots.
pub const ENV_SHOW_ALL_LABELS: &str = "PLANETES_SHOW_ALL_LABELS";

/// Debug: show the floating label of every [`PickupItem`], heavy item and [`Lookable`], not
/// just the [`PickupTarget`]'s or [`LookTarget`]'s.
///
/// Labels are only shown for what the player is aiming at, so a screenshot from a posed
/// camera would show none. Inserted by [`plugin`] from [`ENV_SHOW_ALL_LABELS`]; change it
/// at runtime to toggle. Labels are still hidden while their prop is behind the camera.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ShowAllLabels(pub bool);

impl ShowAllLabels {
    /// From [`ENV_SHOW_ALL_LABELS`]: off when it is unset or not truthy.
    pub fn from_env() -> Self {
        Self(std::env::var(ENV_SHOW_ALL_LABELS).is_ok_and(|value| is_truthy(&value)))
    }
}

/// Whether `value` turns a switch on: `1`, `true`, `yes` or `on`, in any case, surrounding
/// whitespace ignored.
fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

/// Marker for props light enough to be picked up by the player.
///
/// Named `PickupItem` rather than `Pickable` to avoid shadowing `bevy::picking::Pickable`.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct PickupItem;

/// Marker for dynamic props too heavy to be picked up.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct HeavyProp;

/// Gives every [`PickupItem`] a floating label: its [`ItemLabel`] if it is an item, its
/// [`Name`] otherwise.
///
/// The label starts hidden; [`show_labels`] shows it while the item is the
/// [`PickupTarget`].
///
/// [`spawn_item`] adds [`ItemLabel`] after the prop's scene, so it may land before or after
/// [`PickupItem`]; [`label_item_props`] covers the other order. Whichever observer runs
/// last sees both components, and its label (the item's) wins.
fn label_pickup_items(
    add: On<Add<PickupItem>>,
    labels: Query<(Option<&Name>, Option<&ItemLabel>)>,
    mut commands: Commands,
) {
    let Ok((name, item_label)) = labels.get(add.entity) else {
        return;
    };
    let text = match (item_label, name) {
        (Some(label), _) => label.0.clone(),
        (None, Some(name)) => name.as_str().to_owned(),
        (None, None) => return,
    };
    commands
        .entity(add.entity)
        .insert((FloatingLabel(text), LabelShown(false)));
}

/// Gives a heavy item (an [`ItemLabel`] on a [`HeavyProp`]) its floating label when
/// [`HeavyProp`] lands after the [`ItemLabel`]; [`label_item_props`] covers the other
/// order. Plain heavy props (no [`ItemLabel`]) stay unlabeled.
///
/// The label starts hidden; [`show_labels`] shows it while the item is the
/// [`LookTarget`].
fn label_heavy_items(add: On<Add<HeavyProp>>, labels: Query<&ItemLabel>, mut commands: Commands) {
    let Ok(label) = labels.get(add.entity) else {
        return;
    };
    commands
        .entity(add.entity)
        .insert((FloatingLabel(heavy_item_label(&label.0)), LabelShown(false)));
}

/// Shows an [`ItemLabel`] on an item prop's floating label, whenever it is inserted or
/// replaced: as is on a [`PickupItem`], with [`HEAVY_ITEM_HINT`] on a [`HeavyProp`]
/// ([`heavy_item_label`]).
///
/// On a label that already exists only the text is written: re-inserting [`LabelShown`]
/// would flash or hide the current target's label. A heavy item labeled here for the
/// first time (its [`HeavyProp`] landed first, so [`label_heavy_items`] saw no
/// [`ItemLabel`]) starts hidden. A light item's label always exists by now, or
/// [`label_pickup_items`] will add it with this text.
fn label_item_props(
    insert: On<Insert<ItemLabel>>,
    items: Query<(
        &ItemLabel,
        Has<PickupItem>,
        Has<HeavyProp>,
        Has<FloatingLabel>,
    )>,
    mut commands: Commands,
) {
    let Ok((label, pickup, heavy, labeled)) = items.get(insert.entity) else {
        return;
    };
    let mut entity = commands.entity(insert.entity);
    if pickup {
        entity.insert(FloatingLabel(label.0.clone()));
    } else if heavy {
        let text = FloatingLabel(heavy_item_label(&label.0));
        if labeled {
            entity.insert(text);
        } else {
            entity.insert((text, LabelShown(false)));
        }
    }
}

/// Second line of a heavy item's floating label, under its [`ItemLabel`]: heavy items
/// can't be picked up, so this tells the player what to do with them instead.
pub const HEAVY_ITEM_HINT: &str = "Too heavy to carry: push it to the ship";

/// The floating label text of a heavy item whose [`ItemLabel`] is `item_label`: the item
/// label, then [`HEAVY_ITEM_HINT`] on its own line.
pub fn heavy_item_label(item_label: &str) -> String {
    format!("{item_label}\n{HEAVY_ITEM_HINT}")
}

/// Shows an entity's managed floating label (see [`show_labels`]) for as long as its timer
/// runs, wherever the player aims; the component removes itself when the timer finishes
/// ([`tick_revealed`]).
///
/// For a game's "reveal" effects, such as a scanner pulse uncovering loot and hazards
/// through walls for a few seconds. A component per entity rather than a global switch
/// like [`ShowAllLabels`], so a reveal can be local (a radius around the player) and each
/// entity's lasts its own time. Re-inserting it restarts the reveal.
///
/// Only affects the labels [`show_labels`] manages (items, heavy items, [`Lookable`]s);
/// a game's own labels it shows itself.
#[derive(Component, Debug, Clone, PartialEq, Eq)]
pub struct Revealed(pub Timer);

impl Revealed {
    /// Revealed for `secs` seconds.
    pub fn for_secs(secs: f32) -> Self {
        Self(Timer::from_seconds(secs, TimerMode::Once))
    }
}

/// Ticks every [`Revealed`] and removes the finished ones, in [`Update`] (before
/// [`show_labels`] in `PostUpdate`, so a reveal ends the frame its timer does). Added by
/// [`plugin`]; public for headless apps that use [`Revealed`] without the whole plugin.
pub fn tick_revealed(
    time: Res<Time>,
    mut revealed: Query<(Entity, &mut Revealed)>,
    mut commands: Commands,
) {
    for (entity, mut reveal) in &mut revealed {
        if reveal.0.tick(time.delta()).is_finished() {
            commands.entity(entity).remove::<Revealed>();
        }
    }
}

/// Whether a managed floating label is shown: when its entity is the target it is shown
/// for (`is_pickup_target`, `is_look_target`), while it is [`Revealed`], or when
/// [`ShowAllLabels`] is on.
///
/// [`show_labels`] decides what counts as each target per kind of entity; this only ORs.
pub fn label_shown(
    is_pickup_target: bool,
    is_look_target: bool,
    revealed: bool,
    show_all: bool,
) -> bool {
    is_pickup_target || is_look_target || revealed || show_all
}

/// The labels [`show_labels`] manages: every [`PickupItem`], every heavy item (a
/// [`WorldItem`] that is a [`HeavyProp`]) and every [`Lookable`]. Other labelled entities
/// (a game's own buttons, say) keep their [`LabelShown`] to themselves.
type ManagedLabels = Or<(
    With<PickupItem>,
    (With<WorldItem>, With<HeavyProp>),
    With<Lookable>,
)>;

/// The one writer of [`LabelShown`] for the labels in [`ManagedLabels`], via
/// [`label_shown`]:
///
/// - a [`PickupItem`] shows while it is the [`PickupTarget`]: what a press would grab. Not
///   while it is merely the [`LookTarget`] (held, cooling down, or the button would grab
///   something else), so its label never promises a pickup that won't happen.
/// - a heavy item or a [`Lookable`] shows while it is the [`LookTarget`].
/// - every one shows while it is [`Revealed`], and with [`ShowAllLabels`].
///
/// One system ORing every condition, rather than one per condition, so no two systems
/// fight over the same [`LabelShown`]. Rewrites all of them rather than just the old and
/// new targets, so nothing goes stale when a target despawns; `set_if_neq` keeps change
/// detection quiet.
fn show_labels(
    pickup_target: Res<PickupTarget>,
    look_target: Res<LookTarget>,
    show_all: Option<Res<ShowAllLabels>>,
    mut labels: Query<(Entity, &mut LabelShown, Has<PickupItem>, Has<Revealed>), ManagedLabels>,
) {
    let show_all = show_all.is_some_and(|show_all| show_all.0);
    for (entity, mut shown, pickup, revealed) in &mut labels {
        let is_pickup_target = pickup && pickup_target.0 == Some(entity);
        let is_look_target = !pickup && look_target.0 == Some(entity);
        shown.set_if_neq(LabelShown(label_shown(
            is_pickup_target,
            is_look_target,
            revealed,
            show_all,
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truthy_values() {
        for on in ["1", "true", "TRUE", " yes ", "on"] {
            assert!(is_truthy(on), "{on}");
        }
        for off in ["", "0", "false", "no", "off"] {
            assert!(!is_truthy(off), "{off}");
        }
    }

    #[test]
    fn label_shown_ors_every_condition() {
        for pickup in [false, true] {
            for look in [false, true] {
                for revealed in [false, true] {
                    for all in [false, true] {
                        assert_eq!(
                            label_shown(pickup, look, revealed, all),
                            pickup || look || revealed || all,
                            "pickup {pickup}, look {look}, revealed {revealed}, all {all}"
                        );
                    }
                }
            }
        }
        assert!(!label_shown(false, false, false, false));
    }

    #[test]
    fn show_labels_shows_each_kind_on_its_own_target() {
        let mut app = App::new();
        app.init_resource::<PickupTarget>()
            .init_resource::<LookTarget>()
            .add_systems(Update, show_labels);
        let item = || {
            WorldItem(
                planetes_items::ItemCatalog::default_catalog()
                    .instance("copper_wire", planetes_items::ItemUid(1), 1)
                    .expect("copper_wire"),
            )
        };
        let hidden = LabelShown(false);
        let world = app.world_mut();
        let light = world.spawn((PickupItem, item(), hidden)).id();
        let heavy = world.spawn((HeavyProp, item(), hidden)).id();
        let console = world.spawn((Lookable, hidden)).id();
        // Not managed: a plain heavy prop's (or a game's own) label is left alone.
        let other = world.spawn((HeavyProp, hidden)).id();
        let shown = |app: &mut App, pickup: Option<Entity>, look: Option<Entity>| {
            app.insert_resource(PickupTarget(pickup))
                .insert_resource(LookTarget(look));
            app.update();
            [light, heavy, console, other].map(|e| app.world().get::<LabelShown>(e).unwrap().0)
        };

        assert_eq!(shown(&mut app, None, None), [false; 4]);
        assert_eq!(
            shown(&mut app, Some(light), Some(light)),
            [true, false, false, false]
        );
        // A light item only shows as the pickup target, not merely looked at.
        assert_eq!(shown(&mut app, None, Some(light)), [false; 4]);
        assert_eq!(
            shown(&mut app, None, Some(heavy)),
            [false, true, false, false]
        );
        assert_eq!(
            shown(&mut app, None, Some(console)),
            [false, false, true, false]
        );
        app.insert_resource(ShowAllLabels(true));
        assert_eq!(shown(&mut app, None, None), [true, true, true, false]);
    }

    #[test]
    fn revealed_shows_a_label_until_it_runs_out() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
                std::time::Duration::from_millis(250),
            ))
            .init_resource::<PickupTarget>()
            .init_resource::<LookTarget>()
            .add_systems(Update, (tick_revealed, show_labels).chain());
        let hazard = app
            .world_mut()
            .spawn((Lookable, LabelShown(false), Revealed::for_secs(1.0)))
            .id();
        // Time starts ticking from the second update.
        app.update();
        assert!(app.world().get::<LabelShown>(hazard).unwrap().0);
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().get::<LabelShown>(hazard).unwrap().0);
        // 1 s in: the reveal is over and removed, the label hidden again.
        app.update();
        app.update();
        assert!(app.world().get::<Revealed>(hazard).is_none());
        assert!(!app.world().get::<LabelShown>(hazard).unwrap().0);
    }

    #[test]
    fn heavy_item_label_adds_the_hint_line() {
        assert_eq!(
            heavy_item_label("Server Rack\n[Rare] value: 1 cr"),
            format!("Server Rack\n[Rare] value: 1 cr\n{HEAVY_ITEM_HINT}")
        );
    }
}
