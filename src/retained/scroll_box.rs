//! `ScrollBoxRenderable` — a container renderable that shows a window onto a
//! larger content area.
//!
//! # How it differs from every other renderable here
//!
//! Every other renderable draws into the frame buffer at its own `left`/`top`,
//! and [`Renderable::render_recursive`] hands each child the same buffer. A
//! parent can clip its children with [`Renderable::scissor_rect`], but it
//! cannot displace them: there is no coordinate to displace them by.
//!
//! A scroll box needs both. It gets them through the retained layer's shared
//! [`ChildRenderBuffer`], which draws the
//! children offscreen from [`Renderable::render`] and copies a clipped,
//! displaced window into the frame. So:
//!
//! - **Child coordinates are content coordinates.** A child at `top: 40` sits
//!   40 rows down the content, not 40 rows down the screen. `(0, 0)` is the top
//!   left of the content, not of the viewport.
//! - **Clipping is exact.** The copy carries the buffer's wide-character
//!   repair, so a double-width grapheme straddling the viewport edge lands as a
//!   blank rather than a torn half.
//! - **Nothing escapes the viewport.** A child drawing far outside the content
//!   area is clipped by its own buffer, exactly as a child drawing outside the
//!   screen is clipped by the frame buffer today.
//!
//! # Scrolling is a value, not an input handler
//!
//! This is a renderer-first crate, so the scroll box holds the offset and
//! clamps it; it does not read the keyboard, and it reads the mouse wheel
//! only when [`ScrollBoxRenderable::set_wheel_scrolling`] turns that on. An
//! application passes its events in: [`ScrollBoxRenderable::handle_key_press`]
//! and [`ScrollBoxRenderable::handle_wheel`] apply upstream's key table and
//! wheel rules. [`ScrollBoxRenderable::try_wheel_step`] takes a wheel step
//! only when the box can move that way, so that with
//! [`RenderableMouseEvent::scroll_taker`](crate::retained::RenderableMouseEvent::scroll_taker)
//! one step moves only the innermost scroller. [`ScrollBoxRenderable::scroll_by`],
//! [`ScrollBoxRenderable::scroll_by_unit`] and
//! [`ScrollBoxRenderable::scroll_child_into_view`] scroll from anything else:
//! a scrollbar drag, a search hit, or a streaming append.
//!
//! # Example
//!

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::input::{LinearScrollAccel, ScrollAcceleration};
use crate::retained::base::{
    ChildRenderBuffer, ChildRenderRegion, Renderable, RenderableHandle, RenderableOptions,
    RenderableState, options_to_state,
};
use std::fmt;

#[path = "scroll_box_sticky.rs"]
mod sticky;
pub use sticky::StickyStart;

#[path = "scroll_box_into_view.rs"]
mod into_view;
use into_view::IntoViewTarget;
pub use into_view::{ScrollAlign, ScrollIntoViewOptions};

#[path = "scroll_box_units.rs"]
mod units;

#[path = "scroll_box_wheel.rs"]
mod wheel;

#[path = "scroll_box_keys.rs"]
mod keys;

#[path = "scroll_box_bars.rs"]
mod bars;

#[path = "scroll_box_edge_scroll.rs"]
mod edge_scroll;
pub use edge_scroll::EdgeAutoScrollConfig;

/// When a scrollbar is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollbarVisibility {
    /// Draw the scrollbar only while the content is larger than the viewport.
    #[default]
    Auto,
    /// Always reserve and draw the scrollbar.
    Always,
    /// Never reserve or draw the scrollbar; the viewport keeps the full size.
    Never,
}

/// Options specific to [`ScrollBoxRenderable`].
#[derive(Clone, Debug)]
pub struct ScrollBoxOptions {
    /// Width of the scrollable content area in cells.
    pub content_width: u32,
    /// Height of the scrollable content area in cells.
    pub content_height: u32,
    /// Fill drawn behind the content. `None` leaves whatever is underneath.
    pub background_color: Option<Rgba>,
    /// When the vertical scrollbar is drawn.
    pub vertical_scrollbar: ScrollbarVisibility,
    /// When the horizontal scrollbar is drawn.
    pub horizontal_scrollbar: ScrollbarVisibility,
    /// Color of the scrollbar thumb. `None` is upstream's `#9a9ea3`.
    pub scrollbar_color: Option<Rgba>,
    /// Fill of the scrollbar track, which is also the thumb's background.
    /// `None` is upstream's `#252527`.
    pub scrollbar_track_color: Option<Rgba>,
    /// Keep the view pinned to the end when the content grows while it is
    /// already at the end. This is what a streaming log wants: it follows new
    /// output, and stops following the moment the reader scrolls up.
    pub sticky_scroll: bool,
}

