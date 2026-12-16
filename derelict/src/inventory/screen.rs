//! The inventory screen (Tab during a run) and the pointer handling it shares with the
//! hub's stash and deploy loadout.
//!
//! # The screen
//!
//! Tab opens it while playing (and Tab or Esc closes it): a dimmed overlay over the world
//! with the loadout ([`spawn_loadout`]), the carried mass and the controls. While it is
//! open [`InventoryOpen`] keeps the cursor free and player input off (the run's cursor gate
//! reads it, see [`run`](crate::run)); the world keeps going behind it, so opening it
//! mid-station is a risk, not a pause. It closes by itself when the run stops being played.
//! It is rebuilt whenever the loadout changes.
//!
//! # Pointer
//!
//! One set of systems serves both the run's screen and the hub ([`Host`]):
//!
//! | Input                      | Does                                                    |
//! |----------------------------|---------------------------------------------------------|
//! | Drag                       | move (between grids and slots; onto a stack tops it up) |
//! | R while dragging           | turn the item a quarter                                 |
//! | Shift + drag               | take half the stack                                     |
//! | Right click while dragging | cancel                                                  |
//! | Release off the panels     | drop it in the world (run only)                         |
//! | X over an item             | drop it in the world (run only)                         |
//! | H over a stack             | split half off into the same grid                       |
//! | E over an item             | equip it ([`quick_equip`])                              |
//!
//! [`handle_pointer`] turns that into [`InventoryAction`] messages, and [`apply_actions`]
//! applies them to the host's containers through [`apply_action`] (the pure part, see
//! [`moves`](super::moves)). A move the rules refuse changes nothing, so the item "snaps
//! back" by itself, and the reason shows as a notice.

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use bevy_ahoy::camera::CharacterControllerCamera;
use planetes_character::cursor::MenuState;
use planetes_items::{ItemCatalog, ItemInstance, ItemUid, ItemUidSource};
use planetes_props::PropShapes;

use super::encumbrance::{Encumbrance, EncumbranceSettings};
use super::equip::HandsOrigin;
use super::moves::{
    Area, Containers, Dest, MoveError, Taken, drop_cell, move_item, quick_equip, split_half,
    take_out,
};
use super::stow::{drop_transform, item_name, spawn_taken};
use super::view::{DropTarget, InventoryPanel, ItemBlock, RUN_CELL, spawn_loadout};
use crate::catalog::Catalog;
use crate::loadout::PlayerLoadout;
use crate::profile::Profile;
use crate::run::{HudNotice, RunPlayer, RunState};
use crate::ui;

/// Whether the inventory screen is open (during a run).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InventoryOpen(pub bool);

/// Where split-off stacks get their uids, for the session. Seeded at random: uids only
/// have to be unique, and [`moves`](super::moves) skips any already in the containers.
#[derive(Resource, Clone, Copy, Debug)]
pub struct SplitUids(pub ItemUidSource);

impl Default for SplitUids {
    fn default() -> Self {
        Self(ItemUidSource::new(rand::random()))
    }
}

/// Whose containers the pointer is working on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    /// The inventory screen: the run player's loadout; items can go to the world.
    Run,
    /// The hub: the stash and the profile's deploy loadout.
    Hub,
}

/// An item being dragged.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub from: Area,
    pub uid: ItemUid,
    pub item: ItemInstance,
    /// Taking only this many (a shift-drag split).
    pub count: Option<u16>,
    pub rotated: bool,
    /// The cell of the item (from its top-left, as turned now) the pointer holds it by.
    pub grab: UVec2,
    /// Where it was, to tell a drop on the same spot from a move.
    pub pos: UVec2,
    pub was_rotated: bool,
    pub cell_px: f32,
}

/// The drag in progress, if any.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct DragState(pub Option<Drag>);

/// The item block under the pointer, if any.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoveredBlock(pub Option<Entity>);

/// What the player asked the inventory to do. See the [module docs](self).
#[derive(Message, Clone, Debug, PartialEq)]
pub enum InventoryAction {
    Move {
        from: Area,
        uid: ItemUid,
        count: Option<u16>,
        dest: Dest,
    },
    /// Drop into the world (run only).
    Drop {
        from: Area,
        uid: ItemUid,
        count: Option<u16>,
    },
    SplitHalf {
        area: Area,
        uid: ItemUid,
    },
    QuickEquip {
        area: Area,
        uid: ItemUid,
    },
    /// Nothing to do but say why (a drop that would stick out of a grid).
    Refuse(String),
}

