//! Mouse input on a standalone scroll bar: a press on
//! a visible arrow scrolls half a viewport (`ScrollBar.ts:185-223`); every
//! other event goes to the slider (`Slider.ts:129-201`), whose value change
//! becomes the bar's position (`ScrollBar.ts:130-134`).
//!
//! The "standard bar" is vertical at (0, 0), width 1, height 10, with
//! `scroll_size = 100` set before `viewport_size = 20`. Its slider runs from
//! 0 to 80 with a view-port size of 20.
//!
//! The bar runs inside a [`CliRenderer`] and receives events through
//! `dispatch_mouse`, as in an application. A small probe node holds the bar,
//! hands it the dispatcher's event and context, and records whether the bar
//! stopped the event and prevented its default action. Positions are read
//! from the bar's change callback.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, channel};

use cellblit::buffer::OptimizedBuffer;
use cellblit::retained::{
    CliRenderer, LifecyclePass, RenderContext, Renderable, RenderableMouseEvent, RenderableOptions,
    RenderableState, ScrollBarOptions, ScrollBarRenderable, SliderOrientation,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};

/// `(propagation stopped, default prevented)` after the bar's handler.
type Flags = Rc<Cell<(bool, bool)>>;

/// Holds the bar and records the event flags the bar leaves.
#[derive(Debug)]
struct Probe {
    bar: ScrollBarRenderable,
    flags: Flags,
}

impl Renderable for Probe {
    fn state(&self) -> &RenderableState {
        self.bar.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.bar.state_mut()
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        self.bar.on_lifecycle_pass_with_context(pass, ctx);
    }

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        self.bar.on_mouse_default(event, ctx);
        self.flags
            .set((event.propagation_stopped(), event.default_prevented()));
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.bar.render(buffer, delta_time);
    }
}

/// A standard bar with `show_arrows`, and the receiver of its callback.
fn standard_bar(show_arrows: bool) -> (ScrollBarRenderable, Receiver<f64>) {
    let (sender, receiver) = channel();
    let mut bar = ScrollBarRenderable::new(
        ScrollBarOptions::new(SliderOrientation::Vertical)
            .with_renderable(RenderableOptions {
                width: Some(1),
                height: Some(10),
                ..RenderableOptions::default()
            })
            .with_show_arrows(show_arrows)
            .with_on_change(move |position| {
                let _ = sender.send(position);
            }),
    );
    bar.set_scroll_size(100.0);
    bar.set_viewport_size(20.0);
    (bar, receiver)
}

/// Put `bar` at `position` in a drawn headless renderer, so hit testing
/// knows it, and drop the callback values the setup produced.
fn mount(
    mut bar: ScrollBarRenderable,
    position: f64,
    changes: &Receiver<f64>,
) -> (CliRenderer, Flags) {
    bar.set_scroll_position(position);
    let flags = Flags::default();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.root().add(Box::new(Probe {
        bar,
        flags: Rc::clone(&flags),
    }));
    renderer.render_frame_headless();
    let _ = changes.try_iter().count();
    (renderer, flags)
}

/// Send one left-button event of `kind` at `(x, y)`.
fn send(renderer: &mut CliRenderer, kind: MouseEventKind, x: u32, y: u32) {
    renderer.dispatch_mouse(&MouseEvent::new(x, y, MouseButton::Left, kind));
}

/// The positions the callback received since the last call.
fn taken(changes: &Receiver<f64>) -> Vec<f64> {
    changes.try_iter().collect()
}

