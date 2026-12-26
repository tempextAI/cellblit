//! Behaviour tests for `ScrollBarRenderable` layout and drawing
//!. Every expected cell is traced by hand from
//! upstream `Slider.ts:228-341` (thumb size, start, and glyphs) and
//! `ScrollBar.ts:103-180` (parts and their order), as ported at
//! `slider.rs:408-432`. Approved by the operator on 2026-10-21.
//!
//! Thumb rules used below, in half cells, for track length `T` cells:
//! size `max(1, min(floor(2T * vp / (range + vp)), 2T))` with
//! `vp = max(1, view_port_size)`; start `round(value / range * (2T - size))`;
//! a cell is `█` when the thumb covers both halves, otherwise the half glyph
//! for the covered side.

use std::error::Error;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    Renderable, RenderableOptions, ScrollBarOptions, ScrollBarRenderable, SliderOrientation,
};

type TestResult = Result<(), Box<dyn Error>>;

/// Upstream slider track color, `#252527`.
const TRACK: Rgba = Rgba::from_rgb_hex(0x25_25_27);
/// Upstream slider thumb color, `#9a9ea3`.
const THUMB: Rgba = Rgba::from_rgb_hex(0x9a_9e_a3);
/// Upstream arrow foreground, `RGBA.fromValues(1, 1, 1, 1)`.
const ARROW_FG: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);
const FULL: CellContent = CellContent::Char('█');

/// A bar at (0, 0) of `width` x `height` running `orientation`, with
/// `scroll_size = 100` set before `viewport_size = 20`.
fn bar(
    orientation: SliderOrientation,
    width: u32,
    height: u32,
    arrows: bool,
) -> ScrollBarRenderable {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(width),
        height: Some(height),
        ..RenderableOptions::default()
    };
    let mut bar = ScrollBarRenderable::new(
        ScrollBarOptions::new(orientation)
            .with_renderable(renderable)
            .with_show_arrows(arrows),
    );
    bar.set_scroll_size(100.0);
    bar.set_viewport_size(20.0);
    bar
}

fn draw(bar: &ScrollBarRenderable, width: u32, height: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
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

/// The rows of column `x` in `rows` that hold track fill: track background
/// and no thumb glyph. Returns the rows that do not.
fn not_track(buffer: &OptimizedBuffer, x: u32, rows: std::ops::Range<u32>) -> Vec<u32> {
    rows.filter(|&y| {
        let Some(cell) = buffer.get(x, y) else {
            return true;
        };
        cell.bg != TRACK || is_thumb_glyph(cell.content)
    })
    .collect()
}

const fn is_thumb_glyph(content: CellContent) -> bool {
    matches!(content, CellContent::Char('█' | '▀' | '▄' | '▌' | '▐'))
}

#[test]
fn standard_bar_thumb_follows_the_position() -> TestResult {
    // Track 10 cells = 20 half cells; range 80, view port 20: size
    // floor(20 * 20 / 100) = 4. Start at 0: 0, so rows 0-1. At 40:
    // round(0.5 * 16) = 8, rows 4-5. At 80: round(1 * 16) = 16, rows 8-9.
    let mut bar = bar(SliderOrientation::Vertical, 1, 10, false);
    let at_0 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_0, 0, 0)?, FULL);
    assert_eq!(glyph(&at_0, 0, 1)?, FULL);
    assert_eq!(fg(&at_0, 0, 0)?, THUMB);
    assert_eq!(not_track(&at_0, 0, 2..10), Vec::<u32>::new());

    bar.set_scroll_position(40.0);
    let at_40 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_40, 0, 4)?, FULL);
    assert_eq!(glyph(&at_40, 0, 5)?, FULL);
    assert_eq!(not_track(&at_40, 0, 0..4), Vec::<u32>::new());
    assert_eq!(not_track(&at_40, 0, 6..10), Vec::<u32>::new());

    bar.set_scroll_position(80.0);
    let at_80 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_80, 0, 8)?, FULL);
    assert_eq!(glyph(&at_80, 0, 9)?, FULL);
    assert_eq!(not_track(&at_80, 0, 0..8), Vec::<u32>::new());
    Ok(())
}

