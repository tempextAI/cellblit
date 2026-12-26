//! Behaviour tests for `ScrollBarRenderable` state and units (
//! piece 2). Expected values are traced from upstream `ScrollBar.ts`
//! (:64-90, :130-134, :237-258) and `Slider.ts` (:48-82).
#![allow(
    clippy::float_cmp,
    reason = "positions are whole numbers; exact comparison is the upstream rule"
)]

use std::error::Error;
use std::sync::mpsc::{self, Receiver};

use cellblit::retained::{
    RenderableOptions, ScrollBarOptions, ScrollBarRenderable, ScrollUnit, SliderOrientation,
};

type TestResult = Result<(), Box<dyn Error>>;

/// A vertical bar at (0, 0), width 1, height 10, no arrows, with a channel
/// that receives each value the change callback reports.
fn new_bar() -> (ScrollBarRenderable, Receiver<f64>) {
    let (tx, rx) = mpsc::channel();
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(1),
        height: Some(10),
        ..RenderableOptions::default()
    };
    let options = ScrollBarOptions::new(SliderOrientation::Vertical)
        .with_renderable(renderable)
        .with_on_change(move |position| {
            let _ = tx.send(position);
        });
    (ScrollBarRenderable::new(options), rx)
}

/// The standard bar: `scroll_size = 100` set before `viewport_size = 20`.
/// Fails when the bar does not start at 0 or reports a change while set up.
fn standard_bar() -> Result<(ScrollBarRenderable, Receiver<f64>), Box<dyn Error>> {
    let (mut bar, rx) = new_bar();
    bar.set_scroll_size(100.0);
    bar.set_viewport_size(20.0);
    if bar.scroll_position() != 0.0 {
        return Err(format!("standard bar starts at {}", bar.scroll_position()).into());
    }
    if let Ok(position) = rx.try_recv() {
        return Err(format!("standard bar reported {position} while set up").into());
    }
    Ok((bar, rx))
}

#[test]
fn viewport_and_content_units_scale_the_delta() -> TestResult {
    let (mut bar, rx) = standard_bar()?;
    bar.scroll_by(0.5, ScrollUnit::Viewport);
    assert_eq!(bar.scroll_position(), 10.0);
    assert_eq!(rx.try_recv()?, 10.0);
    bar.scroll_by(-0.2, ScrollUnit::Viewport);
    assert_eq!(bar.scroll_position(), 6.0);
    assert_eq!(rx.try_recv()?, 6.0);
    bar.scroll_by(1.0, ScrollUnit::Content);
    assert_eq!(bar.scroll_position(), 80.0);
    assert_eq!(rx.try_recv()?, 80.0);
    assert_eq!(bar.slider().value(), 80.0);
    Ok(())
}

#[test]
fn step_unit_uses_one_until_a_step_is_set() -> TestResult {
    let (mut bar, rx) = standard_bar()?;
    assert_eq!(bar.scroll_step(), None);
    bar.scroll_by(1.0, ScrollUnit::Step);
    assert_eq!(bar.scroll_position(), 1.0);
    assert_eq!(rx.try_recv()?, 1.0);
    bar.set_scroll_step(Some(7.0));
    bar.scroll_by(1.0, ScrollUnit::Step);
    assert_eq!(bar.scroll_position(), 8.0);
    assert_eq!(rx.try_recv()?, 8.0);
    bar.set_scroll_step(Some(0.0));
    bar.scroll_by(1.0, ScrollUnit::Step);
    assert_eq!(bar.scroll_position(), 8.0);
    assert!(
        rx.try_recv().is_err(),
        "a zero step must not report a change"
    );
    Ok(())
}

#[test]
fn absolute_unit_rounds_half_up_and_reports_rounded_positions() -> TestResult {
    let (mut bar, rx) = standard_bar()?;
    bar.scroll_by(0.4, ScrollUnit::Absolute);
    assert_eq!(bar.scroll_position(), 0.0);
    assert!(rx.try_recv().is_err(), "0.4 rounds to 0, so no change");
    bar.scroll_by(2.5, ScrollUnit::Absolute);
    assert_eq!(bar.scroll_position(), 3.0);
    assert_eq!(rx.try_recv()?, 3.0);
    bar.set_scroll_position(10.0);
    assert_eq!(rx.try_recv()?, 10.0);
    bar.scroll_by(-2.5, ScrollUnit::Absolute);
    assert_eq!(bar.scroll_position(), 8.0);
    assert_eq!(rx.try_recv()?, 8.0);
    Ok(())
}

#[test]
fn shrinking_scroll_size_pulls_the_position_back_and_reports_once() -> TestResult {
    let (mut bar, rx) = standard_bar()?;
    bar.set_scroll_position(80.0);
    assert_eq!(rx.try_recv()?, 80.0);
    bar.set_scroll_size(50.0);
    assert_eq!(bar.scroll_position(), 30.0);
    let reported: Vec<f64> = rx.try_iter().collect();
    assert_eq!(reported, vec![30.0]);
    assert_eq!(bar.slider().max(), 30.0);
    assert_eq!(bar.slider().value(), 30.0);
    Ok(())
}

/// Upstream `controls.test.ts`: the position stays at 0 when the content fits.
#[test]
fn scroll_position_stays_zero_when_content_fits() -> TestResult {
    let (mut bar, _rx) = new_bar();
    bar.set_scroll_size(10.0);
    bar.set_viewport_size(20.0);
    bar.set_scroll_position(3.0);
    assert_eq!(bar.scroll_position(), 0.0);
    assert_eq!(bar.slider().value(), 0.0);
    Ok(())
}

/// Upstream clamps with `max(0, min(value, range))`, so no negative position.
#[test]
fn viewport_set_before_scroll_size_keeps_position_zero() -> TestResult {
    let (mut bar, rx) = new_bar();
    bar.set_viewport_size(20.0);
    assert_eq!(bar.viewport_size(), 20.0);
    assert_eq!(bar.scroll_position(), 0.0);
    assert_eq!(bar.slider().value(), 0.0);
    assert!(rx.try_recv().is_err(), "the slider value did not change");
    bar.set_scroll_size(100.0);
    assert_eq!(bar.scroll_size(), 100.0);
    assert_eq!(bar.scroll_position(), 0.0);
    assert!(rx.try_recv().is_err(), "healing to 0 reports no change");
    Ok(())
}
