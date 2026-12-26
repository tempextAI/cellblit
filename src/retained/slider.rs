//! `SliderRenderable` — a horizontal or vertical slider with a half-cell thumb.
//!
//! Port of upstream `SliderOptions` and `SliderRenderable`
//! (`packages/core/src/renderables/Slider.ts`, anomalyco/opentui `da5507e1`,
//! unchanged since `32d67005`). The value, bounds, view-port size, drawing,
//! and mouse rules follow upstream step by step, with its JavaScript number
//! rules: `Math.max` and `Math.min` pass a NaN through, `Math.round` rounds a
//! half toward positive infinity, and the setters compare with `!==`.
//!
//! # Value
//!
//! [`SliderRenderable::set_value`] clamps into `min..=max`. When `min` is
//! greater than `max` the result is `min`, as upstream's
//! `Math.max(min, Math.min(max, value))` gives. A changed value calls
//! [`SliderOptions::on_change`] and marks the slider dirty. Like upstream's
//! constructor, [`SliderRenderable::new`] stores the starting value and
//! view-port size as given, without clamping.
//!
//! # Drawing
//!
//! The track fills the slider's rectangle with the background color. The
//! thumb is measured in half cells along the slider's axis, so its edges move
//! by half a cell. Its length is the track length times
//! `view_port / (range + view_port)`, with the view port at least 1, rounded
//! down and at least one half cell. A cell the thumb covers fully draws `█`;
//! a cell it covers by half draws `▌` or `▐` when horizontal and `▀` or `▄`
//! when vertical, in the foreground color on the background color. Each glyph
//! takes one cell. The thumb never draws outside the slider's rectangle, and a
//! zero width or height draws nothing.
//!
//! # Input
//!
//! [`Renderable::on_mouse_default`], the built-in mouse hook, takes the
//! retained renderer's mouse events. A press on the track moves the thumb
//! under the pointer, and a press on the thumb grabs it where it was pressed.
//! Either press starts a drag: each drag event, and the release, moves the
//! thumb so that the grabbed point stays under the pointer. A press stops
//! propagation and prevents the default action, as upstream does; a drag
//! stops propagation only while the slider is dragging. A change made by the
//! mouse also asks the renderer for a frame. The pointer is measured in the
//! slider's own coordinate space, so a slider inside a
//! [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable) takes the
//! cell under the pointer, as upstream's screen position does. One case
//! differs. A slider that is scrolled fully out of view has no hit rectangle
//! in the renderer. If a captured drag goes on after that, the renderer
//! measures the pointer from the screen origin, so the thumb follows the
//! screen position instead of the slider's own coordinates.
//!
//! # Differences from upstream
//!
//! - Upstream also emits a `"change"` event with the new value.
//!   [`RenderableEvent`](crate::retained::RenderableEvent) listeners take no
//!   payload and the enum has no change variant, so the value reaches the
//!   application through [`SliderOptions::on_change`] only.
//! - Colors are [`Rgba`] values. Upstream also takes color strings, which
//!   [`Rgba::from_hex`] parses.
//! - With a negative `left` or `top`, the track fill is clipped to the cells
//!   on screen. Upstream draws no track fill there: its native `fillRect`
//!   takes unsigned coordinates, so a negative one wraps to a large value and
//!   the fill is skipped. The thumb cells on screen are the same in both.
//! - Upstream passes `flexShrink: 0` to its layout. The retained tree has no
//!   flex layout, so the slider's size is its `width` and `height`.

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id, rect_from_box,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType};
use crate::style::Style;

/// Upstream `defaultTrackBackgroundColor`, `#252527`.
const DEFAULT_TRACK_COLOR: Rgba = Rgba::from_rgb_hex(0x252527);
/// Upstream `defaultThumbBackgroundColor`, `#9a9ea3`.
const DEFAULT_THUMB_COLOR: Rgba = Rgba::from_rgb_hex(0x9a9ea3);

