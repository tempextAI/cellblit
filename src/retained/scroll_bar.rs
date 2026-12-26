//! `ScrollBarRenderable` — a standalone scroll bar that keeps a scroll
//! position and drives a [`SliderRenderable`] from it.
//!
//! Port of the state and unit rules of upstream `ScrollBarRenderable`
//! (`packages/core/src/renderables/ScrollBar.ts` in `@opentui/core` 0.5.14).
//! Line numbers below refer to that file. The slider's own clamp and change
//! rule are [`SliderRenderable`]'s, which ports `Slider.ts`.
//!
//! # Position and units
//!
//! [`ScrollBarRenderable::set_scroll_position`] clamps the new position into
//! `0..=scroll_size - viewport_size` and rounds it with JavaScript
//! `Math.round`, which rounds a half toward positive infinity (:73). Only a
//! changed position updates the slider (:74-76).
//! [`ScrollBarRenderable::scroll_by`] adds `delta` times the unit's
//! multiplier (:246-258): one cell for [`ScrollUnit::Absolute`], the
//! viewport size for [`ScrollUnit::Viewport`], the scroll size for
//! [`ScrollUnit::Content`], and the scroll step for [`ScrollUnit::Step`]. A
//! step of `None` counts as 1; a step of `Some(0.0)` stays 0, as upstream's
//! `??` keeps a zero.
//!
//! Setting the scroll size or the viewport size updates the slider's bounds
//! and value and then clamps the position again (:64-70, :83-90). The
//! viewport setter also sets the slider's view-port size to at least 1.
//!
//! # Content that fits
//!
//! The position is clamped as `max(0, min(value, scroll_size -
//! viewport_size))`, so a bar whose scroll size is smaller than its
//! viewport size reports 0, not a negative number. A new bar with viewport
//! size 20 and scroll size 10 reports 0, and a write of 3 also reads 0.
//!
//! # Change reporting
//!
//! The bar does not report a position change from its own setters (:77-79).
//! It reports each change of the slider's value (:130-134): the bar stores
//! the slider value rounded with `Math.round` as its position and calls
//! [`ScrollBarOptions::on_change`] with it. So a shrinking scroll size that
//! pulls the slider value down reports the new position once, and a change
//! of position that leaves the slider value as it was reports nothing.
//!
//! # Visibility
//!
//! Setting the scroll size or the viewport size applies the size rule
//! (:64-70, :83-90, :260-265): the bar is visible only when the viewport
//! size is smaller than the scroll size. The constructor does not apply it,
//! so a new bar keeps the `visible` option until a size setter runs.
//! [`Renderable::set_visible`] puts the visible flag under manual control
//! (:42-45): the size rule then leaves it alone until
//! [`ScrollBarRenderable::reset_visibility_control`] ends manual control
//! and applies the rule again (:47-50).
//!
//! # Arrows
//!
//! The bar holds a start arrow (up or left) and an end arrow (down or
//! right), each one row high (:162-176). They are visible only while
//! [`ScrollBarRenderable::show_arrows`] is `true` (:96-101); the default is
//! `false`.
//!
//! # Layout and drawing
//!
//! Upstream lays out the arrows and the slider with Yoga flex rules
//! (:107-112, :135-147, :162-176). The retained tree has no flex layout, so
//! the bar places its parts itself, in its own coordinate space, from its
//! `left`, `top`, width `W` and height `H` (a missing size counts as 0):
//!
//! - Vertical: the start arrow at row `top` and the end arrow at row
//!   `top + H - 1`, both at column `left + (W - arrow width) / 2`. The
//!   slider is `max(1, min(2, W))` columns wide (:135-139) at the right edge
//!   (`marginLeft: "auto"`), and fills the rows between the visible arrows.
//! - Horizontal: the start arrow at column `left` and the end arrow at
//!   column `left + W - arrow width`, both at row `top + (H - 1) / 2`. The
//!   slider is one row high at row `top + H - 1` (`marginTop: "auto"`,
//!   :140-144), and fills the columns between the visible arrows.
//!
//! Hidden arrows take no space (`Renderable.ts:351`). A zero size gives
//! empty parts. The column of a vertical bar's arrows, and the row of a
//! horizontal bar's arrows, round down when the spare space is odd. This is
//! unverified: upstream's `alignSelf: "center"` leaves the rounding to Yoga,
//! which the source does not show.
//!
//! The bar lays out its parts when it is created, when the arrows are shown
//! or hidden, when the bar itself is shown again (a hidden bar gets no resize
//! notice), on [`Renderable::set_position`] and [`Renderable::on_resize`],
//! and on each lifecycle pass, which covers a caller that writes
//! [`Renderable::state_mut`] directly. A visible bar draws its parts in
//! upstream's child order (:178-180): start arrow, slider, end arrow. The
//! slider draws the track and the thumb (`Slider.ts:228-341`).
//!
//! # Differences from upstream
//!
//! - Upstream also emits a `"change"` event with the position.
//!   [`RenderableEvent`](crate::retained::RenderableEvent) listeners take no
//!   payload and the enum has no change variant, so the position reaches the
//!   application through [`ScrollBarOptions::on_change`] and
//!   [`ScrollBarRenderable::scroll_position`] only, as for the slider.
//! - The slider and the two arrows are private parts of the bar, reached
//!   through [`ScrollBarRenderable::slider`],
//!   [`ScrollBarRenderable::start_arrow`] and
//!   [`ScrollBarRenderable::end_arrow`], not children in the retained tree.