/// Applies `action` to `containers`. `Ok(Some(taken))` for a drop: the caller spawns it.
pub fn apply_action(
    containers: &mut Containers,
    catalog: &ItemCatalog,
    action: &InventoryAction,
) -> Result<Option<Taken>, MoveError> {
    match *action {
        InventoryAction::Move {
            from,
            uid,
            count,
            dest,
        } => move_item(containers, catalog, from, uid, count, dest).map(|()| None),
        InventoryAction::Drop { from, uid, count } => {
            take_out(containers, catalog, from, uid, count).map(Some)
        }
        InventoryAction::SplitHalf { area, uid } => {
            split_half(containers, catalog, area, uid).map(|_| None)
        }
        InventoryAction::QuickEquip { area, uid } => {
            quick_equip(containers, catalog, area, uid).map(|()| None)
        }
        InventoryAction::Refuse(_) => Ok(None),
    }
}

/// The inventory screen's root node.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct InventoryScreen;

/// The dragged item's ghost, following the pointer.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct DragGhost;

/// A text showing the current [`HudNotice`] (in the inventory screen and the hub, which
/// cover the HUD's own).
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct NoticeLine;

/// Tab toggles the screen while playing; Esc closes it; it closes when play stops.
pub fn toggle_screen(
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<State<RunState>>,
    menu: Option<Res<State<MenuState>>>,
    mut open: ResMut<InventoryOpen>,
    mut drag: ResMut<DragState>,
) {
    let playing = state.is_playing();
    let menu_open = menu.is_some_and(|menu| *menu.get() == MenuState::Open);
    let wanted = if !playing {
        false
    } else if keys.just_pressed(KeyCode::Tab) && !menu_open {
        !open.0
    } else if keys.just_pressed(KeyCode::Escape) {
        false
    } else {
        open.0
    };
    if open.0 != wanted {
        open.0 = wanted;
        drag.0 = None;
    }
}

/// Spawns, rebuilds and removes the screen: rebuilt whenever the loadout or the
/// encumbrance it shows changed.
pub fn sync_screen(
    open: Res<InventoryOpen>,
    catalog: Catalog,
    settings: Res<EncumbranceSettings>,
    players: Query<(&PlayerLoadout, Option<&Encumbrance>), With<RunPlayer>>,
    screens: Query<Entity, With<InventoryScreen>>,
    mut drawn: Local<Option<(PlayerLoadout, Option<Encumbrance>)>>,
    mut commands: Commands,
) {
    let player = players.iter().next();
    let wanted = open.0.then_some(player).flatten();
    let Some((loadout, encumbrance)) = wanted else {
        for screen in &screens {
            commands.entity(screen).despawn();
        }
        *drawn = None;
        return;
    };
    let current = (loadout.clone(), encumbrance.copied());
    if !screens.is_empty() && drawn.as_ref() == Some(&current) {
        return;
    }
    for screen in &screens {
        commands.entity(screen).despawn();
    }
    spawn_screen(
        &mut commands,
        catalog.get(),
        &settings,
        loadout,
        encumbrance,
    );
    *drawn = Some(current);
}