impl Default for ScrollBoxOptions {
    fn default() -> Self {
        Self {
            content_width: 0,
            content_height: 0,
            background_color: None,
            vertical_scrollbar: ScrollbarVisibility::default(),
            horizontal_scrollbar: ScrollbarVisibility::Never,
            scrollbar_color: None,
            scrollbar_track_color: None,
            sticky_scroll: false,
        }
    }
}

/// Resolved viewport geometry for one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Viewport {
    width: u32,
    height: u32,
    show_vertical: bool,
    show_horizontal: bool,
}

/// Per-frame scroll and geometry snapshot delivered to
/// [`ScrollBoxRenderable::set_on_scroll_change`] and returned by
/// [`ScrollBoxRenderable::scroll_state`] (GH #28 / upstream PRs #1798, #1805).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScrollChangeEvent {
    /// Current horizontal scroll offset in cells.
    pub scroll_left: u32,
    /// Current vertical scroll offset in cells.
    pub scroll_top: u32,
    /// Current visible viewport width in cells.
    pub viewport_width: u32,
    /// Current visible viewport height in cells.
    pub viewport_height: u32,
    /// Current scrollable content width in cells.
    pub content_width: u32,
    /// Current scrollable content height in cells (excluding viewport padding).
    pub content_height: u32,
}

#[derive(Clone, Debug)]
enum AnchorTarget {
    Handle(RenderableHandle),
    Id(String),
}

#[derive(Clone, Debug)]
struct ScrollAnchor {
    target: AnchorTarget,
    /// Viewport-relative `(child.left - scroll_left, child.top - scroll_top)`
    /// captured when anchored (or on first sighting after anchoring).
    viewport_offset: Option<(i32, i32)>,
}

type AfterLayoutFn = Box<dyn FnOnce(&mut ScrollBoxRenderable)>;
struct AfterLayoutCallback(AfterLayoutFn);

impl fmt::Debug for AfterLayoutCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AfterLayoutCallback(..)")
    }
}

type ScrollChangeFn = Box<dyn FnMut(ScrollChangeEvent)>;
struct ScrollChangeCallback(ScrollChangeFn);

impl fmt::Debug for ScrollChangeCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ScrollChangeCallback(..)")
    }
}

/// A container renderable that draws a scrollable window onto its children.
///
/// See the [module documentation](self) for the coordinate contract.
#[derive(Debug)]
pub struct ScrollBoxRenderable {
    /// Shared renderable state. `width`/`height` are the outer size, including
    /// any reserved scrollbar row or column.
    pub state: RenderableState,
    opts: ScrollBoxOptions,
    /// The edge the view holds to; upstream `stickyStart`.
    sticky_start: Option<StickyStart>,
    scroll_left: u32,
    /// Unapplied horizontal wheel movement; upstream `scrollAccumulatorX`.
    wheel_accumulator_x: f64,
    /// Unapplied vertical wheel movement; upstream `scrollAccumulatorY`.
    wheel_accumulator_y: f64,
    /// The wheel acceleration policy; upstream `scrollAccel`.
    scroll_accel: Box<dyn ScrollAcceleration>,
    scroll_top: u32,
    /// The reader has scrolled away from the sticky start; upstream
    /// `_hasManualScroll`.
    has_manual_scroll: bool,
    /// Whether the reader's last explicit scroll landed within one row/col of
    /// the sticky edge (so a same-size resize can re-engage, while content
    /// shrinking onto a manually scrolled position does not — upstream #2185).
    near_sticky_edge: bool,
    /// A sticky start is being applied; upstream `_isApplyingStickyScroll`.
    applying_sticky: bool,
    /// Deferred programmatic scroll targets when `scroll_to` is called while
    /// laid out at zero rows/columns or past the current range (upstream #2185).
    pending_scroll_top: Option<u32>,
    pending_scroll_left: Option<u32>,
    /// Deferred post-layout `scroll_*_into_view` request (GH #31 / PR #1811).
    pending_into_view: Option<(IntoViewTarget, ScrollIntoViewOptions)>,
    /// Active viewport-pinned child anchor (GH #31 / PR #1811).
    anchor: Option<ScrollAnchor>,
    /// One-shot callbacks executed after layout resolution and before paint.
    after_layout_callbacks: Vec<AfterLayoutCallback>,
    /// Optional per-frame coalesced scroll-change listener (GH #28 / PR #1805).
    on_scroll_change: Option<ScrollChangeCallback>,
    /// Last state reported to `on_scroll_change`.
    last_reported_scroll: Option<ScrollChangeEvent>,
    /// Vertical padding rows above and below content inside the scroll range.
    padding_top: u32,
    padding_bottom: u32,
    /// Shared clipped/offset draw target for the children, reused across frames.
    content: ChildRenderBuffer,
    /// The step that `ScrollUnit::Step` multiplies, for both axes. `None` counts as 1.
    scroll_step: Option<f64>,
    /// The box takes wheel steps itself; off by default.
    wheel_scrolling: bool,
    /// Skip rendering children outside the visible viewport (upstream PR #1756).
    viewport_culling: bool,
    /// Frame-paced drag edge auto-scroll configuration.
    edge_auto_scroll: EdgeAutoScrollConfig,
    /// Fractional horizontal cell accumulator for edge auto-scroll.
    edge_scroll_accum_x: f64,
    /// Fractional vertical cell accumulator for edge auto-scroll.
    edge_scroll_accum_y: f64,
}