/// Which way a slider runs: upstream's `"vertical" | "horizontal"`.
///
/// The set is closed, as upstream's is, so the enum is exhaustive and a
/// caller can match on it without a wildcard arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SliderOrientation {
    /// The thumb moves left and right; the value grows to the right.
    Horizontal,
    /// The thumb moves up and down; the value grows downward.
    Vertical,
}

/// Called with the new value each time a slider's value changes.
pub type SliderChangeCallback = Box<dyn FnMut(f64)>;

/// Options for a [`SliderRenderable`]: upstream `SliderOptions`.
///
/// `#[non_exhaustive]`: start from [`SliderOptions::new`] and set the rest
/// with the `with_*` methods or by assigning the public fields.
#[non_exhaustive]
pub struct SliderOptions {
    /// Shared retained options: id, position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// Which way the slider runs. Required, as upstream.
    pub orientation: SliderOrientation,
    /// Starting value. `None` starts at `min`. It is not clamped.
    pub value: Option<f64>,
    /// Lower bound. Default 0.
    pub min: f64,
    /// Upper bound. Default 100.
    pub max: f64,
    /// How much of the range one view shows, which sets the thumb length.
    /// `None` takes upstream's default, a tenth of the range and at least 1.
    /// A given size is not clamped.
    pub view_port_size: Option<f64>,
    /// Track color. Default `#252527`.
    pub background_color: Rgba,
    /// Thumb color. Default `#9a9ea3`.
    pub foreground_color: Rgba,
    /// Called with the new value after each change.
    pub on_change: Option<SliderChangeCallback>,
}

impl SliderOptions {
    /// Options for a slider running `orientation`, with every other option at
    /// upstream's default.
    #[must_use]
    pub fn new(orientation: SliderOrientation) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            orientation,
            value: None,
            min: 0.0,
            max: 100.0,
            view_port_size: None,
            background_color: DEFAULT_TRACK_COLOR,
            foreground_color: DEFAULT_THUMB_COLOR,
            on_change: None,
        }
    }

    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the starting value.
    #[must_use]
    pub fn with_value(mut self, value: f64) -> Self {
        self.value = Some(value);
        self
    }

    /// Set the lower bound.
    #[must_use]
    pub fn with_min(mut self, min: f64) -> Self {
        self.min = min;
        self
    }

    /// Set the upper bound.
    #[must_use]
    pub fn with_max(mut self, max: f64) -> Self {
        self.max = max;
        self
    }

    /// Set the view-port size.
    #[must_use]
    pub fn with_view_port_size(mut self, size: f64) -> Self {
        self.view_port_size = Some(size);
        self
    }

    /// Set the track color.
    #[must_use]
    pub fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = color;
        self
    }

    /// Set the thumb color.
    #[must_use]
    pub fn with_foreground_color(mut self, color: Rgba) -> Self {
        self.foreground_color = color;
        self
    }

    /// Set the callback that receives each new value.
    #[must_use]
    pub fn with_on_change(mut self, on_change: impl FnMut(f64) + 'static) -> Self {
        self.on_change = Some(Box::new(on_change));
        self
    }
}

impl fmt::Debug for SliderOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SliderOptions")
            .field("renderable", &self.renderable)
            .field("orientation", &self.orientation)
            .field("value", &self.value)
            .field("min", &self.min)
            .field("max", &self.max)
            .field("view_port_size", &self.view_port_size)
            .field("background_color", &self.background_color)
            .field("foreground_color", &self.foreground_color)
            .field("on_change", &self.on_change.as_ref().map(|_| "callback"))
            .finish()
    }
}

/// A retained slider: upstream `SliderRenderable`.
pub struct SliderRenderable {
    /// Shared retained state: position, size, visibility, and the rest.
    pub state: RenderableState,
    orientation: SliderOrientation,
    value: f64,
    min: f64,
    max: f64,
    view_port_size: f64,
    background_color: Rgba,
    foreground_color: Rgba,
    on_change: Option<SliderChangeCallback>,
    /// Upstream `isDragging`: a press started a drag that no release ended.
    dragging: bool,
    /// Upstream `dragOffsetVirtual`: where the thumb was grabbed, in half
    /// cells from its unrounded value-implied start.
    drag_offset: f64,
    /// Pointer coordinate along the track where the current press began, used
    /// to ignore stationary clicks without moving the value (GH #77).
    drag_start_pointer: Option<f64>,
    /// True once a drag has moved away from `drag_start_pointer`.
    drag_moved: bool,
}

