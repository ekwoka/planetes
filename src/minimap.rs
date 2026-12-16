//! A top-down minimap of the generated station, in a corner of the screen.
//!
//! The minimap is a fixed-size panel ([`MINIMAP_SIZE`] px, in the [`MINIMAP_CORNER`] of the
//! screen) of plain `bevy_ui` nodes: every room, hallway, door and the landing pad is an
//! absolutely positioned [`Node`] with a [`BackgroundColor`], and the player is a small
//! marker rotated with a [`UiTransform`]. A "Seed: N" caption sits under the panel.
//!
//! # What is shown
//!
//! - The landing pad (from [`pad_layout`](station::pad_layout)), with a railing-colored edge.
//! - Every [`PlacedRoom`](planetes_station_gen::PlacedRoom), projected onto the XZ plane
//!   (rooms on different levels simply overlap), [`RoomKind::Room`]s and
//!   [`RoomKind::Hallway`]s in their wall colors. Rooms are inset by [`ROOM_INSET_PX`], so
//!   neighbouring rooms are separated by a thin dark seam.
//! - Every [`Doorway`](planetes_station_gen::Doorway) as a short tick across that seam,
//!   as wide as the door: [`DoorState::Open`] ones in the door-frame amber,
//!   [`DoorState::Capped`] ones in the orange-red of the 3D closed door panels.
//! - The player: a dot with a heading tick that points where the camera is looking. It is
//!   clamped to the panel's edge while the player is outside the mapped area.
//!
//! # Projection
//!
//! [`MapProjection`] maps world space to panel pixels. The map is oriented so the
//! entrance's facing (the direction from the landing pad into the station, which is also
//! where the player looks when spawning) points *up*, and the player's right points
//! right, so the map reads like the view from the pad. It is scaled uniformly to fit the
//! landing pad and the whole station inside the panel, minus [`MAP_PADDING`], and centered.
//!
//! # Lifecycle
//!
//! The panel is spawned once, at [`Startup`]. Its shapes are rebuilt only when
//! [`CurrentStation`] (or [`StationSettings`]) changes: before the first generation that is
//! just the landing pad, and afterwards every [`RegenerateStation`](station::RegenerateStation)
//! sets a new layout. The player marker is updated every frame from the [`UICamera`]'s
//! [`GlobalTransform`].
//!
//! # Camera
//!
//! Like the floating labels (see [`labels`](planetes_props::labels)), the minimap is rendered on the
//! [`UICamera`] through [`UiTargetCamera`], set every frame if missing or stale, rather than
//! on Bevy's default UI camera, which can be another camera (the editor's, for example).
//! With the `editor` feature, the minimap is hidden while the editor is in
//! `EditorMode::Edit`.

use bevy::prelude::*;
use bevy::ui::UiSystems;
#[cfg(feature = "editor")]
use planetes_editor::EditorMode;
use planetes_station_gen::{DoorState, RoomKind, StationLayout, cell_min};

use planetes_props::UICamera;
use planetes_station::{self as station, CurrentStation, StationSettings};

/// Which corner of the screen the minimap sits in.
pub const MINIMAP_CORNER: MinimapCorner = MinimapCorner::TopRight;
/// Outer size (in px) of the square minimap panel, border included.
pub const MINIMAP_SIZE: f32 = 220.0;
/// Distance (in px) between the minimap and the edges of the screen.
pub const MINIMAP_MARGIN: f32 = 12.0;
/// Width (in px) of the panel's border.
pub const MINIMAP_BORDER: f32 = 1.0;
/// Size (in px) of the area inside the panel's border that the map is drawn in.
pub const MAP_INNER_SIZE: Vec2 = Vec2::splat(MINIMAP_SIZE - 2.0 * MINIMAP_BORDER);
/// Free space (in px) kept between the mapped area and the panel's border.
pub const MAP_PADDING: f32 = 8.0;
/// How far (in px) every room is shrunk on each side, leaving a dark seam between
/// neighbouring rooms for the door ticks to cross.
pub const ROOM_INSET_PX: f32 = 1.0;
/// Thickness (in px) of a door tick, across the wall.
pub const DOOR_TICK_THICKNESS: f32 = 3.0;
/// Smallest length (in px) of a door tick, along the wall, so doors stay visible on a map
/// of a big station.
pub const DOOR_TICK_MIN_LENGTH: f32 = 3.0;