impl ScrollBoxRenderable {
    /// Create a scroll box.
    ///
    /// `options.width`/`options.height` give the outer size on screen. A scroll
    /// box with no width or height draws nothing.
    #[must_use]
    pub fn new(id: impl Into<String>, options: RenderableOptions, opts: ScrollBoxOptions) -> Self {
        let mut state = options_to_state(options);
        state.id = id.into();
        let content = ChildRenderBuffer::new(1, 1);
        Self {
            state,
            opts,
            sticky_start: None,
            scroll_left: 0,
            wheel_accumulator_x: 0.0,
            wheel_accumulator_y: 0.0,
            scroll_accel: Box::new(LinearScrollAccel::new()),
            scroll_top: 0,
            has_manual_scroll: false,
            near_sticky_edge: false,
            applying_sticky: false,
            pending_scroll_top: None,
            pending_scroll_left: None,
            pending_into_view: None,
            anchor: None,
            after_layout_callbacks: Vec::new(),
            on_scroll_change: None,
            last_reported_scroll: None,
            padding_top: 0,
            padding_bottom: 0,
            content,
            scroll_step: None,
            wheel_scrolling: false,
            viewport_culling: true,
            edge_auto_scroll: EdgeAutoScrollConfig::default(),
            edge_scroll_accum_x: 0.0,
            edge_scroll_accum_y: 0.0,
        }
    }

    /// Outer width, including a reserved scrollbar column.
    pub(super) fn outer_width(&self) -> u32 {
        self.state.width.unwrap_or(0)
    }

    /// Outer height, including a reserved scrollbar row.
    pub(super) fn outer_height(&self) -> u32 {
        self.state.height.unwrap_or(0)
    }

    /// Current `(width, height)` of the internal offscreen child buffer.
    #[must_use]
    pub fn backing_buffer_size(&self) -> (u32, u32) {
        self.content.size()
    }

    /// Total scrollable vertical extent including viewport top and bottom padding.
    pub(super) const fn effective_content_height(&self) -> u32 {
        self.opts
            .content_height
            .saturating_add(self.padding_top)
            .saturating_add(self.padding_bottom)
    }

    /// Set vertical viewport padding rows above and below the content area
    /// (GH #28 / upstream PR #1805).
    ///
    /// Both `top` and `bottom` are included in the vertical scroll range so
    /// the last content rows remain reachable when vertical padding is set.
    pub fn set_viewport_padding(&mut self, top: u32, bottom: u32) {
        if self.padding_top != top || self.padding_bottom != bottom {
            self.padding_top = top;
            self.padding_bottom = bottom;
            self.clamp_offsets();
            self.mark_dirty();
        }
    }

    /// Current vertical `(top, bottom)` viewport padding in rows.
    #[must_use]
    pub const fn viewport_padding(&self) -> (u32, u32) {
        (self.padding_top, self.padding_bottom)
    }

