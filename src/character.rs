use avian3d::collision::collider::Collider;
use bevy::prelude::*;
use bevy_ahoy::{
    CharacterController,
    input::{Jump, Movement, RotateCamera},
};
use bevy_enhanced_input::{
    action::{Action, relationship::Actions},
    binding::{Binding, relationship::Bindings},
    modifier::dead_zone::DeadZone,
    preset::{
        axial::{left_stick, right_stick},
        cardinal::wasd_keys,
    },
};

#[derive(Component, Default, Clone)]
pub struct PlayerInput;

pub fn player() -> impl Scene {
    bsn! {
        CharacterController
        Collider::capsule(1.0, 2.0)
        Transform::from_xyz(0.0, 10.0, 0.0)
        PlayerInput
        Actions<PlayerInput> [
            Action::<Movement>::new()
            DeadZone
            Bindings [
               {wasd_keys()}
               --
               {left_stick()}
            ]
            --
            Action::<Jump>::new()
            Bindings [
                Binding(KeyCode::Space)
                --
                Binding(GamepadButton::South)
            ]
            --
            Action::<RotateCamera>::new()
            Bindings [
                Binding::mouse_motion()
                --
                {right_stick()}
            ]
        ]
    }
}