#[test]
fn viewport_before_scroll_size_gives_a_one_half_cell_thumb() -> TestResult {
    // The view port is clamped against range 0 first: max(0.01, min(20, 0))
    // = 0.01. Then range 80, view port max(1, 0.01) = 1: size
    // max(1, floor(20 * 1 / 81)) = 1. At 0: half cell 0, row 0 top half
    // `▀`. At 80: start round(1 * 19) = 19, row 9 bottom half `▄`.
    let renderable = RenderableOptions {
        width: Some(1),
        height: Some(10),
        ..RenderableOptions::default()
    };
    let mut bar = ScrollBarRenderable::new(
        ScrollBarOptions::new(SliderOrientation::Vertical).with_renderable(renderable),
    );
    bar.set_viewport_size(20.0);
    bar.set_scroll_size(100.0);
    let at_0 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_0, 0, 0)?, CellContent::Char('▀'));
    assert_eq!(bg(&at_0, 0, 0)?, TRACK);
    assert_eq!(not_track(&at_0, 0, 1..10), Vec::<u32>::new());

    bar.set_scroll_position(80.0);
    let at_80 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_80, 0, 9)?, CellContent::Char('▄'));
    assert_eq!(not_track(&at_80, 0, 0..9), Vec::<u32>::new());
    Ok(())
}

#[test]
fn vertical_arrows_take_the_end_rows() -> TestResult {
    // Arrows at rows 0 and 9; slider rows 1-8, track 16 half cells, size
    // floor(16 * 20 / 100) = 3. At 0: half cells 0-3, so slider row 0 `█`
    // and slider row 1 top half `▀`. At 80: start round(1 * 13) = 13, half
    // cells 13-16, so slider row 6 bottom half `▄` and slider row 7 `█`.
    let mut bar = bar(SliderOrientation::Vertical, 1, 10, false);
    bar.set_show_arrows(true);
    let at_0 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_0, 0, 0)?, CellContent::Char('▲'));
    assert_eq!(fg(&at_0, 0, 0)?, ARROW_FG);
    assert_eq!(glyph(&at_0, 0, 9)?, CellContent::Char('▼'));
    assert_eq!(glyph(&at_0, 0, 1)?, FULL);
    assert_eq!(glyph(&at_0, 0, 2)?, CellContent::Char('▀'));
    assert_eq!(not_track(&at_0, 0, 3..9), Vec::<u32>::new());

    bar.set_scroll_position(80.0);
    let at_80 = draw(&bar, 1, 10);
    assert_eq!(glyph(&at_80, 0, 7)?, CellContent::Char('▄'));
    assert_eq!(glyph(&at_80, 0, 8)?, FULL);
    assert_eq!(glyph(&at_80, 0, 0)?, CellContent::Char('▲'));
    assert_eq!(glyph(&at_80, 0, 9)?, CellContent::Char('▼'));
    assert_eq!(not_track(&at_80, 0, 1..7), Vec::<u32>::new());
    Ok(())
}

#[test]
fn horizontal_arrows_take_the_end_columns() -> TestResult {
    // Arrows at columns 0 and 9; slider columns 1-8, track 16 half cells,
    // size 3. At 0: slider column 0 `█`, slider column 1 left half `▌`. At
    // 80: start 13, slider column 6 right half `▐`, slider column 7 `█`.
    let mut bar = bar(SliderOrientation::Horizontal, 10, 1, true);
    let at_0 = draw(&bar, 10, 1);
    assert_eq!(glyph(&at_0, 0, 0)?, CellContent::Char('◀'));
    assert_eq!(glyph(&at_0, 9, 0)?, CellContent::Char('▶'));
    assert_eq!(glyph(&at_0, 1, 0)?, FULL);
    assert_eq!(glyph(&at_0, 2, 0)?, CellContent::Char('▌'));
    assert_eq!(bg(&at_0, 3, 0)?, TRACK);

    bar.set_scroll_position(80.0);
    let at_80 = draw(&bar, 10, 1);
    assert_eq!(glyph(&at_80, 7, 0)?, CellContent::Char('▐'));
    assert_eq!(glyph(&at_80, 8, 0)?, FULL);
    assert_eq!(glyph(&at_80, 0, 0)?, CellContent::Char('◀'));
    assert_eq!(glyph(&at_80, 9, 0)?, CellContent::Char('▶'));
    assert_eq!(bg(&at_80, 6, 0)?, TRACK);
    Ok(())
}

