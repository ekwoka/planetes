# planetes_capture

Saves screenshots of the running game to image files, so visual progress can be attached to docs: an F12 hotkey for humans, and one-shot or scripted captures driven by environment variables for agents running the game non-interactively.

```rust
app.add_plugins(planetes_capture::CapturePlugin); // after DefaultPlugins
```

## Hotkey

F12 saves the primary window to `screenshots/<unix-time-ms>.png` in the current directory (created if missing, gitignored).

## One-shot capture

```sh
PLANETES_CAPTURE=shots/game.png cargo run
```

Waits `PLANETES_CAPTURE_DELAY` seconds (default 3), saves one shot of the normal game view, waits until the file is written and exits with `AppExit::Success`.

| Variable                  | Meaning                                                              |
|---------------------------|----------------------------------------------------------------------|
| `PLANETES_CAPTURE`        | Save one shot of the normal game view to this path.                  |
| `PLANETES_CAPTURE_DELAY`  | Seconds to wait first (default 3.0).                                 |
| `PLANETES_CAPTURE_EXIT`   | `0`/`false` keeps the app running after the last shot.               |
| `PLANETES_CAPTURE_SCRIPT` | A RON capture script of several shots; wins over `PLANETES_CAPTURE`. |
| `PLANETES_CAPTURE_SIZE`   | Window size `WxH` in pixels (default 1600x900 while capturing).      |
| `PLANETES_SEED`           | A `u64`, exposed as `CaptureOverrides::seed`.                        |

Malformed values or an unreadable script log an error and exit with an error code right away, and a shot that isn't written within 20 s fails the run (error exit code), so an agent's run never hangs waiting.

## Scripted capture

```sh
PLANETES_CAPTURE_SCRIPT=planetes_capture/examples/sandbox.capture.ron cargo run
```

A script is a list of shots, each taken `wait` seconds after the previous one:

```ron
(
    shots: [
        (wait: 3.0, path: "shots/player.png"),
        (
            wait: 0.5,
            path: "shots/overhead.png",
            camera: (position: (2.5, 26.0, 24.0), look_at: (2.5, 0.0, 4.0), fov_degrees: 50.0),
            hide_ui: true,
        ),
    ],
    exit: true, // default; or write just the `[...]` list
)
```

| Field     | Default  | Meaning                                                                     |
|-----------|----------|-----------------------------------------------------------------------------|
| `wait`    | `0.0`    | Seconds after the previous shot (or startup).                               |
| `path`    | required | Output file, relative to the current dir; the extension picks the format.   |
| `camera`  | none     | `(position, look_at, fov_degrees)`: shoot from a dedicated capture camera.  |
| `hide_ui` | `false`  | Hide every root UI node during the shot.                                    |

With a `camera`, a `Camera3d` (marked `CaptureCamera`, order 1000) is spawned at the pose and every other camera gets `is_active = false` for that shot, then they are switched back on and the capture camera despawned. The player's camera is never moved. Looking straight down, the top of the image points along -Z. UI that targets a specific camera through `UiTargetCamera` isn't drawn while that camera is off (`planetes_station` moves `planetes_props::UICamera` onto the capture camera for the shot, so its floating labels still show). `hide_ui` sets `Visibility::Hidden` once, so UI whose visibility another system rewrites every frame (bevy_ui_anchor's anchored labels) stays visible.

UI without a `UiTargetCamera` goes to bevy's default UI camera, which during a posed shot is the capture camera (the only active one). A full-screen menu (derelict's hub, which it now starts in unless `DERELICT_AUTODEPLOY=1`) then covers the whole shot, which comes out (nearly) black: use `hide_ui: true` for posed shots taken behind a menu. It is not the pose: a pose that renders black behind the hub renders fine with `hide_ui: true`.

See [`examples/sandbox.capture.ron`](examples/sandbox.capture.ron) for a commented example.

## Readiness: `CaptureHold`

A shot's `wait` only counts down while no entity has `CaptureHold`. Apps that need time before a shot is worth taking (generating a level, streaming assets) spawn one while busy and despawn it when done; `capture_ready` is the matching run condition. Optional.

```rust
let hold = commands.spawn((Name::new("Generating station"), CaptureHold)).id();
// ... once generated:
commands.entity(hold).despawn();
```

## Reproducible runs: `CaptureOverrides`

`CaptureOverrides { seed: Option<u64> }` is always inserted, parsed from `PLANETES_SEED`. The plugin only exposes it: apps should read it wherever they pick a random seed (e.g. station generation) so a capture can be repeated exactly. `planetes_station` does: a seed becomes the station generator's seed and makes the station generate at startup (as does any capture run), holding the shots with `CaptureHold` until its loot has settled.

## Window size

While capturing, or whenever `PLANETES_CAPTURE_SIZE` is set, the primary window is resized at startup with its scale factor forced to 1, so images are exactly `W x H` pixels on any display (on a Retina screen the window looks half as big, and UI is drawn at scale 1). Otherwise the window is left alone.

## How a shot is taken

Shots run in `Last`: wait, set up the camera and UI, render a few frames, then spawn a `Screenshot::primary_window()` observed by Bevy's `save_to_disk`. Any stale file at the path is deleted first, and the shot is done once the image has been captured and the file exists (`save_to_disk` writes synchronously inside its observer). Timing uses real time, so a paused game still gets captured.
