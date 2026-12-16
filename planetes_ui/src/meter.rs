//! Meters: a bordered trough with a fill, for health, oxygen and progress.
//!
//! Include one with `@meter(..)` in a scene (add a marker to find it again), then write its [`Meter`]: the
//! fill's width and color follow in [`MeterSystems::Sync`], before UI layout.

use bevy::prelude::*;
use bevy::ui::UiSystems;

use crate::theme::{DIM, INSET_BACKGROUND};

/// How full a meter is (0 to 1) and the color of its fill.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
pub struct Meter {
    pub fraction: f32,
    pub color: Color,
}

impl Meter {
    /// A meter `fraction` full (clamped to 0..=1) in `color`.
    pub fn new(fraction: f32, color: Color) -> Self {
        Self {
            fraction: if fraction.is_nan() {
                0.0
            } else {
                fraction.clamp(0.0, 1.0)
            },
            color,
        }
    }
}

/// The fill of a [`Meter`], its child.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct MeterFill;

/// System sets of meters, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MeterSystems {
    /// Applies changed [`Meter`]s to their fills. Runs before UI layout.
    Sync,
}

pub(crate) fn plugin(app: &mut App) {
    app.configure_sets(PostUpdate, MeterSystems::Sync.before(UiSystems::Prepare))
        .add_systems(PostUpdate, sync_meters.in_set(MeterSystems::Sync));
}

/// A meter of `size` (px), starting as `value`.
pub fn meter(size: Vec2, value: Meter) -> impl Scene {
    bsn! {
        Name("Meter")
        value
        Node {
            width: {px(size.x)},
            height: {px(size.y)},
            border: {UiRect::all(px(1))},
        }
        ~{BorderColor::all(DIM)}
        BackgroundColor(INSET_BACKGROUND)
        Children [
            MeterFill
            Node {
                width: {percent(value.fraction * 100.0)},
                height: {percent(100)},
            }
            BackgroundColor({value.color})
        ]
    }
}

fn sync_meters(
    meters: Query<(&Meter, &Children), Changed<Meter>>,
    mut fills: Query<(&mut Node, &mut BackgroundColor), With<MeterFill>>,
) {
    for (meter, children) in &meters {
        for &child in children {
            let Ok((mut node, mut background)) = fills.get_mut(child) else {
                continue;
            };
            let width = Val::Percent(meter.fraction * 100.0);
            if node.width != width {
                node.width = width;
            }
            background.set_if_neq(BackgroundColor(meter.color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fill_follows_the_meter() {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            AssetPlugin::default(),
            bevy::scene::ScenePlugin,
        ));
        app.add_systems(PostUpdate, sync_meters);
        let meter_entity = app
            .world_mut()
            .spawn_scene(meter(Vec2::new(100.0, 10.0), Meter::new(1.0, DIM)))
            .expect("meter")
            .id();
        app.update();
        *app.world_mut().get_mut::<Meter>(meter_entity).unwrap() =
            Meter::new(0.25, crate::theme::BAD);
        app.update();
        let fill = app.world().get::<Children>(meter_entity).unwrap()[0];
        assert_eq!(
            app.world().get::<Node>(fill).unwrap().width,
            Val::Percent(25.0)
        );
        assert_eq!(
            app.world().get::<BackgroundColor>(fill).unwrap().0,
            crate::theme::BAD
        );
        assert_eq!(Meter::new(f32::NAN, DIM).fraction, 0.0);
        assert_eq!(Meter::new(3.0, DIM).fraction, 1.0);
    }
}
