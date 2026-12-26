//! Frame-paced drag edge auto-scroll for [`ScrollBoxRenderable`](super::ScrollBoxRenderable).
//!
//! Mirrors the edge-scroll feel of native GPU UI toolkits (`anomalyco/rune`
//! `#3407`, `#3415`) while preserving `cellblit`'s renderer-first rule:
//! the application advances [`step_edge_auto_scroll_local`](super::ScrollBoxRenderable::step_edge_auto_scroll_local)
//! with the active pointer position and frame time during a drag, and calls
//! [`reset_edge_auto_scroll`](super::ScrollBoxRenderable::reset_edge_auto_scroll)
//! on release or cancel.

use crate::retained::RenderableMouseEvent;

/// Configuration for frame-paced drag edge auto-scroll on [`ScrollBoxRenderable`](super::ScrollBoxRenderable).
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct EdgeAutoScrollConfig {
    /// Inward activation band from each enabled viewport edge, in cells.
    ///
    /// Dragging inside this band or past the edge activates auto-scroll.
    pub edge_margin_cells: u32,
    /// Scroll speed in cells/sec at the inner boundary of the edge band.
    pub min_speed_cells_per_sec: f64,
    /// Maximum scroll speed in cells/sec when dragging past the edge.
    pub max_speed_cells_per_sec: f64,
    /// Whether left and right viewport edges trigger horizontal auto-scroll.
    pub horizontal: bool,
    /// Whether top and bottom viewport edges trigger vertical auto-scroll.
    pub vertical: bool,
}

impl Default for EdgeAutoScrollConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl EdgeAutoScrollConfig {
    /// Create an edge auto-scroll configuration with sensible defaults
    /// (`edge_margin_cells = 2`, `4.0..=48.0` cells/sec, both axes enabled).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            edge_margin_cells: 2,
            min_speed_cells_per_sec: 4.0,
            max_speed_cells_per_sec: 48.0,
            horizontal: true,
            vertical: true,
        }
    }

    /// Set the inward edge activation margin in cells.
    #[must_use]
    pub const fn with_edge_margin(mut self, cells: u32) -> Self {
        self.edge_margin_cells = cells;
        self
    }

    /// Set the minimum and maximum auto-scroll speeds in cells per second.
    #[must_use]
    pub const fn with_speed_range(
        mut self,
        min_cells_per_sec: f64,
        max_cells_per_sec: f64,
    ) -> Self {
        self.min_speed_cells_per_sec = min_cells_per_sec;
        self.max_speed_cells_per_sec = max_cells_per_sec;
        self
    }

    /// Choose which axes respond to edge auto-scroll.
    #[must_use]
    pub const fn with_axes(mut self, horizontal: bool, vertical: bool) -> Self {
        self.horizontal = horizontal;
        self.vertical = vertical;
        self
    }
}

/// Compute signed edge-scroll velocity (cells/sec) along a single axis.
///
/// Returns `0.0` when the pointer sits in the safe interior or when the axis
/// has zero extent or non-positive speed bounds.
fn axis_velocity(pointer: i64, extent: u32, margin: u32, min_speed: f64, max_speed: f64) -> f64 {
    if extent == 0 || !min_speed.is_finite() || !max_speed.is_finite() || max_speed <= 0.0 {
        return 0.0;
    }
    let min_v = min_speed.max(0.0).min(max_speed);
    let max_v = max_speed.max(min_v);
    let effective_margin = i64::from(margin.min(extent / 2));
    let end_band = i64::from(extent) - effective_margin;
    let ramp = effective_margin.max(1) as f64;

    if pointer < effective_margin {
        let depth = effective_margin.saturating_sub(pointer) as f64;
        let t = (depth / (ramp * 2.0)).clamp(0.0, 1.0);
        -(min_v + (max_v - min_v) * t)
    } else if pointer >= end_band {
        let depth = (pointer - end_band).saturating_add(1) as f64;
        let t = (depth / (ramp * 2.0)).clamp(0.0, 1.0);
        min_v + (max_v - min_v) * t
    } else {
        0.0
    }
}

fn take_whole_step(accum: &mut f64) -> i32 {
    if !accum.is_finite() {
        *accum = 0.0;
        return 0;
    }
    let whole = accum.trunc();
    if whole == 0.0 {
        return 0;
    }
    *accum -= whole;
    if whole >= f64::from(i32::MAX) {
        i32::MAX
    } else if whole <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        whole as i32
    }
}

fn apply_clamped(current: u32, delta: i32, max: u32) -> (u32, i32) {
    let target = if delta >= 0 {
        current.saturating_add(delta as u32).min(max)
    } else {
        current.saturating_sub(delta.unsigned_abs())
    };
    let applied = i64::from(target) - i64::from(current);
    let applied_i32 =
        i32::try_from(applied).unwrap_or(if applied > 0 { i32::MAX } else { i32::MIN });
    (target, applied_i32)
}

fn step_axis_accum(
    velocity: f64,
    delta_time_secs: f64,
    current: u32,
    max: u32,
    accum: &mut f64,
) -> Option<(u32, i32)> {
    if velocity == 0.0 {
        *accum = 0.0;
        return None;
    }
    let at_limit = (velocity < 0.0 && current == 0) || (velocity > 0.0 && current >= max);
    if at_limit {
        *accum = 0.0;
        return None;
    }
    if accum.signum() != velocity.signum() {
        *accum = 0.0;
    }
    *accum += velocity * delta_time_secs;
    let step = take_whole_step(accum);
    if step == 0 {
        return None;
    }
    let (next, applied) = apply_clamped(current, step, max);
    if next == 0 || next == max {
        *accum = 0.0;
    }
    (applied != 0).then_some((next, applied))
}