use std::cell::Cell;
use std::fmt;
use std::rc::Rc;

use crate::buffer::OptimizedBuffer;
use crate::retained::arrow::{ArrowDirection, ArrowOptions, ArrowRenderable};
use crate::retained::base::{
    LifecyclePass, Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::retained::context::RenderContext;
use crate::retained::slider::{
    SliderOptions, SliderOrientation, SliderRenderable, js_eq, js_max, js_min, js_round,
};

#[path = "scroll_bar_input.rs"]
mod input;
pub(crate) use input::key_scroll;

#[path = "scroll_bar_options.rs"]
mod options;
pub use options::{
    ScrollBarArrowOptions, ScrollBarChangeCallback, ScrollBarOptions, ScrollBarTrackOptions,
    ScrollUnit,
};

/// A retained scroll bar: upstream `ScrollBarRenderable`.
pub struct ScrollBarRenderable {
    /// Shared retained state: position, size, visibility, and the rest.
    pub state: RenderableState,
    orientation: SliderOrientation,
    slider: SliderRenderable,
    /// The slider's change callback stores each new slider value here; the
    /// bar takes it after each slider call.
    slider_change: Rc<Cell<Option<f64>>>,
    scroll_size: f64,
    scroll_position: f64,
    viewport_size: f64,
    scroll_step: Option<f64>,
    on_change: Option<ScrollBarChangeCallback>,
    show_arrows: bool,
    /// Set by [`Renderable::set_visible`]; while set, the size rule leaves
    /// the visible flag alone (:42-45, :260-265).
    manual_visibility: bool,
    start_arrow: ArrowRenderable,
    end_arrow: ArrowRenderable,
    hold: Option<input::ArrowHold>,
}

impl fmt::Debug for ScrollBarRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScrollBarRenderable")
            .field("state", &self.state)
            .field("orientation", &self.orientation)
            .field("slider", &self.slider)
            .field("scroll_size", &self.scroll_size)
            .field("scroll_position", &self.scroll_position)
            .field("viewport_size", &self.viewport_size)
            .field("scroll_step", &self.scroll_step)
            .field("on_change", &self.on_change.as_ref().map(|_| "callback"))
            .field("show_arrows", &self.show_arrows)
            .field("manual_visibility", &self.manual_visibility)
            .field("start_arrow", &self.start_arrow)
            .field("end_arrow", &self.end_arrow)
            .finish_non_exhaustive()
    }
}