impl fmt::Debug for SliderRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SliderRenderable")
            .field("state", &self.state)
            .field("orientation", &self.orientation)
            .field("value", &self.value)
            .field("min", &self.min)
            .field("max", &self.max)
            .field("view_port_size", &self.view_port_size)
            .field("background_color", &self.background_color)
            .field("foreground_color", &self.foreground_color)
            .field("on_change", &self.on_change.as_ref().map(|_| "callback"))
            .field("dragging", &self.dragging)
            .field("drag_offset", &self.drag_offset)
            .field("drag_start_pointer", &self.drag_start_pointer)
            .field("drag_moved", &self.drag_moved)
            .finish()
    }
}

impl SliderRenderable {
    /// Create a slider from its options.
    #[must_use]
    pub fn new(options: SliderOptions) -> Self {
        let SliderOptions {
            renderable,
            orientation,
            value,
            min,
            max,
            view_port_size,
            background_color,
            foreground_color,
            on_change,
        } = options;
        Self {
            state: options_to_state_with_default_id(renderable),
            orientation,
            value: value.unwrap_or(min),
            min,
            max,
            view_port_size: view_port_size.unwrap_or_else(|| js_max(1.0, (max - min) * 0.1)),
            background_color,
            foreground_color,
            on_change,
            dragging: false,
            drag_offset: 0.0,
            drag_start_pointer: None,
            drag_moved: false,
        }
    }

    /// Which way the slider runs.
    #[must_use]
    pub const fn orientation(&self) -> SliderOrientation {
        self.orientation
    }

    /// The current value.
    #[must_use]
    pub const fn value(&self) -> f64 {
        self.value
    }

    /// Clamp `value` into `min..=max`. If the result differs from the current
    /// value, store it, call `on_change` with it, and mark the slider dirty.
    pub fn set_value(&mut self, value: f64) {
        self.update_value(value);
    }

    /// The lower bound.
    #[must_use]
    pub const fn min(&self) -> f64 {
        self.min
    }

    /// Set the lower bound. A value below the new bound moves up to it
    /// through [`set_value`](Self::set_value).
    pub fn set_min(&mut self, min: f64) {
        if !js_eq(min, self.min) {
            self.min = min;
            if self.value < min {
                self.update_value(min);
            }
            self.mark_dirty();
        }
    }

    /// The upper bound.
    #[must_use]
    pub const fn max(&self) -> f64 {
        self.max
    }

    /// Set the upper bound. A value above the new bound moves down to it
    /// through [`set_value`](Self::set_value).
    pub fn set_max(&mut self, max: f64) {
        if !js_eq(max, self.max) {
            self.max = max;
            if self.value > max {
                self.update_value(max);
            }
            self.mark_dirty();
        }
    }

    /// The view-port size.
    #[must_use]
    pub const fn view_port_size(&self) -> f64 {
        self.view_port_size
    }

    /// Set the view-port size, clamped to at least 0.01 and at most the
    /// range, as upstream's setter clamps it.
    pub fn set_view_port_size(&mut self, size: f64) {
        let clamped = js_max(0.01, js_min(size, self.max - self.min));
        if !js_eq(clamped, self.view_port_size) {
            self.view_port_size = clamped;
            self.mark_dirty();
        }
    }

    /// The track color.
    #[must_use]
    pub const fn background_color(&self) -> Rgba {
        self.background_color
    }

    /// Set the track color.
    pub fn set_background_color(&mut self, color: Rgba) {
        self.background_color = color;
        self.mark_dirty();
    }

    /// The thumb color.
    #[must_use]
    pub const fn foreground_color(&self) -> Rgba {
        self.foreground_color
    }