    /// Decide the scrollbars and the resulting viewport for the current sizes.
    ///
    /// Reserving one bar can shrink the other axis enough to need a bar there
    /// too, so `Auto` is resolved in two passes rather than one.
    fn viewport(&self) -> Viewport {
        let outer_width = self.outer_width();
        let outer_height = self.outer_height();
        let effective_h = self.effective_content_height();

        let mut show_vertical = match self.opts.vertical_scrollbar {
            ScrollbarVisibility::Always => true,
            ScrollbarVisibility::Never => false,
            ScrollbarVisibility::Auto => effective_h > outer_height,
        };
        let mut show_horizontal = match self.opts.horizontal_scrollbar {
            ScrollbarVisibility::Always => true,
            ScrollbarVisibility::Never => false,
            ScrollbarVisibility::Auto => self.opts.content_width > outer_width,
        };

        let first_pass_width = outer_width.saturating_sub(u32::from(show_vertical));
        let first_pass_height = outer_height.saturating_sub(u32::from(show_horizontal));
        if self.opts.vertical_scrollbar == ScrollbarVisibility::Auto
            && !show_vertical
            && effective_h > first_pass_height
        {
            show_vertical = true;
        }
        if self.opts.horizontal_scrollbar == ScrollbarVisibility::Auto
            && !show_horizontal
            && self.opts.content_width > first_pass_width
        {
            show_horizontal = true;
        }

        Viewport {
            width: outer_width.saturating_sub(u32::from(show_vertical)),
            height: outer_height.saturating_sub(u32::from(show_horizontal)),
            show_vertical,
            show_horizontal,
        }
    }

    /// Visible content width in cells, excluding any reserved scrollbar column.
    #[must_use]
    pub fn viewport_width(&self) -> u32 {
        self.viewport().width
    }

    /// Visible content height in cells, excluding any reserved scrollbar row.
    #[must_use]
    pub fn viewport_height(&self) -> u32 {
        self.viewport().height
    }

    /// Content area size in cells.
    #[must_use]
    pub const fn content_size(&self) -> (u32, u32) {
        (self.opts.content_width, self.opts.content_height)
    }

    /// Total scrollable height in cells: the content height plus vertical
    /// viewport padding, whether or not it fits the viewport.
    #[must_use]
    pub const fn scroll_height(&self) -> u32 {
        self.effective_content_height()
    }

    /// Total scrollable width in cells.
    #[must_use]
    pub const fn scroll_width(&self) -> u32 {
        self.opts.content_width
    }

    /// Set when the vertical scrollbar is drawn.
    pub fn set_vertical_scrollbar(&mut self, visibility: ScrollbarVisibility) {
        if self.opts.vertical_scrollbar != visibility {
            self.opts.vertical_scrollbar = visibility;
            self.clamp_offsets();
            self.mark_dirty();
        }
    }

    /// Set when the horizontal scrollbar is drawn.
    pub fn set_horizontal_scrollbar(&mut self, visibility: ScrollbarVisibility) {
        if self.opts.horizontal_scrollbar != visibility {
            self.opts.horizontal_scrollbar = visibility;
            self.clamp_offsets();
            self.mark_dirty();
        }
    }

    /// Set the scrollbar thumb color, or `None` for white.
    pub fn set_scrollbar_color(&mut self, color: Option<Rgba>) {
        self.opts.scrollbar_color = color;
        self.mark_dirty();
    }

    /// Set the scrollbar track color, or `None` to draw no track.
    pub fn set_scrollbar_track_color(&mut self, color: Option<Rgba>) {
        self.opts.scrollbar_track_color = color;
        self.mark_dirty();
    }

    /// Bring both offsets back into range after a geometry change. Returns
    /// whether an offset moved.
    pub(super) fn clamp_offsets(&mut self) -> bool {
        let (top, left) = (self.scroll_top, self.scroll_left);
        self.scroll_top = top.min(self.max_scroll_top());
        self.scroll_left = left.min(self.max_scroll_left());
        (self.scroll_top, self.scroll_left) != (top, left)
    }

    /// Largest valid vertical offset. Zero when the content fits.
    #[must_use]
    pub fn max_scroll_top(&self) -> u32 {
        self.effective_content_height()
            .saturating_sub(self.viewport().height)
    }

    /// Largest valid horizontal offset. Zero when the content fits.
    #[must_use]
    pub fn max_scroll_left(&self) -> u32 {
        self.opts
            .content_width
            .saturating_sub(self.viewport().width)
    }