impl ScrollBarRenderable {
    /// Create a bar from its options. Scroll size, viewport size, and
    /// position start at 0; the slider starts with bounds `0..=0`, value 0,
    /// and view-port size 1 or the track options' size (:116-148). Arrow
    /// options apply to both arrows (:153-160).
    #[must_use]
    pub fn new(options: ScrollBarOptions) -> Self {
        let ScrollBarOptions {
            renderable,
            orientation,
            on_change,
            arrow_options,
            track_options,
            show_arrows,
        } = options;
        let slider_change = Rc::new(Cell::new(None));
        let sink = Rc::clone(&slider_change);
        // Upstream's range `max(0, 0 - 0)` is 0 and its view-port size
        // `max(1, 0)` is 1 at construction, unless the track options give
        // one; the track colors go to the slider (:116-148).
        let track = track_options.unwrap_or_default();
        let mut slider_options = SliderOptions::new(orientation)
            .with_min(0.0)
            .with_max(0.0)
            .with_value(0.0)
            .with_view_port_size(track.view_port_size.unwrap_or(1.0))
            .with_on_change(move |value| sink.set(Some(value)));
        if let Some(color) = track.foreground_color {
            slider_options = slider_options.with_foreground_color(color);
        }
        if let Some(color) = track.background_color {
            slider_options = slider_options.with_background_color(color);
        }
        let slider = SliderRenderable::new(slider_options);
        // Start arrow up or left, end arrow down or right, each one row high
        // and shown only with `show_arrows` (:162-176).
        let (start, end) = match orientation {
            SliderOrientation::Vertical => (ArrowDirection::Up, ArrowDirection::Down),
            SliderOrientation::Horizontal => (ArrowDirection::Left, ArrowDirection::Right),
        };
        let arrow_renderable = RenderableOptions {
            height: Some(1),
            visible: show_arrows,
            ..RenderableOptions::default()
        };
        let arrow = |direction| {
            arrow_from_options(
                ArrowOptions::new(direction).with_renderable(arrow_renderable.clone()),
                arrow_options.as_ref(),
            )
        };
        let (start_arrow, end_arrow) = (arrow(start), arrow(end));
        let mut bar = Self {
            state: options_to_state_with_default_id(renderable),
            orientation,
            slider,
            slider_change,
            scroll_size: 0.0,
            scroll_position: 0.0,
            viewport_size: 0.0,
            scroll_step: None,
            on_change,
            show_arrows,
            manual_visibility: false,
            start_arrow,
            end_arrow,
            hold: None,
        };
        bar.layout_parts();
        bar
    }

    /// Which way the bar runs.
    #[must_use]
    pub const fn orientation(&self) -> SliderOrientation {
        self.orientation
    }

    /// The scroll size: the length of the scrolled content.
    #[must_use]
    pub const fn scroll_size(&self) -> f64 {
        self.scroll_size
    }

    /// Set the scroll size, update the slider, and clamp the position again
    /// (:64-70).
    pub fn set_scroll_size(&mut self, value: f64) {
        if js_eq(value, self.scroll_size) {
            return;
        }
        self.scroll_size = value;
        self.mark_dirty();
        self.recalculate_visibility();
        self.update_slider_from_scroll_state();
        self.set_scroll_position(self.scroll_position);
    }

    /// The viewport size: how much of the content one view shows.
    #[must_use]
    pub const fn viewport_size(&self) -> f64 {
        self.viewport_size
    }

    /// Set the viewport size, set the slider's view-port size to at least 1,
    /// update the slider, and clamp the position again (:83-90).
    pub fn set_viewport_size(&mut self, value: f64) {
        if js_eq(value, self.viewport_size) {
            return;
        }
        self.viewport_size = value;
        self.mark_dirty();
        self.slider
            .set_view_port_size(js_max(1.0, self.viewport_size));
        self.drain_slider_change();
        self.recalculate_visibility();
        self.update_slider_from_scroll_state();
        self.set_scroll_position(self.scroll_position);
    }