    /// Set the thumb color.
    pub fn set_foreground_color(&mut self, color: Rgba) {
        self.foreground_color = color;
        self.mark_dirty();
    }

    /// Upstream's `value` setter. Returns whether the value changed.
    fn update_value(&mut self, value: f64) -> bool {
        let clamped = js_max(self.min, js_min(self.max, value));
        if js_eq(clamped, self.value) {
            return false;
        }
        self.value = clamped;
        if let Some(on_change) = self.on_change.as_mut() {
            on_change(clamped);
        }
        self.mark_dirty();
        true
    }

    /// Track length in cells: upstream `this.width` or `this.height`.
    fn track_cells(&self) -> f64 {
        let cells = match self.orientation {
            SliderOrientation::Horizontal => self.state.width,
            SliderOrientation::Vertical => self.state.height,
        };
        f64::from(cells.unwrap_or(0))
    }

    /// The track's first cell along the axis: upstream `this.x` or `this.y`.
    fn track_origin(&self) -> f64 {
        f64::from(match self.orientation {
            SliderOrientation::Horizontal => self.state.left,
            SliderOrientation::Vertical => self.state.top,
        })
    }

    /// Upstream `getVirtualThumbSize`: the thumb length in half cells.
    fn virtual_thumb_size(&self) -> f64 {
        let track = self.track_cells() * 2.0;
        let range = self.max - self.min;
        if range == 0.0 {
            return track;
        }
        let view_port = js_max(1.0, self.view_port_size);
        let content = range + view_port;
        if content <= view_port {
            return track;
        }
        let calculated = (track * (view_port / content)).floor();
        js_max(1.0, js_min(calculated, track))
    }

    /// Exact (unrounded) thumb start in half cells implied by the current value.
    fn virtual_thumb_start_exact(&self) -> f64 {
        let track = self.track_cells() * 2.0;
        let range = self.max - self.min;
        if range == 0.0 {
            return 0.0;
        }
        let ratio = (self.value - self.min) / range;
        ratio * (track - self.virtual_thumb_size())
    }

    /// Upstream `getVirtualThumbStart`: the painted thumb start in half cells.
    fn virtual_thumb_start(&self) -> f64 {
        js_round(self.virtual_thumb_start_exact())
    }

    /// Upstream `getThumbRect` hit test: whether the cell at `(x, y)` is on
    /// the thumb, which is at least one cell long.
    fn thumb_contains(&self, x: f64, y: f64) -> bool {
        let start = self.virtual_thumb_start();
        let first = (start / 2.0).floor();
        // `midpoint` is `(a + b) / 2` for every start a slider reaches.
        let end_cell = f64::midpoint(start, self.virtual_thumb_size()).ceil();
        let cells = js_max(1.0, end_cell - first);
        let left = f64::from(self.state.left);
        let top = f64::from(self.state.top);
        let width = f64::from(self.state.width.unwrap_or(0));
        let height = f64::from(self.state.height.unwrap_or(0));
        let (thumb_x, thumb_y, thumb_w, thumb_h) = match self.orientation {
            SliderOrientation::Vertical => (left, top + first, width, cells),
            SliderOrientation::Horizontal => (left + first, top, cells, height),
        };
        x >= thumb_x && x < thumb_x + thumb_w && y >= thumb_y && y < thumb_y + thumb_h
    }

    /// Upstream `calculateDragOffsetVirtual`: where the pointer holds the
    /// thumb, in half cells from the unrounded value-implied thumb start
    /// (GH #77 / upstream PR #2031).
    fn drag_offset_at(&self, pointer: f64) -> f64 {
        let along = pointer - self.track_origin();
        let virtual_pointer = js_max(0.0, js_min(self.track_cells() * 2.0, along * 2.0));
        let offset = virtual_pointer - self.virtual_thumb_start_exact();
        js_max(0.0, js_min(self.virtual_thumb_size(), offset))
    }