/// Size (in px) of the player marker's square node, and of the dot in its middle.
const MARKER_SIZE: f32 = 16.0;
const MARKER_DOT_SIZE: f32 = 8.0;
/// Width (in px) of the marker's heading tick, which runs from the dot to the node's top.
const MARKER_TICK_WIDTH: f32 = 2.0;
/// Gap (in px) between the panel and the caption.
const CAPTION_GAP: f32 = 4.0;
const CAPTION_FONT_SIZE: f32 = 12.0;

const PANEL_BACKGROUND: Color = Color::srgba(0.02, 0.03, 0.05, 0.72);
const PANEL_BORDER: Color = Color::srgba(0.70, 0.74, 0.80, 0.55);
const CAPTION_COLOR: Color = Color::srgba(0.85, 0.87, 0.90, 0.9);
/// The landing pad: a little lighter than its 3D deck, so it stands out from the panel.
const PAD_COLOR: Color = Color::srgb(0.34, 0.35, 0.38);
/// The pad's edge, in the 3D railing color.
const PAD_EDGE_COLOR: Color = Color::srgb(0.85, 0.66, 0.12);
/// Rooms and hallways, in the colors of their 3D walls.
const ROOM_COLOR: Color = Color::srgb(0.62, 0.64, 0.67);
const HALLWAY_COLOR: Color = Color::srgb(0.36, 0.42, 0.50);
/// Open doors, in the 3D door-frame color.
const OPEN_DOOR_COLOR: Color = Color::srgb(0.80, 0.62, 0.18);
/// Capped doors, in the 3D closed door panel color (`Surface::ClosedDoor` in `station`).
const CAPPED_DOOR_COLOR: Color = Color::srgb(0.80, 0.24, 0.10);
const MARKER_COLOR: Color = Color::srgb(0.30, 0.95, 1.0);
const MARKER_OUTLINE: Color = Color::srgb(0.02, 0.05, 0.08);

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, spawn_minimap);
    app.add_systems(
        Update,
        rebuild_minimap.run_if(
            resource_changed::<CurrentStation>.or_eager(resource_changed::<StationSettings>),
        ),
    );
    app.add_systems(
        PostUpdate,
        (
            target_minimap_camera.before(UiSystems::Prepare),
            // The camera's pose of this frame, before UI layout reads the marker's transform.
            update_player_marker
                .after(TransformSystems::Propagate)
                .before(UiSystems::Layout),
        ),
    );
    #[cfg(feature = "editor")]
    app.add_systems(Update, hide_in_edit_mode);
}

/// A corner of the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code, reason = "only the `MINIMAP_CORNER` variant is constructed")]
pub enum MinimapCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl MinimapCorner {
    /// A root [`Node`] placed [`MINIMAP_MARGIN`] from this corner, stacking the panel and
    /// its caption so the caption is on the side away from the screen's edge.
    fn root_node(self) -> Node {
        let margin = Val::Px(MINIMAP_MARGIN);
        let (top, bottom, flex_direction) = match self {
            Self::TopLeft | Self::TopRight => (margin, Val::Auto, FlexDirection::Column),
            Self::BottomLeft | Self::BottomRight => {
                (Val::Auto, margin, FlexDirection::ColumnReverse)
            }
        };
        let (left, right, align_items) = match self {
            Self::TopLeft | Self::BottomLeft => (margin, Val::Auto, AlignItems::FlexStart),
            Self::TopRight | Self::BottomRight => (Val::Auto, margin, AlignItems::FlexEnd),
        };
        Node {
            position_type: PositionType::Absolute,
            top,
            bottom,
            left,
            right,
            flex_direction,
            align_items,
            row_gap: Val::Px(CAPTION_GAP),
            ..default()
        }
    }
}

// ---------------------------------------------------------------------------------------
// Projection and shapes (pure)
// ---------------------------------------------------------------------------------------

/// The horizontal (XZ) part of a world-space vector, as `(x, z)`.
fn xz(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

/// Maps world space to minimap pixels: top-down onto XZ, rotated so [`Self::forward`] is up,
/// scaled by [`Self::scale`] and shifted by [`Self::offset`].
///
/// Pixels are relative to the top-left corner of the map area, with y pointing down, as in
/// `bevy_ui`. In between, "map space" is world XZ rotated into `(right, forward)`
/// coordinates, in meters, with y pointing *up*.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct MapProjection {
    /// World XZ direction (unit) drawn pointing right.
    pub right: Vec2,
    /// World XZ direction (unit) drawn pointing up.
    pub forward: Vec2,
    /// Pixels per meter.
    pub scale: f32,
    /// Pixel position of the world origin.
    pub offset: Vec2,
}

