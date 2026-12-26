//! Mouse-wheel scrolling for [`ScrollBoxRenderable`](super::ScrollBoxRenderable):
//! the `scroll` branch of upstream `onMouseEvent` (`ScrollBox.ts:542-584`).

use std::time::Instant;

use crate::input::{KeyModifiers, ScrollAcceleration};
use crate::retained::mouse::{RenderableMouseEvent, ScrollDirection, ScrollInfo};

impl super::ScrollBoxRenderable {
    /// Scroll by one mouse-wheel event received at `now`, with `shift` held
    /// or not.
    ///
    /// Each wheel event asks the acceleration policy for a multiplier
    /// (`ScrollBox.ts:549-551`) and adds `delta x multiplier` to an accumulator,
    /// one for each axis. Up and left subtract, down and right add. The whole part
    /// of the accumulator, rounded toward zero, moves the offset and leaves the
    /// accumulator; the fraction waits for the next event. The whole part leaves
    /// the accumulator even when the offset is already at the end of its range and
    /// cannot move (`ScrollBox.ts:553-581`), so the wheel does not build up past an
    /// end. Shift turns the wheel sideways: up becomes left, down becomes right,
    /// right becomes down and left becomes up (`ScrollBox.ts:545-546`). After every
    /// event the manual-scroll state is recomputed (`ScrollBox.ts:583`).
    ///
    /// The default policy is [`LinearScrollAccel`](crate::input::LinearScrollAccel)
    /// (`ScrollBox.ts:316`), which gives a multiplier of 1, so each unit of delta
    /// moves one row or column.
    ///
    /// # Differences from upstream
    ///
    /// - The method takes the shift state as a `bool`, not the event's modifiers.
    /// - The event time is a required [`Instant`]. Upstream reads `Date.now()`
    ///   (`ScrollBox.ts:549`); here the caller chooses the clock, as
    ///   [`ScrollAcceleration::tick`] does.
    /// - A whole part that is not a finite number (from a NaN or infinite
    ///   multiplier) does not move the offset. Upstream adds the NaN to the
    ///   offset; an offset here is a `u32` and has no NaN.
    pub fn handle_wheel(&mut self, scroll: ScrollInfo, shift: bool, now: Instant) {
        let direction = scroll.direction.turned_by_shift(shift);

        let amount = f64::from(scroll.delta) * self.scroll_accel.tick(now);

        match direction {
            ScrollDirection::Up | ScrollDirection::Down => {
                self.wheel_accumulator_y += signed(direction, amount);
                if let Some(whole) = take_whole(&mut self.wheel_accumulator_y) {
                    let top = moved(self.scroll_top, whole);
                    self.set_scroll_top(top);
                }
            }
            ScrollDirection::Left | ScrollDirection::Right => {
                self.wheel_accumulator_x += signed(direction, amount);
                if let Some(whole) = take_whole(&mut self.wheel_accumulator_x) {
                    let left = moved(self.scroll_left, whole);
                    self.set_scroll_left(left);
                }
            }
        }

        self.sync_manual_scroll_state();
    }

