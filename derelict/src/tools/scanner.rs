//! The scanner: a press tool whose pulse reveals what is around, through walls.
//!
//! A press costs one charge (the catalog's `use_cost`; the kit's scanner has 5) and
//! triggers a [`ScanPulse`] at the user. For [`SCAN_SECS`], everything within
//! [`SCAN_RADIUS`] of it shows its label wherever the player looks:
//!
//! - every item ([`WorldItem`]): name, rarity and value;
//! - every hazard and sealed door: what it is and what deals with it (see
//!   [`hazards`](crate::hazards));
//! - every room (not hallway) whose middle is in range: its air, as a temporary label at
//!   the room's center ([`ScanLabel`]).
//!
//! Items and hazards get `planetes_props`' [`Revealed`] (which `planetes_props` counts down
//! and removes), so their labels keep a single writer. The room labels are this module's
//! own short-lived entities, despawned when the pulse runs out. A new pulse replaces the
//! last one's room labels and restarts every reveal it reaches.
//!
//! Labels show through walls already, which is what makes this a scan. The pulse is a
//! sphere: on a multi-storey station it reaches the floors above and below too.

use bevy::prelude::*;
use planetes_equipment::{EquipmentUse, UseSlot};
use planetes_items::ToolKind;
use planetes_props::{Revealed, WorldItem};
use planetes_station::{CurrentStation, Hazard, SealedDoor, StationPiece};
use planetes_station_gen::RoomKind;
use planetes_ui::{FloatingLabel, LabelOffset, LabelShown};
use planetes_vitals::AtmosphereVolume;

use crate::survival::atmosphere_readout;

/// How far (in m) a pulse reaches.
pub const SCAN_RADIUS: f32 = 20.0;
/// How long (in s) a pulse's reveal lasts.
pub const SCAN_SECS: f32 = 8.0;

/// A scanner pulse at `origin`: see the [module docs](self). Triggered by the scanner
/// (and, for captures, by `DERELICT_DEBUG_SCAN`).
#[derive(Event, Clone, Copy, Debug, PartialEq)]
pub struct ScanPulse {
    pub origin: Vec3,
}

/// The last pulse's time left, for the HUD.
#[derive(Resource, Default, Clone, Debug)]
pub struct ScanActive(pub Option<Timer>);

impl ScanActive {
    /// Seconds left of the current pulse, if one is running.
    pub fn remaining(&self) -> Option<f32> {
        self.0
            .as_ref()
            .filter(|timer| !timer.is_finished())
            .map(Timer::remaining_secs)
    }
}

/// A room's temporary air label from a pulse; despawned when the pulse runs out.
#[derive(Component, Default, Clone, Debug)]
pub struct ScanLabel;

/// The scanner's behavior: every press pays and pulses.
pub(crate) fn scan(
    mut use_: On<EquipmentUse>,
    users: Query<&GlobalTransform>,
    mut commands: Commands,
) {
    if use_.tool != ToolKind::Scanner || use_.slot != UseSlot::Primary || !use_.pressed {
        return;
    }
    use_.consume();
    let origin = users
        .get(use_.user)
        .map_or(use_.origin, GlobalTransform::translation);
    commands.trigger(ScanPulse { origin });
}

/// The label of a room's air in a scan.
pub fn room_scan_label(volume: &AtmosphereVolume) -> String {
    format!("ROOM AIR: {}", atmosphere_readout(volume.0).0)
}

/// Handles [`ScanPulse`].
pub(crate) fn pulse(
    pulse: On<ScanPulse>,
    revealable: Query<
        (Entity, &GlobalTransform),
        Or<(With<WorldItem>, With<Hazard>, With<SealedDoor>)>,
    >,
    volumes: Query<(&StationPiece, &AtmosphereVolume, &GlobalTransform)>,
    station: Res<CurrentStation>,
    old: Query<Entity, With<ScanLabel>>,
    mut active: ResMut<ScanActive>,
    mut commands: Commands,
) {
    let origin = pulse.origin;
    let in_range = |point: Vec3| point.distance(origin) <= SCAN_RADIUS;
    let mut revealed = 0;
    for (entity, transform) in &revealable {
        if in_range(transform.translation()) {
            commands
                .entity(entity)
                .insert(Revealed::for_secs(SCAN_SECS));
            revealed += 1;
        }
    }
    for label in &old {
        commands.entity(label).despawn();
    }
    let mut rooms = 0;
    if let Some(layout) = station.0.as_ref() {
        for (piece, volume, transform) in &volumes {
            let is_room = layout
                .rooms
                .get(piece.0)
                .is_some_and(|room| room.kind == RoomKind::Room);
            let center = transform.translation();
            if !is_room || !in_range(center) {
                continue;
            }
            let name = Name::new(format!("Scan: room {}", piece.0));
            let label = FloatingLabel(room_scan_label(volume));
            let transform = Transform::from_translation(center);
            commands.spawn_scene(bsn! {
                name
                ScanLabel
                label
                ~{LabelShown(true)}
                ~{LabelOffset(0.0)}
                transform
            });
            rooms += 1;
        }
    }
    info!("Scan pulse: {revealed} thing(s) revealed, {rooms} room(s) read");
    active.0 = Some(Timer::from_seconds(SCAN_SECS, TimerMode::Once));
}

/// Counts the pulse down, and clears its room labels when it is over.
pub(crate) fn tick_scan(
    time: Res<Time>,
    mut active: ResMut<ScanActive>,
    labels: Query<Entity, With<ScanLabel>>,
    mut commands: Commands,
) {
    let Some(timer) = active.0.as_mut() else {
        return;
    };
    if timer.tick(time.delta()).just_finished() {
        for label in &labels {
            commands.entity(label).despawn();
        }
        active.0 = None;
    }
}
