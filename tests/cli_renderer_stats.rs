//! Frame statistics of the retained renderer (`CliRendererConfig::gather_stats`).
//!
//! Each test drives a headless `CliRenderer` on a shared `ManualClock`. A
//! frame callback advances the clock to stand in for frame work, so every
//! frame time is exact.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use cellblit::clock::ManualClock;
use cellblit::retained::{CliRenderer, CliRendererConfig};

const fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

/// A headless renderer on a manual clock whose frame callback advances the
/// clock by the next entry of `steps`, one entry per frame.
fn renderer_with_steps(gather_stats: bool, steps: Vec<Duration>) -> CliRenderer {
    let mut renderer = CliRenderer::from_config_headless(CliRendererConfig {
        width: 10,
        height: 2,
        gather_stats,
        ..CliRendererConfig::default()
    });
    let clock = ManualClock::new();
    renderer.set_clock(clock.clone());
    let next = Rc::new(Cell::new(0_usize));
    renderer.set_frame_callback(move |_delta| {
        let index = next.get();
        next.set(index + 1);
        if let Some(step) = steps.get(index) {
            clock.advance(*step);
        }
    });
    renderer
}

#[test]
fn stats_record_frame_times_when_gather_stats_is_on() {
    let mut renderer = renderer_with_steps(true, vec![ms(4), ms(8), ms(12)]);
    for _ in 0..3 {
        renderer.render_frame_headless();
    }
    let stats = renderer.stats();
    assert_eq!(stats.frame_times, vec![ms(4), ms(8), ms(12)]);
    assert_eq!(stats.average_frame_time, ms(8));
    assert_eq!(stats.min_frame_time, ms(4));
    assert_eq!(stats.max_frame_time, ms(12));
    assert_eq!(stats.frame_count, 3);
}

#[test]
fn stats_record_no_samples_when_gather_stats_is_off() {
    let mut renderer = renderer_with_steps(false, vec![ms(4), ms(8), ms(12)]);
    for _ in 0..3 {
        renderer.render_frame_headless();
    }
    let stats = renderer.stats();
    assert!(stats.frame_times.is_empty(), "{:?}", stats.frame_times);
    assert_eq!(stats.frame_count, 3);
}

#[test]
fn stats_keep_the_last_300_samples() {
    let mut steps = vec![ms(10)];
    steps.extend(std::iter::repeat_n(ms(1), 300));
    let mut renderer = renderer_with_steps(true, steps);
    for _ in 0..301 {
        renderer.render_frame_headless();
    }
    let stats = renderer.stats();
    assert_eq!(stats.frame_times.len(), 300);
    assert_eq!(stats.max_frame_time, ms(1));
}

#[test]
fn turning_gather_stats_off_clears_the_samples() {
    let mut renderer = renderer_with_steps(true, vec![ms(4), ms(8), ms(12)]);
    for _ in 0..3 {
        renderer.render_frame_headless();
    }
    assert_eq!(renderer.stats().frame_times.len(), 3);
    renderer.config_mut().gather_stats = false;
    renderer.render_frame_headless();
    let stats = renderer.stats();
    assert!(stats.frame_times.is_empty(), "{:?}", stats.frame_times);
}