fn spawn_screen(
    commands: &mut Commands,
    catalog: &ItemCatalog,
    settings: &EncumbranceSettings,
    loadout: &PlayerLoadout,
    encumbrance: Option<&Encumbrance>,
) {
    let mass = encumbrance.map_or_else(|| loadout.total_mass(catalog), |e| e.mass);
    let status = settings.status(mass);
    commands
        .spawn((
            InventoryScreen,
            Name::new("Inventory"),
            Node {
                width: percent(100),
                height: percent(100),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                row_gap: px(10),
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.01, 0.03, 0.6)),
            GlobalZIndex(ui::SCREEN_Z),
        ))
        .with_children(|screen| {
            screen
                .spawn((
                    InventoryPanel,
                    Node {
                        flex_direction: FlexDirection::Column,
                        row_gap: px(10),
                        padding: UiRect::all(px(20)),
                        border: UiRect::all(px(1)),
                        ..default()
                    },
                    BackgroundColor(ui::PANEL_BACKGROUND.with_alpha(0.92)),
                    BorderColor::all(ui::DIM.with_alpha(0.4)),
                ))
                .with_children(|panel| {
                    panel.spawn(ui::row()).with_children(|title| {
                        title.spawn(ui::text("INVENTORY", 26.0, ui::TEXT));
                        title.spawn(ui::text(
                            format!(
                                "{}  {}  |  {} cr",
                                ui::kg(mass),
                                status.word(),
                                loadout.total_value(catalog)
                            ),
                            18.0,
                            ui::ACCENT,
                        ));
                    });
                    spawn_loadout(panel, catalog, loadout, RUN_CELL);
                    panel.spawn(ui::text(
                        "Drag to move  |  [R] turn while dragging  |  Shift+drag: half a stack\n\
                         Drag off the panel or [X]: drop  |  [H] split  |  [E] equip  |  [Tab] close",
                        13.0,
                        ui::DIM,
                    ));
                });
            screen.spawn((NoticeLine, ui::text("", 18.0, ui::ACCENT)));
        });
}

/// Spawns the (hidden) drag ghost once.
pub fn spawn_ghost(mut commands: Commands) {
    commands.spawn((
        DragGhost,
        Name::new("Drag Ghost"),
        Node {
            position_type: PositionType::Absolute,
            display: Display::None,
            border: UiRect::all(px(2)),
            padding: UiRect::all(px(3)),
            ..default()
        },
        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.18)),
        BorderColor::all(ui::ACCENT),
        GlobalZIndex(ui::SCREEN_Z + 50),
        Pickable::IGNORE,
        children![(
            Text::new(""),
            TextFont::from_font_size(13.0),
            TextColor(ui::TEXT),
            Pickable::IGNORE,
        )],
    ));
}

/// Which host the pointer works for now, if any.
fn host(state: RunState, open: bool) -> Option<Host> {
    if state == RunState::Hub {
        Some(Host::Hub)
    } else if open && state.is_playing() {
        Some(Host::Run)
    } else {
        None
    }
}

/// The cell of a `cells`-sized widget under the normalized point `n` (-0.5..0.5 across).
fn cell_at(n: Vec2, cells: UVec2) -> UVec2 {
    let cell = ((n + 0.5) * cells.as_vec2())
        .floor()
        .max(Vec2::ZERO)
        .as_uvec2();
    cell.min(cells.saturating_sub(UVec2::ONE))
}

