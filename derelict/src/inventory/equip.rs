//! The hands: which belt tool is out, and keeping `planetes_equipment` in step.
//!
//! # One owner
//!
//! The tool in the hands is [`Loadout::hands`] of the player's
//! [`PlayerLoadout`]. That is the only copy that counts: banking and the death wipe read
//! the loadout, and the inventory screen draws it. `planetes_equipment`'s [`Equipped`]
//! (which the use pipeline reads and spends charge on) is a **mirror** of it, kept in step
//! by [`sync_equipment`] after the use pipeline every frame ([`sync_hands`]):
//!
//! 1. the charge of the mirrored item is written back to the same item (by uid) in the
//!    loadout, wherever it is now;
//! 2. if the hands now hold something else (the inventory screen, cycling, a stow), the
//!    mirror is replaced by it.
//!
//! A tool that runs dry and is used up ([`EquipmentDepleted`] with `removed`, the patch
//! kit) is cleared from the mirror by the pipeline and taken out of the loadout here
//! ([`remove_depleted`]), so it isn't banked.
//!
//! # Choosing what's in the hands
//!
//! - [`CycleEquipped`] (mouse wheel, Q) steps through *empty hands* and the belt slots that
//!   hold a tool, in order, wrapping: the tool in the hands goes back to the belt slot it
//!   came from ([`HandsOrigin`]) and the next one comes out ([`cycle_hands`]).
//! - **1, 2, 3** take the tool from that belt slot; pressing the slot that's already out
//!   puts it away ([`select_slot`]).
//!
//! The hands rule (`planetes_equipment`) still applies: with a tool out, the pull button is
//! the tool's, so empty hands are part of the cycle. Consumables can sit on the belt but
//! aren't held: cycling skips them, and selecting one says so.

use bevy::prelude::*;
use planetes_equipment::{CycleEquipped, EquipmentDepleted, Equipped, EquippedItem};
use planetes_inventory::{InventoryError, Loadout, TOOL_BELT_SLOTS};
use planetes_items::{ItemCatalog, ItemCategory};

use super::moves::{MoveError, item_mut, put_away_hands, remove_item};
use crate::catalog::Catalog;
use crate::loadout::PlayerLoadout;
use crate::run::{HudNotice, RunPlayer, RunState};

/// The belt slot the tool in the hands came from, so putting it away (cycling, or the
/// same number key again) returns it there. `None`: from nowhere in particular (the
/// inventory screen put it there), so it goes to the first free slot.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandsOrigin(pub Option<usize>);

/// Puts the tool from belt slot `slot` in the hands (`None`: empty the hands). The tool
/// that was out goes back to `origin` (or the first free belt slot, or the pockets/bag).
/// The same slot again puts it away. Updates `origin`. On error nothing changed.
pub fn select_slot(
    loadout: &mut Loadout,
    catalog: &ItemCatalog,
    origin: &mut Option<usize>,
    slot: Option<usize>,
) -> Result<(), MoveError> {
    let Some(slot) = slot else {
        put_away_hands(loadout, catalog, *origin)?;
        *origin = None;
        return Ok(());
    };
    if loadout.hands.is_some() && *origin == Some(slot) && loadout.tool_belt[slot].is_none() {
        put_away_hands(loadout, catalog, Some(slot))?;
        *origin = None;
        return Ok(());
    }
    let item = loadout
        .tool_belt
        .get(slot)
        .ok_or(InventoryError::BadSlot(slot))?
        .as_ref()
        .ok_or(MoveError::NothingToEquip)?;
    if !is_tool(catalog, item.def.as_str()) {
        return Err(InventoryError::NotEquippable(item.def.clone()).into());
    }
    let mut work = loadout.clone();
    put_away_hands(&mut work, catalog, *origin)?;
    let tool = work.take_belt(slot).ok_or(MoveError::Missing)?;
    work.equip_hands(catalog, tool)
        .map_err(|rejected| rejected.error)?;
    *loadout = work;
    *origin = Some(slot);
    Ok(())
}

/// Steps the hands `direction` (positive: next) through *empty hands* and the belt slots
/// holding a tool. See the [module docs](self).
pub fn cycle_hands(
    loadout: &mut Loadout,
    catalog: &ItemCatalog,
    origin: &mut Option<usize>,
    direction: f32,
) -> Result<(), MoveError> {
    // Positions: 0 is empty hands, 1 + i is belt slot i.
    const POSITIONS: usize = TOOL_BELT_SLOTS + 1;
    let valid = |position: usize| {
        position == 0
            || loadout.tool_belt[position - 1]
                .as_ref()
                .is_some_and(|item| is_tool(catalog, item.def.as_str()))
    };
    let current = match (&loadout.hands, *origin) {
        (None, _) => Some(0),
        (Some(_), Some(slot)) if loadout.tool_belt[slot].is_none() => Some(slot + 1),
        // A tool from somewhere else: not a position of the cycle.
        (Some(_), _) => None,
    };
    let start = current.unwrap_or(0);
    let step = if direction < 0.0 { POSITIONS - 1 } else { 1 };
    let next = (1..=POSITIONS)
        .map(|k| (start + k * step) % POSITIONS)
        .find(|&position| Some(position) != current && valid(position));
    match next {
        Some(0) => select_slot(loadout, catalog, origin, None),
        Some(position) => select_slot(loadout, catalog, origin, Some(position - 1)),
        None => Ok(()),
    }
}