    /// Take one mouse-wheel step received at `now`, with `shift` held or not,
    /// only when the box can still move that way; upstream `scrollByWheel`
    /// (`ScrollBox.ts`, 6fff9169).
    ///
    /// Returns whether the box took the step. It takes it when its offset on
    /// the step's axis is not already at the end the step moves toward, even
    /// when the step adds only a fraction that does not move the offset yet.
    /// A box that cannot move that way returns `false`, does not ask the
    /// acceleration policy for a multiplier, and leaves the step to the next
    /// scroller out. Shift turns the wheel sideways, as in
    /// [`handle_wheel`](Self::handle_wheel).
    ///
    /// The carried fraction belongs to the box that takes the step. A step
    /// against the carried fraction drops it first, and a step that the end
    /// of the range clamps leaves no fraction. [`handle_wheel`](Self::handle_wheel)
    /// keeps both.
    ///
    /// A wheel hook on a scroll box calls this when
    /// [`RenderableMouseEvent::scroll_taker`](crate::retained::RenderableMouseEvent::scroll_taker)
    /// is `None`, and calls
    /// [`RenderableMouseEvent::take_scroll`](crate::retained::RenderableMouseEvent::take_scroll)
    /// when it returns `true`.
    pub fn try_wheel_step(&mut self, scroll: ScrollInfo, shift: bool, now: Instant) -> bool {
        let direction = scroll.direction.turned_by_shift(shift);
        let vertical = matches!(direction, ScrollDirection::Up | ScrollDirection::Down);
        let (position, max) = if vertical {
            (self.scroll_top, self.max_scroll_top())
        } else {
            (self.scroll_left, self.max_scroll_left())
        };
        let toward_start = matches!(direction, ScrollDirection::Up | ScrollDirection::Left);
        if (toward_start && position == 0) || (!toward_start && position >= max) {
            return false;
        }

        let mut carried = if vertical {
            self.wheel_accumulator_y
        } else {
            self.wheel_accumulator_x
        };
        let amount = signed(
            direction,
            f64::from(scroll.delta) * self.scroll_accel.tick(now),
        );
        if carried * amount < 0.0 {
            carried = 0.0;
        }
        carried += amount;
        if let Some(whole) = take_whole(&mut carried) {
            let target = moved(position, whole);
            let reached = if vertical {
                self.set_scroll_top(target);
                self.scroll_top
            } else {
                self.set_scroll_left(target);
                self.scroll_left
            };
            if reached != target {
                carried = 0.0;
            }
        }
        if vertical {
            self.wheel_accumulator_y = carried;
        } else {
            self.wheel_accumulator_x = carried;
        }

        self.sync_manual_scroll_state();
        true
    }

    /// The wheel acceleration policy; upstream `scrollAcceleration`.
    #[must_use]
    pub fn scroll_acceleration(&self) -> &dyn ScrollAcceleration {
        &*self.scroll_accel
    }

    /// Replace the wheel acceleration policy; upstream `scrollAcceleration`
    /// setter (`ScrollBox.ts:883-885`). The accumulators keep their values.
    pub fn set_scroll_acceleration(&mut self, accel: Box<dyn ScrollAcceleration>) {
        self.scroll_accel = accel;
    }

    /// Turn wheel scrolling on or off; off by default. When on, the box takes a wheel step
    /// that no renderable below it took, as [`try_wheel_step`](Self::try_wheel_step)
    /// does, and marks the step taken. Upstream always reads the wheel
    /// (`ScrollBox.ts:542-584`); here an application that maps the wheel
    /// itself keeps it off.
    pub const fn set_wheel_scrolling(&mut self, enabled: bool) {
        self.wheel_scrolling = enabled;
    }

    /// The box's built-in wheel handling, run from
    /// [`Renderable::on_mouse_default`](crate::retained::Renderable::on_mouse_default):
    /// with wheel scrolling on, take a wheel step that no renderable below
    /// took, and mark it taken so a scroll box further out skips it.
    pub(super) fn wheel_default(&mut self, event: &mut RenderableMouseEvent) {
        if !self.wheel_scrolling || event.scroll_taker().is_some() {
            return;
        }
        let Some(scroll) = event.scroll else {
            return;
        };
        let shift = event.modifiers.contains(KeyModifiers::SHIFT);
        if self.try_wheel_step(scroll, shift, Instant::now()) {
            event.take_scroll();
        }
    }

    /// Drop the carried wheel fractions on both axes; upstream
    /// `resetScrollAccumulators` (`ScrollBox.ts:610-613`).
    pub(super) fn reset_scroll_accumulators(&mut self) {
        self.wheel_accumulator_x = 0.0;
        self.wheel_accumulator_y = 0.0;
    }
}

/// `amount` with the sign of `direction`: up and left subtract, down and right
/// add (`ScrollBox.ts:553-581`).
fn signed(direction: ScrollDirection, amount: f64) -> f64 {
    match direction {
        ScrollDirection::Up | ScrollDirection::Left => -amount,
        ScrollDirection::Down | ScrollDirection::Right => amount,
    }
}