/// Turns pointer and key input into [`InventoryAction`]s. See the [module docs](self).
pub fn handle_pointer(
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    state: Res<State<RunState>>,
    open: Res<InventoryOpen>,
    blocks: Query<(Entity, &ItemBlock, &ComputedNode, &UiGlobalTransform)>,
    targets: Query<(&DropTarget, &ComputedNode, &UiGlobalTransform)>,
    panels: Query<(&ComputedNode, &UiGlobalTransform), With<InventoryPanel>>,
    mut drag: ResMut<DragState>,
    mut hovered: ResMut<HoveredBlock>,
    mut actions: MessageWriter<InventoryAction>,
) {
    let Some(host) = host(*state.get(), open.0) else {
        drag.0 = None;
        hovered.set_if_neq(HoveredBlock(None));
        return;
    };
    let Some(cursor) = windows
        .iter()
        .next()
        .and_then(Window::physical_cursor_position)
    else {
        return;
    };
    let under = blocks
        .iter()
        .find(|(_, _, node, transform)| node.contains_point(**transform, cursor));
    hovered.set_if_neq(HoveredBlock(under.map(|(entity, ..)| entity)));

    let Some(current) = drag.0.as_mut() else {
        let Some((_, block, node, transform)) = under else {
            return;
        };
        if mouse.just_pressed(MouseButton::Left) {
            let n = node.normalize_point(*transform, cursor).unwrap_or_default();
            let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            drag.0 = Some(Drag {
                from: block.area,
                uid: block.uid,
                item: block.item.clone(),
                count: (shift && block.item.count > 1).then_some(block.item.count / 2),
                rotated: block.rotated,
                grab: cell_at(n, block.cells),
                pos: block.pos,
                was_rotated: block.rotated,
                cell_px: block.cell_px,
            });
        } else if keys.just_pressed(KeyCode::KeyX) && host == Host::Run {
            actions.write(InventoryAction::Drop {
                from: block.area,
                uid: block.uid,
                count: None,
            });
        } else if keys.just_pressed(KeyCode::KeyH) {
            actions.write(InventoryAction::SplitHalf {
                area: block.area,
                uid: block.uid,
            });
        } else if keys.just_pressed(KeyCode::KeyE) {
            actions.write(InventoryAction::QuickEquip {
                area: block.area,
                uid: block.uid,
            });
        }
        return;
    };

    if keys.just_pressed(KeyCode::KeyR) {
        current.rotated = !current.rotated;
        current.grab = UVec2::new(current.grab.y, current.grab.x);
    }
    if mouse.just_pressed(MouseButton::Right) {
        drag.0 = None;
        return;
    }
    if !mouse.just_released(MouseButton::Left) {
        return;
    }
    let Some(done) = drag.0.take() else {
        return;
    };
    let target = targets
        .iter()
        .find(|(_, node, transform)| node.contains_point(**transform, cursor));
    let action = match target {
        Some((target, node, transform)) if target.is_grid => {
            let n = node.normalize_point(*transform, cursor).unwrap_or_default();
            match drop_cell(cell_at(n, target.cells), done.grab) {
                Some(cell) => {
                    let same_spot = target.area == done.from
                        && cell == done.pos
                        && done.rotated == done.was_rotated
                        && done.count.is_none();
                    (!same_spot).then_some(InventoryAction::Move {
                        from: done.from,
                        uid: done.uid,
                        count: done.count,
                        dest: Dest::cell(target.area, cell, done.rotated),
                    })
                }
                None => Some(InventoryAction::Refuse("No room".to_owned())),
            }
        }
        Some((target, ..)) => {
            (target.area != done.from || done.count.is_some()).then_some(InventoryAction::Move {
                from: done.from,
                uid: done.uid,
                count: done.count,
                dest: Dest::slot(target.area),
            })
        }
        None => {
            let over_panel = panels
                .iter()
                .any(|(node, transform)| node.contains_point(*transform, cursor));
            (!over_panel && host == Host::Run).then_some(InventoryAction::Drop {
                from: done.from,
                uid: done.uid,
                count: done.count,
            })
        }
    };
    if let Some(action) = action {
        actions.write(action);
    }
}

/// Applies the [`InventoryAction`]s to the host's containers, spawns dropped items, and
/// shows why a refused one was refused.
pub fn apply_actions(
    mut actions: MessageReader<InventoryAction>,
    state: Res<State<RunState>>,
    catalog: Catalog,
    mut profile: ResMut<Profile>,
    mut players: Query<
        (
            &mut PlayerLoadout,
            Option<&CharacterControllerCamera>,
            &GlobalTransform,
            Option<&mut HandsOrigin>,
        ),
        With<RunPlayer>,
    >,
    cameras: Query<&GlobalTransform>,
    shapes: Option<Res<PropShapes>>,
    mut uids: ResMut<SplitUids>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    let catalog = catalog.get();
    for action in actions.read() {
        if let InventoryAction::Refuse(reason) = action {
            notice.show(reason.clone());
            continue;
        }
        let hub = *state.get() == RunState::Hub;
        // A drop takes the item out before its prop is spawned, so refuse one that can't
        // be spawned before taking anything: the hub has no world to drop into, and
        // without prop shapes there is nothing to draw it with. The item stays put.
        if matches!(action, InventoryAction::Drop { .. }) && (hub || shapes.is_none()) {
            if !hub {
                warn!("No prop shapes: refusing to drop an item that couldn't be spawned");
            }
            notice.show("Can't drop that here");
            continue;
        }
        let result = if hub {
            let profile_ref = profile.bypass_change_detection();
            let mut containers = Containers {
                loadout: &mut profile_ref.next_loadout,
                stash: Some(&mut profile_ref.stash),
                uids: &mut uids.0,
            };
            let result = apply_action(&mut containers, catalog, action);
            if result.is_ok() {
                profile.set_changed();
            }
            result.map(|taken| (taken, None))
        } else {
            let Some((mut loadout, camera, player_transform, origin)) = players.iter_mut().next()
            else {
                continue;
            };
            let loadout_ref = loadout.bypass_change_detection();
            let mut containers = Containers {
                loadout: &mut loadout_ref.0,
                stash: None,
                uids: &mut uids.0,
            };
            let result = apply_action(&mut containers, catalog, action);
            if result.is_ok() {
                loadout.set_changed();
                // The hands changed by hand: forget which belt slot they came from,
                // unless the tool came straight from one.
                if let Some(mut origin) = origin {
                    let from_belt = match action {
                        InventoryAction::Move {
                            from: Area::Belt(slot),
                            dest:
                                Dest {
                                    area: Area::Hands, ..
                                },
                            ..
                        }
                        | InventoryAction::QuickEquip {
                            area: Area::Belt(slot),
                            ..
                        } => Some(*slot),
                        _ => origin.0.filter(|_| !touches_hands(action)),
                    };
                    origin.set_if_neq(HandsOrigin(from_belt));
                }
            }
            let at = camera
                .and_then(|camera| cameras.get(camera.get()).ok())
                .unwrap_or(player_transform);
            result.map(|taken| (taken, Some(drop_transform(at))))
        };
        match result {
            Ok((Some(taken), Some(transform))) => {
                // Checked before the drop was applied: there are shapes.
                if let Some(shapes) = shapes.as_deref() {
                    let name = item_name(catalog, taken.item());
                    spawn_taken(&mut commands, shapes, catalog, taken, transform);
                    notice.show(format!("Dropped {name}"));
                }
            }
            Ok(_) => {}
            Err(error) => notice.show(error.notice()),
        }
    }
}