impl MapProjection {
    /// An unscaled projection (1 px per m, origin at the top-left corner) with `forward`
    /// pointing up.
    ///
    /// `forward` is a world-space direction; only its horizontal part counts, and a vertical
    /// one falls back to -Z. Right is `forward × Y`, the player's right hand when facing
    /// `forward`, so the map is not mirrored.
    pub fn oriented(forward: Vec3) -> Self {
        let forward = xz(forward).normalize_or(Vec2::NEG_Y);
        Self {
            // (fx, 0, fz) × (0, 1, 0) = (-fz, 0, fx).
            right: Vec2::new(-forward.y, forward.x),
            forward,
            scale: 1.0,
            offset: Vec2::ZERO,
        }
    }

    /// The projection with `forward` up that fits every world XZ rect in `rects` (as
    /// `(x, z)` corners) into a `size` px map area, keeping `padding` px free on every side,
    /// centered. Scaling is uniform, so one axis has exactly `padding` px to spare and the
    /// other at least that. With no rects, the world origin is centered at 1 px per m.
    pub fn fit(
        forward: Vec3,
        rects: impl IntoIterator<Item = Rect>,
        size: Vec2,
        padding: f32,
    ) -> Self {
        let mut projection = Self::oriented(forward);
        let bounds = rects
            .into_iter()
            .map(|rect| {
                let a = projection.map_coords(rect.min);
                let b = projection.map_coords(rect.max);
                Rect::from_corners(a, b)
            })
            .reduce(|a, b| a.union(b));
        let center = match bounds {
            Some(bounds) => {
                // A degenerate (zero-sized) extent would give an infinite scale.
                let extent = bounds.size().max(Vec2::splat(1.0e-3));
                let available = (size - Vec2::splat(2.0 * padding)).max(Vec2::splat(1.0));
                projection.scale = (available / extent).min_element();
                bounds.center()
            }
            None => Vec2::ZERO,
        };
        projection.offset = size * 0.5 - Vec2::new(center.x, -center.y) * projection.scale;
        projection
    }

    /// World XZ point `(x, z)` in map space: meters along `(right, forward)`.
    pub fn map_coords(&self, world_xz: Vec2) -> Vec2 {
        Vec2::new(world_xz.dot(self.right), world_xz.dot(self.forward))
    }

    /// Pixel position of world XZ point `(x, z)`.
    pub fn xz_to_pixels(&self, world_xz: Vec2) -> Vec2 {
        let map = self.map_coords(world_xz);
        self.offset + Vec2::new(map.x, -map.y) * self.scale
    }

    /// Pixel position of a world-space point (its height is ignored).
    pub fn world_to_pixels(&self, world: Vec3) -> Vec2 {
        self.xz_to_pixels(xz(world))
    }

    /// Pixel rect of a world XZ rect (as `(x, z)` corners). The map is only ever rotated in
    /// quarter turns (entrances face along an axis), so the result covers exactly the rect.
    pub fn rect_to_pixels(&self, world_xz: Rect) -> Rect {
        Rect::from_corners(
            self.xz_to_pixels(world_xz.min),
            self.xz_to_pixels(world_xz.max),
        )
    }

    /// A world-space direction on the map: unscaled, in pixel axes (y down). Its length is
    /// that of the direction's horizontal part.
    pub fn direction_to_pixels(&self, direction: Vec3) -> Vec2 {
        let map = self.map_coords(xz(direction));
        Vec2::new(map.x, -map.y)
    }

    /// The [`UiTransform`] rotation that turns something drawn pointing up so it points
    /// along world `direction` on the map, or `None` when `direction` is (nearly) vertical.
    ///
    /// `bevy_ui` rotates clockwise on screen (y is down), so up `(0, -1)` turned by `angle`
    /// is `(sin, -cos)`, and the angle to reach pixel direction `d` is `atan2(d.x, -d.y)`.
    pub fn heading(&self, direction: Vec3) -> Option<Rot2> {
        let pixels = self.direction_to_pixels(direction);
        (pixels.length_squared() > 1.0e-6).then(|| Rot2::radians(pixels.x.atan2(-pixels.y)))
    }
}

/// What a [`MapShape`] depicts. Shapes are drawn in the order they are listed, so later
/// ones (doors) are on top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapShapeKind {
    Pad,
    Room,
    Hallway,
    OpenDoor,
    CappedDoor,
}