    /// Current vertical offset, in content rows.
    #[must_use]
    pub const fn scroll_top(&self) -> u32 {
        self.scroll_top
    }

    /// Current horizontal offset, in content columns.
    #[must_use]
    pub const fn scroll_left(&self) -> u32 {
        self.scroll_left
    }

    /// Whether the last content row is visible.
    #[must_use]
    pub fn is_at_bottom(&self) -> bool {
        self.scroll_top >= self.max_scroll_top()
    }

    /// Whether the first content row is visible.
    #[must_use]
    pub const fn is_at_top(&self) -> bool {
        self.scroll_top == 0
    }

    /// Set the vertical offset, clamped to the scrollable range.
    pub fn set_scroll_top(&mut self, top: u32) {
        self.pending_scroll_top = None;
        if !self.applying_sticky {
            self.anchor = None;
            self.pending_into_view = None;
        }
        let clamped = top.min(self.max_scroll_top());
        if clamped != self.scroll_top {
            self.scroll_top = clamped;
            self.mark_dirty();
        }
        self.sync_manual_scroll_state();
    }

    /// Set the horizontal offset, clamped to the scrollable range.
    pub fn set_scroll_left(&mut self, left: u32) {
        self.pending_scroll_left = None;
        if !self.applying_sticky {
            self.anchor = None;
            self.pending_into_view = None;
        }
        let clamped = left.min(self.max_scroll_left());
        if clamped != self.scroll_left {
            self.scroll_left = clamped;
            self.mark_dirty();
        }
        self.sync_manual_scroll_state();
    }

    /// Programmatically scroll to `(left, top)`, clamping immediately and
    /// preserving out-of-range or zero-row targets for the next geometry update
    /// without falsely pinning a zero-row box to the end (upstream PRs #1811, #2185).
    ///
    /// Calling `scroll_to` with `top >= scroll_height()` on a non-empty box
    /// (including `u32::MAX`) keeps the view pinned to the end if content grows
    /// before the next layout pass.
    pub fn scroll_to(&mut self, left: u32, top: u32) {
        self.anchor = None;
        self.pending_into_view = None;
        let viewport = self.viewport();
        let effective_h = self.effective_content_height();
        let zero_y = effective_h == 0 || viewport.height == 0;
        let zero_x = self.opts.content_width == 0 || viewport.width == 0;
        let max_top = self.max_scroll_top();
        let max_left = self.max_scroll_left();

        if zero_y || top > max_top {
            let deferred_top = if !zero_y && top >= effective_h {
                u32::MAX
            } else {
                top
            };
            self.pending_scroll_top = Some(deferred_top);
        } else {
            self.pending_scroll_top = None;
        }
        if zero_x || left > max_left {
            let deferred_left = if !zero_x && left >= self.opts.content_width {
                u32::MAX
            } else {
                left
            };
            self.pending_scroll_left = Some(deferred_left);
        } else {
            self.pending_scroll_left = None;
        }

        let clamped_top = top.min(max_top);
        let clamped_left = left.min(max_left);
        if clamped_top != self.scroll_top || clamped_left != self.scroll_left {
            self.scroll_top = clamped_top;
            self.scroll_left = clamped_left;
            self.mark_dirty();
        }
        if !zero_y || !zero_x {
            self.sync_manual_scroll_state();
        }
    }

    /// Apply any pending programmatic `scroll_to` targets once the
    /// corresponding axis has non-zero content and viewport dimensions.
    /// Returns `(applied_x, applied_y)`.
    pub(super) fn apply_pending_scroll(&mut self) -> (bool, bool) {
        let viewport = self.viewport();
        let now_has_y = self.effective_content_height() > 0 && viewport.height > 0;
        let now_has_x = self.opts.content_width > 0 && viewport.width > 0;
        let mut applied_y = false;
        let mut applied_x = false;
        if now_has_y && let Some(target_top) = self.pending_scroll_top.take() {
            self.scroll_top = target_top.min(self.max_scroll_top());
            applied_y = true;
        }
        if now_has_x && let Some(target_left) = self.pending_scroll_left.take() {
            self.scroll_left = target_left.min(self.max_scroll_left());
            applied_x = true;
        }
        (applied_x, applied_y)
    }

