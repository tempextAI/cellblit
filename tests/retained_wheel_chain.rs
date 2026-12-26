//! Wheel chaining: one wheel step moves only the innermost
//! scroller that can move that way (upstream `controls.test.ts`, "wheel
//! chaining", 6fff9169).
//!
//! The setup follows upstream: an outer scroll box 30x10 that also scrolls
//! sideways, with five filler rows, then the inner node (20x4), then thirty
//! filler rows, scrolled to 5, with the wheel at (2, 1). Here the fillers are
//! content size: the outer content is 40 by 39 cells and the inner node sits
//! at content row 5. Each test changes one upstream row and reads the inner
//! offset and the outer box's top and left.
//!
//! The scroll box reads no mouse on its own, so each box gets the wheel hook
//! an application installs: it skips a step that a node below took, and marks
//! the step taken when the box takes it. Text reads the wheel itself. Each
//! node writes its offsets to a shared cell after every event and frame.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use cellblit::buffer::OptimizedBuffer;
use cellblit::input::{KeyModifiers, ScrollAcceleration};
use cellblit::renderer::Rect;
use cellblit::retained::{
    CliRenderer, HitRegistration, LifecyclePass, RenderContext, Renderable, RenderableMouseEvent,
    RenderableOptions, RenderableState, ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility,
    TextOptions, TextRenderable,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::text::WrapMode;

/// `(vertical, horizontal)` offsets of a node.
type Offsets = Rc<Cell<(u32, u32)>>;

/// The wheel hook an application installs on a scroll box: skip a step that
/// a node below took, and mark the step taken when this box takes it.
fn take_step(scroll: &mut ScrollBoxRenderable, event: &mut RenderableMouseEvent) {
    let Some(info) = event.scroll else {
        return;
    };
    if event.scroll_taker().is_some() {
        return;
    }
    let shift = event.modifiers.contains(KeyModifiers::SHIFT);
    if scroll.try_wheel_step(info, shift, Instant::now()) {
        event.take_scroll();
    }
}

/// A scroll box with the wheel hook. `grow` holds rows to add to the content
/// before the next frame.
#[derive(Debug)]
struct WheelBox {
    scroll: ScrollBoxRenderable,
    offsets: Offsets,
    grow: Rc<Cell<u32>>,
}

impl WheelBox {
    fn record(&self) {
        self.offsets
            .set((self.scroll.scroll_top(), self.scroll.scroll_left()));
    }
}

impl Renderable for WheelBox {
    fn state(&self) -> &RenderableState {
        self.scroll.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.scroll.state_mut()
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        let rows = self.grow.replace(0);
        if rows > 0 {
            let (width, height) = self.scroll.content_size();
            self.scroll.set_content_size(width, height + rows);
        }
        self.scroll.on_lifecycle_pass_with_context(pass, ctx);
        self.record();
    }

    fn on_mouse_event(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
        take_step(&mut self.scroll, event);
        self.record();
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

/// Text that reads the wheel itself.
#[derive(Debug)]
struct TextProbe {
    text: TextRenderable,
    offsets: Offsets,
}

impl TextProbe {
    fn record(&self) {
        self.offsets
            .set((self.text.scroll_y(), self.text.scroll_x()));
    }
}

impl Renderable for TextProbe {
    fn state(&self) -> &RenderableState {
        self.text.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.text.state_mut()
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        self.text.on_lifecycle_pass_with_context(pass, ctx);
        self.record();
    }

    fn on_mouse_event(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        self.text.on_mouse_event(event, ctx);
        self.record();
    }

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        self.text.on_mouse_default(event, ctx);
        self.record();
    }

    fn hit_rect(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        self.text.hit_rect(frame_width, frame_height)
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.text.render(buffer, delta_time);
    }
}

/// Upstream's fixed acceleration: the next value on each tick, then the last
/// value again.
#[derive(Debug)]
struct Fixed {
    values: Vec<f64>,
    ticks: usize,
}

impl ScrollAcceleration for Fixed {
    fn tick(&mut self, _now: Instant) -> f64 {
        let value = self
            .values
            .get(self.ticks)
            .or_else(|| self.values.last())
            .copied()
            .unwrap_or(1.0);
        self.ticks += 1;
        value
    }

    fn reset(&mut self) {}
}

/// The inner node's place in the outer content: row 5, 20 by 4.
fn inner_place() -> RenderableOptions {
    RenderableOptions {
        left: 0,
        top: 5,
        width: Some(20),
        height: Some(4),
        ..RenderableOptions::default()
    }
}

/// Inner text with ten lines `line i`, at `(scroll_y, scroll_x)`. Wide text
/// adds 33 `x` to each line (40 cells) and does not wrap.
fn text(wide: bool, start: (u32, u32)) -> (Box<dyn Renderable>, Offsets) {
    let lines: Vec<String> = (0..10)
        .map(|i| {
            if wide {
                format!("line {i} {}", "x".repeat(33))
            } else {
                format!("line {i}")
            }
        })
        .collect();
    let mut text = TextRenderable::with_options(
        "inner",
        TextOptions {
            content: lines.join("\n").as_str().into(),
            wrap_mode: if wide { WrapMode::None } else { WrapMode::Word },
            renderable: inner_place(),
            ..TextOptions::default()
        },
    );
    text.set_scroll_y(start.0);
    text.set_scroll_x(start.1);
    let offsets = Offsets::default();
    let probe = TextProbe {
        text,
        offsets: Rc::clone(&offsets),
    };
    probe.record();
    (Box::new(probe), offsets)
}

/// An inner scroll box with ten rows (10 by 10 content), or with `sideways`
/// one that scrolls only sideways (60 by 4 content, no bars), at `start`
/// `(top, left)`, with acceleration `accel`. Returns the cell that adds rows.
fn inner_box(
    sideways: bool,
    start: (u32, u32),
    accel: &[f64],
) -> (Box<dyn Renderable>, Offsets, Rc<Cell<u32>>) {
    let opts = if sideways {
        ScrollBoxOptions {
            content_width: 60,
            content_height: 4,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..ScrollBoxOptions::default()
        }
    } else {
        ScrollBoxOptions {
            content_width: 10,
            content_height: 10,
            ..ScrollBoxOptions::default()
        }
    };
    let mut scroll = ScrollBoxRenderable::new("inner", inner_place(), opts);
    scroll.set_scroll_acceleration(Box::new(Fixed {
        values: accel.to_vec(),
        ticks: 0,
    }));
    scroll.set_scroll_top(start.0);
    scroll.set_scroll_left(start.1);
    let offsets = Offsets::default();
    let grow = Rc::new(Cell::new(0));
    let node = WheelBox {
        scroll,
        offsets: Rc::clone(&offsets),
        grow: Rc::clone(&grow),
    };
    node.record();
    (Box::new(node), offsets, grow)
}

/// The outer box scrolled to 5 holding `inner`, drawn once. Checks that both
/// boxes start where the row puts them, as upstream does.
fn mount(inner: Box<dyn Renderable>, inner_offsets: &Offsets) -> (CliRenderer, Offsets) {
    let start = inner_offsets.get();
    let mut scroll = ScrollBoxRenderable::new(
        "outer",
        RenderableOptions {
            width: Some(30),
            height: Some(10),
            ..RenderableOptions::default()
        },
        ScrollBoxOptions {
            content_width: 40,
            content_height: 39,
            ..ScrollBoxOptions::default()
        },
    );
    scroll.add(inner);
    scroll.set_scroll_top(5);
    let offsets = Offsets::default();
    let outer = WheelBox {
        scroll,
        offsets: Rc::clone(&offsets),
        grow: Rc::default(),
    };
    outer.record();
    let mut renderer = CliRenderer::new(40, 20);
    renderer.root().add(Box::new(outer));
    renderer.render_frame_headless();
    assert_eq!(
        (inner_offsets.get(), offsets.get()),
        (start, (5, 0)),
        "the start state"
    );
    (renderer, offsets)
}

/// One wheel step of `kind` at (2, 1), then a frame.
fn wheel(renderer: &mut CliRenderer, kind: MouseEventKind, shift: bool) {
    let mut event = MouseEvent::new(2, 1, MouseButton::None, kind);
    event.shift = shift;
    renderer.dispatch_mouse(&event);
    renderer.render_frame_headless();
}

/// Upstream row `["text", 3, "down", 4, "5,0"]`.
#[test]
fn inner_text_takes_a_step_it_can_take() {
    let (node, inner) = text(false, (3, 0));
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    assert_eq!((inner.get().0, outer.get()), (4, (5, 0)));
}

/// Upstream row `["text", 6, "down", 6, "6,0"]`.
#[test]
fn text_at_its_bottom_passes_the_step_out() {
    let (node, inner) = text(false, (6, 0));
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    assert_eq!((inner.get().0, outer.get()), (6, (6, 0)));
}

/// Upstream row `["text", 0, "up", 0, "4,0"]`.
#[test]
fn text_at_its_top_passes_the_step_out() {
    let (node, inner) = text(false, (0, 0));
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollUp, false);
    assert_eq!((inner.get().0, outer.get()), (0, (4, 0)));
}

/// Upstream row `["text", 3, "shift+down", 3, "5,1"]`.
#[test]
fn shift_wheel_on_wrapped_text_scrolls_the_outer_sideways() {
    let (node, inner) = text(false, (3, 0));
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, true);
    assert_eq!((inner.get().0, outer.get()), (3, (5, 1)));
}