impl MapShapeKind {
    fn name(self) -> &'static str {
        match self {
            Self::Pad => "Minimap Pad",
            Self::Room => "Minimap Room",
            Self::Hallway => "Minimap Hallway",
            Self::OpenDoor => "Minimap Open Door",
            Self::CappedDoor => "Minimap Capped Door",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Pad => PAD_COLOR,
            Self::Room => ROOM_COLOR,
            Self::Hallway => HALLWAY_COLOR,
            Self::OpenDoor => OPEN_DOOR_COLOR,
            Self::CappedDoor => CAPPED_DOOR_COLOR,
        }
    }

    /// Border width (in px) and color.
    fn border(self) -> Option<(f32, Color)> {
        match self {
            Self::Pad => Some((1.0, PAD_EDGE_COLOR)),
            _ => None,
        }
    }
}

/// One rectangle of the minimap, in pixels of the map area.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MapShape {
    pub kind: MapShapeKind,
    pub rect: Rect,
}

/// World XZ rect (as `(x, z)` corners) of the cells `[min, end)`.
fn cells_rect(min: IVec3, end: IVec3, cell_size: Vec3) -> Rect {
    Rect::from_corners(xz(cell_min(min, cell_size)), xz(cell_min(end, cell_size)))
}

/// `rect` shrunk by `inset` on each side, but never below a pixel across.
fn inset(rect: Rect, inset: f32) -> Rect {
    let half = (rect.half_size() - Vec2::splat(inset)).max(Vec2::splat(0.5));
    Rect::from_center_half_size(rect.center(), half)
}

/// Pixel rect of a door tick centered at `center`, across a wall whose outward normal
/// points along pixel direction `normal`, `length` px along the wall.
pub fn door_tick(center: Vec2, normal: Vec2, length: f32) -> Rect {
    let length = length.max(DOOR_TICK_MIN_LENGTH);
    let size = if normal.x.abs() > normal.y.abs() {
        // A vertical wall on the map.
        Vec2::new(DOOR_TICK_THICKNESS, length)
    } else {
        Vec2::new(length, DOOR_TICK_THICKNESS)
    };
    Rect::from_center_size(center, size)
}

/// Everything the minimap draws for `layout` (just the pad when `None`), fitted into a
/// `size` px map area, and the projection it was drawn with. See the [module docs](self).
pub fn minimap_shapes(
    layout: Option<&StationLayout>,
    settings: &StationSettings,
    size: Vec2,
) -> (MapProjection, Vec<MapShape>) {
    let cell_size = settings.cell_size;
    let pad = station::pad_layout(settings);
    let pad_rect = Rect::from_corners(xz(pad.deck.min), xz(pad.deck.max));
    let rooms = layout.map_or(&[][..], |layout| &layout.rooms);
    let room_rects: Vec<Rect> = rooms
        .iter()
        .map(|room| cells_rect(room.origin, room.end(), cell_size))
        .collect();
    let projection = MapProjection::fit(
        pad.forward,
        std::iter::once(pad_rect).chain(room_rects.iter().copied()),
        size,
        MAP_PADDING,
    );

    let mut shapes = vec![MapShape {
        kind: MapShapeKind::Pad,
        rect: projection.rect_to_pixels(pad_rect),
    }];
    shapes.extend(rooms.iter().zip(&room_rects).map(|(room, &rect)| MapShape {
        kind: match room.kind {
            RoomKind::Room => MapShapeKind::Room,
            RoomKind::Hallway => MapShapeKind::Hallway,
        },
        rect: inset(projection.rect_to_pixels(rect), ROOM_INSET_PX),
    }));
    let doors = layout.map_or(&[][..], |layout| &layout.doors);
    shapes.extend(doors.iter().map(|door| {
        let center = projection.world_to_pixels(door.floor_center(cell_size));
        let normal = projection.direction_to_pixels(door.facing.offset().as_vec3());
        MapShape {
            kind: match door.state {
                DoorState::Open { .. } => MapShapeKind::OpenDoor,
                DoorState::Capped { .. } => MapShapeKind::CappedDoor,
            },
            rect: door_tick(center, normal, settings.door_size.x * projection.scale),
        }
    }));
    (projection, shapes)
}

// ---------------------------------------------------------------------------------------
// UI
// ---------------------------------------------------------------------------------------

/// Root of the minimap: the panel and its caption.
#[derive(Component, Default, Clone, Copy, Debug)]
pub struct MinimapRoot;

/// Parent of the map's shapes, filling the panel's inside. Its children are replaced on
/// every rebuild.
#[derive(Component, Default, Clone, Copy, Debug)]
struct MinimapContent;

