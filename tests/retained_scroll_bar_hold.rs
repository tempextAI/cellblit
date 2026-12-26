//! Hold repeat on a standalone scroll bar's arrows.
//!
//! Upstream (`ScrollBar.ts:181-224`) scrolls half a viewport on the press,
//! half a viewport again after 500 ms, then a fifth of a viewport every
//! 200 ms until the release. The port has no timers: each lifecycle pass adds
//! its `delta_time` to the held time and fires at most one repeat.
//!
//! The "standard bar with arrows" is vertical at (0, 0), width 1, height 10,
//! with `scroll_size = 100` set before `viewport_size = 20`, so half a
//! viewport is 10 cells, a fifth is 4, and the position runs from 0 to 80.
//! The start arrow is at row 0 and the end arrow at row 9.
//!
//! The bar runs inside a [`CliRenderer`] driven by a [`ManualClock`], so
//! each frame's `delta_time` is exactly the time the test advanced.
//! Positions are read from the bar's change callback.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use cellblit::clock::ManualClock;
use cellblit::retained::{
    CliRenderer, Renderable, RenderableOptions, ScrollBarOptions, ScrollBarRenderable,
    SliderOrientation,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};

/// A drawn renderer holding one standard bar with arrows, its clock, and
/// the receiver of the bar's callback.
struct Mounted {
    renderer: CliRenderer,
    clock: ManualClock,
    changes: Receiver<f64>,
}

impl Mounted {
    /// Mount a standard bar with arrows at `position`, draw it once so hit
    /// testing knows it, and drop the callback values and render request
    /// the setup produced.
    fn new(position: f64) -> Self {
        let (sender, changes) = channel();
        let mut bar = ScrollBarRenderable::new(
            ScrollBarOptions::new(SliderOrientation::Vertical)
                .with_renderable(RenderableOptions {
                    width: Some(1),
                    height: Some(10),
                    ..RenderableOptions::default()
                })
                .with_show_arrows(true)
                .with_on_change(move |position| {
                    let _ = sender.send(position);
                }),
        );
        bar.set_scroll_size(100.0);
        bar.set_viewport_size(20.0);
        bar.set_scroll_position(position);
        let clock = ManualClock::new();
        let mut renderer = CliRenderer::new(10, 10);
        renderer.set_clock(clock.clone());
        renderer.root().add(Box::new(bar));
        renderer.render_frame_headless();
        let _ = changes.try_iter().count();
        let _ = renderer.take_render_request();
        Self {
            renderer,
            clock,
            changes,
        }
    }

    /// Send one left-button event of `kind` at `(x, y)`, then drop the
    /// render request the dispatch itself made.
    fn send(&mut self, kind: MouseEventKind, x: u32, y: u32) {
        self.renderer
            .dispatch_mouse(&MouseEvent::new(x, y, MouseButton::Left, kind));
        let _ = self.renderer.take_render_request();
    }

    /// Advance the clock by `millis` and run one frame, whose lifecycle pass
    /// then has that `delta_time`.
    fn pass(&mut self, millis: u64) {
        self.clock.advance(Duration::from_millis(millis));
        self.renderer.render_frame_headless();
    }

    /// The positions the callback received since the last call.
    fn taken(&self) -> Vec<f64> {
        self.changes.try_iter().collect()
    }
}

#[test]
fn an_end_arrow_hold_repeats_half_a_viewport_at_half_a_second()
-> Result<(), Box<dyn std::error::Error>> {
    let mut bar = Mounted::new(40.0);
    // Press: 40 + 0.5 * 20 = 50.
    bar.send(MouseEventKind::Press, 0, 9);
    assert_eq!(bar.taken(), vec![50.0], "the press adds half a viewport");
    // Held 0.3 s: before the 0.5 s first repeat.
    bar.pass(300);
    assert_eq!(bar.taken(), Vec::<f64>::new(), "no repeat at 0.3 s");
    // Held 0.3 + 0.2 = 0.5 s: 50 + 0.5 * 20 = 60.
    bar.pass(200);
    assert_eq!(
        bar.taken(),
        vec![60.0],
        "the first repeat adds half a viewport"
    );
    Ok(())
}

