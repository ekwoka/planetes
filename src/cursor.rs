//! Mouse capture while playing.
//!
//! The cursor is captured (locked and hidden) while the game is being played and
//! released whenever a menu is open or the window loses focus. All of that is decided
//! in one system, [`sync_cursor_capture`], which also switches [`PlayerInput`] on and
//! off so player input only acts while the cursor is captured.
//!
//! Menus don't touch the cursor themselves: they set [`MenuState`] and this module
//! does the rest.

#[cfg(not(feature = "editor"))]
use std::marker::PhantomData;

use bevy::{
    input::InputSystems,
    prelude::*,
    window::{CursorGrabMode, CursorOptions, PrimaryWindow, WindowFocused},
};
use bevy_enhanced_input::prelude::{ContextActivity, EnhancedInputSystems};
use bevy_gc_mouse::GcMotionOverride;
#[cfg(feature = "editor")]
use planetes_editor::EditorMode;

use planetes_character::PlayerInput;

/// Registers [`MenuState`], the placeholder pause menu and cursor capture.
pub fn plugin(app: &mut App) {
    app.init_state::<MenuState>();

    let placeholder_pause_menu = placeholder_pause_menu.run_if(in_play_mode);
    app.add_systems(
        PreUpdate,
        (placeholder_pause_menu, sync_cursor_capture)
            .chain()
            .after(InputSystems)
            // Player input must see this frame's `ContextActivity`.
            .before(EnhancedInputSystems::Update),
    );
    // The GCMouse override (macOS) sees this frame's lock state, so its lock-start frame
    // is the one in which the lock is requested here, and runs before BEI reads
    // `AccumulatedMouseMotion` for `Binding::mouse_motion()`.
    app.configure_sets(
        PreUpdate,
        GcMotionOverride
            .after(sync_cursor_capture)
            .before(EnhancedInputSystems::Update),
    );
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

/// PLACEHOLDER until a real pause menu exists: Escape toggles [`MenuState`], and a left
/// click into the window closes it again.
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

/// System parameter [`in_play_mode`] needs: the editor's mode with the `editor` feature,
/// nothing without it.
#[cfg(feature = "editor")]
type PlayModeParam<'w> = Option<Res<'w, State<EditorMode>>>;
#[cfg(not(feature = "editor"))]
type PlayModeParam<'w> = PhantomData<&'w ()>;

/// Whether the game is in play mode, as opposed to the editor's edit mode, which counts
/// as being in a menu. Always true without the `editor` feature.
#[cfg(feature = "editor")]
fn in_play_mode(editor: PlayModeParam) -> bool {
    editor.is_some_and(|mode| *mode.get() == EditorMode::View)
}

#[cfg(not(feature = "editor"))]
fn in_play_mode(_: PlayModeParam) -> bool {
    true
}

/// The single place that decides whether the game has the mouse.
///
/// The cursor is captured while the menu is closed, the primary window is focused and
/// (with the `editor` feature) the editor is in [`EditorMode::View`]. Otherwise it is
/// released and shown, which also means it is recaptured as soon as the window gets
/// focus back (e.g. after alt-tab).
///
/// [`PlayerInput`] is only active while the cursor is captured, so mouse motion doesn't
/// turn the camera and clicks don't pull or throw while the cursor is free. When it is
/// turned back on, it waits until no key, mouse button or gamepad button is held: an
/// input that started while the context was off would otherwise fire `Press` actions
/// as if freshly pressed (e.g. the click that recaptured the cursor would also throw,
/// or a Space held through Escape would jump). Once active, held inputs don't turn it
/// off again. An inactive context doesn't evaluate its conditions at all, so the
/// custom conditions in `planetes_character` keep their state while it is off.
///
/// [`MenuState`] changes made earlier in this frame apply in `StateTransition`, which
/// runs after `PreUpdate`, so they are picked up one frame later.
fn sync_cursor_capture(
    mut commands: Commands,
    window: Single<(Entity, &mut Window, &mut CursorOptions), With<PrimaryWindow>>,
    menu: Res<State<MenuState>>,
    play_mode: PlayModeParam,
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

    let capture = *menu.get() == MenuState::Closed && window.focused && in_play_mode(play_mode);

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