/// The player marker, drawn pointing up and rotated to the camera's heading.
#[derive(Component, Default, Clone, Copy, Debug)]
struct MinimapMarker;

/// The "Seed: N" caption under the panel.
#[derive(Component, Default, Clone, Copy, Debug)]
struct MinimapCaption;

/// A node at `rect` (pixels of its parent's inside).
fn absolute(rect: Rect) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(rect.min.x),
        top: Val::Px(rect.min.y),
        width: Val::Px(rect.width()),
        height: Val::Px(rect.height()),
        ..default()
    }
}

/// The UI node of a [`MapShape`].
fn shape_node(shape: MapShape) -> impl Bundle {
    let (border, border_color) = shape.kind.border().unwrap_or((0.0, Color::NONE));
    (
        Name::new(shape.kind.name()),
        Node {
            border: UiRect::all(Val::Px(border)),
            ..absolute(shape.rect)
        },
        BackgroundColor(shape.kind.color()),
        BorderColor::all(border_color),
        Pickable::IGNORE,
    )
}

/// Spawns the empty minimap panel, its caption and the (hidden) player marker. Its shapes
/// are added by [`rebuild_minimap`].
fn spawn_minimap(mut commands: Commands) {
    let half_marker = MARKER_SIZE * 0.5;
    let half_dot = MARKER_DOT_SIZE * 0.5;
    commands
        .spawn((
            Name::new("Minimap"),
            MinimapRoot,
            MINIMAP_CORNER.root_node(),
            Pickable::IGNORE,
        ))
        .with_children(|root| {
            root.spawn((
                Name::new("Minimap Panel"),
                Node {
                    width: Val::Px(MINIMAP_SIZE),
                    height: Val::Px(MINIMAP_SIZE),
                    border: UiRect::all(Val::Px(MINIMAP_BORDER)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(PANEL_BACKGROUND),
                BorderColor::all(PANEL_BORDER),
                Pickable::IGNORE,
            ))
            .with_children(|panel| {
                panel.spawn((
                    Name::new("Minimap Content"),
                    MinimapContent,
                    absolute(Rect::from_corners(Vec2::ZERO, MAP_INNER_SIZE)),
                    Pickable::IGNORE,
                ));
                // Centered on the map area's top-left corner; `update_player_marker` moves
                // it with its `UiTransform`, which also rotates it about its center.
                panel
                    .spawn((
                        Name::new("Minimap Player"),
                        MinimapMarker,
                        absolute(Rect::from_center_half_size(
                            Vec2::ZERO,
                            Vec2::splat(half_marker),
                        )),
                        UiTransform::default(),
                        Visibility::Hidden,
                        Pickable::IGNORE,
                    ))
                    .with_children(|marker| {
                        marker.spawn((
                            Name::new("Minimap Player Heading"),
                            absolute(Rect::new(
                                half_marker - MARKER_TICK_WIDTH * 0.5,
                                0.0,
                                half_marker + MARKER_TICK_WIDTH * 0.5,
                                half_marker,
                            )),
                            BackgroundColor(MARKER_COLOR),
                            Pickable::IGNORE,
                        ));
                        marker.spawn((
                            Name::new("Minimap Player Dot"),
                            Node {
                                border: UiRect::all(Val::Px(1.0)),
                                border_radius: BorderRadius::MAX,
                                ..absolute(Rect::from_center_half_size(
                                    Vec2::splat(half_marker),
                                    Vec2::splat(half_dot),
                                ))
                            },
                            BackgroundColor(MARKER_COLOR),
                            BorderColor::all(MARKER_OUTLINE),
                            Pickable::IGNORE,
                        ));
                    });
            });
            root.spawn((
                Name::new("Minimap Caption"),
                MinimapCaption,
                Text::default(),
                TextFont::from_font_size(CAPTION_FONT_SIZE),
                TextColor(CAPTION_COLOR),
                Pickable::IGNORE,
            ));
        });
}

/// Replaces the map's shapes and caption with those of the [`CurrentStation`], and stores
/// the [`MapProjection`] they were drawn with for [`update_player_marker`]. Runs only when
/// the station or its settings change (including once at startup).
fn rebuild_minimap(
    current: Res<CurrentStation>,
    settings: Res<StationSettings>,
    content: Single<Entity, With<MinimapContent>>,
    mut caption: Single<&mut Text, With<MinimapCaption>>,
    mut commands: Commands,
) {
    let layout = current.0.as_ref();
    let (projection, shapes) = minimap_shapes(layout, &settings, MAP_INNER_SIZE);
    commands
        .entity(*content)
        .despawn_children()
        .with_children(|content| {
            for shape in shapes {
                content.spawn(shape_node(shape));
            }
        });
    commands.insert_resource(projection);
    caption.0 = match layout {
        Some(layout) => format!("Seed: {}", layout.seed),
        None => "No station yet".to_owned(),
    };
}

/// Moves the player marker to the [`UICamera`]'s position on the map (clamped to the map
/// area) and turns it to the camera's heading. Keeps the last heading while the camera
/// looks straight up or down, and hides the marker while there is no camera or map yet.
fn update_player_marker(
    camera: Query<&GlobalTransform, With<UICamera>>,
    projection: Option<Res<MapProjection>>,
    marker: Single<(&mut UiTransform, &mut Visibility), With<MinimapMarker>>,
) {
    let (mut transform, mut visibility) = marker.into_inner();
    let (Ok(camera), Some(projection)) = (camera.single(), projection) else {
        visibility.set_if_neq(Visibility::Hidden);
        return;
    };
    visibility.set_if_neq(Visibility::Inherited);
    let position = projection
        .world_to_pixels(camera.translation())
        .clamp(Vec2::ZERO, MAP_INNER_SIZE);
    let rotation = projection
        .heading(camera.forward().into())
        .unwrap_or(transform.rotation);
    let target = UiTransform {
        translation: Val2::px(position.x, position.y),
        rotation,
        ..*transform
    };
    transform.set_if_neq(target);
}

/// Renders the minimap on the [`UICamera`] via [`UiTargetCamera`]; see
/// `target_label_camera` in [`labels`](planetes_props::labels) for why this runs every frame.
fn target_minimap_camera(
    camera: Single<Entity, With<UICamera>>,
    roots: Query<(Entity, Option<&UiTargetCamera>), With<MinimapRoot>>,
    mut commands: Commands,
) {
    let camera = *camera;
    for (root, target) in &roots {
        if target.is_none_or(|target| target.0 != camera) {
            commands.entity(root).insert(UiTargetCamera(camera));
        }
    }
}

/// Hides the minimap while the editor is in [`EditorMode::Edit`].
#[cfg(feature = "editor")]
fn hide_in_edit_mode(
    mode: Option<Res<State<EditorMode>>>,
    mut roots: Query<&mut Visibility, With<MinimapRoot>>,
) {
    let playing = mode.is_none_or(|mode| *mode.get() == EditorMode::View);
    let visibility = if playing {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for mut root in &mut roots {
        root.set_if_neq(visibility);
    }
}

#[cfg(test)]
mod tests {
    use planetes_station_gen::{Entrance, Facing, RoomCatalog};

    use super::*;

    const EPSILON: f32 = 1.0e-4;

    fn approx(a: Vec2, b: Vec2) -> bool {
        (a - b).abs().max_element() < EPSILON
    }

    fn contains(outer: Rect, inner: Rect) -> bool {
        inner.min.cmpge(outer.min - EPSILON).all() && inner.max.cmple(outer.max + EPSILON).all()
    }

    fn settings_facing(facing: Facing) -> StationSettings {
        StationSettings {
            entrance: Entrance {
                cell: IVec3::new(2, 0, -1),
                facing,
            },
            ..default()
        }
    }

    #[test]
    fn forward_is_up_and_right_is_right_for_every_facing() {
        for facing in Facing::ALL {
            let forward = facing.offset().as_vec3();
            let right = forward.cross(Vec3::Y);
            let projection = MapProjection::oriented(forward);
            assert!(approx(projection.direction_to_pixels(forward), Vec2::NEG_Y));
            assert!(approx(projection.direction_to_pixels(right), Vec2::X));
            assert!(approx(projection.direction_to_pixels(-forward), Vec2::Y));
            assert!(approx(projection.direction_to_pixels(Vec3::Y), Vec2::ZERO));
        }
    }

    #[test]
    fn default_entrance_keeps_the_world_north_up() {
        // The default entrance faces -Z, so the map is the plain top-down view: -Z up,
        // +X right.
        let projection = MapProjection::oriented(
            StationSettings::default()
                .entrance
                .facing
                .offset()
                .as_vec3(),
        );
        assert!(approx(projection.forward, Vec2::NEG_Y));
        assert!(approx(projection.right, Vec2::X));
        let a = projection.world_to_pixels(Vec3::new(0.0, 0.0, 0.0));
        let b = projection.world_to_pixels(Vec3::new(3.0, 7.0, -5.0));
        assert!(approx(b - a, Vec2::new(3.0, -5.0)));
    }

    #[test]
    fn map_is_not_mirrored() {
        // Turning left in the world (counter-clockwise from above) turns left on the map.
        for facing in Facing::ALL {
            let forward = facing.offset().as_vec3();
            let projection = MapProjection::oriented(forward);
            let left = facing.rotated(1).offset().as_vec3();
            assert!(approx(projection.direction_to_pixels(left), Vec2::NEG_X));
        }
    }

    #[test]
    fn fit_scales_to_the_tighter_axis_and_centers() {
        // 40 m wide (x) by 10 m deep (z), facing -Z: x is across the map.
        let rect = Rect::new(-10.0, -4.0, 30.0, 6.0);
        let size = Vec2::splat(220.0);
        let projection = MapProjection::fit(Vec3::NEG_Z, [rect], size, 10.0);
        assert!((projection.scale - 200.0 / 40.0).abs() < EPSILON);
        let pixels = projection.rect_to_pixels(rect);
        assert!(approx(pixels.min, Vec2::new(10.0, 110.0 - 25.0)));
        assert!(approx(pixels.max, Vec2::new(210.0, 110.0 + 25.0)));

        // Facing +X turns the same rect a quarter: its 40 m now run up the map.
        let projection = MapProjection::fit(Vec3::X, [rect], size, 10.0);
        let pixels = projection.rect_to_pixels(rect);
        assert!(approx(pixels.size(), Vec2::new(50.0, 200.0)));
        assert!(approx(pixels.center(), size * 0.5));
    }

    #[test]
    fn fit_covers_the_union_of_all_rects() {
        let rects = [
            Rect::new(0.0, 0.0, 5.0, 5.0),
            Rect::new(-20.0, 10.0, -15.0, 35.0),
        ];
        let size = Vec2::new(100.0, 60.0);
        for facing in Facing::ALL {
            let projection = MapProjection::fit(facing.offset().as_vec3(), rects, size, 4.0);
            let area = Rect::from_corners(Vec2::splat(4.0), size - 4.0);
            let mut union = Rect::EMPTY;
            for rect in rects {
                let pixels = projection.rect_to_pixels(rect);
                assert!(
                    contains(area, pixels),
                    "{facing:?}: {pixels:?} outside {area:?}"
                );
                union = union.union(pixels);
            }
            // Tight on one axis.
            let spare = area.size() - union.size();
            assert!(
                spare.min_element().abs() < EPSILON,
                "{facing:?}: spare {spare}"
            );
        }
    }

    #[test]
    fn fit_without_rects_centers_the_origin() {
        let projection = MapProjection::fit(Vec3::NEG_Z, [], Vec2::splat(50.0), 5.0);
        assert!(projection.scale.is_finite());
        assert!(approx(
            projection.world_to_pixels(Vec3::ZERO),
            Vec2::splat(25.0)
        ));
    }

    #[test]
    fn rect_conversion_orders_corners() {
        // Facing +Z flips both axes: world min ends up at the bottom-right.
        let projection = MapProjection::oriented(Vec3::Z);
        let rect = projection.rect_to_pixels(Rect::new(1.0, 2.0, 4.0, 3.0));
        assert!(rect.min.cmple(rect.max).all());
        assert!(approx(rect.size(), Vec2::new(3.0, 1.0)));
        // +Z is up, so world z 3 is higher (smaller y) than z 2; +Z's right is -X.
        assert!(approx(rect.min, Vec2::new(-4.0, -3.0)));
    }

    #[test]
    fn heading_turns_clockwise_from_up() {
        let projection = MapProjection::oriented(Vec3::NEG_Z);
        let angle = |direction: Vec3| projection.heading(direction).unwrap().as_radians();
        assert!(angle(Vec3::NEG_Z).abs() < EPSILON);
        assert!((angle(Vec3::X) - std::f32::consts::FRAC_PI_2).abs() < EPSILON);
        assert!((angle(Vec3::Z).abs() - std::f32::consts::PI).abs() < EPSILON);
        assert!((angle(Vec3::NEG_X) + std::f32::consts::FRAC_PI_2).abs() < EPSILON);
        // Looking down at an angle still has a heading; straight down has none.
        assert!(projection.heading(Vec3::new(0.0, -1.0, -0.1)).is_some());
        assert!(projection.heading(Vec3::NEG_Y).is_none());
        // Rotating "up" by the heading gives the direction's pixel direction, as `UiTransform`
        // does (Mat2 of the rotation, applied in y-down pixels).
        for facing in Facing::ALL {
            let projection = MapProjection::oriented(facing.offset().as_vec3());
            let direction = Vec3::new(0.6, -0.3, 0.8);
            let rotated = projection.heading(direction).unwrap() * Vec2::NEG_Y;
            let expected = projection.direction_to_pixels(direction).normalize();
            assert!(
                approx(rotated, expected),
                "{facing:?}: {rotated} != {expected}"
            );
        }
    }

    #[test]
    fn door_ticks_lie_across_their_wall() {
        let vertical_wall = door_tick(Vec2::new(10.0, 20.0), Vec2::X, 12.0);
        assert!(approx(
            vertical_wall.size(),
            Vec2::new(DOOR_TICK_THICKNESS, 12.0)
        ));
        assert!(approx(vertical_wall.center(), Vec2::new(10.0, 20.0)));
        let horizontal_wall = door_tick(Vec2::ZERO, Vec2::NEG_Y, 0.5);
        assert!(approx(
            horizontal_wall.size(),
            Vec2::new(DOOR_TICK_MIN_LENGTH, DOOR_TICK_THICKNESS)
        ));
    }

    #[test]
    fn inset_never_inverts() {
        let rect = inset(Rect::new(0.0, 0.0, 10.0, 1.0), 1.0);
        assert!(approx(rect.min, Vec2::new(1.0, 0.0)));
        assert!(approx(rect.max, Vec2::new(9.0, 1.0)));
    }

    #[test]
    fn pad_alone_fills_the_map_with_the_station_ahead() {
        for facing in Facing::ALL {
            let settings = settings_facing(facing);
            let (projection, shapes) = minimap_shapes(None, &settings, MAP_INNER_SIZE);
            assert_eq!(shapes.len(), 1);
            assert_eq!(shapes[0].kind, MapShapeKind::Pad);
            let area = Rect::from_corners(Vec2::splat(MAP_PADDING), MAP_INNER_SIZE - MAP_PADDING);
            assert!(contains(area, shapes[0].rect));
            // The door is at the top of the pad, the button below it.
            let pad = station::pad_layout(&settings);
            let door = projection.world_to_pixels(pad.door);
            let button = projection.world_to_pixels(pad.button);
            assert!(
                (door.y - shapes[0].rect.min.y).abs() < EPSILON,
                "{facing:?}"
            );
            assert!(button.y > door.y);
            assert!((button.x - door.x).abs() < EPSILON);
        }
    }

    #[test]
    fn generated_station_fits_the_map() {
        let catalog = RoomCatalog::default_catalog();
        for facing in Facing::ALL {
            let mut settings = settings_facing(facing);
            for seed in 0..8 {
                settings.generator.seed = Some(seed);
                let layout = planetes_station_gen::generate(
                    &catalog,
                    &settings.generator,
                    settings.entrance,
                );
                let (projection, shapes) = minimap_shapes(Some(&layout), &settings, MAP_INNER_SIZE);
                assert_eq!(shapes.len(), 1 + layout.rooms.len() + layout.doors.len());
                let rooms = shapes.iter().filter(|shape| {
                    matches!(shape.kind, MapShapeKind::Room | MapShapeKind::Hallway)
                });
                assert_eq!(rooms.count(), layout.rooms.len());
                let capped = shapes
                    .iter()
                    .filter(|shape| shape.kind == MapShapeKind::CappedDoor)
                    .count();
                assert_eq!(capped, layout.capped_door_count());
                // Pad and rooms inside the padded map; door ticks may poke out by a bit.
                let area =
                    Rect::from_corners(Vec2::splat(MAP_PADDING), MAP_INNER_SIZE - MAP_PADDING);
                for shape in &shapes {
                    let bounds = if matches!(
                        shape.kind,
                        MapShapeKind::OpenDoor | MapShapeKind::CappedDoor
                    ) {
                        area.inflate(DOOR_TICK_THICKNESS)
                    } else {
                        area
                    };
                    assert!(contains(bounds, shape.rect), "{facing:?} {seed}: {shape:?}");
                }
                // The station is ahead of the pad: above it on the map.
                let pad = shapes[0].rect;
                let first_room =
                    projection.world_to_pixels(planetes_station_gen::cell_floor_center(
                        settings.entrance.cell + facing.offset(),
                        settings.cell_size,
                    ));
                assert!(first_room.y < pad.min.y, "{facing:?} {seed}");
            }
        }
    }
}