#[test]
fn wide_vertical_bar_draws_a_two_column_slider_at_the_right() -> TestResult {
    // Slider width max(1, min(2, 3)) = 2 at column 0 + 3 - 2 = 1. At 0 the
    // thumb covers rows 0-1 in columns 1 and 2.
    let bar = bar(SliderOrientation::Vertical, 3, 10, false);
    let buffer = draw(&bar, 4, 10);
    let fresh = OptimizedBuffer::new(4, 10);
    for x in [1, 2] {
        assert_eq!(glyph(&buffer, x, 0)?, FULL);
        assert_eq!(glyph(&buffer, x, 1)?, FULL);
        assert_eq!(not_track(&buffer, x, 2..10), Vec::<u32>::new());
    }
    let changed: Vec<(u32, u32)> = [0, 3]
        .into_iter()
        .flat_map(|x| (0..10).map(move |y| (x, y)))
        .filter(|&(x, y)| buffer.get(x, y) != fresh.get(x, y))
        .collect();
    assert!(changed.is_empty(), "columns 0 and 3 changed: {changed:?}");
    Ok(())
}

#[test]
fn slider_follows_a_new_height_without_a_lifecycle_pass() -> TestResult {
    // Height 10 at 80: track 20 half cells, size 4, start 16, rows 8-9.
    // After `set_height(Some(5))`: track 10 half cells, range 80, view port
    // 20, size floor(10 * 20 / 100) = 2 (`Slider.ts:314-328`); start
    // round((80 / 80) * (10 - 2)) = 8 (`Slider.ts:330-341`); half cells
    // 8-10, so row 4 is `█` (coverage 2) and rows 0-3 are track. Rows 5-9
    // are outside the bar and stay as a fresh buffer has them.
    let mut bar = bar(SliderOrientation::Vertical, 1, 10, false);
    bar.set_scroll_position(80.0);
    let before = draw(&bar, 1, 10);
    assert_eq!(glyph(&before, 0, 8)?, FULL);
    assert_eq!(glyph(&before, 0, 9)?, FULL);

    bar.set_height(Some(5));
    assert_eq!(bar.slider().state.height, Some(5));
    let after = draw(&bar, 1, 10);
    let fresh = OptimizedBuffer::new(1, 10);
    assert_eq!(glyph(&after, 0, 4)?, FULL);
    assert_eq!(fg(&after, 0, 4)?, THUMB);
    assert_eq!(not_track(&after, 0, 0..4), Vec::<u32>::new());
    let changed: Vec<u32> = (5..10)
        .filter(|&y| after.get(0, y) != fresh.get(0, y))
        .collect();
    assert!(
        changed.is_empty(),
        "rows below the bar changed: {changed:?}"
    );
    Ok(())
}

/// Lead test: a bar resized while hidden gets no resize notice, so showing
/// it again must lay its parts out again. Expected: the same cells as a bar
/// built at the new height, here a 2-half-cell thumb at row 0 and nothing
/// below row 4.
#[test]
fn a_bar_resized_while_hidden_draws_at_the_new_size_when_shown() -> TestResult {
    let mut resized = bar(SliderOrientation::Vertical, 1, 10, false);
    resized.set_visible(false);
    resized.set_height(Some(5));
    resized.set_visible(true);
    assert!(resized.visible(), "the manual flag shows the bar again");

    let reference = bar(SliderOrientation::Vertical, 1, 5, false);
    let got = draw(&resized, 1, 10);
    let want = draw(&reference, 1, 10);
    assert_eq!(got.get(0, 0).ok_or("no cell at row 0")?.content, FULL);
    for row in 0..10 {
        assert_eq!(got.get(0, row), want.get(0, row), "row {row}");
    }
    Ok(())
}
