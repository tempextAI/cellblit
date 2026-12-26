//! Behaviour tests for the `ScrollBarRenderable` arrow and track options and
//! the arrow accessors. Expected colors follow upstream
//! `ScrollBar.ts:121-160` (constructor) and `:226-235` (setters). Approved by
//! the operator on 2026-10-21.
//!
//! Every bar here is vertical at (0, 0), width 1, height 10, with
//! `scroll_size = 100` set before `viewport_size = 20`, at position 0. With
//! arrows, the start arrow is at row 0 and the end arrow at row 9. Without
//! arrows, the thumb covers rows 0-1 and rows 2-9 hold track fill.
#![allow(
    clippy::float_cmp,
    reason = "view-port sizes are stored as given; exact comparison is the rule"
)]

use std::error::Error;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    ArrowDirection, Renderable, RenderableOptions, ScrollBarArrowOptions, ScrollBarOptions,
    ScrollBarRenderable, ScrollBarTrackOptions, SliderOrientation,
};

type TestResult = Result<(), Box<dyn Error>>;

/// Upstream slider track color, `#252527`.
const TRACK: Rgba = Rgba::from_rgb_hex(0x25_25_27);
/// Upstream arrow foreground, `RGBA.fromValues(1, 1, 1, 1)`.
const ARROW_FG: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
const RED: Rgba = Rgba::from_rgb_hex(0xff_00_00);
const GREEN: Rgba = Rgba::from_rgb_hex(0x00_ff_00);
const BLUE: Rgba = Rgba::from_rgb_hex(0x00_00_ff);
const WHITE: Rgba = Rgba::from_rgb_hex(0xff_ff_ff);
const FULL: CellContent = CellContent::Char('█');

/// A vertical 1 x 10 bar at (0, 0) built from `options`, with
/// `scroll_size = 100` set before `viewport_size = 20`.
fn bar(options: ScrollBarOptions) -> ScrollBarRenderable {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(1),
        height: Some(10),
        ..RenderableOptions::default()
    };
    let mut bar = ScrollBarRenderable::new(options.with_renderable(renderable));
    bar.set_scroll_size(100.0);
    bar.set_viewport_size(20.0);
    bar
}

fn vertical() -> ScrollBarOptions {
    ScrollBarOptions::new(SliderOrientation::Vertical)
}

fn draw(bar: &ScrollBarRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(1, 10);
    bar.render(&mut buffer, 0.0);
    buffer
}

fn glyph(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<CellContent, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.content)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn fg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.fg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn bg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.bg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

/// The rows of column 0 in `rows` whose background is not `color`.
fn rows_without_bg(buffer: &OptimizedBuffer, color: Rgba, rows: std::ops::Range<u32>) -> Vec<u32> {
    rows.filter(|&y| buffer.get(0, y).is_none_or(|cell| cell.bg != color))
        .collect()
}

#[test]
fn arrow_options_with_only_a_background_color_both_sides() -> TestResult {
    // :153-160: `foregroundColor: arrowOptions.backgroundColor` comes before
    // the spread, so an unset foreground takes the background color.
    let bar = bar(vertical()
        .with_show_arrows(true)
        .with_arrow_options(ScrollBarArrowOptions::new().with_background_color(RED)));
    let buffer = draw(&bar);
    assert_eq!(glyph(&buffer, 0, 0)?, CellContent::Char('▲'));
    assert_eq!(fg(&buffer, 0, 0)?, RED);
    assert_eq!(bg(&buffer, 0, 0)?, RED);
    assert_eq!(glyph(&buffer, 0, 9)?, CellContent::Char('▼'));
    assert_eq!(fg(&buffer, 0, 9)?, RED);
    assert_eq!(bg(&buffer, 0, 9)?, RED);
    Ok(())
}