impl super::ScrollBoxRenderable {
    /// Current drag edge auto-scroll configuration.
    #[must_use]
    pub const fn edge_auto_scroll_config(&self) -> EdgeAutoScrollConfig {
        self.edge_auto_scroll
    }

    /// Update the drag edge auto-scroll configuration.
    pub fn set_edge_auto_scroll_config(&mut self, config: EdgeAutoScrollConfig) {
        self.edge_auto_scroll = config;
    }

    /// Reset fractional drag edge auto-scroll accumulators.
    ///
    /// Call when a drag gesture ends, cancels, or leaves the widget.
    pub fn reset_edge_auto_scroll(&mut self) {
        self.edge_scroll_accum_x = 0.0;
        self.edge_scroll_accum_y = 0.0;
    }

    /// Advance drag edge auto-scroll in the same coordinates as `left` and `top`.
    ///
    /// Pass screen cells for a box drawn directly on screen. For a box inside
    /// scroll content, pass parent content cells or use
    /// [`step_edge_auto_scroll_for_event`](Self::step_edge_auto_scroll_for_event).
    /// Returns the clamped cell delta `(dx, dy)`.
    pub fn step_edge_auto_scroll(
        &mut self,
        pointer_x: i32,
        pointer_y: i32,
        delta_time_secs: f64,
    ) -> (i32, i32) {
        self.step_edge_auto_scroll_in_space(
            (i64::from(pointer_x), i64::from(pointer_y)),
            delta_time_secs,
        )
    }

    /// Advance drag edge auto-scroll using a mouse event dispatched to this box.
    ///
    /// The dispatcher supplies the offset through enclosing scroll boxes.
    /// Call this from this box's mouse handler, not another node's handler.
    /// Returns the clamped cell delta `(dx, dy)`.
    pub fn step_edge_auto_scroll_for_event(
        &mut self,
        event: &RenderableMouseEvent,
        delta_time_secs: f64,
    ) -> (i32, i32) {
        self.step_edge_auto_scroll_in_space(event.local_position(), delta_time_secs)
    }

    /// Advance drag edge auto-scroll from a pointer relative to the viewport.
    ///
    /// `(0, 0)` is the viewport's top-left cell. The caller can pass
    /// negative coordinates or coordinates past the far edges.
    /// Returns the clamped cell delta `(dx, dy)`. Non-finite or non-positive
    /// `delta_time_secs` leaves scroll state untouched and returns `(0, 0)`.
    pub fn step_edge_auto_scroll_local(
        &mut self,
        pointer_x: i32,
        pointer_y: i32,
        delta_time_secs: f64,
    ) -> (i32, i32) {
        self.step_edge_auto_scroll_at(
            i64::from(pointer_x),
            i64::from(pointer_y),
            delta_time_secs,
            self.edge_auto_scroll,
        )
    }

    fn step_edge_auto_scroll_in_space(
        &mut self,
        (x, y): (i64, i64),
        delta_time_secs: f64,
    ) -> (i32, i32) {
        self.step_edge_auto_scroll_at(
            x.saturating_sub(i64::from(self.state.left)),
            y.saturating_sub(i64::from(self.state.top)),
            delta_time_secs,
            self.edge_auto_scroll,
        )
    }

    // A selection scrolls only along axes where the pointer left the viewport.
    // Small viewports may have no cell outside both edge bands.
    pub(crate) fn step_selection_scroll(&mut self, x: i64, y: i64, delta: f64) -> (i32, i32) {
        let vp = self.viewport();
        let mut cfg = self.edge_auto_scroll;
        cfg.horizontal &= !(0..i64::from(vp.width)).contains(&x);
        cfg.vertical &= !(0..i64::from(vp.height)).contains(&y);
        self.step_edge_auto_scroll_at(x, y, delta, cfg)
    }

    fn step_edge_auto_scroll_at(
        &mut self,
        pointer_x: i64,
        pointer_y: i64,
        delta_time_secs: f64,
        cfg: EdgeAutoScrollConfig,
    ) -> (i32, i32) {
        if !delta_time_secs.is_finite() || delta_time_secs <= 0.0 {
            return (0, 0);
        }
        let vp = self.viewport();
        if vp.width == 0 || vp.height == 0 {
            self.reset_edge_auto_scroll();
            return (0, 0);
        }

        let vx = if cfg.horizontal {
            axis_velocity(
                pointer_x,
                vp.width,
                cfg.edge_margin_cells,
                cfg.min_speed_cells_per_sec,
                cfg.max_speed_cells_per_sec,
            )
        } else {
            0.0
        };
        let vy = if cfg.vertical {
            axis_velocity(
                pointer_y,
                vp.height,
                cfg.edge_margin_cells,
                cfg.min_speed_cells_per_sec,
                cfg.max_speed_cells_per_sec,
            )
        } else {
            0.0
        };

        let max_left = self.max_scroll_left();
        let dx = match step_axis_accum(
            vx,
            delta_time_secs,
            self.scroll_left,
            max_left,
            &mut self.edge_scroll_accum_x,
        ) {
            Some((next_left, applied)) => {
                self.set_scroll_left(next_left);
                applied
            }
            None => 0,
        };

        let max_top = self.max_scroll_top();
        let dy = match step_axis_accum(
            vy,
            delta_time_secs,
            self.scroll_top,
            max_top,
            &mut self.edge_scroll_accum_y,
        ) {
            Some((next_top, applied)) => {
                self.set_scroll_top(next_top);
                applied
            }
            None => 0,
        };

        if dx != 0 || dy != 0 {
            self.sync_manual_scroll_state();
        }
        (dx, dy)
    }
}
