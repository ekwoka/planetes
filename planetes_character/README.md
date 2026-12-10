# planetes_character

The Planetes player character: its scene and its input context.

`player()` is a `bevy_ahoy` `CharacterController` with a capsule collider on `PLAYER_LAYER` and the `PlayerInput` actions (move, jump, look, pull, drop, throw) bound to keyboard, mouse and gamepad. `plugin` registers `PlayerInput`, the input conditions that block jumping while a prop is held and make the pull button be released after a drop, and `bevy_gc_mouse`'s raw mouse look on macOS.

```rust
use bevy::prelude::*;
use bevy_enhanced_input::prelude::EnhancedInputPlugin;

app.add_plugins((EnhancedInputPlugin, PhysicsPlugins::default(), AhoyPlugins::default()))
    // After EnhancedInputPlugin, during plugin build.
    .add_plugins(planetes_character::plugin);

commands.spawn_scene(bsn! {
    @planetes_character::player()
    CharacterControllerCamera [ Camera3d ]
});
```

The player has no camera of its own: the app adds one through ahoy's `CharacterControllerCamera`, and that camera is the pickup actor. Pickup tuning, cursor capture (switching `PlayerInput` on and off) and ordering `bevy_gc_mouse::GcMotionOverride` are up to the app. See the crate docs (`cargo doc -p planetes_character --open`) for the bindings table.

Depends directly only on the Bevy subcrates it uses, not the `bevy` umbrella crate (though its dependencies `bevy_enhanced_input`, `bevy_ahoy` and `avian3d` still pull the umbrella in).
