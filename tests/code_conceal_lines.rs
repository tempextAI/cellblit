//! Behaviour tests for the rendered-line to source-line map of concealed
//! lines in [`CodeRenderable`].
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`, `getMergedConcealLineRanges` and
//! `getConcealLinesSourceMap`) builds a map from each rendered line to its
//! source line when a highlight with `concealLines` and an empty conceal text
//! drops a line. Overlapping ranges merge first. `lineInfo` and
//! `getLineSources` remap their row sources through the map, and an
//! `onChunks` callback drops it. These tests check those rules through the
//! public Rust API against fixed expected rows and vectors.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::renderer::Rect;
use cellblit::retained::{
    CodeOptions, CodeRenderable, HighlightMeta, Renderable, RenderableOptions, SimpleHighlight,
    TextBufferRenderable,
};
use cellblit::text::{DiffMark, LineInfoProvider, StyledText, TextChunk, WrapMode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Four source lines; line 1 is the byte range `2..3`.
const FOUR_LINES: &str = "a\nb\nc\nd";

const WIDTH: u32 = 10;
const HEIGHT: u32 = 5;

fn code(content: &str) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            filetype: Some("rust".to_owned()),
            show_line_numbers: true,
            renderable: RenderableOptions {
                width: Some(WIDTH),
                height: Some(HEIGHT),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

/// A highlight that hides its range and the newline after it.
fn conceal_lines(start: usize, end: usize, conceal: &str) -> SimpleHighlight {
    SimpleHighlight {
        start,
        end,
        group: "conceal".to_owned(),
        meta: Some(HighlightMeta {
            conceal: Some(conceal.to_owned()),
            conceal_lines: Some(String::new()),
            ..HighlightMeta::default()
        }),
    }
}

fn set_highlights(code: &mut CodeRenderable, highlights: Vec<SimpleHighlight>) {
    code.set_on_highlight(Some(Box::new(move |_highlights, _context| {
        Some(highlights.clone())
    })));
}

/// The text of row `y`, one character per cell, with trailing blanks cut.
fn row_text(buffer: &OptimizedBuffer, y: u32) -> Result<String, String> {
    let mut row = String::new();
    for x in 0..buffer.width() {
        let cell = buffer
            .get(x, y)
            .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
        match cell.content {
            CellContent::Char(ch) => row.push(ch),
            _ => row.push(' '),
        }
    }
    Ok(row.trim_end().to_owned())
}

fn draw(code: &CodeRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(WIDTH, HEIGHT);
    code.render(&mut buffer, 0.0);
    buffer
}

/// Height of the short viewport the scroll tests use: two rows.
const SHORT: u32 = 2;

/// Draw `code` into a viewport `WIDTH` wide and `SHORT` rows high.
fn draw_short(code: &CodeRenderable) -> OptimizedBuffer {
    code.set_viewport(Rect::new(0, 0, WIDTH, SHORT));
    let mut buffer = OptimizedBuffer::new(WIDTH, SHORT);
    code.render(&mut buffer, 0.0);
    buffer
}

fn gutter_bg(buffer: &OptimizedBuffer, y: u32) -> Result<Rgba, String> {
    buffer
        .get(0, y)
        .map(|cell| cell.bg)
        .ok_or_else(|| format!("no cell at (0, {y})"))
}

#[test]
fn a_concealed_line_keeps_the_source_numbers_of_the_rows_below() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    let buffer = draw(&block);
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 3 c");
    assert_eq!(row_text(&buffer, 2)?, " 4 d");
    assert_eq!(row_text(&buffer, 3)?, "");
    assert_eq!(block.line_sources(0, 3), vec![0, 2, 3]);
    assert_eq!(block.line_info().line_sources, vec![0, 2, 3]);
    Ok(())
}

#[test]
fn a_diff_mark_tints_the_row_drawn_for_its_source_line() -> TestResult {
    let mut block = code(FOUR_LINES);
    block.set_mark(2, DiffMark::Added);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    let buffer = draw(&block);
    let tint = Rgba::from_rgb_u8(0x1A, 0x4D, 0x1A);
    assert_eq!(gutter_bg(&buffer, 1)?, tint);
    assert_ne!(gutter_bg(&buffer, 0)?, tint);
    assert_ne!(gutter_bg(&buffer, 2)?, tint);
    assert_eq!(row_text(&buffer, 1)?, " 3 +c");
    Ok(())
}

#[test]
fn turning_conceal_off_brings_back_every_row() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    assert_eq!(block.line_sources(0, 4), vec![0, 2, 3]);

    block.set_conceal(false);
    // The flag takes effect at the next pass; setting the chunk callback
    // starts one.
    block.set_on_chunks(None);
    let buffer = draw(&block);
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 2 b");
    assert_eq!(row_text(&buffer, 2)?, " 3 c");
    assert_eq!(row_text(&buffer, 3)?, " 4 d");
    assert_eq!(block.line_sources(0, 4), vec![0, 1, 2, 3]);
    assert_eq!(block.line_info().line_sources, vec![0, 1, 2, 3]);
    Ok(())
}

#[test]
fn a_chunk_callback_drops_the_map() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    assert_eq!(block.line_sources(0, 4), vec![0, 2, 3]);

    block.set_on_chunks(Some(Box::new(|_chunks, _context| None)));
    let buffer = draw(&block);
    // The chunks still drop line 1, but the rows keep the view's numbers.
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 2 c");
    assert_eq!(block.line_sources(0, 4), vec![0, 1, 2, 3]);
    assert_eq!(block.line_info().line_sources, vec![0, 1, 2, 3]);
    Ok(())
}

#[test]
fn overlapping_conceal_ranges_merge_before_the_map_is_built() -> TestResult {
    // Line 1 is "bb" at bytes 2..4. Neither range alone covers it with its
    // newline at byte 4; merged, `2..4` does.
    let mut block = code("a\nbb\nc");
    set_highlights(
        &mut block,
        vec![conceal_lines(2, 3, ""), conceal_lines(2, 4, "")],
    );
    let buffer = draw(&block);
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 3 c");
    assert_eq!(block.line_sources(0, 3), vec![0, 2]);
    assert_eq!(block.line_info().line_sources, vec![0, 2]);
    Ok(())
}

#[test]
fn a_non_empty_conceal_text_builds_no_map() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "x")]);
    let buffer = draw(&block);
    // The replacement joins line 2, and the rows keep the view's numbers.
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 2 xc");
    assert_eq!(block.line_sources(0, 4), vec![0, 1, 2, 3]);
    assert_eq!(block.line_info().line_sources, vec![0, 1, 2, 3]);
    Ok(())
}

#[test]
fn a_streaming_preview_after_a_concealed_pass_numbers_its_own_rows() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    assert_eq!(block.line_sources(0, 4), vec![0, 2, 3]);

    // The preview is new text: the map built for the concealed pass must not
    // renumber its rows.
    let styled = StyledText::new(vec![TextChunk {
        text: "x\ny\nz".to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: None,
    }]);
    block.update_streaming_preview("x\ny\nz", styled);
    let buffer = draw(&block);
    assert_eq!(row_text(&buffer, 0)?, " 1 x");
    assert_eq!(row_text(&buffer, 1)?, " 2 y");
    assert_eq!(row_text(&buffer, 2)?, " 3 z");
    assert_eq!(block.line_sources(0, 3), vec![0, 1, 2]);
    Ok(())
}

#[test]
fn the_scroll_range_follows_the_drawn_rows() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    draw_short(&block);
    // Three drawn rows in a two-row viewport scroll by one row, not two.
    assert_eq!(TextBufferRenderable::max_scroll_y(&block), 1);
    assert_eq!(TextBufferRenderable::scroll_height(&block), 3);
    assert_eq!(TextBufferRenderable::virtual_line_count(&block), 3);
    assert_eq!(block.measure(WIDTH), 3);
    Ok(())
}

#[test]
fn scrolling_to_the_end_stops_at_the_last_drawn_row() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    draw_short(&block);
    TextBufferRenderable::set_scroll_y(&mut block, 10);
    let buffer = draw_short(&block);
    assert_eq!(TextBufferRenderable::scroll_y(&block), 1);
    assert_eq!(row_text(&buffer, 0)?, " 3 c");
    assert_eq!(row_text(&buffer, 1)?, " 4 d");
    assert_eq!(block.line_sources(1, 2), vec![2, 3]);
    Ok(())
}

#[test]
fn the_line_info_counts_agree_with_the_drawn_rows() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    draw_short(&block);
    assert_eq!(block.line_info().line_sources.len(), 3);
    assert_eq!(LineInfoProvider::line_count(&block), 3);
    assert_eq!(LineInfoProvider::virtual_line_count(&block), 3);
    assert_eq!(TextBufferRenderable::line_count(&block), 3);
    // The source still has four lines.
    assert_eq!(block.line_count(), 4);
    Ok(())
}

#[test]
fn turning_conceal_off_brings_back_the_four_row_counts() -> TestResult {
    let mut block = code(FOUR_LINES);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    draw_short(&block);
    assert_eq!(TextBufferRenderable::max_scroll_y(&block), 1);

    block.set_conceal(false);
    block.set_on_chunks(None);
    let buffer = draw_short(&block);
    assert_eq!(TextBufferRenderable::max_scroll_y(&block), 2);
    assert_eq!(TextBufferRenderable::scroll_height(&block), 4);
    assert_eq!(TextBufferRenderable::virtual_line_count(&block), 4);
    assert_eq!(block.measure(WIDTH), 4);
    assert_eq!(LineInfoProvider::line_count(&block), 4);
    assert_eq!(LineInfoProvider::virtual_line_count(&block), 4);
    assert_eq!(row_text(&buffer, 1)?, " 2 b");
    Ok(())
}

/// Four source lines; line 1 is the byte range `2..3` and line 2 is ten
/// characters, wider than the seven content columns beside a three-column
/// gutter.
const WRAPPING: &str = "a\nb\ncdefghijkl\nd";

/// Draw `code` into a viewport `WIDTH` wide and `HEIGHT` rows high.
fn draw_tall(code: &CodeRenderable) -> OptimizedBuffer {
    code.set_viewport(Rect::new(0, 0, WIDTH, HEIGHT));
    let mut buffer = OptimizedBuffer::new(WIDTH, HEIGHT);
    code.render(&mut buffer, 0.0);
    buffer
}

#[test]
fn a_concealed_line_draws_no_wrapped_row() -> TestResult {
    let mut block = code(WRAPPING);
    block.set_wrap_mode(WrapMode::Char);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    let buffer = draw_tall(&block);
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 3 cdefghi");
    assert_eq!(row_text(&buffer, 2)?, "   jkl");
    assert_eq!(row_text(&buffer, 3)?, " 4 d");
    assert_eq!(row_text(&buffer, 4)?, "");
    assert_eq!(block.line_sources(0, 5), vec![0, 2, 2, 3]);
    assert_eq!(block.line_info().line_wraps, vec![0, 0, 1, 0]);
    assert_eq!(TextBufferRenderable::virtual_line_count(&block), 4);
    assert_eq!(LineInfoProvider::line_count(&block), 3);

    draw_short(&block);
    // Four wrapped rows in a two-row viewport scroll by two rows.
    assert_eq!(TextBufferRenderable::max_scroll_y(&block), 2);
    assert_eq!(TextBufferRenderable::scroll_height(&block), 4);
    assert_eq!(block.measure(WIDTH), 4);
    Ok(())
}

#[test]
fn turning_conceal_off_brings_back_the_wrapped_rows_of_every_line() -> TestResult {
    let mut block = code(WRAPPING);
    block.set_wrap_mode(WrapMode::Char);
    set_highlights(&mut block, vec![conceal_lines(2, 3, "")]);
    draw_tall(&block);
    assert_eq!(block.line_sources(0, 5), vec![0, 2, 2, 3]);

    block.set_conceal(false);
    block.set_on_chunks(None);
    let buffer = draw_tall(&block);
    assert_eq!(row_text(&buffer, 0)?, " 1 a");
    assert_eq!(row_text(&buffer, 1)?, " 2 b");
    assert_eq!(row_text(&buffer, 2)?, " 3 cdefghi");
    assert_eq!(row_text(&buffer, 3)?, "   jkl");
    assert_eq!(row_text(&buffer, 4)?, " 4 d");
    assert_eq!(block.line_sources(0, 5), vec![0, 1, 2, 2, 3]);
    assert_eq!(block.line_info().line_wraps, vec![0, 0, 0, 1, 0]);

    draw_short(&block);
    assert_eq!(TextBufferRenderable::max_scroll_y(&block), 3);
    assert_eq!(TextBufferRenderable::scroll_height(&block), 5);
    Ok(())
}
