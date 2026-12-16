//! Mouse capture while playing.
//!
//! The cursor is captured (locked and hidden) while the game is being played and
//! released whenever a menu is open, the window loses focus or the app has turned
//! capture off ([`CaptureAllowed`]). All of that is decided in one system,
//! [`sync_cursor_capture`], which also switches [`PlayerInput`] on and off so player
//! input only acts while the cursor is captured.
//!
//! Menus don't touch the cursor themselves: they set [`MenuState`] and this module
//! does the rest. Modes that aren't menus but still need the mouse (an editor's edit
//! mode, say) clear [`CaptureAllowed`] from a system in [`CursorSystems::Gate`], which
//! runs before the capture is decided in the same frame.

use bevy_app::{App, PreUpdate};
use bevy_ecs::{
    entity::Entity,
    message::MessageReader,
    query::With,
    resource::Resource,
    schedule::{IntoScheduleConfigs, SystemSet, common_conditions::resource_equals},
    system::{Commands, Query, Res, ResMut, Single},
};
use bevy_enhanced_input::prelude::{ContextActivity, EnhancedInputSystems};
use bevy_gc_mouse::GcMotionOverride;
use bevy_input::{
    ButtonInput, InputSystems, gamepad::Gamepad, keyboard::KeyCode, mouse::MouseButton,
};
use bevy_state::{
    app::AppExtStates,
    state::{NextState, State, States},
};
use bevy_window::{CursorGrabMode, CursorOptions, PrimaryWindow, Window, WindowFocused};

use crate::PlayerInput;

/// Registers [`MenuState`], [`CaptureAllowed`], the placeholder pause menu and cursor
/// capture.
///
/// Needs bevy_state's `StatesPlugin` (part of `DefaultPlugins`).
pub fn plugin(app: &mut App) {
    app.init_state::<MenuState>();
    app.init_resource::<CaptureAllowed>();

    app.configure_sets(
        PreUpdate,
        (CursorSystems::Gate, CursorSystems::Capture)
            .chain()
            .after(InputSystems)
            // Player input must see this frame's `ContextActivity`.
            .before(EnhancedInputSystems::Update),
    );
    let placeholder_pause_menu =
        placeholder_pause_menu.run_if(resource_equals(CaptureAllowed(true)));
    app.add_systems(
        PreUpdate,
        (placeholder_pause_menu, sync_cursor_capture)
            .chain()
            .in_set(CursorSystems::Capture),
    );
    // The GCMouse override (macOS) sees this frame's lock state, so its lock-start frame
    // is the one in which the lock is requested here, and runs before BEI reads
    // `AccumulatedMouseMotion` for `Binding::mouse_motion()`.
    app.configure_sets(
        PreUpdate,
        GcMotionOverride
            .after(CursorSystems::Capture)
            .before(EnhancedInputSystems::Update),
    );
}

/// System sets of cursor capture, in [`PreUpdate`], after input is read and before
/// bevy_enhanced_input evaluates actions.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CursorSystems {
    /// Where the app writes [`CaptureAllowed`], so the capture decision of the same frame
    /// sees it.
    Gate,
    /// The placeholder pause menu and [`sync_cursor_capture`].
    Capture,
}

/// Whether a menu that needs the mouse is open.
///
/// Any menu (pause, inventory, settings, ...) should set this to [`MenuState::Open`]
/// while it is shown and back to [`MenuState::Closed`] when it is dismissed. While it
/// is open the cursor is released and visible and player input is switched off.
/// Systems that should only run during play can use `run_if(in_state(MenuState::Closed))`.
#[derive(States, Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum MenuState {
    /// No menu is open; the game has the mouse.
    #[default]
    Closed,
    /// A menu is open and has the mouse.
    Open,
}

/// Whether the game is in play mode, as opposed to a mode of the app that counts as being
/// in a menu (an editor's edit mode, for example). `true` by default.
///
/// While `false` the cursor is released and the placeholder pause menu doesn't react to
/// Escape. Write it in [`CursorSystems::Gate`].
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureAllowed(pub bool);

impl Default for CaptureAllowed {
    fn default() -> Self {
        Self(true)
    }
}

/// PLACEHOLDER until a real pause menu exists: Escape toggles [`MenuState`], and a left
/// click into the window closes it again. Only runs while [`CaptureAllowed`].
///
/// Replace this with the pause menu, which should set [`MenuState`] the same way.
fn placeholder_pause_menu(
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    window: Single<&Window, With<PrimaryWindow>>,
    menu: Res<State<MenuState>>,
    mut next_menu: ResMut<NextState<MenuState>>,
) {
    let open = *menu.get() == MenuState::Open;
    if keys.just_pressed(KeyCode::Escape) {
        next_menu.set(if open {
            MenuState::Closed
        } else {
            MenuState::Open
        });
    } else if open && window.focused && mouse.just_pressed(MouseButton::Left) {
        next_menu.set(MenuState::Closed);
    }
}

