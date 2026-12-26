use super::{
    PositionMode, Renderable, RenderableHandle, RenderableListeners, RenderableOptions,
    RenderableState,
};

use crate::buffer::OptimizedBuffer;
use crate::renderer::Rect;

/// The overlap of two rects, or an empty rect at the later corner when they
/// do not overlap.
pub(super) fn intersect_or_empty(left: Rect, right: Rect) -> Rect {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let max_x = left
        .x
        .saturating_add(left.width)
        .min(right.x.saturating_add(right.width));
    let max_y = left
        .y
        .saturating_add(left.height)
        .min(right.y.saturating_add(right.height));
    Rect::new(x, y, max_x.saturating_sub(x), max_y.saturating_sub(y))
}

pub fn rect_from_box(left: i32, top: i32, width: u32, height: u32) -> Option<Rect> {
    let x = left.max(0);
    let y = top.max(0);
    let clipped_width = i64::from(width).saturating_sub(i64::from(x) - i64::from(left));
    let clipped_height = i64::from(height).saturating_sub(i64::from(y) - i64::from(top));
    if clipped_width <= 0 || clipped_height <= 0 {
        return None;
    }
    Some(Rect::new(
        x as u32,
        y as u32,
        u32::try_from(clipped_width).unwrap_or(u32::MAX),
        u32::try_from(clipped_height).unwrap_or(u32::MAX),
    ))
}

/// The cells from a node's origin to the frame's far edge, along one axis.
///
/// A node with no width or height of its own reaches the right or bottom
/// edge. At a negative origin the cells off the near edge count too, so the
/// visible part still ends at the far edge.
pub fn reach_to_frame_edge(frame_size: u32, origin: i32) -> u32 {
    let reach = i64::from(frame_size) - i64::from(origin);
    u32::try_from(reach.max(0)).unwrap_or(u32::MAX)
}

/// Draw a node whose origin may lie left of or above the frame.
///
/// `draw` receives a target buffer and the column and row to draw at. A node
/// at a negative origin draws at its logical position and loses the cells
/// left of column 0 or above row 0, as upstream does, instead of shifting to
/// column 0 at full size, away from the cells its [`rect_from_box`] hit
/// rectangle claims. See [`OptimizedBuffer::draw_at_signed_origin`].
pub fn draw_at_signed_origin(
    buffer: &mut OptimizedBuffer,
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    draw: impl FnOnce(&mut OptimizedBuffer, u32, u32),
) {
    buffer.draw_at_signed_origin(left, top, width, height, draw);
}

pub(in crate::retained) fn render_children(
    children: &[Box<dyn Renderable>],
    buffer: &mut OptimizedBuffer,
    delta_time: f64,
) {
    for_each_in_z_order(children, |child| child.render_recursive(buffer, delta_time));
}

/// Draw `children` in z-order through [`crate::retained::render_command`] so
/// opacity stacks, scissor clips, buffered layers, and destroyed-node skipping
/// apply inside offscreen containers such as `ScrollBoxRenderable`.
pub(super) fn render_children_with_commands(
    children: &[Box<dyn Renderable>],
    buffer: &mut OptimizedBuffer,
    delta_time: f64,
) {
    let mut commands = Vec::new();
    for_each_in_z_order(children, |child| {
        crate::retained::render_command::collect_render_commands(child, &mut commands);
    });
    crate::retained::render_command::execute_render_commands(&commands, buffer, delta_time);
}

/// Draw only the children whose bounds (or descendants' bounds) intersect the
/// content-space viewport `[vx0, vx1) x [vy0, vy1)` through
/// [`crate::retained::render_command`].
pub(super) fn render_children_with_commands_culled(
    children: &[Box<dyn Renderable>],
    buffer: &mut OptimizedBuffer,
    delta_time: f64,
    vx0: u32,
    vy0: u32,
    vx1: u32,
    vy1: u32,
) {
    let buf_w = buffer.width();
    let buf_h = buffer.height();
    let mut commands = Vec::new();
    for_each_in_z_order(children, |child| {
        if subtree_intersects_viewport(child, vx0, vy0, vx1, vy1, buf_w, buf_h) {
            crate::retained::render_command::collect_render_commands(child, &mut commands);
        }
    });
    crate::retained::render_command::execute_render_commands(&commands, buffer, delta_time);
}

