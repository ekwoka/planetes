//! Debug environment variables for captures and quick tests: put the run's player
//! somewhere, set their vitals, and pulse the scanner, with no input.
//!
//! | Variable                  | Effect on every deployed player                       |
//! |---------------------------|-------------------------------------------------------|
//! | `DERELICT_DEBUG_TELEPORT` | `x,y,z[,yaw]`: start there (capsule center, m), yaw   |
//! |                           | in degrees about +Y (0 looks down -Z)                 |
//! | `DERELICT_DEBUG_OXYGEN`   | `0.25`: start with that fraction of the tank          |
//! | `DERELICT_DEBUG_SUIT`     | `0.6`: start with that suit integrity                 |
//! | `DERELICT_DEBUG_SCAN`     | `2`: a scanner pulse that many seconds into the run   |
//!
//! With `DERELICT_AUTODEPLOY=1` and `PLANETES_SEED`, a capture script can show the HUD in a
//! chosen room (see `derelict/docs/screenshots/hud-o2.capture.ron` and
//! `scanner.capture.ron`). Unset, nothing here runs.
//!
//! The teleport is done like `planetes_station`'s fall reset (see "Teleport timing" there):
//! in `FixedFirst` between the transform easing's reset and start, moving both the
//! `Transform` and avian's `Position` and turning the look, once per player.

use avian3d::prelude::*;
use bevy::prelude::*;
use bevy_ahoy::camera::{CharacterControllerCamera, CharacterControllerCameraOf};
use bevy_ahoy::{CharacterController, CharacterLook};
use planetes_vitals::{Oxygen, SuitIntegrity};

use crate::run::{RunPlayer, RunState};
use crate::tools::ScanPulse;

pub const TELEPORT_ENV: &str = "DERELICT_DEBUG_TELEPORT";
pub const OXYGEN_ENV: &str = "DERELICT_DEBUG_OXYGEN";
pub const SUIT_ENV: &str = "DERELICT_DEBUG_SUIT";
pub const SCAN_ENV: &str = "DERELICT_DEBUG_SCAN";

/// What the variables asked for.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct DebugEnv {
    pub teleport: Option<(Vec3, f32)>,
    pub oxygen: Option<f32>,
    pub suit: Option<f32>,
    pub scan_after: Option<f32>,
}

impl DebugEnv {
    /// Reads the variables; a malformed one is warned about and ignored.
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let number = |name: &str| {
            var(name).and_then(|value| match value.trim().parse::<f32>() {
                Ok(number) => Some(number),
                Err(_) => {
                    warn!("{name}: not a number: {value:?}");
                    None
                }
            })
        };
        Self {
            teleport: var(TELEPORT_ENV).and_then(|value| {
                let parsed = parse_teleport(&value);
                if parsed.is_none() {
                    warn!("{TELEPORT_ENV}: expected x,y,z[,yaw], got {value:?}");
                }
                parsed
            }),
            oxygen: number(OXYGEN_ENV),
            suit: number(SUIT_ENV),
            scan_after: number(SCAN_ENV),
        }
    }

    fn any(&self) -> bool {
        *self != Self::default()
    }
}

/// `x,y,z[,yaw_degrees]` as a position and a yaw in radians.
pub fn parse_teleport(value: &str) -> Option<(Vec3, f32)> {
    let numbers: Vec<f32> = value
        .split(',')
        .map(|part| part.trim().parse().ok())
        .collect::<Option<_>>()?;
    match numbers[..] {
        [x, y, z] => Some((Vec3::new(x, y, z), 0.0)),
        [x, y, z, yaw] => Some((Vec3::new(x, y, z), yaw.to_radians())),
        _ => None,
    }
}

/// A player still to be teleported.
#[derive(Component, Clone, Copy, Debug)]
struct PendingTeleport(Vec3, f32);

/// A run still to be scanned, with seconds to go.
#[derive(Resource, Clone, Copy, Debug)]
struct PendingScan(f32);