    /// Move the offset by a signed delta, clamped to the scrollable range.
    ///
    /// Deltas are `i32` because scrolling up from the top and down from the
    /// bottom are ordinary events, not caller errors: both saturate at the end
    /// of the range rather than wrapping. Zero deltas leave that axis's
    /// pending target, anchor, and sticky state untouched (upstream PR #2249).
    pub fn scroll_by(&mut self, delta_x: i32, delta_y: i32) {
        if delta_y != 0 {
            let next_top = i64::from(self.scroll_top) + i64::from(delta_y);
            self.set_scroll_top(next_top.clamp(0, i64::from(u32::MAX)) as u32);
        }
        if delta_x != 0 {
            let next_left = i64::from(self.scroll_left) + i64::from(delta_x);
            self.set_scroll_left(next_left.clamp(0, i64::from(u32::MAX)) as u32);
        }
    }

    /// Scroll to the first content row.
    pub fn scroll_to_top(&mut self) {
        self.set_scroll_top(0);
    }

    /// Scroll to the last content row.
    pub fn scroll_to_bottom(&mut self) {
        self.set_scroll_top(self.max_scroll_top());
    }

    /// Scroll the smallest distance that brings content row `row` into view.
    ///
    /// A row already visible does not move the view.
    pub fn scroll_row_into_view(&mut self, row: u32) {
        let height = self.viewport().height;
        if height == 0 {
            return;
        }
        let padded_row = row.saturating_add(self.padding_top);
        if padded_row < self.scroll_top {
            self.set_scroll_top(padded_row);
        } else if padded_row >= self.scroll_top.saturating_add(height) {
            self.set_scroll_top(padded_row.saturating_sub(height - 1));
        }
    }

    /// Resize the content area.
    ///
    /// With `sticky_scroll` set and a [`StickyStart`], the view moves to the
    /// start unless the reader has scrolled away from it, and returns to the
    /// start once the reader is within one row or column of it. With
    /// `sticky_scroll` set and no start, a view already at the bottom stays at
    /// the new bottom; a view scrolled up keeps its position. Without
    /// `sticky_scroll`, the offset is only re-clamped.
    pub fn set_content_size(&mut self, width: u32, height: u32) {
        if width == self.opts.content_width && height == self.opts.content_height {
            return;
        }
        let was_at_bottom = self.is_at_bottom();
        self.opts.content_width = width;
        self.opts.content_height = height;

        let (applied_x, applied_y) = self.apply_pending_scroll();
        let applied_iv = self.apply_pending_into_view();
        let (anchor_active, _anchored_moved) = self.apply_anchor();
        let pending_on_sticky_axis = applied_iv
            || anchor_active
            || match self.sticky_start {
                Some(StickyStart::Top | StickyStart::Bottom) | None => applied_y,
                Some(StickyStart::Left | StickyStart::Right) => applied_x,
            };

        if pending_on_sticky_axis {
            self.clamp_offsets();
            self.sync_manual_scroll_state();
        } else if self.opts.sticky_scroll
            && let Some(start) = self.sticky_start
        {
            self.clamp_offsets();
            self.apply_sticky_start_after_resize(start);
        } else if self.opts.sticky_scroll && was_at_bottom {
            self.scroll_top = self.max_scroll_top();
            self.clamp_offsets();
        } else {
            self.clamp_offsets();
        }
        if (applied_x || applied_y) && !pending_on_sticky_axis {
            self.sync_manual_scroll_state();
        }
        self.mark_dirty();
    }

    /// Whether the view follows content appended at the end.
    #[must_use]
    pub const fn sticky_scroll(&self) -> bool {
        self.opts.sticky_scroll
    }

    /// Set whether the view follows content appended at the end.
    ///
    /// Turning sticky scroll on after layout re-sticks only when the view is
    /// already at its sticky edge (or has at most one scrollable row/column);
    /// setting it to `true` while already enabled leaves the current follow
    /// state unchanged (upstream PR #2185).
    pub fn set_sticky_scroll(&mut self, sticky: bool) {
        if sticky == self.opts.sticky_scroll {
            return;
        }
        self.opts.sticky_scroll = sticky;
        if sticky {
            let scrollable = self.max_scroll_top() > 1 || self.max_scroll_left() > 1;
            let at_edge = match self.sticky_start {
                Some(_) => self.is_at_sticky_position(),
                None => self.is_at_bottom(),
            };
            self.has_manual_scroll = scrollable && !at_edge;
            self.near_sticky_edge = !scrollable || at_edge;
        } else {
            self.has_manual_scroll = false;
            self.near_sticky_edge = false;
        }
    }