    /// The scroll position.
    #[must_use]
    pub const fn scroll_position(&self) -> f64 {
        self.scroll_position
    }

    /// Clamp `value` into `0..=scroll_size - viewport_size` and round it. The
    /// lower bound wins when the content fits, so the position stays 0. If
    /// the result differs from the current position, store it and update the
    /// slider (:72-81).
    pub fn set_scroll_position(&mut self, value: f64) {
        let position = js_round(js_max(
            0.0,
            js_min(value, self.scroll_size - self.viewport_size),
        ));
        if !js_eq(position, self.scroll_position) {
            self.scroll_position = position;
            self.mark_dirty();
            self.update_slider_from_scroll_state();
        }
    }

    /// The step that [`ScrollUnit::Step`] multiplies. `None` counts as 1.
    #[must_use]
    pub const fn scroll_step(&self) -> Option<f64> {
        self.scroll_step
    }

    /// Set the step that [`ScrollUnit::Step`] multiplies.
    pub const fn set_scroll_step(&mut self, step: Option<f64>) {
        self.scroll_step = step;
    }

    /// Move the position by `delta` in `unit` (:246-258).
    pub fn scroll_by(&mut self, delta: f64, unit: ScrollUnit) {
        let multiplier = match unit {
            ScrollUnit::Viewport => self.viewport_size,
            ScrollUnit::Content => self.scroll_size,
            ScrollUnit::Step => self.scroll_step.unwrap_or(1.0),
            ScrollUnit::Absolute => 1.0,
        };
        self.set_scroll_position(self.scroll_position + multiplier * delta);
    }

    /// Whether the start and end arrows are visible.
    #[must_use]
    pub const fn show_arrows(&self) -> bool {
        self.show_arrows
    }

    /// Show or hide the start and end arrows (:96-101).
    pub fn set_show_arrows(&mut self, show_arrows: bool) {
        if show_arrows == self.show_arrows {
            return;
        }
        self.show_arrows = show_arrows;
        self.start_arrow.set_visible(show_arrows);
        self.end_arrow.set_visible(show_arrows);
        // Hidden arrows take no space, so the slider grows or shrinks.
        self.layout_parts();
        // The arrows are parts of the bar, not tree children, so the bar
        // carries the dirty mark.
        self.mark_dirty();
    }

    /// End manual control of the visible flag and apply the size rule again
    /// (:47-50).
    pub fn reset_visibility_control(&mut self) {
        self.manual_visibility = false;
        self.recalculate_visibility();
    }

    /// The arrow at the start of the bar.
    #[must_use]
    pub const fn start_arrow(&self) -> &ArrowRenderable {
        &self.start_arrow
    }

    /// The arrow at the end of the bar.
    #[must_use]
    pub const fn end_arrow(&self) -> &ArrowRenderable {
        &self.end_arrow
    }

    /// The slider the bar drives.
    #[must_use]
    pub const fn slider(&self) -> &SliderRenderable {
        &self.slider
    }

    /// The arrow at the start of the bar, to change. A change shows at the
    /// next draw. The bar still places the arrow.
    pub const fn start_arrow_mut(&mut self) -> &mut ArrowRenderable {
        &mut self.start_arrow
    }

    /// The arrow at the end of the bar, to change. A change shows at the next
    /// draw. The bar still places the arrow.
    pub const fn end_arrow_mut(&mut self) -> &mut ArrowRenderable {
        &mut self.end_arrow
    }

    /// Change the given arrow options on both arrows and leave the rest as
    /// they are (:226-230). Unlike the constructor, an unset foreground does
    /// not take the background color. Glyph overrides merge into the current
    /// glyphs.
    pub fn set_arrow_options(&mut self, options: ScrollBarArrowOptions) {
        let ScrollBarArrowOptions {
            foreground_color,
            background_color,
            attributes,
            arrow_chars,
        } = options;
        for arrow in [&mut self.start_arrow, &mut self.end_arrow] {
            if let Some(color) = foreground_color {
                arrow.set_foreground_color(color);
            }
            if let Some(color) = background_color {
                arrow.set_background_color(color);
            }
            if let Some(attributes) = attributes {
                arrow.set_attributes(attributes);
            }
            if let Some(arrow_chars) = arrow_chars.clone() {
                arrow.set_arrow_chars(arrow_chars);
            }
        }
        // The arrows are parts of the bar, not tree children, so the bar
        // carries the dirty mark.
        self.mark_dirty();
    }