fn touches_hands(action: &InventoryAction) -> bool {
    match action {
        InventoryAction::Move { from, dest, .. } => {
            *from == Area::Hands || dest.area == Area::Hands
        }
        InventoryAction::Drop { from, .. } => *from == Area::Hands,
        InventoryAction::QuickEquip { .. } => true,
        _ => false,
    }
}

/// Moves the ghost with the pointer while dragging, and dims the dragged item's block and
/// outlines the hovered one.
pub fn style_drag(
    drag: Res<DragState>,
    hovered: Res<HoveredBlock>,
    catalog: Catalog,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut ghosts: Query<(&mut Node, &Children), With<DragGhost>>,
    mut texts: Query<&mut Text>,
    mut blocks: Query<(Entity, &ItemBlock, &mut BackgroundColor, &mut BorderColor)>,
) {
    for (entity, block, mut background, mut border) in &mut blocks {
        let dragged = drag
            .0
            .as_ref()
            .is_some_and(|d| d.uid == block.uid && d.from == block.area);
        let alpha = if dragged { 0.3 } else { 1.0 };
        background.set_if_neq(BackgroundColor(block.color.with_alpha(alpha)));
        let edge = if hovered.0 == Some(entity) && drag.0.is_none() {
            ui::ACCENT
        } else {
            block.color.with_alpha(alpha)
        };
        border.set_if_neq(BorderColor::all(edge));
    }

    let cursor = windows.iter().next().and_then(Window::cursor_position);
    for (mut node, children) in &mut ghosts {
        let (Some(current), Some(cursor)) = (drag.0.as_ref(), cursor) else {
            if node.display != Display::None {
                node.display = Display::None;
            }
            continue;
        };
        let footprint = catalog
            .get()
            .def_of(&current.item)
            .and_then(|def| def.footprint(current.rotated))
            .unwrap_or(UVec2::ONE)
            .as_vec2();
        let cell = current.cell_px;
        let top_left = cursor - (current.grab.as_vec2() + 0.5) * cell;
        node.display = Display::Flex;
        node.left = px(top_left.x);
        node.top = px(top_left.y);
        node.width = px(footprint.x * cell);
        node.height = px(footprint.y * cell);
        let label = match current.count {
            Some(count) => format!("{} x{count}", item_name(catalog.get(), &current.item)),
            None => item_name(catalog.get(), &current.item),
        };
        for child in children.iter() {
            if let Ok(mut text) = texts.get_mut(child)
                && text.0 != label
            {
                text.0.clone_from(&label);
            }
        }
    }
}

/// Shows the current [`HudNotice`] on every [`NoticeLine`].
pub fn update_notice_lines(notice: Res<HudNotice>, mut lines: Query<&mut Text, With<NoticeLine>>) {
    let value = notice.current().unwrap_or_default();
    for mut text in &mut lines {
        if text.0 != value {
            value.clone_into(&mut text.0);
        }
    }
}
