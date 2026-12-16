//! [`BlockedWhileEquipped`]: the half of the hands rule that lives in input, keeping the
//! pull button from pulling while a tool is equipped.

use bevy_ecs::{component::Component, system::Query};
use bevy_enhanced_input::{
    action::relationship::Actions,
    prelude::{
        ActionValue, ActionsQuery, ConditionKind, ContextTime, InputCondition, TriggerState,
    },
};
use planetes_character::PlayerInput;

use crate::Equipped;

/// Blocker condition that keeps an action from firing while its context has something
/// [`Equipped`].
///
/// The plugin makes it a required component of ahoy's `Action<PullObject>`, so every pull
/// action gets one without `planetes_character` knowing this crate exists, and keeps its
/// flag in sync with the player's [`Equipped`] every frame before input is evaluated.
/// Like `planetes_character`'s `BlockedWhileHolding`, a [`ConditionKind::Blocker`] forces
/// the action to [`TriggerState::None`] without changing how its bindings evaluate, so a
/// pull in progress stops the frame a tool is equipped.
///
/// Drop is deliberately left alone: equipping while holding a prop must still let you
/// put the prop down.
#[derive(Component, Debug, Default, Clone)]
pub struct BlockedWhileEquipped {
    equipped: bool,
}

impl BlockedWhileEquipped {
    /// Whether the action is currently blocked.
    pub fn is_blocking(&self) -> bool {
        self.equipped
    }
}

impl InputCondition for BlockedWhileEquipped {
    fn evaluate(
        &mut self,
        _actions: &ActionsQuery,
        _time: &ContextTime,
        _value: ActionValue,
    ) -> TriggerState {
        if self.equipped {
            TriggerState::None
        } else {
            TriggerState::Fired
        }
    }

    fn kind(&self) -> ConditionKind {
        ConditionKind::Blocker
    }
}

/// Copies "something is equipped" into every [`BlockedWhileEquipped`] among the player's
/// actions.
///
/// Polled rather than driven by change detection or hooks: it has to notice the
/// [`Equipped`] component being removed as well as its value changing, there is one
/// player, and it only writes a flag that changed. A player without [`Equipped`] counts as
/// empty-handed.
pub(crate) fn sync_blocked_while_equipped(
    players: Query<(Option<&Equipped>, &Actions<PlayerInput>)>,
    mut blocks: Query<&mut BlockedWhileEquipped>,
) {
    for (equipped, actions) in &players {
        let equipped = equipped.is_some_and(|equipped| !equipped.is_empty());
        for action in actions {
            if let Ok(mut block) = blocks.get_mut(action)
                && block.equipped != equipped
            {
                block.equipped = equipped;
            }
        }
    }
}
