//! Keeping menus inside the window.
//!
//! Screens are laid out at their natural size (stash grids, item blocks and fonts are in
//! fixed pixels), so a small window would cut them off. A node with [`FitToWindow`] is
//! scaled down, as a whole, until it fits the window less its parent's padding (the
//! parent is a full-screen [`screen`](crate::screen) or
//! [`modal_backdrop`](crate::modal_backdrop)). It is never scaled up.
//!
//! The window's size comes from the node's render target, not the parent's layout: a
//! root node grows past the window to hold content that doesn't fit, whatever its
//! `height: 100%`, `max_height` or `overflow` say.
//!
//! The scale is a [`UiTransform`], which changes how the node is drawn and picked but not
//! its layout, so nothing reflows: the menu looks the same, smaller. The same transform
//! moves the node's center onto the window's (less the parent's padding): the root grows
//! to hold content that overflows it, so scaling the node in place would leave it low. Pointer hit tests
//! ([`ComputedNode::contains_point`] with the [`UiGlobalTransform`]) follow it.
//!
//! The node starts hidden and is shown once it has been fitted (its size is only known
//! after its first layout), so it never flashes at full size over the window's edges.

use bevy::prelude::*;
use bevy::ui::UiSystems;

/// Scales this node down to fit its parent's content box. See the [module docs](self).
#[derive(Component, Debug, Default, Clone, Copy, PartialEq)]
#[require(UiTransform, Visibility = Visibility::Hidden)]
pub struct FitToWindow {
    /// The scale applied, 1 when the node fits as it is.
    pub scale: f32,
    /// The shift applied (physical px) to center the node in the window.
    pub offset: Vec2,
}

/// System sets of fitting, in [`PostUpdate`].
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FitSystems {
    /// Updates every [`FitToWindow`]'s scale from the last layout. Runs before this
    /// frame's layout, so the new scale is drawn (and picked) this frame.
    Fit,
}

/// Scales closer than this to the current one are not written, so a node doesn't churn
/// over sub-pixel rounding.
const SCALE_EPSILON: f32 = 0.002;

pub(crate) fn plugin(app: &mut App) {
    app.configure_sets(PostUpdate, FitSystems::Fit.before(UiSystems::Layout))
        .add_systems(PostUpdate, fit_to_window.in_set(FitSystems::Fit));
}

/// The scale (at most 1) that fits `size` into `available`.
pub fn fit_scale(size: Vec2, available: Vec2) -> f32 {
    if size.x <= 0.0 || size.y <= 0.0 {
        return 1.0;
    }
    (available / size).min_element().clamp(0.05, 1.0)
}

fn fit_to_window(
    mut nodes: Query<(
        &ComputedNode,
        &UiGlobalTransform,
        &ComputedUiRenderTargetInfo,
        &ChildOf,
        &mut FitToWindow,
        &mut UiTransform,
        &mut Visibility,
    )>,
    parents: Query<&ComputedNode>,
) {
    for (node, global, target, child_of, mut fit, mut transform, mut visibility) in &mut nodes {
        let Ok(parent) = parents.get(child_of.parent()) else {
            continue;
        };
        let size = node.size();
        let window = target.physical_size().as_vec2();
        // Not laid out yet: stay hidden until there is a size to fit.
        if size == Vec2::ZERO || window == Vec2::ZERO {
            continue;
        }
        let inset = parent.content_inset();
        let available = window - inset.min_inset - inset.max_inset;
        let scale = fit_scale(size, available);
        // Where layout put the node's center: where it is drawn, less the shift applied.
        let laid_out = global.translation - fit.offset;
        let padding_shift = (inset.min_inset - inset.max_inset) * 0.5;
        let offset = window * 0.5 + padding_shift - laid_out;
        let moved = (offset - fit.offset).abs().max_element() > 0.5;
        if (scale - fit.scale).abs() > SCALE_EPSILON || fit.scale == 0.0 || moved {
            fit.scale = scale;
            fit.offset = offset;
            transform.scale = Vec2::splat(scale);
            let logical = offset * node.inverse_scale_factor();
            transform.translation = Val2::px(logical.x, logical.y);
        }
        visibility.set_if_neq(Visibility::Inherited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_down_to_the_tighter_axis_and_never_up() {
        assert_eq!(
            fit_scale(Vec2::new(1600.0, 900.0), Vec2::new(800.0, 900.0)),
            0.5
        );
        assert_eq!(
            fit_scale(Vec2::new(1000.0, 1000.0), Vec2::new(2000.0, 500.0)),
            0.5
        );
        assert_eq!(
            fit_scale(Vec2::new(100.0, 100.0), Vec2::new(2000.0, 2000.0)),
            1.0
        );
        assert_eq!(fit_scale(Vec2::ZERO, Vec2::new(10.0, 10.0)), 1.0);
    }
}
