//! The text and textarea renderables report the row layout they draw
//!, as upstream's `lineInfo`, `lineCount`,
//! `virtualLineCount`, `scrollY` and `getLineSources`.
//!
//! Each test sets the width the way a caller does, draws the node once into a
//! buffer when the node learns its width at draw time, and reads the layout
//! through `LineInfoProvider`.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{
    Renderable, RenderableOptions, TextOptions, TextRenderable, TextareaOptions, TextareaRenderable,
};
use cellblit::text::{LineInfoProvider, StyledText, WrapMode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// One line of 25 letters, which wraps to three rows at 10 cells by
/// character, then a one-letter line.
const LONG: &str = "abcdefghijklmnopqrstuvwxy\nz";

/// Ten one-letter lines.
const TEN: &str = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj";

fn sized(width: Option<u32>, height: Option<u32>) -> RenderableOptions {
    RenderableOptions {
        width,
        height,
        ..RenderableOptions::default()
    }
}

fn text_node(
    content: &str,
    mode: WrapMode,
    width: Option<u32>,
    height: Option<u32>,
) -> TextRenderable {
    TextRenderable::with_options(
        "text",
        TextOptions {
            content: StyledText::from(content),
            wrap_mode: mode,
            renderable: sized(width, height),
            ..TextOptions::default()
        },
    )
}

fn textarea_node(content: &str, mode: WrapMode, width: u32, height: u32) -> TextareaRenderable {
    let mut node = TextareaRenderable::new(
        "area",
        sized(Some(width), Some(height)),
        TextareaOptions {
            wrap_mode: mode,
            ..TextareaOptions::default()
        },
    );
    node.set_text(content);
    node
}

fn draw(node: &dyn Renderable, width: u32, height: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
    node.render(&mut buffer, 0.0);
    buffer
}

/// The character drawn in the top-left cell.
fn top_left(buffer: &OptimizedBuffer) -> Option<char> {
    match buffer.get(0, 0).map(|cell| cell.content) {
        Some(CellContent::Char(ch)) => Some(ch),
        _ => None,
    }
}

/// The letter of line `line` of [`TEN`].
fn ten_line(line: usize) -> Option<char> {
    TEN.lines().nth(line).and_then(|text| text.chars().next())
}

#[test]
fn text_counts_each_source_line_as_one_row_when_nothing_wraps() -> TestResult {
    let node = text_node("one\ntwo\nthree", WrapMode::Word, Some(20), Some(5));
    draw(&node, 20, 5);
    let info = node.line_column_info();
    assert_eq!(LineInfoProvider::line_count(&node), 3);
    assert_eq!(node.virtual_line_count(), 3);
    assert_eq!(info.line_sources, vec![0, 1, 2]);
    let last = info.line_width_cols.last().ok_or("no rows")?;
    assert_eq!(*last, 5, "the row of `three` is five columns wide");
    Ok(())
}

#[test]
fn text_reports_wrapped_rows_at_the_width_it_was_drawn_at() -> TestResult {
    // No width is set, so the node learns its width from the frame.
    let node = text_node(LONG, WrapMode::Char, None, None);
    draw(&node, 10, 8);
    let info = node.line_column_info();
    assert_eq!(LineInfoProvider::line_count(&node), 2);
    assert_eq!(node.virtual_line_count(), 4);
    assert_eq!(
        LineInfoProvider::line_sources(&node, 0, 10),
        vec![0, 0, 0, 1]
    );
    assert_eq!(info.line_wraps, vec![0, 1, 2, 0]);
    let first = info.line_width_cols.first().ok_or("no rows")?;
    assert_eq!(*first, 10, "a wrapped row fills the drawn width");
    Ok(())
}

#[test]
fn text_reports_its_own_scroll_offset() -> TestResult {
    let mut node = text_node(TEN, WrapMode::Word, Some(5), Some(3));
    node.set_scroll_y(4);
    let buffer = draw(&node, 5, 3);
    let top = LineInfoProvider::scroll_y(&node);
    assert_eq!(top, 4);
    let drawn = top_left(&buffer).ok_or("nothing drawn at the top")?;
    assert_eq!(
        Some(drawn),
        ten_line(top),
        "the top row shows line scroll_y"
    );
    assert_eq!(u32::try_from(top)?, node.scroll_y());
    assert_eq!(LineInfoProvider::line_sources(&node, top, 3), vec![4, 5, 6]);
    Ok(())
}

#[test]
fn text_gives_no_sources_past_its_last_row() -> TestResult {
    let node = text_node("one\ntwo\nthree", WrapMode::Word, Some(20), Some(5));
    draw(&node, 20, 5);
    let rows = node.virtual_line_count();
    assert_eq!(rows, 3);
    assert_eq!(
        LineInfoProvider::line_sources(&node, rows, 5),
        [] as [usize; 0]
    );
    assert_eq!(
        LineInfoProvider::line_sources(&node, 100, 1),
        [] as [usize; 0]
    );
    assert_eq!(LineInfoProvider::line_sources(&node, rows - 1, 5), vec![2]);
    let info = node.line_column_info();
    let last = info.line_sources.get(rows - 1).ok_or("no last row")?;
    assert_eq!(*last, 2);
    Ok(())
}

#[test]
fn textarea_counts_each_source_line_as_one_row_when_nothing_wraps() -> TestResult {
    let node = textarea_node("one\ntwo\nthree", WrapMode::Word, 20, 5);
    draw(&node, 20, 5);
    let info = node.line_column_info();
    assert_eq!(LineInfoProvider::line_count(&node), 3);
    assert_eq!(node.virtual_line_count(), 3);
    assert_eq!(info.line_sources, vec![0, 1, 2]);
    let last = info.line_width_cols.last().ok_or("no rows")?;
    assert_eq!(*last, 5, "the row of `three` is five columns wide");
    Ok(())
}

#[test]
fn textarea_reports_wrapped_rows_at_the_width_it_was_drawn_at() -> TestResult {
    let node = textarea_node(LONG, WrapMode::Char, 10, 8);
    draw(&node, 10, 8);
    let info = node.line_column_info();
    assert_eq!(LineInfoProvider::line_count(&node), 2);
    assert_eq!(node.virtual_line_count(), 4);
    assert_eq!(
        LineInfoProvider::line_sources(&node, 0, 10),
        vec![0, 0, 0, 1]
    );
    assert_eq!(info.line_wraps, vec![0, 1, 2, 0]);
    let first = info.line_width_cols.first().ok_or("no rows")?;
    assert_eq!(*first, 10, "a wrapped row fills the drawn width");
    Ok(())
}

#[test]
fn textarea_reports_the_scroll_that_follows_its_cursor() -> TestResult {
    let mut node = textarea_node(TEN, WrapMode::Word, 5, 3);
    node.set_cursor_offset(TEN.len());
    let buffer = draw(&node, 5, 3);
    let top = LineInfoProvider::scroll_y(&node);
    assert!(top > 0, "the cursor on the last line scrolls the text down");
    assert_eq!(u32::try_from(top)?, node.scroll().1);
    let drawn = top_left(&buffer).ok_or("nothing drawn at the top")?;
    assert_eq!(
        Some(drawn),
        ten_line(top),
        "the top row shows line scroll_y"
    );
    let sources = LineInfoProvider::line_sources(&node, top, 3);
    assert_eq!(sources.first(), Some(&top));
    Ok(())
}

#[test]
fn textarea_gives_no_sources_past_its_last_row() -> TestResult {
    let node = textarea_node("one\ntwo\nthree", WrapMode::Word, 20, 5);
    draw(&node, 20, 5);
    let rows = node.virtual_line_count();
    assert_eq!(rows, 3);
    assert_eq!(
        LineInfoProvider::line_sources(&node, rows, 5),
        [] as [usize; 0]
    );
    assert_eq!(
        LineInfoProvider::line_sources(&node, 100, 1),
        [] as [usize; 0]
    );
    assert_eq!(LineInfoProvider::line_sources(&node, rows - 1, 5), vec![2]);
    let info = node.line_column_info();
    let last = info.line_sources.get(rows - 1).ok_or("no last row")?;
    assert_eq!(*last, 2);
    Ok(())
}