#[test]
fn a_press_on_an_arrow_scrolls_half_a_viewport_and_stops_the_event()
-> Result<(), Box<dyn std::error::Error>> {
    // End arrow at row 9: 40 + 0.5 * 20 = 50.
    let (bar, changes) = standard_bar(true);
    let (mut renderer, flags) = mount(bar, 40.0, &changes);
    send(&mut renderer, MouseEventKind::Press, 0, 9);
    assert_eq!(
        taken(&changes),
        vec![50.0],
        "the end arrow adds half a viewport"
    );
    assert_eq!(
        flags.get(),
        (true, true),
        "the press is stopped and its default prevented"
    );
    send(&mut renderer, MouseEventKind::Release, 0, 9);
    assert_eq!(
        taken(&changes),
        Vec::<f64>::new(),
        "the release moves nothing"
    );

    // Start arrow at row 0: 40 - 0.5 * 20 = 30.
    let (bar, changes) = standard_bar(true);
    let (mut renderer, flags) = mount(bar, 40.0, &changes);
    send(&mut renderer, MouseEventKind::Press, 0, 0);
    assert_eq!(
        taken(&changes),
        vec![30.0],
        "the start arrow takes half a viewport"
    );
    assert_eq!(
        flags.get(),
        (true, true),
        "the press is stopped and its default prevented"
    );
    Ok(())
}

#[test]
fn a_track_press_jumps_to_the_pointer_and_stationary_release_emits_no_second_change()
-> Result<(), Box<dyn std::error::Error>> {
    let (bar, changes) = standard_bar(false);
    let (mut renderer, flags) = mount(bar, 0.0, &changes);
    // Thumb at 0 covers rows 0-1, so row 9 is track: value 0 + 9 / 10 * 80.
    send(&mut renderer, MouseEventKind::Press, 0, 9);
    assert_eq!(
        taken(&changes),
        vec![72.0],
        "the press jumps to the pointer"
    );
    assert_eq!(flags.get(), (true, true), "the slider stops the press");
    // GH #77 (upstream PR #2031): a click without pointer movement must not
    // shift the value or emit a second change event on release.
    send(&mut renderer, MouseEventKind::Release, 0, 9);
    assert_eq!(
        taken(&changes),
        Vec::<f64>::new(),
        "stationary release must not emit a second change"
    );
    Ok(())
}

#[test]
fn a_thumb_drag_moves_the_position_by_the_dragged_distance()
-> Result<(), Box<dyn std::error::Error>> {
    let (bar, changes) = standard_bar(false);
    let (mut renderer, _flags) = mount(bar, 0.0, &changes);
    send(&mut renderer, MouseEventKind::Press, 0, 0);
    assert_eq!(
        taken(&changes),
        Vec::<f64>::new(),
        "a press on the thumb moves nothing"
    );
    // Derivation (slider.rs:472-483, Slider.ts:182-201), slider of height
    // 10 at top 0, min 0, max 80, view-port size 20:
    // - thumb size: track 2 * 10 = 20 half cells, content 80 + 20 = 100,
    //   floor(20 * 20 / 100) = 4 half cells;
    // - the press at row 0 grabs the thumb at 0 * 2 - start 0 = offset 0;
    // - drag to row 5: along = clamp(5 - 0, 0, 10) = 5; max start
    //   20 - 4 = 16; start = clamp(5 * 2 - 0, 0, 16) = 10;
    //   ratio 10 / 16 = 0.625; value 0 + 0.625 * (80 - 0) = 50;
    // - the bar's position is Math.round(50) = 50 (ScrollBar.ts:131).
    send(&mut renderer, MouseEventKind::Move, 0, 5);
    assert_eq!(
        taken(&changes),
        vec![50.0],
        "the drag moves the thumb with the pointer"
    );
    send(&mut renderer, MouseEventKind::Release, 0, 5);
    assert_eq!(
        taken(&changes),
        Vec::<f64>::new(),
        "the release at the same row moves nothing"
    );
    Ok(())
}

#[test]
fn a_press_on_a_hidden_arrow_cell_goes_to_the_slider() -> Result<(), Box<dyn std::error::Error>> {
    let (mut bar, changes) = standard_bar(true);
    bar.set_show_arrows(false);
    assert!(!bar.end_arrow().visible(), "the end arrow is hidden");
    let (mut renderer, flags) = mount(bar, 40.0, &changes);
    // Row 9 is track for the slider, not the hidden end arrow: 9 / 10 * 80,
    // where the arrow would give 40 + 10 = 50.
    send(&mut renderer, MouseEventKind::Press, 0, 9);
    assert_eq!(taken(&changes), vec![72.0], "the slider takes the press");
    assert_eq!(flags.get(), (true, true), "the slider stops the press");
    Ok(())
}