    /// Upstream `updateValueFromMouseDirect`: the value under the pointer.
    fn value_at(&self, pointer: f64) -> f64 {
        let track = self.track_cells();
        let along = js_max(0.0, js_min(track, pointer - self.track_origin()));
        let ratio = if track == 0.0 { 0.0 } else { along / track };
        self.min + ratio * (self.max - self.min)
    }

    /// Upstream `updateValueFromMouseWithOffset`: the value that puts the
    /// grabbed point of the thumb under the pointer.
    fn value_dragged_to(&self, pointer: f64) -> f64 {
        let track = self.track_cells();
        let along = js_max(0.0, js_min(track, pointer - self.track_origin()));
        let max_start = js_max(0.0, track * 2.0 - self.virtual_thumb_size());
        let start = js_max(0.0, js_min(max_start, along * 2.0 - self.drag_offset));
        let ratio = if max_start == 0.0 {
            0.0
        } else {
            start / max_start
        };
        self.min + ratio * (self.max - self.min)
    }

    /// Upstream's glyph for thumb cell `index`, which spans half cells
    /// `2 * index` to `2 * index + 2`.
    fn thumb_glyph(&self, index: f64, start: f64, end: f64) -> char {
        let cell_start = index * 2.0;
        let covered_from = js_max(start, cell_start);
        let coverage = js_min(end, cell_start + 2.0) - covered_from;
        let at_cell_start = js_eq(covered_from, cell_start);
        if coverage >= 2.0 {
            return '█';
        }
        match self.orientation {
            SliderOrientation::Horizontal if at_cell_start => '▌',
            SliderOrientation::Horizontal => '▐',
            SliderOrientation::Vertical if coverage > 0.0 && at_cell_start => '▀',
            SliderOrientation::Vertical if coverage > 0.0 => '▄',
            SliderOrientation::Vertical => ' ',
        }
    }

    /// Upstream `renderHorizontal` and `renderVertical` after the track fill:
    /// draw each thumb cell across the slider's full thickness.
    fn draw_thumb(&self, buffer: &mut OptimizedBuffer) {
        let width = self.state.width.unwrap_or(0);
        let height = self.state.height.unwrap_or(0);
        let (along_cells, across_cells, along_origin, across_origin, along_limit, across_limit) =
            match self.orientation {
                SliderOrientation::Horizontal => (
                    width,
                    height,
                    self.state.left,
                    self.state.top,
                    buffer.width(),
                    buffer.height(),
                ),
                SliderOrientation::Vertical => (
                    height,
                    width,
                    self.state.top,
                    self.state.left,
                    buffer.height(),
                    buffer.width(),
                ),
            };
        let start = self.virtual_thumb_start();
        let end = start + self.virtual_thumb_size();
        let first = js_max(0.0, (start / 2.0).floor());
        let last = js_min(f64::from(along_cells) - 1.0, (end / 2.0).ceil() - 1.0);
        // Upstream's loop never runs on NaN or crossed bounds; neither do we.
        if first.is_nan() || last.is_nan() || first > last || across_cells == 0 {
            return;
        }
        // `first` and `last` are whole numbers in `0..along_cells` here.
        let Some((along_lo, along_hi)) =
            visible_offsets(along_origin, first as u32, last as u32, along_limit)
        else {
            return;
        };
        let Some((across_lo, across_hi)) =
            visible_offsets(across_origin, 0, across_cells - 1, across_limit)
        else {
            return;
        };
        let style = Style::fg(self.foreground_color).with_bg(self.background_color);
        for along in along_lo..=along_hi {
            let cell = Cell::new(self.thumb_glyph(f64::from(along), start, end), style);
            for across in across_lo..=across_hi {
                let (x, y) = match self.orientation {
                    SliderOrientation::Horizontal => (
                        offset_coordinate(along_origin, along),
                        offset_coordinate(across_origin, across),
                    ),
                    SliderOrientation::Vertical => (
                        offset_coordinate(across_origin, across),
                        offset_coordinate(along_origin, along),
                    ),
                };
                if let (Some(x), Some(y)) = (x, y) {
                    buffer.set_blended(x, y, cell);
                }
            }
        }
    }
}