    /// Change the given track options on the slider and leave the rest as
    /// they are (:232-235). The slider clamps a view-port size to its range.
    /// A later viewport size set on the bar replaces the view-port size
    /// (:83-90).
    pub fn set_track_options(&mut self, options: ScrollBarTrackOptions) {
        let ScrollBarTrackOptions {
            view_port_size,
            foreground_color,
            background_color,
        } = options;
        if let Some(size) = view_port_size {
            self.slider.set_view_port_size(size);
        }
        if let Some(color) = foreground_color {
            self.slider.set_foreground_color(color);
        }
        if let Some(color) = background_color {
            self.slider.set_background_color(color);
        }
        self.mark_dirty();
    }

    /// Place the slider and both arrows from the bar's position and size, as
    /// the module documentation's "Layout and drawing" section says.
    fn layout_parts(&mut self) {
        let (left, top) = (self.state.left, self.state.top);
        let width = self.state.width.unwrap_or(0);
        let height = self.state.height.unwrap_or(0);
        let start_shown = self.start_arrow.visible();
        let end_shown = self.end_arrow.visible();
        let start_width = self.start_arrow.state.width.unwrap_or(0);
        let end_width = self.end_arrow.state.width.unwrap_or(0);
        let (start_at, end_at, slider_at, slider_size) = match self.orientation {
            SliderOrientation::Vertical => {
                // `max(1, min(2, W))` for a bar at least one column wide; an
                // empty bar gets an empty slider.
                let slider_width = width.min(2);
                let before = u32::from(start_shown);
                let slider_height = height.saturating_sub(before + u32::from(end_shown));
                (
                    (offset(left, width.saturating_sub(start_width) / 2), top),
                    (
                        offset(left, width.saturating_sub(end_width) / 2),
                        offset(top, height.saturating_sub(1)),
                    ),
                    (offset(left, width - slider_width), offset(top, before)),
                    (slider_width, slider_height),
                )
            }
            SliderOrientation::Horizontal => {
                let row = offset(top, height.saturating_sub(1) / 2);
                let before = if start_shown { start_width } else { 0 };
                let after = if end_shown { end_width } else { 0 };
                (
                    (left, row),
                    (offset(left, width.saturating_sub(end_width)), row),
                    (offset(left, before), offset(top, height.saturating_sub(1))),
                    (
                        width.saturating_sub(before.saturating_add(after)),
                        height.min(1),
                    ),
                )
            }
        };
        for (arrow, (x, y)) in [
            (&mut self.start_arrow, start_at),
            (&mut self.end_arrow, end_at),
        ] {
            arrow.state.left = x;
            arrow.state.top = y;
            arrow.state.height = Some(1);
        }
        let slider = &mut self.slider.state;
        (slider.left, slider.top) = slider_at;
        slider.width = Some(slider_size.0);
        slider.height = Some(slider_size.1);
    }

    /// Upstream `updateSliderFromScrollState` (:237-244). Upstream's slider
    /// callback runs inside each slider setter, so the bar takes the change
    /// after each call, before the next reads the position.
    fn update_slider_from_scroll_state(&mut self) {
        let scroll_range = js_max(0.0, self.scroll_size - self.viewport_size);
        self.slider.set_min(0.0);
        self.drain_slider_change();
        self.slider.set_max(scroll_range);
        self.drain_slider_change();
        self.slider
            .set_value(js_min(self.scroll_position, scroll_range));
        self.drain_slider_change();
    }