#[inline]
fn rect_intersects_viewport(rect: Rect, vx0: u32, vy0: u32, vx1: u32, vy1: u32) -> bool {
    rect.width > 0
        && rect.height > 0
        && rect.x < vx1
        && rect.x.saturating_add(rect.width) > vx0
        && rect.y < vy1
        && rect.y.saturating_add(rect.height) > vy0
}

#[inline]
fn clip_intersects_viewport(
    clip: crate::buffer::ClipRect,
    vx0: u32,
    vy0: u32,
    vx1: u32,
    vy1: u32,
) -> bool {
    if clip.is_empty() {
        return false;
    }
    let cx0 = i64::from(clip.x);
    let cy0 = i64::from(clip.y);
    let cx1 = cx0 + i64::from(clip.width);
    let cy1 = cy0 + i64::from(clip.height);
    cx0 < i64::from(vx1) && cx1 > i64::from(vx0) && cy0 < i64::from(vy1) && cy1 > i64::from(vy0)
}

pub(in crate::retained) fn subtree_intersects_viewport(
    child: &dyn Renderable,
    vx0: u32,
    vy0: u32,
    vx1: u32,
    vy1: u32,
    buf_w: u32,
    buf_h: u32,
) -> bool {
    if !child.visible() {
        return false;
    }
    let state = child.state();
    let has_children = !state.children.is_empty();
    let vx1_i = i32::try_from(vx1).unwrap_or(i32::MAX);
    let vy1_i = i32::try_from(vy1).unwrap_or(i32::MAX);

    // Fast O(1) reject for leaf rows starting at or past the viewport edge.
    if !has_children && (state.top >= vy1_i || state.left >= vx1_i) {
        return false;
    }

    let own_intersects = child.paint_bounds(buf_w, buf_h).map_or_else(
        || {
            // Unknown paint bounds: keep conservatively unless zero-sized or
            // strictly past the viewport's far edge.
            state.width != Some(0)
                && state.height != Some(0)
                && state.top < vy1_i
                && state.left < vx1_i
        },
        |rect| rect_intersects_viewport(rect, vx0, vy0, vx1, vy1),
    );

    if own_intersects {
        return true;
    }
    if !has_children {
        return false;
    }
    if let Some(clip) = child.scissor_rect()
        && !clip_intersects_viewport(clip, vx0, vy0, vx1, vy1)
    {
        return false;
    }
    state.children.iter().any(|grandchild| {
        subtree_intersects_viewport(grandchild.as_ref(), vx0, vy0, vx1, vy1, buf_w, buf_h)
    })
}

/// Visit `children` in stable z-order: ascending `z_index`, and insertion
/// order within equal `z_index` values.
pub(in crate::retained) fn for_each_in_z_order<'a>(
    children: &'a [Box<dyn Renderable>],
    mut visit: impl FnMut(&'a dyn Renderable),
) {
    // Skip the index allocation and sort whenever children are already in
    // non-decreasing z-order (the common case for lists and scroll boxes).
    if children.len() <= 1
        || children
            .windows(2)
            .all(|w| w[0].z_index() <= w[1].z_index())
    {
        for child in children {
            visit(child.as_ref());
        }
        return;
    }
    let mut child_indices: Vec<usize> = (0..children.len()).collect();
    child_indices.sort_by_key(|idx| (children[*idx].z_index(), *idx));
    for idx in child_indices {
        visit(children[idx].as_ref());
    }
}

/// The root container. Holds the top-level renderable tree.
///
/// [`RootRenderable::render_commands`] and
/// [`RootRenderable::render_with_commands`] build and run the tree's draw
/// list, as upstream's `RootRenderable.render` does.
#[derive(Debug, Default)]
pub struct RootRenderable {
    /// The root's shared state; its children are the top-level renderables.
    pub state: RenderableState,
}

impl RootRenderable {
    /// Create an empty root with the ID `id` and default state.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            state: state_with_id(RenderableHandle::next(), id.into()),
        }
    }

    /// Create an empty root from `options`. An `id` of `None` gives
    /// `renderable-<handle>`.
    #[must_use]
    pub fn with_options(options: RenderableOptions) -> Self {
        Self {
            state: options_to_state_with_default_id(options),
        }
    }
}

