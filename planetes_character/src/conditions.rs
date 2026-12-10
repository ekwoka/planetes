//! The player's custom input conditions and the observers that drive them from the
//! pickup actor's [`Holding`] component.

use bevy_ahoy::{
    camera::CharacterControllerCameraOf, input::AccumulatedInput, pickup::interaction::Holding,
};
use bevy_ecs::{
    component::Component,
    lifecycle::{Add, Remove},
    observer::On,
    system::Query,
};
use bevy_enhanced_input::{
    action::relationship::Actions,
    prelude::{
        ActionValue, ActionsQuery, ConditionKind, ContextTime, InputCondition, TriggerState,
    },
};

use crate::PlayerInput;

/// Blocker condition that keeps an action from firing while the player holds a prop.
///
/// Used on [`Jump`](bevy_ahoy::input::Jump): ahoy turns every `Fire<Jump>` into a buffered jump in
/// [`AccumulatedInput::jumped`], so blocking the action itself is the cleanest cut-off.
/// The flag is flipped by observers on the pickup actor's [`Holding`] component, and a
/// [`ConditionKind::Blocker`] condition forces the action to [`TriggerState::None`]
/// without otherwise changing how its bindings evaluate.
#[derive(Component, Debug, Default, Clone)]
pub struct BlockedWhileHolding {
    holding: bool,
}

impl InputCondition for BlockedWhileHolding {
    fn evaluate(
        &mut self,
        _actions: &ActionsQuery,
        _time: &ContextTime,
        _value: ActionValue,
    ) -> TriggerState {
        if self.holding {
            TriggerState::None
        } else {
            TriggerState::Fired
        }
    }

    fn kind(&self) -> ConditionKind {
        ConditionKind::Blocker
    }
}

/// Blocker condition that, once a prop leaves the player's hands, keeps the action
/// blocked until its input has been released.
///
/// avian_pickup only puts a 0.5 s cooldown on `Pull` after a drop/throw, so without this
/// holding the button that dropped a prop would grab it again half a second later.
/// Source debounces the button the same way.
#[derive(Component, Debug, Clone)]
pub struct RequireReleaseAfterHold {
    armed: bool,
}

impl Default for RequireReleaseAfterHold {
    fn default() -> Self {
        Self { armed: true }
    }
}

impl InputCondition for RequireReleaseAfterHold {
    fn evaluate(
        &mut self,
        _actions: &ActionsQuery,
        _time: &ContextTime,
        value: ActionValue,
    ) -> TriggerState {
        if !value.as_bool() {
            self.armed = true;
        }
        if self.armed {
            TriggerState::Fired
        } else {
            TriggerState::None
        }
    }

    fn kind(&self) -> ConditionKind {
        ConditionKind::Blocker
    }
}

/// When the player's camera starts holding a prop: block jumping and drop any jump
/// that ahoy already buffered, so it can't fire the moment the prop is picked up.
pub(crate) fn on_pickup(
    add: On<Add<Holding>>,
    cameras: Query<&CharacterControllerCameraOf>,
    mut accumulated: Query<&mut AccumulatedInput>,
    players: Query<&Actions<PlayerInput>>,
    mut jump_blocks: Query<&mut BlockedWhileHolding>,
) {
    let Ok(camera_of) = cameras.get(add.entity) else {
        return;
    };
    let player = camera_of.character_controller;
    if let Ok(mut accumulated) = accumulated.get_mut(player) {
        accumulated.jumped = None;
    }
    let Ok(actions) = players.get(player) else {
        return;
    };
    for action in actions {
        if let Ok(mut block) = jump_blocks.get_mut(action) {
            block.holding = true;
        }
    }
}

/// When the player's camera stops holding a prop (dropped, thrown, or the hold broke):
/// re-enable jumping and require the pull button to be released before pulling again.
pub(crate) fn on_release(
    remove: On<Remove<Holding>>,
    cameras: Query<&CharacterControllerCameraOf>,
    players: Query<&Actions<PlayerInput>>,
    mut jump_blocks: Query<&mut BlockedWhileHolding>,
    mut pull_gates: Query<&mut RequireReleaseAfterHold>,
) {
    let Ok(camera_of) = cameras.get(remove.entity) else {
        return;
    };
    let Ok(actions) = players.get(camera_of.character_controller) else {
        return;
    };
    for action in actions {
        if let Ok(mut block) = jump_blocks.get_mut(action) {
            block.holding = false;
        }
        if let Ok(mut gate) = pull_gates.get_mut(action) {
            gate.armed = false;
        }
    }
}