#[test]
fn after_the_first_repeat_each_0_2_s_adds_a_fifth_of_a_viewport()
-> Result<(), Box<dyn std::error::Error>> {
    let mut bar = Mounted::new(40.0);
    bar.send(MouseEventKind::Press, 0, 9);
    bar.pass(300);
    bar.pass(200);
    assert_eq!(bar.taken(), vec![50.0, 60.0], "press, then 0.5 s repeat");
    // Held 0.7 s: 60 + 0.2 * 20 = 64.
    bar.pass(200);
    assert_eq!(bar.taken(), vec![64.0], "the 0.7 s repeat adds 4");
    // Held 0.9 s: 64 + 4 = 68.
    bar.pass(200);
    assert_eq!(bar.taken(), vec![68.0], "the 0.9 s repeat adds 4");
    // Held 1.0 s: the next repeat is due at 1.1 s.
    bar.pass(100);
    assert_eq!(bar.taken(), Vec::<f64>::new(), "no repeat at 1.0 s");
    Ok(())
}

#[test]
fn a_release_ends_the_hold() -> Result<(), Box<dyn std::error::Error>> {
    let mut bar = Mounted::new(40.0);
    bar.send(MouseEventKind::Press, 0, 9);
    for millis in [300, 200, 200, 200] {
        bar.pass(millis);
    }
    // 50 at the press, 60 at 0.5 s, 64 at 0.7 s, 68 at 0.9 s.
    assert_eq!(
        bar.taken(),
        vec![50.0, 60.0, 64.0, 68.0],
        "the hold reaches 68"
    );
    bar.send(MouseEventKind::Release, 0, 9);
    assert_eq!(bar.taken(), Vec::<f64>::new(), "the release moves nothing");
    // A held time of 1.9 s would be past three more due times.
    bar.pass(1000);
    assert_eq!(
        bar.taken(),
        Vec::<f64>::new(),
        "no repeat after the release: still 68"
    );
    Ok(())
}

#[test]
fn a_start_arrow_hold_repeats_toward_the_start() -> Result<(), Box<dyn std::error::Error>> {
    let mut bar = Mounted::new(40.0);
    // Press: 40 - 0.5 * 20 = 30.
    bar.send(MouseEventKind::Press, 0, 0);
    assert_eq!(bar.taken(), vec![30.0], "the press takes half a viewport");
    // Held 0.3 + 0.2 = 0.5 s: 30 - 10 = 20.
    bar.pass(300);
    bar.pass(200);
    assert_eq!(bar.taken(), vec![20.0], "the 0.5 s repeat takes 10");
    // Held 0.7 s: 20 - 0.2 * 20 = 16.
    bar.pass(200);
    assert_eq!(bar.taken(), vec![16.0], "the 0.7 s repeat takes 4");
    // Held 1.3 s in one pass: the due times 0.9, 1.1 and 1.3 s have all
    // passed, but one pass fires one repeat (ruling 7): 16 - 4 = 12.
    bar.pass(600);
    assert_eq!(bar.taken(), vec![12.0], "one repeat per pass");
    Ok(())
}

#[test]
fn a_held_arrow_requests_a_render_on_every_pass_until_released()
-> Result<(), Box<dyn std::error::Error>> {
    let mut bar = Mounted::new(40.0);
    bar.pass(100);
    assert!(
        !bar.renderer.take_render_request(),
        "with no hold a pass requests no render"
    );
    bar.send(MouseEventKind::Press, 0, 9);
    assert_eq!(bar.taken(), vec![50.0], "the press adds half a viewport");
    // Held 0.1 s and 0.2 s: no repeat yet, so only the hold asks.
    bar.pass(100);
    assert!(
        bar.renderer.take_render_request(),
        "the first held pass requests a render"
    );
    bar.pass(100);
    assert!(
        bar.renderer.take_render_request(),
        "the second held pass requests a render"
    );
    assert_eq!(bar.taken(), Vec::<f64>::new(), "no repeat before 0.5 s");
    bar.send(MouseEventKind::Release, 0, 9);
    bar.pass(100);
    assert!(
        !bar.renderer.take_render_request(),
        "after the release a pass requests no render"
    );
    Ok(())
}