/// The single place that decides whether the game has the mouse.
///
/// The cursor is captured while the menu is closed, the primary window is focused and
/// [`CaptureAllowed`] is set. Otherwise it is released and shown, which also means it is
/// recaptured as soon as the window gets focus back (e.g. after alt-tab).
///
/// [`PlayerInput`] is only active while the cursor is captured, so mouse motion doesn't
/// turn the camera and clicks don't pull or throw while the cursor is free. When it is
/// turned back on, it waits until no key, mouse button or gamepad button is held: an
/// input that started while the context was off would otherwise fire `Press` actions
/// as if freshly pressed (e.g. the click that recaptured the cursor would also throw,
/// or a Space held through Escape would jump). Once active, held inputs don't turn it
/// off again. An inactive context doesn't evaluate its conditions at all, so the
/// custom conditions in this crate keep their state while it is off.
///
/// [`MenuState`] changes made earlier in this frame apply in `StateTransition`, which
/// runs after `PreUpdate`, so they are picked up one frame later.
pub fn sync_cursor_capture(
    mut commands: Commands,
    window: Single<(Entity, &mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    menu: Res<State<MenuState>>,
    allowed: Res<CaptureAllowed>,
    mut focus_events: MessageReader<WindowFocused>,
    keys: Res<ButtonInput<KeyCode>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    gamepads: Query<&Gamepad>,
    players: Query<(Entity, &ContextActivity<PlayerInput>)>,
) {
    let (window_entity, mut window, mut cursor) = window.into_inner();

    // bevy_winit releases held keys when the window loses keyboard focus, but not mouse
    // buttons. A mouse button released while unfocused (e.g. a drag that ends over
    // another app) would then stay pressed forever and keep player input off below.
    // Only the last focus change of the frame counts, so a click that refocuses the
    // window in the same frame isn't dropped.
    let lost_focus = focus_events
        .read()
        .filter(|event| event.window == window_entity)
        .last()
        .is_some_and(|event| !event.focused);
    if lost_focus && mouse.get_pressed().len() > 0 {
        mouse.release_all();
    }

    let capture = *menu.get() == MenuState::Closed && window.focused && allowed.0;

    // `Locked` keeps the cursor in place and only reports motion, which is what a
    // first-person camera wants. Where the platform can't lock (X11), bevy_winit falls
    // back to `Confined` by itself. Don't use `Confined` directly: macOS doesn't
    // support it and would leave the cursor free.
    let (grab_mode, visible) = if capture {
        (CursorGrabMode::Locked, false)
    } else {
        (CursorGrabMode::None, true)
    };
    // Only write on change: bevy_winit re-applies the grab whenever `CursorOptions`
    // is marked changed.
    if cursor.grab_mode != grab_mode || cursor.visible != visible {
        // `Locked` holds the cursor wherever it is (macOS freezes it, Windows clips it to
        // its current pixel), but it is only hidden over the window. If capture starts
        // with the cursor outside the window, it would sit visibly over another app and
        // the next click would go there. Move it to the window's centre first.
        //
        // bevy_winit applies both in `Last`, `changed_windows` (cursor position) before
        // `changed_cursor_options` (grab), so the move lands before the lock. That
        // order matters on macOS, where moving the cursor also unlocks it.
        if grab_mode == CursorGrabMode::Locked && cursor.grab_mode != CursorGrabMode::Locked {
            let centre = window.size() / 2.0;
            window.set_cursor_position(Some(centre));
        }
        cursor.grab_mode = grab_mode;
        cursor.visible = visible;
    }

    // Keyboard keys are already released on focus loss (see above), and gamepad state
    // doesn't depend on window focus, and a disconnected gamepad loses its `Gamepad`
    // component, so none of these can get stuck pressed.
    let any_input_held = keys.get_pressed().len() > 0
        || mouse.get_pressed().len() > 0
        || gamepads
            .iter()
            .any(|gamepad| gamepad.get_pressed().next().is_some());
    for (player, activity) in &players {
        let active = capture && (**activity || !any_input_held);
        if **activity != active {
            commands
                .entity(player)
                .insert(ContextActivity::<PlayerInput>::new(active));
        }
    }
}