fn is_tool(catalog: &ItemCatalog, id: &str) -> bool {
    catalog
        .get(id)
        .is_some_and(|def| def.category == ItemCategory::Tool && def.tool.is_some())
}

/// Brings `equipped` in step with `loadout.hands`: the mirrored item's state goes back
/// into the loadout, then the mirror follows the hands. Returns whether the loadout
/// changed. See the [module docs](self).
pub fn sync_hands(loadout: &mut Loadout, equipped: &mut Equipped, catalog: &ItemCatalog) -> bool {
    let mut changed = false;
    if let Some(mirror) = equipped.item()
        && let Some(item) = item_mut(loadout, mirror.instance.uid)
        && item.state != mirror.instance.state
    {
        item.state = mirror.instance.state;
        changed = true;
    }
    let hands_uid = loadout.hands.as_ref().map(|item| item.uid);
    let mirror_uid = equipped.item().map(|item| item.instance.uid);
    if hands_uid != mirror_uid {
        equipped.0 = loadout.hands.as_ref().and_then(|item| {
            catalog
                .def_of(item)
                .and_then(|def| EquippedItem::from_def(def, item.clone()))
        });
    }
    changed
}

/// [`sync_hands`] for every run player, after the use pipeline.
pub fn sync_equipment(
    catalog: Catalog,
    mut players: Query<(&mut PlayerLoadout, &mut Equipped), With<RunPlayer>>,
) {
    for (mut loadout, mut equipped) in &mut players {
        // Through `bypass_change_detection` so a frame without changes doesn't mark them.
        let mirror_before = equipped.bypass_change_detection().clone();
        if sync_hands(
            loadout.bypass_change_detection(),
            equipped.bypass_change_detection(),
            catalog.get(),
        ) {
            loadout.set_changed();
        }
        if *equipped.bypass_change_detection() != mirror_before {
            equipped.set_changed();
        }
    }
}

/// Takes a used-up tool out of the loadout too, so it isn't banked.
pub fn remove_depleted(
    depleted: On<EquipmentDepleted>,
    mut players: Query<(&mut PlayerLoadout, Option<&mut HandsOrigin>)>,
) {
    if !depleted.removed {
        return;
    }
    let Ok((mut loadout, origin)) = players.get_mut(depleted.user) else {
        return;
    };
    if remove_item(&mut loadout, depleted.item.uid).is_some()
        && let Some(mut origin) = origin
    {
        origin.0 = None;
    }
}

/// [`CycleEquipped`] (wheel, Q) while playing.
pub fn cycle_on_input(
    fire: On<bevy_enhanced_input::prelude::Fire<CycleEquipped>>,
    state: Res<State<RunState>>,
    catalog: Catalog,
    mut players: Query<(&mut PlayerLoadout, Option<&mut HandsOrigin>), With<RunPlayer>>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    if !state.is_playing() || fire.value == 0.0 {
        return;
    }
    let Ok((mut loadout, origin)) = players.get_mut(fire.context) else {
        return;
    };
    let mut slot = origin.as_deref().and_then(|origin| origin.0);
    let mut work = loadout.0.clone();
    match cycle_hands(&mut work, catalog.get(), &mut slot, fire.value) {
        Ok(()) => {
            if work != loadout.0 {
                loadout.0 = work;
            }
            set_origin(&mut commands, fire.context, origin, slot);
        }
        Err(error) => notice.show(error.notice()),
    }
}

/// Number keys 1–3 select a belt slot while playing (not with the inventory open).
pub fn number_keys(
    keys: Res<ButtonInput<KeyCode>>,
    catalog: Catalog,
    mut players: Query<(Entity, &mut PlayerLoadout, Option<&mut HandsOrigin>), With<RunPlayer>>,
    mut notice: ResMut<HudNotice>,
    mut commands: Commands,
) {
    const KEYS: [KeyCode; TOOL_BELT_SLOTS] = [KeyCode::Digit1, KeyCode::Digit2, KeyCode::Digit3];
    let Some(slot) = KEYS.iter().position(|&key| keys.just_pressed(key)) else {
        return;
    };
    for (player, mut loadout, origin) in &mut players {
        let mut current = origin.as_deref().and_then(|origin| origin.0);
        let mut work = loadout.0.clone();
        match select_slot(&mut work, catalog.get(), &mut current, Some(slot)) {
            Ok(()) => {
                loadout.0 = work;
                set_origin(&mut commands, player, origin, current);
            }
            Err(MoveError::NothingToEquip) => {
                notice.show(format!("Belt slot {} is empty", slot + 1))
            }
            Err(error) => notice.show(error.notice()),
        }
    }
}

fn set_origin(
    commands: &mut Commands,
    player: Entity,
    origin: Option<Mut<HandsOrigin>>,
    slot: Option<usize>,
) {
    match origin {
        Some(mut origin) => origin.set_if_neq(HandsOrigin(slot)),
        None => {
            commands.entity(player).insert(HandsOrigin(slot));
            true
        }
    };
}
