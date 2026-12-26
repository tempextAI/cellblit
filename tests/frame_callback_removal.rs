//! Frame callbacks of a headless `CliRenderer` can be removed one at a time
//! by the id that `set_frame_callback` returns.

use cellblit::{CliRenderer, TimelineEngine};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn counter(renderer: &mut CliRenderer) -> (usize, Rc<Cell<usize>>) {
    let calls = Rc::new(Cell::new(0_usize));
    let seen = Rc::clone(&calls);
    let id = renderer.set_frame_callback(move |_| seen.set(seen.get() + 1));
    (id, calls)
}

#[test]
fn remove_frame_callback_stops_only_that_callback() -> TestResult {
    let mut renderer = CliRenderer::new(20, 4);
    let (a, a_calls) = counter(&mut renderer);
    let (b, b_calls) = counter(&mut renderer);

    renderer.render_frame_headless();
    assert!(
        renderer.remove_frame_callback(a),
        "removing A must report true"
    );
    renderer.render_frame_headless();
    renderer.render_frame_headless();

    assert_eq!(a_calls.get(), 1, "A must stop after its removal");
    assert_eq!(b_calls.get(), 3, "B must keep running");

    // B keeps its own id after A has gone.
    assert!(
        renderer.remove_frame_callback(b),
        "removing B must report true"
    );
    renderer.render_frame_headless();
    assert_eq!(b_calls.get(), 3, "B must stop after its removal");
    Ok(())
}

#[test]
fn removed_frame_callback_is_released() -> TestResult {
    let mut renderer = CliRenderer::new(20, 4);
    let owned = Rc::new(());
    let held = Rc::clone(&owned);
    let id = renderer.set_frame_callback(move |_| {
        let _ = &held;
    });
    assert_eq!(Rc::strong_count(&owned), 2);

    assert!(renderer.remove_frame_callback(id));
    assert_eq!(
        Rc::strong_count(&owned),
        1,
        "the renderer must drop the removed closure"
    );
    Ok(())
}

#[test]
fn frame_callback_ids_are_not_reused_after_clear() -> TestResult {
    let mut renderer = CliRenderer::new(20, 4);
    let (a, _a_calls) = counter(&mut renderer);
    renderer.clear_frame_callbacks();
    let (_b, b_calls) = counter(&mut renderer);

    assert!(
        !renderer.remove_frame_callback(a),
        "a stale id must not remove a newer callback"
    );
    renderer.render_frame_headless();
    assert_eq!(b_calls.get(), 1, "B must still run");
    Ok(())
}

#[test]
fn timeline_detach_from_removes_its_callback() -> TestResult {
    let mut renderer = CliRenderer::new(20, 4);
    let engine = Rc::new(RefCell::new(TimelineEngine::new()));
    let id = TimelineEngine::attach(&engine, &mut renderer).ok_or("attach registered nothing")?;
    let attached = engine.borrow().is_attached();
    assert!(attached, "attach must leave the engine attached");

    engine.borrow_mut().detach_from(&mut renderer);

    assert!(
        !renderer.remove_frame_callback(id),
        "detach_from must already have removed the callback"
    );
    let attached = engine.borrow().is_attached();
    assert!(!attached, "detach_from must leave the engine detached");
    Ok(())
}