pub fn plugin(app: &mut App) {
    let env = DebugEnv::from_env();
    if !env.any() {
        return;
    }
    info!("Debug environment: {env:?}");
    app.insert_resource(env)
        .add_observer(mark_player)
        .add_systems(OnEnter(RunState::Deploying), arm_scan)
        .add_systems(
            FixedFirst,
            teleport
                .after(TransformEasingSystems::Reset)
                .before(TransformEasingSystems::UpdateStart),
        )
        .add_systems(
            Update,
            (set_vitals, scan_later).run_if(in_state(RunState::InRun)),
        );
}

/// Marks a player spawned by a deploy (not the hub's, nor a cancelled launch's return to
/// InRun) for the teleport.
fn mark_player(
    add: On<Add<RunPlayer>>,
    env: Res<DebugEnv>,
    state: Res<State<RunState>>,
    mut commands: Commands,
) {
    if let (Some((position, yaw)), RunState::Deploying) = (env.teleport, state.get()) {
        commands
            .entity(add.entity)
            .insert(PendingTeleport(position, yaw));
    }
}

fn arm_scan(env: Res<DebugEnv>, mut commands: Commands) {
    if let Some(secs) = env.scan_after {
        commands.insert_resource(PendingScan(secs));
    }
}

fn teleport(
    mut players: Query<
        (
            Entity,
            &PendingTeleport,
            &mut Transform,
            Option<&mut Position>,
            Option<&mut LinearVelocity>,
            Option<&mut CharacterLook>,
            Option<&CharacterControllerCamera>,
        ),
        With<CharacterController>,
    >,
    mut cameras: Query<
        &mut Transform,
        (
            With<CharacterControllerCameraOf>,
            Without<CharacterController>,
        ),
    >,
    mut commands: Commands,
) {
    for (entity, pending, mut transform, position, velocity, look, camera) in &mut players {
        let PendingTeleport(target, yaw) = *pending;
        info!("Debug teleport to {target} (yaw {:.0}°)", yaw.to_degrees());
        transform.translation = target;
        transform.rotation = Quat::from_rotation_y(yaw);
        if let Some(mut position) = position {
            position.0 = target;
        }
        if let Some(mut velocity) = velocity {
            velocity.0 = Vec3::ZERO;
        }
        if let Some(mut look) = look {
            *look = CharacterLook { yaw, pitch: 0.0 };
        }
        if let Some(mut camera) = camera.and_then(|camera| cameras.get_mut(camera.get()).ok()) {
            camera.rotation = Quat::from_rotation_y(yaw);
        }
        commands.entity(entity).remove::<PendingTeleport>();
    }
}

/// Sets the vitals of players that just got them.
fn set_vitals(
    env: Res<DebugEnv>,
    mut players: Query<(&mut Oxygen, Option<&mut SuitIntegrity>), (With<RunPlayer>, Added<Oxygen>)>,
) {
    for (mut oxygen, suit) in &mut players {
        if let Some(fraction) = env.oxygen {
            oxygen.current = oxygen.capacity * fraction.clamp(0.0, 1.0);
        }
        if let (Some(integrity), Some(mut suit)) = (env.suit, suit) {
            suit.current = integrity.clamp(0.0, 1.0);
        }
    }
}

fn scan_later(
    time: Res<Time>,
    pending: Option<ResMut<PendingScan>>,
    players: Query<&GlobalTransform, With<RunPlayer>>,
    mut commands: Commands,
) {
    let Some(mut pending) = pending else {
        return;
    };
    pending.0 -= time.delta_secs();
    if pending.0 > 0.0 {
        return;
    }
    commands.remove_resource::<PendingScan>();
    for player in &players {
        commands.trigger(ScanPulse {
            origin: player.translation(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teleport_values_parse() {
        assert_eq!(
            parse_teleport("1, 2.5,-3"),
            Some((Vec3::new(1.0, 2.5, -3.0), 0.0))
        );
        let (_, yaw) = parse_teleport("0,0,0,90").unwrap();
        assert!((yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert_eq!(parse_teleport("1,2"), None);
        assert_eq!(parse_teleport("a,b,c"), None);
    }
}