impl Renderable for SliderRenderable {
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

    /// Upstream `setupMouseHandling`: press, drag, and release. These are
    /// built-in behavior, so they run in the built-in hook, after any
    /// caller-defined [`Renderable::on_mouse_event`]. The pointer is read in
    /// the slider's own coordinate space, so a slider inside a scroll box
    /// takes the cell under the pointer, as upstream's screen coordinates do.
    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        let (x, y) = event.local_position();
        let (x, y) = (x as f64, y as f64);
        let pointer = match self.orientation {
            SliderOrientation::Horizontal => x,
            SliderOrientation::Vertical => y,
        };
        let changed = match event.kind {
            RenderableMouseEventType::Down => {
                event.stop_propagation();
                event.prevent_default();
                let on_thumb = self.thumb_contains(x, y);
                let changed = !on_thumb && self.update_value(self.value_at(pointer));
                self.dragging = true;
                self.drag_offset = self.drag_offset_at(pointer);
                self.drag_start_pointer = Some(pointer);
                self.drag_moved = false;
                changed
            }
            RenderableMouseEventType::Drag if self.dragging => {
                event.stop_propagation();
                let stationary =
                    !self.drag_moved && self.drag_start_pointer.is_some_and(|s| js_eq(s, pointer));
                if stationary {
                    false
                } else {
                    self.drag_moved = true;
                    self.update_value(self.value_dragged_to(pointer))
                }
            }
            RenderableMouseEventType::Up => {
                let moved =
                    self.drag_moved || self.drag_start_pointer.is_some_and(|s| !js_eq(s, pointer));
                let changed =
                    self.dragging && moved && self.update_value(self.value_dragged_to(pointer));
                self.dragging = false;
                self.drag_start_pointer = None;
                self.drag_moved = false;
                changed
            }
            _ => false,
        };
        if changed {
            ctx.request_render();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let opacity = self.state.opacity;
        if opacity < 1.0 {
            buffer.push_opacity(opacity);
        }
        let width = self.state.width.unwrap_or(0);
        let height = self.state.height.unwrap_or(0);
        if let Some(rect) = rect_from_box(self.state.left, self.state.top, width, height) {
            buffer.fill_rect(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                self.background_color,
            );
        }
        self.draw_thumb(buffer);
        if opacity < 1.0 {
            buffer.pop_opacity();
        }
    }

    /// `render` applies the opacity itself, so the render commands push none
    /// and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }
}

/// The offsets `first..=last` from `origin` whose cells land in `0..limit`.
/// Clipping here bounds every drawing loop by the buffer, however large the
/// slider is.
fn visible_offsets(origin: i32, first: u32, last: u32, limit: u32) -> Option<(u32, u32)> {
    let origin = i64::from(origin);
    let lo = i64::from(first).max(-origin);
    let hi = i64::from(last).min(i64::from(limit) - 1 - origin);
    if lo > hi {
        return None;
    }
    Some((u32::try_from(lo).ok()?, u32::try_from(hi).ok()?))
}

/// The buffer coordinate `offset` cells past `origin`.
fn offset_coordinate(origin: i32, offset: u32) -> Option<u32> {
    u32::try_from(i64::from(origin) + i64::from(offset)).ok()
}

/// JavaScript `Math.max` of two numbers: a NaN operand gives NaN, where
/// `f64::max` returns the other operand.
pub(crate) fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.max(b)
    }
}

/// JavaScript `Math.min` of two numbers: a NaN operand gives NaN.
pub(crate) fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}

/// JavaScript `Math.round`: the nearest whole number, a half rounding toward
/// positive infinity. `(value + 0.5).floor()` differs for values such as
/// 0.49999999999999994, where the addition rounds up.
pub(crate) fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// JavaScript `a === b` for two numbers: exact IEEE comparison, so a NaN
/// equals nothing, itself included.
pub(crate) fn js_eq(a: f64, b: f64) -> bool {
    a == b
}

#[cfg(test)]
#[path = "slider_tests.rs"]
mod tests;
