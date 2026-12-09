# bevy_gc_mouse

Raw mouse look on macOS for Bevy, from Apple's GameController framework (`GCMouse`).

While the primary window's cursor is `CursorGrabMode::Locked`, this replaces `AccumulatedMouseMotion::delta` (winit's accelerated motion) with GameController's raw deltas, falling back to winit when GameController delivers nothing. It needs the Input Monitoring permission (System Settings > Privacy & Security). On other platforms the plugin does nothing.

```rust
use bevy::prelude::*;
use bevy_gc_mouse::{GcMotionOverride, GcMousePlugin};

app.add_plugins(GcMousePlugin { motion_scale: 0.25 })
    // After whatever locks the cursor, before whatever reads the look delta.
    .configure_sets(PreUpdate, GcMotionOverride.after(grab_cursor).before(read_look));
```

See the crate docs (`cargo doc -p bevy_gc_mouse --open`) for the fallback rules and calibrating `motion_scale`.

Depends only on the Bevy subcrates it uses, not the `bevy` umbrella crate, and logs through `tracing` so Bevy's `LogPlugin` picks the messages up.
