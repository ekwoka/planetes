//! GCMouse capture and the [`AccumulatedMouseMotion`] override.
//!
//! GC handlers (on their default `handlerQueue`) and the connect observer run on the
//! main queue, which winit's run loop services between frames, so they only share
//! [`GcPending`] with the override through a mutex.

use std::ffi::c_float;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, PoisonError};

use bevy_app::prelude::*;
use bevy_ecs::prelude::*;
use bevy_ecs::system::NonSendMarker;
use bevy_input::mouse::AccumulatedMouseMotion;
use bevy_math::Vec2;
use bevy_time::{Real, Time};
use bevy_window::{CursorGrabMode, CursorOptions, PrimaryWindow};
use block2::RcBlock;
use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue};
use objc2_game_controller::{GCMouse, GCMouseDidConnectNotification, GCMouseInput};
use tracing::{debug, info, warn};

use crate::source::{MotionSource, SourceSelector, gc_to_winit};
use crate::{GC_STARVATION_SECONDS, GcMotionOverride, GcMouseSettings};

pub(crate) fn build(app: &mut App) {
    app.init_resource::<GcShared>();
    app.add_systems(Startup, start_gc_capture);
    app.add_systems(PreUpdate, use_gc_motion.in_set(GcMotionOverride));
}

/// GC motion received since [`use_gc_motion`] last drained it, in GC's convention.
#[derive(Debug, Default)]
struct GcPending {
    sum: Vec2,
    /// Whether any handler call arrived, even one with a zero delta.
    received: bool,
}

/// [`GcPending`], shared with the Objective-C handlers.
#[derive(Resource, Clone, Default)]
struct GcShared(Arc<Mutex<GcPending>>);

impl GcShared {
    fn with<R>(&self, f: impl FnOnce(&mut GcPending) -> R) -> R {
        // Never panic here: this also runs inside Objective-C blocks.
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Attaches the motion handler to the mice connected now and to every mouse that connects
/// later.
///
/// GameController usually posts a connect notification for each mouse shortly after
/// launch, but mice it discovered before the observer was registered only show up in
/// `GCMouse.mice`, hence the initial attach.
fn start_gc_capture(shared: Res<GcShared>, _main_thread: NonSendMarker) {
    attach_handlers(&shared);

    let shared = shared.clone();
    let block = RcBlock::new(move |_: NonNull<NSNotification>| attach_handlers(&shared));
    // SAFETY: the notification name is a constant `NSString` exported by
    // GameController.framework. No object filter; the block only captures a `Send` `Arc`
    // and runs on the main queue. The center copies the block and keeps the observer
    // registered for the app's lifetime, so the returned token can be dropped.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(GCMouseDidConnectNotification),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &block,
        );
    }
}

/// Sets a fresh `mouseMovedHandler` on every mouse in `GCMouse.mice`, replacing any
/// previous one, so it can run any number of times. Main thread only.
fn attach_handlers(shared: &GcShared) {
    let handler_shared = shared.clone();
    let handler: RcBlock<dyn Fn(NonNull<GCMouseInput>, c_float, c_float)> =
        RcBlock::new(move |_: NonNull<GCMouseInput>, dx: c_float, dy: c_float| {
            handler_shared.with(|pending| {
                pending.sum += Vec2::new(dx, dy);
                pending.received = true;
            });
        });

    // SAFETY: called on the main thread (a `NonSendMarker` system or a main-queue observer).
    let mice = unsafe { GCMouse::mice() };
    for mouse in &mice {
        // SAFETY: `mouseInput` is a plain getter; the setter copies the handler block, so
        // dropping our `RcBlock` afterwards is fine.
        unsafe {
            if let Some(input) = mouse.mouseInput() {
                input.setMouseMovedHandler(RcBlock::as_ptr(&handler));
            }
        }
    }
    debug!(
        "GCMouse: motion handlers attached ({} connected)",
        mice.count()
    );
}

/// Drains this frame's GC motion and, while locked and GC is the source, writes it over
/// [`AccumulatedMouseMotion`].
fn use_gc_motion(
    shared: Res<GcShared>,
    settings: Res<GcMouseSettings>,
    cursor: Query<&CursorOptions, With<PrimaryWindow>>,
    time: Res<Time<Real>>,
    mut accumulated: ResMut<AccumulatedMouseMotion>,
    mut selector: Local<SourceSelector>,
    mut was_locked: Local<bool>,
) {
    // Always drain, so motion from while unlocked never reaches a locked frame.
    let gc = shared.with(std::mem::take);
    let locked = cursor
        .single()
        .is_ok_and(|cursor| cursor.grab_mode == CursorGrabMode::Locked);
    let lock_start = locked && !*was_locked;
    *was_locked = locked;

    if let Some(source) = selector.update(
        gc.received,
        accumulated.delta != Vec2::ZERO,
        locked && !lock_start,
        time.delta_secs(),
    ) {
        match source {
            MotionSource::GameController => info!("Mouse look: using GCMouse motion"),
            MotionSource::Winit => warn!(
                "Mouse look: falling back to winit motion (no GCMouse motion for \
                 {GC_STARVATION_SECONDS} s while the cursor was locked)"
            ),
        }
    }

    if locked && selector.source() == MotionSource::GameController {
        // On the lock-start frame GC's motion is from before the lock and winit's is in
        // another unit, so the camera gets nothing.
        accumulated.delta = if lock_start {
            Vec2::ZERO
        } else {
            gc_to_winit(gc.sum, settings.motion_scale)
        };
    }
}
