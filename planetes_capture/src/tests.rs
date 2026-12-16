//! Unit tests: environment and RON parsing, and pose math.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy::prelude::*;

use crate::settings::*;

/// [`CaptureSettings::from_vars`] over a fixed set of variables and script files.
fn settings(vars: &[(&str, &str)], files: &[(&str, &str)]) -> Result<CaptureSettings, String> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect();
    let files: HashMap<PathBuf, String> = files
        .iter()
        .map(|(path, text)| (PathBuf::from(path), text.to_string()))
        .collect();
    CaptureSettings::from_vars(
        |name| vars.get(name).cloned(),
        |path: &Path| {
            files
                .get(path)
                .cloned()
                .ok_or_else(|| "not found".to_string())
        },
    )
}

fn approx(a: Vec3, b: Vec3) -> bool {
    a.abs_diff_eq(b, 1e-5)
}

#[test]
fn nothing_set_captures_nothing() {
    let settings = settings(&[], &[]).expect("empty env parses");
    assert_eq!(settings, CaptureSettings::default());
}

#[test]
fn one_shot_defaults() {
    let settings = settings(&[(ENV_CAPTURE, "shots/a.png")], &[]).expect("parses");
    let script = settings.script.expect("a script");
    assert!(script.exit);
    assert_eq!(
        script.shots,
        vec![Shot {
            wait: DEFAULT_DELAY,
            path: "shots/a.png".into(),
            camera: None,
            hide_ui: false,
        }]
    );
    assert_eq!(settings.window_size, Some(DEFAULT_CAPTURE_SIZE));
}

#[test]
fn one_shot_delay_exit_and_size() {
    let settings = settings(
        &[
            (ENV_CAPTURE, "a.png"),
            (ENV_CAPTURE_DELAY, "0.5"),
            (ENV_CAPTURE_EXIT, "0"),
            (ENV_CAPTURE_SIZE, "800x600"),
        ],
        &[],
    )
    .expect("parses");
    let script = settings.script.expect("a script");
    assert!(!script.exit);
    assert_eq!(script.shots[0].wait, 0.5);
    assert_eq!(settings.window_size, Some(UVec2::new(800, 600)));
}

#[test]
fn size_without_capture_is_honored() {
    let settings = settings(&[(ENV_CAPTURE_SIZE, "1280X720")], &[]).expect("parses");
    assert!(settings.script.is_none());
    assert_eq!(settings.window_size, Some(UVec2::new(1280, 720)));
}

#[test]
fn empty_vars_are_unset() {
    let settings = settings(&[(ENV_CAPTURE, ""), (ENV_SEED, " ")], &[]).expect("parses");
    assert_eq!(settings, CaptureSettings::default());
}

#[test]
fn bad_values_are_errors() {
    assert!(settings(&[(ENV_CAPTURE, "a.png"), (ENV_CAPTURE_DELAY, "-1")], &[]).is_err());
    assert!(settings(&[(ENV_CAPTURE, "a.png"), (ENV_CAPTURE_DELAY, "soon")], &[]).is_err());
    assert!(settings(&[(ENV_CAPTURE, "a.png"), (ENV_CAPTURE_EXIT, "maybe")], &[]).is_err());
    assert!(settings(&[(ENV_CAPTURE_SIZE, "1600")], &[]).is_err());
    assert!(settings(&[(ENV_CAPTURE_SIZE, "0x900")], &[]).is_err());
    assert!(settings(&[(ENV_SEED, "-3")], &[]).is_err());
    assert!(settings(&[(ENV_CAPTURE_SCRIPT, "missing.ron")], &[]).is_err());
}

#[test]
fn seed_override() {
    let settings = settings(&[(ENV_SEED, "18446744073709551615")], &[]).expect("parses");
    assert_eq!(settings.overrides.seed, Some(u64::MAX));
    assert!(settings.script.is_none());
    assert_eq!(settings.window_size, None);
}

#[test]
fn bool_and_size_parsing() {
    for yes in ["1", "true", "YES", " on "] {
        assert_eq!(parse_bool(yes), Ok(true));
    }
    for no in ["0", "False", "no", "off"] {
        assert_eq!(parse_bool(no), Ok(false));
    }
    assert_eq!(parse_size(" 1600 x 900 "), Ok(UVec2::new(1600, 900)));
    assert_eq!(parse_size("640*480"), Ok(UVec2::new(640, 480)));
    assert!(parse_size("axb").is_err());
    assert!(parse_seconds("inf").is_err());
}

const SCRIPT: &str = r#"
// A comment.
(
    shots: [
        (wait: 2.0, path: "a.png"),
        (
            wait: 0.5,
            path: "b.png",
            camera: (position: (0.0, 40.0, 10.0), look_at: (0.0, 0.0, -5.0), fov_degrees: 60.0),
            hide_ui: true,
        ),
        (path: "c.png", camera: Some((position: (1.0, 2.0, 3.0), look_at: (0.0, 0.0, 0.0)))),
    ],
    exit: false,
)
"#;