/// Upstream row `["textx", 0, "shift+down", 1, "5,0"]`.
#[test]
fn shift_wheel_scrolls_wide_text_sideways() {
    let (node, inner) = text(true, (0, 0));
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, true);
    assert_eq!((inner.get().1, outer.get()), (1, (5, 0)));
}

/// Upstream row `["textx", 20, "right", 20, "5,1"]`.
#[test]
fn wide_text_at_its_right_edge_passes_the_step_out() {
    let (node, inner) = text(true, (0, 20));
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollRight, false);
    assert_eq!((inner.get().1, outer.get()), (20, (5, 1)));
}

/// Upstream row `["scrollbox", 3, "down,down,down,down", 5, "5,0", [0.5]]`.
#[test]
fn half_steps_add_up_in_the_inner_box_only() {
    let (node, inner, _) = inner_box(false, (3, 0), &[0.5]);
    let (mut renderer, outer) = mount(node, &inner);
    for _ in 0..4 {
        wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    }
    assert_eq!((inner.get().0, outer.get()), (5, (5, 0)));
}

/// Upstream row `["scrollbox", 3, "down,up", 4, "5,0", [2.5, 1]]`.
#[test]
fn a_reversal_drops_the_fraction() {
    let (node, inner, _) = inner_box(false, (3, 0), &[2.5, 1.0]);
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    wheel(&mut renderer, MouseEventKind::ScrollUp, false);
    assert_eq!((inner.get().0, outer.get()), (4, (5, 0)));
}

/// Upstream row `["x", 0, "down,down,shift+down", 1, "7,0", [1, 5, 9]]`.
#[test]
fn steps_the_inner_cannot_take_do_not_tick_acceleration() {
    let (node, inner, _) = inner_box(true, (0, 0), &[1.0, 5.0, 9.0]);
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    wheel(&mut renderer, MouseEventKind::ScrollDown, true);
    assert_eq!((inner.get().1, outer.get()), (1, (7, 0)));
}

/// Upstream row `["scrollbox", 5, "down,grow,down", 6, "5,0", [2.5, 0.6]]`.
#[test]
fn an_edge_clamp_drops_the_fraction() {
    let (node, inner, grow) = inner_box(false, (5, 0), &[2.5, 0.6]);
    let (mut renderer, outer) = mount(node, &inner);
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    grow.set(4);
    renderer.render_frame_headless();
    wheel(&mut renderer, MouseEventKind::ScrollDown, false);
    assert_eq!((inner.get().0, outer.get()), (6, (5, 0)));
}
