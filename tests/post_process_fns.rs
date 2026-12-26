//! Post-process functions on a headless `CliRenderer`: they run in the order
//! they were added, after the tree draws, on every frame, with the frame
//! delta in milliseconds.
//!
//! Upstream parity: `CliRenderer.addPostProcessFn`, `removePostProcessFn` and
//! `clearPostProcessFns` (`renderer.ts`) and the frame loop. The closures share
//! state through `Rc<Cell<..>>`.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use cellblit::clock::ManualClock;
use cellblit::retained::{
    CliRenderer, Renderable, RenderableOptions, TextRenderable, create_headless_renderer,
};
use cellblit::{OptimizedBuffer, Rgba};

type TestResult = Result<(), Box<dyn std::error::Error>>;

const RED: Rgba = Rgba::from_rgb_u8(255, 0, 0);
const BLUE: Rgba = Rgba::from_rgb_u8(0, 0, 255);
const PAINT: Rgba = Rgba::from_rgb_u8(51, 68, 85);

/// A 4 x 1 headless renderer with the text `ab` at (0, 0).
fn renderer_with_text() -> CliRenderer {
    let mut renderer = create_headless_renderer(4, 1);
    let text = TextRenderable::new(
        "text",
        "ab",
        RenderableOptions {
            width: Some(4),
            height: Some(1),
            ..Default::default()
        },
    );
    renderer.root().add(Box::new(text));
    renderer
}

/// The character of cell (0, 0), or a space when it holds none.
fn first_char(buffer: &OptimizedBuffer) -> char {
    buffer
        .get(0, 0)
        .and_then(|cell| cell.content.as_char())
        .unwrap_or(' ')
}

/// H1: the functions run after the tree draws, in the order they were
/// added.
#[test]
fn post_process_fns_run_after_the_tree_in_order() -> TestResult {
    let mut renderer = renderer_with_text();
    let a_saw = Rc::new(Cell::new(' '));
    let b_saw = Rc::new(Cell::new(None::<Rgba>));
    let a_record = Rc::clone(&a_saw);
    renderer.add_post_process_fn(move |buffer, _| {
        a_record.set(first_char(buffer));
        if let Some(cell) = buffer.get_mut(0, 0) {
            cell.bg = RED;
        }
    });
    let b_record = Rc::clone(&b_saw);
    renderer.add_post_process_fn(move |buffer, _| {
        b_record.set(buffer.get(0, 0).map(|cell| cell.bg));
        if let Some(cell) = buffer.get_mut(0, 0) {
            cell.fg = BLUE;
        }
    });

    let buffer = renderer.render_frame_headless();
    let cell = buffer.get(0, 0).ok_or("cell (0, 0) in range")?;

    assert_eq!(a_saw.get(), 'a', "A runs after the tree drew `ab`");
    assert_eq!(b_saw.get(), Some(RED), "B runs after A");
    assert_eq!(cell.content.as_char(), Some('a'));
    assert_eq!(cell.bg, RED, "the tree does not paint over A");
    assert_eq!(cell.fg, BLUE);
    Ok(())
}

/// H2: a removed function stops running, a second remove reports false,
/// and clear stops the rest.
#[test]
fn removing_or_clearing_stops_the_fns() -> TestResult {
    let mut renderer = renderer_with_text();
    let a_count = Rc::new(Cell::new(0_u32));
    let b_count = Rc::new(Cell::new(0_u32));
    let a = Rc::clone(&a_count);
    let a_id = renderer.add_post_process_fn(move |_, _| a.set(a.get() + 1));
    let b = Rc::clone(&b_count);
    renderer.add_post_process_fn(move |_, _| b.set(b.get() + 1));

    let _ = renderer.render_frame_headless();
    let after_first = (a_count.get(), b_count.get());
    let removed = renderer.remove_post_process_fn(a_id);
    let _ = renderer.render_frame_headless();
    let after_second = (a_count.get(), b_count.get());
    let removed_again = renderer.remove_post_process_fn(a_id);
    renderer.clear_post_process_fns();
    let _ = renderer.render_frame_headless();
    let after_third = (a_count.get(), b_count.get());

    assert_eq!(after_first, (1, 1));
    assert!(removed, "the first remove finds A");
    assert_eq!(after_second, (1, 2), "A no longer runs");
    assert!(!removed_again, "A is already gone");
    assert_eq!(after_third, (1, 2), "clear stops B");
    Ok(())
}

/// H3: a function gets the frame delta in milliseconds; a frame callback
/// gets seconds.
#[test]
fn post_process_fns_get_the_frame_delta_in_milliseconds() -> TestResult {
    let mut renderer = renderer_with_text();
    let clock = ManualClock::new();
    renderer.set_clock(clock.clone());
    let fn_delta = Rc::new(Cell::new(-1.0_f64));
    let callback_delta = Rc::new(Cell::new(-1.0_f64));
    let fn_record = Rc::clone(&fn_delta);
    renderer.add_post_process_fn(move |_, delta| fn_record.set(delta));
    let callback_record = Rc::clone(&callback_delta);
    renderer.set_frame_callback(move |delta| callback_record.set(delta));

    clock.advance(Duration::from_millis(16));
    let _ = renderer.render_frame_headless();

    assert!(fn_delta.get() >= 0.0, "the function ran");
    assert!(
        (fn_delta.get() - 16.0).abs() < 1e-9,
        "the function got {} ms",
        fn_delta.get()
    );
    assert!(
        (callback_delta.get() - 0.016).abs() < 1e-12,
        "the frame callback got {} s",
        callback_delta.get()
    );
    Ok(())
}

/// H4: while a function is registered, no clean frame is reused.
#[test]
fn a_renderer_with_post_process_fns_reuses_no_frame() -> TestResult {
    let mut renderer = renderer_with_text();
    renderer.set_reuse_clean_frames(true);
    let count = Rc::new(Cell::new(0_u32));
    let counter = Rc::clone(&count);
    renderer.add_post_process_fn(move |buffer, _| {
        counter.set(counter.get() + 1);
        if let Some(cell) = buffer.get_mut(0, 0) {
            cell.bg = PAINT;
        }
    });

    let mut painted = Vec::new();
    for _ in 0..3 {
        let buffer = renderer.render_frame_headless();
        painted.push(buffer.get(0, 0).map(|cell| cell.bg));
    }

    assert!(renderer.reuse_clean_frames(), "frame reuse is on");
    assert_eq!(count.get(), 3, "the function ran on every frame");
    assert_eq!(painted, vec![Some(PAINT); 3], "every frame shows the paint");
    Ok(())
}