/// Former name of [`RootRenderable`].
///
/// TypeScript OpenTUI uses `BaseRenderable` for its polymorphic base class;
/// Rust's corresponding polymorphic type is [`dyn Renderable`](Renderable).
/// Keeping the old concrete name canonical made name-based ports silently
/// narrow trait-object positions to the root container.
#[deprecated(
    since = "0.9.0",
    note = "the concrete root container is RootRenderable; use dyn Renderable for polymorphic positions"
)]
pub type BaseRenderable = RootRenderable;

impl Default for RenderableState {
    fn default() -> Self {
        default_state()
    }
}

/// The ID a renderable gets when it is created without one: upstream's
/// `renderable-<num>`, with the handle as the number.
pub(in crate::retained) fn default_id(handle: RenderableHandle) -> String {
    format!("renderable-{handle}")
}

fn default_state() -> RenderableState {
    let handle = RenderableHandle::next();
    state_with_id(handle, default_id(handle))
}

/// The default state with the ID `id`, so that a constructor with an
/// explicit ID does not format a default ID first.
fn state_with_id(handle: RenderableHandle, id: String) -> RenderableState {
    RenderableState {
        handle,
        id,
        position: PositionMode::default(),
        left: 0,
        top: 0,
        width: None,
        height: None,
        right: None,
        bottom: None,
        margin_top: 0,
        margin_right: 0,
        margin_bottom: 0,
        margin_left: 0,
        z_index: 0,
        visible: true,
        fg: None,
        bg: None,
        bold: false,
        italic: false,
        underline: false,
        strikethrough: false,
        dim: false,
        blink: false,
        opacity: 1.0,
        dirty: false,
        children: Vec::new(),
        parent_handle: None,
        parent: None,
        destroyed: false,
        listeners: RenderableListeners::default(),
    }
}

/// The state for `opts`, for a constructor that has no ID of its own.
///
/// `opts.id` of `None` gives the default ID `renderable-<handle>`.
pub fn options_to_state_with_default_id(mut opts: RenderableOptions) -> RenderableState {
    let handle = RenderableHandle::next();
    let id = opts.id.take().unwrap_or_else(|| default_id(handle));
    state_from_options(handle, id, opts)
}

/// The state for `opts`, for a constructor that sets the ID itself.
///
/// `opts.id` of `None` gives an empty ID, not upstream's default, so the
/// caller must set `state.id` afterwards. This avoids formatting a default ID
/// that the caller discards. A constructor that takes its ID from `opts` must
/// use [`options_to_state_with_default_id`] instead.
pub fn options_to_state(mut opts: RenderableOptions) -> RenderableState {
    let id = opts.id.take().unwrap_or_default();
    state_from_options(RenderableHandle::next(), id, opts)
}

/// Clamp an initial opacity from options to `0.0..=1.0`, mapping `NaN` to `1.0`.
#[inline]
const fn clamp_initial_opacity(opacity: f32) -> f32 {
    if opacity.is_nan() {
        1.0
    } else if opacity <= 0.0 {
        0.0
    } else if opacity >= 1.0 {
        1.0
    } else {
        opacity
    }
}

fn state_from_options(
    handle: RenderableHandle,
    id: String,
    opts: RenderableOptions,
) -> RenderableState {
    RenderableState {
        handle,
        id,
        position: opts.position,
        left: opts.left,
        top: opts.top,
        width: opts.width,
        height: opts.height,
        right: opts.right,
        bottom: opts.bottom,
        margin_top: opts.margin_top,
        margin_right: opts.margin_right,
        margin_bottom: opts.margin_bottom,
        margin_left: opts.margin_left,
        z_index: opts.z_index,
        visible: opts.visible,
        fg: opts.fg,
        bg: opts.bg,
        bold: opts.bold,
        italic: opts.italic,
        underline: opts.underline,
        strikethrough: opts.strikethrough,
        dim: opts.dim,
        blink: opts.blink,
        opacity: clamp_initial_opacity(opts.opacity),
        dirty: false,
        children: Vec::new(),
        parent_handle: None,
        parent: None,
        destroyed: false,
        listeners: RenderableListeners::default(),
    }
}

impl Renderable for RootRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {
        // Root container renders nothing itself
    }
}
