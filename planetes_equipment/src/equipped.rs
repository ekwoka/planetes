//! [`Equipped`]: the item in the user's hands.

use bevy_ecs::component::Component;
use planetes_items::{ItemDef, ItemInstance, ToolParams};

/// What a user (the player) has in their hands: at most one tool.
///
/// **On the player entity**, the one with `Actions<PlayerInput>`, not on its camera. The
/// use actions fire on the player (it is the input context), the loadout it comes from
/// is the character's, and it must outlive camera changes (a third-person camera later).
/// The camera only matters as where the use ray starts and as avian_pickup's actor, and
/// the plugin finds it through ahoy's `CharacterControllerCamera` relationship. The
/// plugin makes `Equipped` a required component of `PlayerInput`, so every player has
/// one (empty by default).
///
/// Holding a tool here is not the same as holding a prop with avian_pickup: see the
/// [hands rule](crate#hands-rule).
///
/// The game moves items in and out (from the tool belt, on cycling) with
/// [`equip`](Self::equip) and [`unequip`](Self::unequip); this crate only spends charge
/// and, for tools [consumed when empty](ToolParams::consumed_when_empty), clears it.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct Equipped(pub Option<EquippedItem>);

/// An equipped item: its instance (which carries the charge) and its tool params.
///
/// The params are copied from the item's [`ItemDef::tool`] at equip time, so the use
/// pipeline never needs the catalog asset, and a catalog reload can't change a tool
/// mid-use. Only tools can be equipped; ballistic weapons will widen this when they
/// arrive.
#[derive(Clone, Debug, PartialEq)]
pub struct EquippedItem {
    /// The item. Its [`ItemState::charge`](planetes_items::ItemState::charge) is the
    /// tool's charge, always `Some` while equipped (see [`EquippedItem::new`]).
    pub instance: ItemInstance,
    /// The tool params of the item's def.
    pub tool: ToolParams,
}

impl EquippedItem {
    /// `instance` as a tool with `tool` params.
    ///
    /// An instance without a charge (made by hand rather than from its def) starts full,
    /// as [`ItemDef::initial_state`] would have it.
    pub fn new(mut instance: ItemInstance, tool: ToolParams) -> Self {
        instance.state.charge.get_or_insert(tool.max_charge);
        Self { instance, tool }
    }

    /// `instance` with the tool params of its `def`, or `None` if `def` isn't a tool.
    pub fn from_def(def: &ItemDef, instance: ItemInstance) -> Option<Self> {
        def.tool.map(|tool| Self::new(instance, tool))
    }

    /// Charge left (fuel, battery, patches).
    pub fn charge(&self) -> f32 {
        self.instance.state.charge.unwrap_or(0.0)
    }

    /// Charge left as a fraction of [`ToolParams::max_charge`], for the HUD.
    pub fn charge_fraction(&self) -> f32 {
        if self.tool.max_charge > 0.0 {
            (self.charge() / self.tool.max_charge).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

impl Equipped {
    /// Puts `item` in the hands, returning what was there before.
    pub fn equip(&mut self, item: EquippedItem) -> Option<EquippedItem> {
        self.0.replace(item)
    }

    /// Empties the hands, returning what was in them.
    pub fn unequip(&mut self) -> Option<EquippedItem> {
        self.0.take()
    }

    /// The equipped item, if any.
    pub fn item(&self) -> Option<&EquippedItem> {
        self.0.as_ref()
    }

    /// Whether nothing is equipped.
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// Charge left in the equipped item, if any.
    pub fn charge(&self) -> Option<f32> {
        self.item().map(EquippedItem::charge)
    }
}