    /// Set the fill drawn behind the content, or `None` for no fill.
    pub fn set_background_color(&mut self, color: Option<Rgba>) {
        self.opts.background_color = color;
        self.mark_dirty();
    }

    /// Whether offscreen children are skipped when drawing the viewport.
    #[must_use]
    pub const fn viewport_culling(&self) -> bool {
        self.viewport_culling
    }

    /// Turn viewport culling of offscreen children on or off.
    pub fn set_viewport_culling(&mut self, enabled: bool) {
        if self.viewport_culling != enabled {
            self.viewport_culling = enabled;
            self.mark_dirty();
        }
    }

    /// Draw the children into the private content buffer and copy the visible
    /// window into `buffer`.
    pub(super) fn render_content(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        let viewport = self.viewport();
        if viewport.width == 0 || viewport.height == 0 {
            return;
        }

        // Apply vertical viewport padding without relocating child coordinates:
        // rows `[0, padding_top)` are top padding and rows after
        // `padding_top + content_height` are bottom padding.
        let (destination_top, source_top, visible_h) = if self.scroll_top < self.padding_top {
            let pad_rows = self.padding_top - self.scroll_top;
            if pad_rows >= viewport.height {
                return;
            }
            let remaining = viewport.height - pad_rows;
            (
                self.state.top.saturating_add_unsigned(pad_rows),
                0,
                remaining.min(self.opts.content_height),
            )
        } else {
            let src_y = self.scroll_top - self.padding_top;
            let remaining = self.opts.content_height.saturating_sub(src_y);
            (self.state.top, src_y, viewport.height.min(remaining))
        };
        if visible_h == 0 {
            return;
        }

        let req_w = self.opts.content_width.max(1);
        let full_h = self.opts.content_height.max(1);
        let visible_end = source_top.saturating_add(visible_h).min(full_h).max(1);
        let req_h = if self.viewport_culling
            && !self
                .state
                .children
                .iter()
                .any(|child| subtree_stretches_to_height(child.as_ref(), req_w, full_h))
        {
            visible_end
        } else {
            full_h
        };
        self.content.ensure_size(req_w, req_h);

        let region = ChildRenderRegion {
            destination_left: self.state.left,
            destination_top,
            source_left: self.scroll_left,
            source_top,
            width: viewport.width,
            height: visible_h,
            alpha_blend: true,
        };
        let clear = self.opts.background_color.unwrap_or(Rgba::TRANSPARENT);
        if self.viewport_culling {
            self.content.render_region_culled(
                &self.state.children,
                buffer,
                delta_time,
                clear,
                region,
            );
        } else {
            self.content
                .render_region(&self.state.children, buffer, delta_time, clear, region);
        }
    }

    /// The part of the viewport that is on the frame, as `(x, y, w, h)`.
    ///
    /// A scroll box positioned off the left or top edge is not simply clamped
    /// to zero: the part that ran off the edge is gone, so the rectangle both
    /// starts later and is that much smaller. `draw_buffer_region` already
    /// works this out for the content; this is the same arithmetic for the
    /// background fill, which would otherwise paint cells the content cannot
    /// reach.
    fn frame_rect(&self, viewport: Viewport) -> Option<(u32, u32, u32, u32)> {
        let x = self.state.left.max(0);
        let y = self.state.top.max(0);
        let width = i32::try_from(viewport.width).ok()? - (x - self.state.left);
        let height = i32::try_from(viewport.height).ok()? - (y - self.state.top);
        if width <= 0 || height <= 0 {
            return None;
        }
        Some((x as u32, y as u32, width as u32, height as u32))
    }
}

/// Whether `child` (or any visible descendant) expands its painted bounds to
/// fill the buffer height rather than staying bounded by its own size.
fn subtree_stretches_to_height(child: &dyn Renderable, width: u32, content_height: u32) -> bool {
    if !child.visible() {
        return false;
    }
    let state = child.state();
    if state.height.is_none() {
        let at_h = child.paint_bounds(width, content_height);
        let at_h_plus = child.paint_bounds(width, content_height.saturating_add(1));
        if at_h != at_h_plus || at_h.is_none() {
            return true;
        }
    }
    state
        .children
        .iter()
        .any(|grandchild| subtree_stretches_to_height(grandchild.as_ref(), width, content_height))
}

#[path = "scroll_box_lifecycle.rs"]
mod lifecycle;

#[cfg(test)]
#[path = "scroll_box_tests.rs"]
mod tests;