#[test]
fn arrow_options_with_both_colors_keep_each() -> TestResult {
    // :153-160: the spread of `arrowOptions` comes last, so a given
    // foreground wins over the background copy.
    let bar = bar(vertical().with_show_arrows(true).with_arrow_options(
        ScrollBarArrowOptions::new()
            .with_foreground_color(GREEN)
            .with_background_color(RED),
    ));
    let buffer = draw(&bar);
    assert_eq!(glyph(&buffer, 0, 0)?, CellContent::Char('▲'));
    assert_eq!(fg(&buffer, 0, 0)?, GREEN);
    assert_eq!(bg(&buffer, 0, 0)?, RED);
    assert_eq!(fg(&buffer, 0, 9)?, GREEN);
    assert_eq!(bg(&buffer, 0, 9)?, RED);
    Ok(())
}

#[test]
fn track_options_color_the_thumb_and_track() -> TestResult {
    // :121-148: the view-port size option replaces `max(1, 0)` at
    // construction, before any size setter runs.
    let fresh = ScrollBarRenderable::new(
        vertical().with_track_options(ScrollBarTrackOptions::new().with_view_port_size(5.0)),
    );
    assert_eq!(fresh.slider().view_port_size(), 5.0);
    let plain = ScrollBarRenderable::new(vertical());
    assert_eq!(plain.slider().view_port_size(), 1.0);

    // The thumb color goes to the slider; the track keeps `#252527`.
    let mut bar =
        bar(vertical()
            .with_track_options(ScrollBarTrackOptions::new().with_foreground_color(WHITE)));
    let buffer = draw(&bar);
    assert_eq!(glyph(&buffer, 0, 0)?, FULL);
    assert_eq!(fg(&buffer, 0, 0)?, WHITE);
    assert_eq!(fg(&buffer, 0, 1)?, WHITE);
    assert_eq!(rows_without_bg(&buffer, TRACK, 0..10), Vec::<u32>::new());

    // :232-235: the setter changes only the given field, the track color.
    bar.set_track_options(ScrollBarTrackOptions::new().with_background_color(BLUE));
    let buffer = draw(&bar);
    assert_eq!(fg(&buffer, 0, 0)?, WHITE);
    assert_eq!(rows_without_bg(&buffer, BLUE, 0..10), Vec::<u32>::new());
    Ok(())
}

#[test]
fn arrow_accessors_change_the_drawn_arrows() -> TestResult {
    let mut bar = bar(vertical().with_show_arrows(true));
    bar.start_arrow_mut().set_direction(ArrowDirection::Right);
    bar.end_arrow_mut().set_foreground_color(GREEN);
    let buffer = draw(&bar);
    assert_eq!(glyph(&buffer, 0, 0)?, CellContent::Char('▶'));
    assert_eq!(fg(&buffer, 0, 0)?, ARROW_FG);
    assert_eq!(glyph(&buffer, 0, 9)?, CellContent::Char('▼'));
    assert_eq!(fg(&buffer, 0, 9)?, GREEN);
    // The slider keeps rows 1-8 between the arrows: thumb at row 1.
    assert_eq!(glyph(&buffer, 0, 1)?, FULL);
    Ok(())
}

#[test]
fn set_arrow_options_with_only_a_background_keeps_the_foreground() -> TestResult {
    // :226-230: `Object.assign` changes only the given fields; the
    // constructor's foreground-from-background rule does not apply.
    let mut bar = bar(vertical().with_show_arrows(true));
    bar.set_arrow_options(ScrollBarArrowOptions::new().with_background_color(BLUE));
    let buffer = draw(&bar);
    assert_eq!(glyph(&buffer, 0, 0)?, CellContent::Char('▲'));
    assert_eq!(fg(&buffer, 0, 0)?, ARROW_FG);
    assert_eq!(bg(&buffer, 0, 0)?, BLUE);
    assert_eq!(fg(&buffer, 0, 9)?, ARROW_FG);
    assert_eq!(bg(&buffer, 0, 9)?, BLUE);
    Ok(())
}
