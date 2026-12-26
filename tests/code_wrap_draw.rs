//! Behaviour tests for drawing and scrolling wrapped rows in `CodeView`.
//!
//! Upstream `CodeRenderable` extends `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts` of `anomalyco/opentui`): when
//! the wrap mode is not `"none"`, each wrapped part of a line is its own row
//! and the scroll offset counts those rows. The line-number gutter
//! (`src/renderables/LineNumberRenderable.ts`) draws a continuation row with
//! its background and the line colour, but with no sign and no number. These
//! tests read drawn rows as literal strings and cells as literal colours.

use cellblit::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::renderer::Rect;
use cellblit::text::{CodeView, DiffMark, TextChunk, WrapMode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Ten cells, no spaces.
const LONG: &str = "abcdefghij";

fn draw(view: &CodeView) -> OptimizedBuffer {
    let viewport = view.viewport();
    let mut buffer = OptimizedBuffer::new(viewport.width, viewport.height);
    view.render(&mut buffer);
    buffer
}

fn row_text(buffer: &OptimizedBuffer, y: u32, width: u32) -> Result<String, String> {
    let mut text = String::new();
    for x in 0..width {
        let cell = buffer
            .get(x, y)
            .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
        match cell.content {
            CellContent::Char(ch) => text.push(ch),
            _ => text.push(' '),
        }
    }
    Ok(text)
}

fn cell_bg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.bg)
        .ok_or_else(|| format!("no cell at ({x}, {y})"))
}

fn cell_fg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.fg)
        .ok_or_else(|| format!("no cell at ({x}, {y})"))
}

fn wrapped(content: &str, width: u32, height: u32) -> CodeView {
    let mut view = CodeView::new(content, Rect::new(0, 0, width, height));
    view.set_wrap_mode(WrapMode::Char);
    view
}

#[test]
fn a_long_line_wraps_onto_rows_with_a_blank_continuation_gutter() -> TestResult {
    // Gutter: three columns (" 1 "); content: seven columns.
    let view = wrapped(&format!("{LONG}\nxy"), 10, 4);
    let buffer = draw(&view);
    assert_eq!(row_text(&buffer, 0, 10)?, " 1 abcdefg");
    assert_eq!(row_text(&buffer, 1, 10)?, "   hij    ");
    assert_eq!(row_text(&buffer, 2, 10)?, " 2 xy     ");
    assert_eq!(row_text(&buffer, 3, 10)?, "          ");
    Ok(())
}

#[test]
fn a_diff_mark_tints_every_row_of_its_wrapped_line() -> TestResult {
    let mut view = wrapped(&format!("{LONG}\nxy"), 10, 4);
    view.set_mark(0, DiffMark::Added);
    let buffer = draw(&view);
    // Gutter: four columns (" 1 +"); content: six columns.
    assert_eq!(row_text(&buffer, 0, 10)?, " 1 +abcdef");
    assert_eq!(row_text(&buffer, 1, 10)?, "    ghij  ");
    assert_eq!(row_text(&buffer, 2, 10)?, " 2  xy    ");
    let gutter_tint = Rgba::from_rgb_u8(0x1A, 0x4D, 0x1A);
    assert_eq!(cell_bg(&buffer, 0, 0)?, gutter_tint);
    assert_eq!(cell_bg(&buffer, 0, 1)?, gutter_tint);
    assert_ne!(cell_bg(&buffer, 0, 2)?, gutter_tint);
    // The content side of the tint is darkened by a fifth on every row.
    let content_tint = Rgba::new(
        gutter_tint.r * 0.8,
        gutter_tint.g * 0.8,
        gutter_tint.b * 0.8,
        gutter_tint.a,
    );
    assert_eq!(cell_bg(&buffer, 9, 0)?, content_tint);
    assert_eq!(cell_bg(&buffer, 9, 1)?, content_tint);
    Ok(())
}

#[test]
fn scrolling_counts_visual_rows_while_wrapping() -> TestResult {
    let mut view = wrapped(&format!("{LONG}\nxy"), 10, 2);
    assert_eq!(view.max_scroll_offset(), 1);
    assert_eq!(view.visible_range(), (0, 2));
    view.scroll_by(1);
    assert_eq!(view.scroll_offset(), 1);
    assert_eq!(view.visible_range(), (1, 3));
    let buffer = draw(&view);
    assert_eq!(row_text(&buffer, 0, 10)?, "   hij    ");
    assert_eq!(row_text(&buffer, 1, 10)?, " 2 xy     ");
    view.set_wrap_mode(WrapMode::None);
    assert_eq!(view.max_scroll_offset(), 0);
    assert_eq!(view.scroll_offset(), 0);
    Ok(())
}

#[test]
fn styled_chunks_keep_their_colours_on_the_continuation_row() -> TestResult {
    let red = Rgba::from_rgb_u8(0xFF, 0x00, 0x00);
    let green = Rgba::from_rgb_u8(0x00, 0xFF, 0x00);
    let chunk = |text: &str, fg: Rgba| TextChunk {
        text: text.to_owned(),
        fg: Some(fg),
        bg: None,
        attributes: None,
        link: None,
    };
    let view = wrapped(&format!("{LONG}\nxy"), 10, 4);
    let lines = vec![
        vec![chunk("abcde", red), chunk("fghij", green)],
        vec![chunk("xy", red)],
    ];
    let mut buffer = OptimizedBuffer::new(10, 4);
    view.render_chunk_lines(&mut buffer, &lines);
    assert_eq!(row_text(&buffer, 0, 10)?, " 1 abcdefg");
    assert_eq!(row_text(&buffer, 1, 10)?, "   hij    ");
    assert_eq!(cell_fg(&buffer, 3, 0)?, red);
    assert_eq!(cell_fg(&buffer, 9, 0)?, green);
    assert_eq!(cell_fg(&buffer, 3, 1)?, green);
    assert_eq!(cell_fg(&buffer, 5, 1)?, green);
    assert_eq!(row_text(&buffer, 2, 10)?, " 2 xy     ");
    Ok(())
}

#[test]
fn a_tab_takes_the_width_the_layout_gives_it() -> TestResult {
    let mut view = wrapped("a\tbcdefgh\nz", 10, 3);
    view.set_show_line_numbers(false);
    assert_eq!(view.visual_row_count(), 3);
    let buffer = draw(&view);
    // The tab runs to the next four-column stop, so "b" starts at column 4.
    assert_eq!(row_text(&buffer, 0, 10)?, "a   bcdefg");
    assert_eq!(row_text(&buffer, 1, 10)?, "h         ");
    assert_eq!(row_text(&buffer, 2, 10)?, "z         ");
    Ok(())
}

#[test]
fn without_wrapping_rows_clip_as_before() -> TestResult {
    let mut view = CodeView::new(&format!("{LONG}\nxy"), Rect::new(0, 0, 10, 2));
    view.set_wrap_mode(WrapMode::None);
    assert_eq!(view.max_scroll_offset(), 0);
    let buffer = draw(&view);
    assert_eq!(row_text(&buffer, 0, 10)?, " 1 abcdefg");
    assert_eq!(row_text(&buffer, 1, 10)?, " 2 xy     ");
    assert_eq!(view.visible_range(), (0, 2));
    Ok(())
}
