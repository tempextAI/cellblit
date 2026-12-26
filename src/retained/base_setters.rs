//! Bodies of the [`Renderable`](super::Renderable) setters for opacity,
//! z-index, width, height and id, and of the resize notice they raise.

use super::{Renderable, RenderableEvent};

/// Clamp `opacity` to `0.0..=1.0` and store it when it differs.
///
/// Upstream `set opacity` clamps with `Math.max(0, Math.min(1, value))` and
/// requests a render only on a change. A NaN argument changes nothing here,
/// where upstream stores it.
#[expect(
    clippy::float_cmp,
    reason = "upstream compares the clamped value with `!==`"
)]
pub(super) fn set_opacity<R: Renderable + ?Sized>(node: &mut R, opacity: f32) {
    if opacity.is_nan() {
        return;
    }
    let clamped = opacity.clamp(0.0, 1.0);
    if clamped != node.state().opacity {
        node.state_mut().opacity = clamped;
        node.mark_dirty();
    }
}

/// Store `z_index` and mark the node dirty when it differs.
pub(super) fn set_z_index<R: Renderable + ?Sized>(node: &mut R, z_index: i32) {
    if node.state().z_index != z_index {
        node.state_mut().z_index = z_index;
        node.mark_dirty();
    }
}

/// Store `width`; on a change mark the node dirty and, while it is visible,
/// raise the resize notice.
pub(super) fn set_width<R: Renderable + ?Sized>(node: &mut R, width: Option<u32>) {
    if node.state().width == width {
        return;
    }
    node.state_mut().width = width;
    node.mark_dirty();
    if node.visible() {
        notify_resize(node);
    }
}

/// Store `height`; on a change mark the node dirty and, while it is visible,
/// raise the resize notice.
pub(super) fn set_height<R: Renderable + ?Sized>(node: &mut R, height: Option<u32>) {
    if node.state().height == height {
        return;
    }
    node.state_mut().height = height;
    node.mark_dirty();
    if node.visible() {
        notify_resize(node);
    }
}

/// Store `id`. Upstream `set id` does not request a render, so the dirty flag
/// stays as it is.
pub(super) fn set_id<R: Renderable + ?Sized>(node: &mut R, id: &str) {
    id.clone_into(&mut node.state_mut().id);
}

/// Call [`Renderable::on_resize`] with the stored width and height, then emit
/// [`RenderableEvent::Resized`].
///
/// Upstream calls the `onSizeChange` option callback and then emits
/// `"resize"`; the listener path here stands for both.
fn notify_resize<R: Renderable + ?Sized>(node: &mut R) {
    let state = node.state();
    let (width, height) = (state.width, state.height);
    node.on_resize(width, height);
    node.state_mut().listeners.emit(RenderableEvent::Resized);
}