/// Remove the whole part, rounded toward zero, from `accumulator` and return
/// it, or `None` when it is zero or not a finite number.
fn take_whole(accumulator: &mut f64) -> Option<f64> {
    let whole = accumulator.trunc();
    if whole == 0.0 || !whole.is_finite() {
        return None;
    }
    *accumulator -= whole;
    Some(whole)
}

/// `offset` moved by the whole number `whole`, saturating at 0 and at
/// `u32::MAX`. The caller's setter clamps to the scrollable range.
fn moved(offset: u32, whole: f64) -> u32 {
    let next = (f64::from(offset) + whole).clamp(0.0, f64::from(u32::MAX));
    next as u32
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::time::Instant;

    use crate::buffer::OptimizedBuffer;
    use crate::input::ScrollAcceleration;
    use crate::renderer::Rect;
    use crate::retained::base::RenderableOptions;
    use crate::retained::mouse::{ScrollDirection, ScrollInfo};
    use crate::retained::scroll_box::{
        ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility, StickyStart,
    };
    use crate::retained::{
        CliRenderer, HitRegistration, LifecyclePass, RenderContext, Renderable,
        RenderableMouseEvent, RenderableState,
    };
    use crate::terminal::{MouseButton, MouseEvent, MouseEventKind};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// A policy that halves every delta, so the accumulators carry fractions.
    #[derive(Debug)]
    struct HalfAccel;

    impl ScrollAcceleration for HalfAccel {
        fn tick(&mut self, _now: Instant) -> f64 {
            0.5
        }

        fn reset(&mut self) {}
    }

    /// Outer `width`x`height`, content `content_width`x`content_height`, both
    /// bars off so the viewport is the outer size.
    fn scroll_box(
        width: u32,
        height: u32,
        content_width: u32,
        content_height: u32,
        sticky_scroll: bool,
    ) -> ScrollBoxRenderable {
        ScrollBoxRenderable::new(
            "s",
            RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width,
                content_height,
                vertical_scrollbar: ScrollbarVisibility::Never,
                horizontal_scrollbar: ScrollbarVisibility::Never,
                sticky_scroll,
                ..Default::default()
            },
        )
    }

    fn wheel(
        scroll: &mut ScrollBoxRenderable,
        direction: ScrollDirection,
        delta: u32,
        shift: bool,
    ) {
        scroll.handle_wheel(ScrollInfo { direction, delta }, shift, Instant::now());
    }

    #[test]
    fn the_default_policy_moves_one_row_per_unit_of_delta() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20, false);
        assert_eq!(
            format!("{:?}", scroll.scroll_acceleration()),
            "LinearScrollAccel"
        );

        scroll.handle_wheel(
            ScrollInfo {
                direction: ScrollDirection::Down,
                delta: 3,
            },
            false,
            Instant::now(),
        );
        assert_eq!(scroll.scroll_top(), 3);

        wheel(&mut scroll, ScrollDirection::Up, 1, false);
        assert_eq!(scroll.scroll_top(), 2);
        assert_eq!(scroll.scroll_left(), 0);
        Ok(())
    }

    #[test]
    fn shift_turns_the_wheel_sideways() -> TestResult {
        let mut scroll = scroll_box(10, 4, 40, 20, false);

        wheel(&mut scroll, ScrollDirection::Down, 2, true);
        assert_eq!(scroll.scroll_left(), 2);
        assert_eq!(scroll.scroll_top(), 0);

        wheel(&mut scroll, ScrollDirection::Up, 1, true);
        assert_eq!(scroll.scroll_left(), 1);

        wheel(&mut scroll, ScrollDirection::Right, 3, true);
        assert_eq!(scroll.scroll_top(), 3);
        assert_eq!(scroll.scroll_left(), 1);

        wheel(&mut scroll, ScrollDirection::Left, 1, true);
        assert_eq!(scroll.scroll_top(), 2);

        wheel(&mut scroll, ScrollDirection::Right, 2, false);
        assert_eq!(scroll.scroll_left(), 3);

        wheel(&mut scroll, ScrollDirection::Left, 1, false);
        assert_eq!(scroll.scroll_left(), 2);
        assert_eq!(scroll.scroll_top(), 2);
        Ok(())
    }

    #[test]
    fn the_wheel_stops_at_each_end_without_building_up() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20, false);
        assert_eq!(scroll.max_scroll_top(), 16);

        wheel(&mut scroll, ScrollDirection::Down, 50, false);
        assert_eq!(scroll.scroll_top(), 16);

        wheel(&mut scroll, ScrollDirection::Up, 50, false);
        assert_eq!(scroll.scroll_top(), 0);

        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        assert_eq!(scroll.scroll_top(), 1);
        Ok(())
    }

    #[test]
    fn fractions_carry_to_the_next_event() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 20, false);
        scroll.set_scroll_acceleration(Box::new(HalfAccel));
        assert_eq!(format!("{:?}", scroll.scroll_acceleration()), "HalfAccel");

        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        assert_eq!(scroll.scroll_top(), 0);
        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        assert_eq!(scroll.scroll_top(), 1);
        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        assert_eq!(scroll.scroll_top(), 1);

        wheel(&mut scroll, ScrollDirection::Up, 1, false);
        assert_eq!(scroll.scroll_top(), 1);
        wheel(&mut scroll, ScrollDirection::Up, 1, false);
        assert_eq!(scroll.scroll_top(), 1);
        wheel(&mut scroll, ScrollDirection::Up, 1, false);
        assert_eq!(scroll.scroll_top(), 0);
        Ok(())
    }

    #[test]
    fn a_reset_drops_the_carried_fraction_on_both_axes() -> TestResult {
        let mut scroll = scroll_box(10, 4, 40, 20, false);
        scroll.set_scroll_acceleration(Box::new(HalfAccel));

        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        wheel(&mut scroll, ScrollDirection::Down, 1, true);
        assert_eq!(scroll.scroll_top(), 0);
        assert_eq!(scroll.scroll_left(), 0);

        scroll.reset_scroll_accumulators();

        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        assert_eq!(scroll.scroll_top(), 0);
        wheel(&mut scroll, ScrollDirection::Down, 1, true);
        assert_eq!(scroll.scroll_left(), 0);

        wheel(&mut scroll, ScrollDirection::Down, 1, false);
        assert_eq!(scroll.scroll_top(), 1);
        wheel(&mut scroll, ScrollDirection::Down, 1, true);
        assert_eq!(scroll.scroll_left(), 1);
        Ok(())
    }

    #[test]
    fn a_wheel_move_away_from_the_start_counts_as_manual() -> TestResult {
        let mut scroll = scroll_box(10, 4, 10, 10, true);
        scroll.scroll_to_bottom();
        assert_eq!(scroll.scroll_top(), 6);
        scroll.set_sticky_start(Some(StickyStart::Bottom));
        assert_eq!(scroll.scroll_top(), 6);

        wheel(&mut scroll, ScrollDirection::Up, 1, false);
        assert_eq!(scroll.scroll_top(), 5);

        scroll.set_content_size(10, 20);
        assert_eq!(scroll.max_scroll_top(), 16);
        assert_eq!(scroll.scroll_top(), 5);
        Ok(())
    }

    /// A policy that counts how often the box asks it for a multiplier.
    #[derive(Debug)]
    struct CountingAccel(std::rc::Rc<std::cell::Cell<u32>>);

    impl ScrollAcceleration for CountingAccel {
        fn tick(&mut self, _now: Instant) -> f64 {
            self.0.set(self.0.get() + 1);
            1.0
        }

        fn reset(&mut self) {}
    }

    #[test]
    fn try_wheel_step_takes_a_step_only_where_the_box_can_move() -> TestResult {
        let ticks = std::rc::Rc::new(std::cell::Cell::new(0));
        let mut scroll = scroll_box(10, 4, 10, 20, false);
        scroll.set_scroll_acceleration(Box::new(CountingAccel(ticks.clone())));
        let step = |direction| ScrollInfo {
            direction,
            delta: 1,
        };

        assert!(!scroll.try_wheel_step(step(ScrollDirection::Up), false, Instant::now()));
        assert_eq!(scroll.scroll_top(), 0);
        assert_eq!(
            ticks.get(),
            0,
            "a step the box cannot take asks no multiplier"
        );

        assert!(scroll.try_wheel_step(step(ScrollDirection::Down), false, Instant::now()));
        assert_eq!(scroll.scroll_top(), 1);
        assert_eq!(ticks.get(), 1);

        scroll.set_scroll_top(16);
        assert!(!scroll.try_wheel_step(step(ScrollDirection::Down), false, Instant::now()));
        assert_eq!(scroll.scroll_top(), 16);
        assert_eq!(ticks.get(), 1, "a step at the bottom asks no multiplier");

        assert!(!scroll.try_wheel_step(step(ScrollDirection::Down), true, Instant::now()));
        assert_eq!(scroll.scroll_left(), 0, "the content has no sideways range");
        Ok(())
    }

    /// A scroll box in the renderer tree that records its vertical offset
    /// after each event and frame. It adds no wheel handling of its own.
    #[derive(Debug)]
    struct Recorded {
        scroll: ScrollBoxRenderable,
        top: Rc<Cell<u32>>,
    }

    impl Renderable for Recorded {
        fn state(&self) -> &RenderableState {
            self.scroll.state()
        }

        fn state_mut(&mut self) -> &mut RenderableState {
            self.scroll.state_mut()
        }

        fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
            self.scroll.on_lifecycle_pass_with_context(pass, ctx);
            self.top.set(self.scroll.scroll_top());
        }

        fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
            self.scroll.on_mouse_default(event, ctx);
            self.top.set(self.scroll.scroll_top());
        }

        fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
            self.scroll.hit_rect(frame_width, frame_height)
        }

        fn register_hits(
            &self,
            registration: &mut HitRegistration<'_>,
            frame_width: u32,
            frame_height: u32,
        ) {
            self.scroll
                .register_hits(registration, frame_width, frame_height);
        }

        fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
            self.scroll.render(buffer, delta_time);
        }

        fn render_recursive(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
            self.scroll.render_recursive(buffer, delta_time);
        }
    }

    /// W1: one wheel step over an inner box inside an outer box. With the
    /// defaults neither box reads the wheel. With wheel scrolling on, the
    /// inner box takes the step and marks it taken, so the outer box skips it.
    #[test]
    fn wheel_scrolling_moves_only_the_innermost_box_that_can_move() {
        for enabled in [false, true] {
            let inner_top = Rc::new(Cell::new(0));
            let outer_top = Rc::new(Cell::new(0));
            let mut inner = ScrollBoxRenderable::new(
                "inner",
                RenderableOptions {
                    width: Some(10),
                    height: Some(4),
                    ..RenderableOptions::default()
                },
                ScrollBoxOptions {
                    content_width: 10,
                    content_height: 30,
                    ..ScrollBoxOptions::default()
                },
            );
            let mut outer = ScrollBoxRenderable::new(
                "outer",
                RenderableOptions {
                    width: Some(12),
                    height: Some(6),
                    ..RenderableOptions::default()
                },
                ScrollBoxOptions {
                    content_width: 12,
                    content_height: 30,
                    ..ScrollBoxOptions::default()
                },
            );
            inner.set_wheel_scrolling(enabled);
            outer.set_wheel_scrolling(enabled);
            outer.add(Box::new(Recorded {
                scroll: inner,
                top: Rc::clone(&inner_top),
            }));
            let mut renderer = CliRenderer::new(12, 6);
            renderer.root().add(Box::new(Recorded {
                scroll: outer,
                top: Rc::clone(&outer_top),
            }));
            renderer.render_frame_headless();

            let event = MouseEvent::new(1, 1, MouseButton::None, MouseEventKind::ScrollDown);
            renderer.dispatch_mouse(&event);
            renderer.render_frame_headless();

            let expected = if enabled { (1, 0) } else { (0, 0) };
            assert_eq!(
                (enabled, inner_top.get(), outer_top.get()),
                (enabled, expected.0, expected.1),
                "(wheel scrolling on, inner offset, outer offset)"
            );
        }
    }
}