#[test]
fn script_struct_form() {
    let script = parse_script(SCRIPT).expect("parses");
    assert!(!script.exit);
    assert_eq!(script.shots.len(), 3);
    assert_eq!(script.shots[0].camera, None);
    assert!(!script.shots[0].hide_ui);
    let pose = script.shots[1].camera.expect("a pose");
    assert_eq!(pose.position, Vec3::new(0.0, 40.0, 10.0));
    assert_eq!(pose.fov_degrees, Some(60.0));
    assert!(script.shots[1].hide_ui);
    assert_eq!(script.shots[2].wait, 0.0);
    assert_eq!(
        script.shots[2].camera.and_then(|pose| pose.fov_degrees),
        None
    );
}

#[test]
fn script_list_form_exits() {
    let script = parse_script(r#"[(wait: 1.0, path: "a.png")]"#).expect("parses");
    assert!(script.exit);
    assert_eq!(script.shots.len(), 1);
}

#[test]
fn script_errors() {
    assert!(parse_script("[]").is_err());
    assert!(parse_script(r#"[(wait: 1.0)]"#).is_err());
    assert!(parse_script(r#"[(wait: -1.0, path: "a.png")]"#).is_err());
    assert!(parse_script(r#"[(path: "")]"#).is_err());
    assert!(
        parse_script(
            r#"[(path: "a.png", camera: (position: (0.0, 0.0, 0.0), look_at: (1.0, 0.0, 0.0), fov_degrees: 200.0))]"#
        )
        .is_err()
    );
    assert!(parse_script("(shots: [(path: \"a.png\", bogus: 1)])").is_err());
}

#[test]
fn script_from_env_wins_and_exit_overrides() {
    let settings = settings(
        &[
            (ENV_CAPTURE, "ignored.png"),
            (ENV_CAPTURE_SCRIPT, "s.ron"),
            (ENV_CAPTURE_EXIT, "true"),
        ],
        &[("s.ron", SCRIPT)],
    )
    .expect("parses");
    let script = settings.script.expect("a script");
    assert!(
        script.exit,
        "PLANETES_CAPTURE_EXIT overrides the script's `exit: false`"
    );
    assert_eq!(script.shots[0].path, PathBuf::from("a.png"));
}

#[test]
fn pose_looks_at_target() {
    let pose = CameraPose {
        position: Vec3::new(3.0, 4.0, 5.0),
        look_at: Vec3::new(-1.0, 0.0, 2.0),
        fov_degrees: None,
    };
    let transform = pose.transform();
    assert!(approx(transform.translation, pose.position));
    let expected = (pose.look_at - pose.position).normalize();
    assert!(approx(*transform.forward(), expected));
    // +Y up: no roll, so the camera's right vector is horizontal.
    assert!(transform.right().y.abs() < 1e-5);
    assert!((pose.fov() - DEFAULT_FOV_DEGREES.to_radians()).abs() < 1e-6);
}

#[test]
fn pose_straight_down_has_negative_z_up() {
    let pose = CameraPose {
        position: Vec3::new(2.5, 40.0, 5.0),
        look_at: Vec3::new(2.5, 0.0, 5.0),
        fov_degrees: Some(90.0),
    };
    let transform = pose.transform();
    assert!(transform.rotation.is_finite());
    assert!(approx(*transform.forward(), Vec3::NEG_Y));
    assert!(approx(*transform.up(), Vec3::NEG_Z));
    assert!((pose.fov() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}

/// The derelict D4 pose once reported as rendering black (seed 22, no ceilings). Its
/// transform is sound: steep but far from vertical, finite, looking at the target with
/// no roll. It renders fine with `hide_ui: true`; behind derelict's hub without it, the menu
/// fills the image (see `Shot::hide_ui`).
#[test]
fn steep_pose_looks_at_target() {
    let pose = CameraPose {
        position: Vec3::new(101.0, 10.0, -20.5),
        look_at: Vec3::new(99.5, 1.0, -30.5),
        fov_degrees: Some(80.0),
    };
    let transform = pose.transform();
    assert!(transform.rotation.is_finite() && transform.rotation.is_normalized());
    let expected = (pose.look_at - pose.position).normalize();
    assert!(approx(*transform.forward(), expected));
    assert!(transform.right().y.abs() < 1e-5);
    assert!(transform.up().y > 0.0);
}

#[test]
fn example_script_parses() {
    let script = parse_script(include_str!("../examples/sandbox.capture.ron"))
        .expect("the example script parses");
    assert!(script.exit);
    assert_eq!(script.shots.len(), 2);
    assert_eq!(script.shots[0].camera, None);
    assert!(script.shots[1].camera.is_some() && script.shots[1].hide_ui);
}