    /// Upstream `recalculateVisibility` (:260-265): unless the visible flag
    /// is under manual control, show the bar only when the viewport is
    /// smaller than the content.
    fn recalculate_visibility(&mut self) {
        if !self.manual_visibility {
            let size_ratio = if self.scroll_size <= self.viewport_size {
                1.0
            } else {
                self.viewport_size / self.scroll_size
            };
            self.store_visible(size_ratio < 1.0);
        }
    }

    /// The base `set_visible` (`base.rs`): store a changed flag and mark the
    /// bar dirty. It leaves the manual flag alone.
    fn store_visible(&mut self, visible: bool) {
        if self.state.visible != visible {
            self.state.visible = visible;
            self.mark_dirty();
            // A hidden bar gets no resize notice, so lay the parts out again
            // for a size set while it was hidden.
            if visible {
                self.layout_parts();
            }
        }
    }

    /// Upstream's slider callback (:130-134): store the rounded slider value
    /// as the position and report it.
    fn drain_slider_change(&mut self) {
        if let Some(value) = self.slider_change.take() {
            self.scroll_position = js_round(value);
            self.mark_dirty();
            if let Some(on_change) = self.on_change.as_mut() {
                on_change(self.scroll_position);
            }
        }
    }
}

impl Renderable for ScrollBarRenderable {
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

    /// Take manual control of the visible flag, then set it (:42-45). The
    /// size rule no longer changes the flag until
    /// [`ScrollBarRenderable::reset_visibility_control`].
    fn set_visible(&mut self, v: bool) {
        self.manual_visibility = true;
        self.store_visible(v);
    }

    /// Store the new position like the base method, then move the parts with
    /// the bar.
    fn set_position(&mut self, left: i32, top: i32) {
        if self.state.left != left || self.state.top != top {
            self.state.left = left;
            self.state.top = top;
            self.mark_dirty();
        }
        self.layout_parts();
    }

    /// Fit the parts to the new size.
    fn on_resize(&mut self, _width: Option<u32>, _height: Option<u32>) {
        self.layout_parts();
    }

    /// Lay out the parts again, for a caller that wrote the bar's position or
    /// size through [`Renderable::state_mut`], then advance a held arrow's
    /// repeat by the pass's frame time.
    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        self.layout_parts();
        self.advance_hold(pass.delta_time, ctx);
    }

    fn on_mouse_default(
        &mut self,
        event: &mut crate::retained::RenderableMouseEvent,
        ctx: &mut RenderContext,
    ) {
        self.route_mouse(event, ctx)
    }

    /// Draw the visible parts in upstream's child order (:178-180): start
    /// arrow, slider, end arrow. A hidden bar draws nothing.
    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        if !self.state.visible {
            return;
        }
        if self.start_arrow.visible() {
            self.start_arrow.render(buffer, delta_time);
        }
        self.slider.render(buffer, delta_time);
        if self.end_arrow.visible() {
            self.end_arrow.render(buffer, delta_time);
        }
    }
}

/// An arrow built from `base` with the bar's arrow options applied, as
/// upstream's constructor does (:153-160): when options are given, an unset
/// foreground takes the background color.
fn arrow_from_options(
    base: ArrowOptions,
    options: Option<&ScrollBarArrowOptions>,
) -> ArrowRenderable {
    let mut base = base;
    if let Some(options) = options {
        if let Some(color) = options.foreground_color.or(options.background_color) {
            base = base.with_foreground_color(color);
        }
        if let Some(color) = options.background_color {
            base = base.with_background_color(color);
        }
        if let Some(attributes) = options.attributes {
            base = base.with_attributes(attributes);
        }
        if let Some(arrow_chars) = options.arrow_chars.clone() {
            base = base.with_arrow_chars(arrow_chars);
        }
    }
    ArrowRenderable::new(base)
}

/// `origin` moved on by `cells`, saturating at the `i32` bounds.
fn offset(origin: i32, cells: u32) -> i32 {
    origin.saturating_add(i32::try_from(cells).unwrap_or(i32::MAX))
}
