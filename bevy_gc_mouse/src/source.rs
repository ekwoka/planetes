//! Platform-independent logic: choosing the motion source and converting GC deltas.

use bevy_math::Vec2;

use crate::{GC_STARVATION_FRAMES, GC_STARVATION_SECONDS, GC_Y_SIGN};

/// Where [`AccumulatedMouseMotion`](bevy_input::mouse::AccumulatedMouseMotion) comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MotionSource {
    Winit,
    GameController,
}

/// Converts a GC delta to winit's convention: Y flipped by [`GC_Y_SIGN`], then scaled.
pub(crate) fn gc_to_winit(delta: Vec2, scale: f32) -> Vec2 {
    Vec2::new(delta.x, delta.y * GC_Y_SIGN) * scale
}

/// Picks the motion source frame by frame, as described in the
/// [crate docs](crate#choosing-the-source).
///
/// Any GC callback, locked or not, selects GC and resets the starvation count. Only
/// counted frames (locked, past the lock-start frame) with winit motion but no GC
/// callback add to it.
#[derive(Debug, Default)]
pub(crate) struct SourceSelector {
    gc_live: bool,
    starved_seconds: f32,
    starved_frames: u32,
}

impl SourceSelector {
    pub(crate) fn source(&self) -> MotionSource {
        if self.gc_live {
            MotionSource::GameController
        } else {
            MotionSource::Winit
        }
    }

    /// Feeds one frame of duration `dt`. Returns the new source if it changed.
    pub(crate) fn update(
        &mut self,
        gc_received: bool,
        winit_moved: bool,
        counted: bool,
        dt: f32,
    ) -> Option<MotionSource> {
        let before = self.source();
        if gc_received {
            self.gc_live = true;
            self.starved_seconds = 0.0;
            self.starved_frames = 0;
        } else if self.gc_live && counted && winit_moved {
            self.starved_seconds += dt;
            self.starved_frames += 1;
            if self.starved_seconds >= GC_STARVATION_SECONDS
                && self.starved_frames >= GC_STARVATION_FRAMES
            {
                self.gc_live = false;
                self.starved_seconds = 0.0;
                self.starved_frames = 0;
            }
        }
        let after = self.source();
        (after != before).then_some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn conversion_flips_y_and_scales() {
        let gc = Vec2::new(3.0, 2.0);
        assert_eq!(
            gc_to_winit(gc, 0.25),
            Vec2::new(3.0, 2.0 * GC_Y_SIGN) * 0.25
        );
    }

    #[test]
    fn stays_on_winit_without_gc_callbacks() {
        let mut selector = SourceSelector::default();
        for _ in 0..600 {
            assert_eq!(selector.update(false, true, true, DT), None);
        }
        assert_eq!(selector.source(), MotionSource::Winit);
    }

    #[test]
    fn first_gc_callback_switches_to_gc_even_while_unlocked() {
        let mut selector = SourceSelector::default();
        assert_eq!(
            selector.update(true, false, false, DT),
            Some(MotionSource::GameController)
        );
        assert_eq!(selector.update(true, true, true, DT), None);
    }

    #[test]
    fn sustained_winit_only_motion_falls_back_once() {
        let mut selector = SourceSelector::default();
        selector.update(true, true, true, DT);
        let frames = (GC_STARVATION_SECONDS / DT).ceil() as u32 + 1;
        let switches: Vec<_> = (0..frames)
            .filter_map(|_| selector.update(false, true, true, DT))
            .collect();
        assert_eq!(switches, [MotionSource::Winit]);
        // A later callback brings GC back.
        assert_eq!(
            selector.update(true, true, true, DT),
            Some(MotionSource::GameController)
        );
    }

    #[test]
    fn starvation_needs_counted_frames_with_winit_motion() {
        let mut selector = SourceSelector::default();
        selector.update(true, true, true, DT);
        for _ in 0..600 {
            assert_eq!(selector.update(false, true, false, DT), None);
            assert_eq!(selector.update(false, false, true, DT), None);
        }
        assert_eq!(selector.source(), MotionSource::GameController);
    }

    #[test]
    fn gc_callback_resets_starvation() {
        let mut selector = SourceSelector::default();
        selector.update(true, true, true, DT);
        for _ in 0..1000 {
            // Just under the limit, then a callback: never falls back.
            for _ in 0..10 {
                assert_eq!(selector.update(false, true, true, DT), None);
            }
            assert_eq!(selector.update(true, true, true, DT), None);
        }
    }

    #[test]
    fn one_long_frame_does_not_fall_back() {
        let mut selector = SourceSelector::default();
        selector.update(true, true, true, DT);
        assert_eq!(selector.update(false, true, true, 1.0), None);
        assert_eq!(selector.source(), MotionSource::GameController);
    }
}
