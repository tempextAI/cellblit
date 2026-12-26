//! Behaviour tests for the tab indicator and truncation on
//! `CodeRenderable`, set through the `TextBufferRenderable` trait.
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`) extends `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts`), whose text buffer view
//! draws the tab indicator in the first cell of each tab and, when not
//! wrapping, an ellipsis in the last column of a line that does not fit.
//! These tests compare the drawn cells against fixed literal rows and
//! colours.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::{Cell, CellContent};
use cellblit::color::Rgba;
use cellblit::retained::{
    CodeOptions, CodeRenderable, Renderable, RenderableOptions, TextBufferRenderable,
};
use cellblit::text::WrapMode;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A code renderable without line numbers, `width` by `height` cells.
fn code(content: &str, width: u32, height: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

fn draw(code: &CodeRenderable, width: u32, height: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, height);
    code.render(&mut buffer, 0.0);
    buffer
}

fn rows(buffer: &OptimizedBuffer) -> Result<Vec<String>, String> {
    let mut rows = Vec::new();
    for y in 0..buffer.height() {
        let mut text = String::new();
        for x in 0..buffer.width() {
            let cell = buffer
                .get(x, y)
                .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
            match cell.content {
                CellContent::Char(ch) => text.push(ch),
                _ => text.push(' '),
            }
        }
        rows.push(text);
    }
    Ok(rows)
}

fn cell(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Cell, String> {
    buffer
        .get(x, y)
        .copied()
        .ok_or_else(|| format!("no cell at ({x}, {y})"))
}

/// Set a member through `&mut dyn TextBufferRenderable`, as code that holds
/// any text-buffer renderable does.
fn as_text_buffer(code: &mut CodeRenderable) -> &mut dyn TextBufferRenderable {
    code
}

const RED: Rgba = Rgba::new(1.0, 0.0, 0.0, 1.0);
const GREEN: Rgba = Rgba::new(0.0, 1.0, 0.0, 1.0);

#[test]
fn tab_indicator_draws_in_the_first_cell_of_the_tab_in_its_colour() -> TestResult {
    let mut code = code("a\tb", 6, 1);
    // Before any indicator, a tab draws two blank columns.
    assert_eq!(rows(&draw(&code, 6, 1))?, vec!["a  b  "]);

    let text = as_text_buffer(&mut code);
    text.set_tab_indicator(Some('→'));
    text.set_tab_indicator_color(Some(RED));
    let buffer = draw(&code, 6, 1);
    assert_eq!(rows(&buffer)?, vec!["a→ b  "]);
    assert_eq!(cell(&buffer, 1, 0)?.fg, RED);
    // The text keeps its place and the second tab column stays blank.
    assert_eq!(cell(&buffer, 3, 0)?.content, CellContent::Char('b'));
    assert_eq!(cell(&buffer, 2, 0)?.content, CellContent::Char(' '));
    Ok(())
}

#[test]
fn tab_indicator_colour_falls_back_to_the_foreground_then_white() -> TestResult {
    let mut code = code("\tx\n\ty", 4, 2);
    as_text_buffer(&mut code).set_tab_indicator(Some('»'));
    let buffer = draw(&code, 4, 2);
    assert_eq!(rows(&buffer)?, vec!["» x ", "» y "]);
    assert_eq!(cell(&buffer, 0, 0)?.fg, Rgba::WHITE);

    as_text_buffer(&mut code).set_fg(GREEN);
    let buffer = draw(&code, 4, 2);
    assert_eq!(cell(&buffer, 0, 1)?.fg, GREEN);

    as_text_buffer(&mut code).set_tab_indicator(None);
    assert_eq!(rows(&draw(&code, 4, 2))?, vec!["  x ", "  y "]);
    Ok(())
}

#[test]
fn truncate_puts_an_ellipsis_in_the_last_column_of_long_lines() -> TestResult {
    let mut code = code("abcdefghij\nab", 6, 2);
    // Before truncation, the long line is cut at the box edge.
    assert_eq!(rows(&draw(&code, 6, 2))?, vec!["abcdef", "ab    "]);

    as_text_buffer(&mut code).set_truncate(true);
    let buffer = draw(&code, 6, 2);
    assert_eq!(rows(&buffer)?, vec!["abcde…", "ab    "]);
    assert_eq!(cell(&buffer, 5, 0)?.content, CellContent::Char('…'));
    assert_eq!(cell(&buffer, 5, 1)?.content, CellContent::Empty);
    Ok(())
}

#[test]
fn truncate_has_no_effect_while_wrapping() -> TestResult {
    let mut code = code("abcdefghij\nab", 6, 3);
    let text = as_text_buffer(&mut code);
    text.set_wrap_mode(WrapMode::Char);
    text.set_truncate(true);
    assert!(text.truncate());
    let buffer = draw(&code, 6, 3);
    assert_eq!(rows(&buffer)?, vec!["abcdef", "ghij  ", "ab    "]);
    assert_eq!(cell(&buffer, 5, 0)?.content, CellContent::Char('f'));
    Ok(())
}

/// A code renderable with line numbers, `width` by `height` cells.
fn numbered(content: &str, width: u32, height: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            show_line_numbers: true,
            renderable: RenderableOptions {
                width: Some(width),
                height: Some(height),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    )
}

#[test]
fn max_scroll_x_is_the_widest_line_past_the_code_area() -> TestResult {
    let mut short = code("abc", 6, 1);
    let mut code = code("abc\nabcdefghij\nab", 6, 3);
    assert_eq!(
        rows(&draw(&code, 6, 3))?,
        vec!["abc   ", "abcdef", "ab    "]
    );
    let text = as_text_buffer(&mut code);
    // The widest line is 10 columns; the code area is 6.
    assert_eq!(text.max_scroll_x(), 4);
    assert_eq!(text.scroll_x(), 0);

    assert_eq!(rows(&draw(&short, 6, 1))?, vec!["abc   "]);
    assert_eq!(as_text_buffer(&mut short).max_scroll_x(), 0);
    Ok(())
}

#[test]
fn set_scroll_x_shifts_the_code_text_and_keeps_the_gutter() -> TestResult {
    let mut code = numbered("abcdefghij\nxy", 8, 2);
    assert_eq!(rows(&draw(&code, 8, 2))?, vec![" 1 abcde", " 2 xy   "]);
    // A 3-column gutter leaves a 5-column code area.
    assert_eq!(as_text_buffer(&mut code).max_scroll_x(), 5);

    as_text_buffer(&mut code).set_scroll_x(3);
    assert_eq!(as_text_buffer(&mut code).scroll_x(), 3);
    let buffer = draw(&code, 8, 2);
    assert_eq!(rows(&buffer)?, vec![" 1 defgh", " 2      "]);
    assert_eq!(cell(&buffer, 1, 0)?.content, CellContent::Char('1'));
    assert_eq!(cell(&buffer, 3, 0)?.content, CellContent::Char('d'));
    Ok(())
}

#[test]
fn a_wide_character_cut_by_the_left_edge_draws_blank() -> TestResult {
    let mut code = code("a漢bcdefgh", 4, 1);
    assert_eq!(rows(&draw(&code, 4, 1))?[0].chars().next(), Some('a'));
    // 10 columns wide in a 4-column area.
    assert_eq!(as_text_buffer(&mut code).max_scroll_x(), 6);

    // Column 2 is the right half of the wide character.
    as_text_buffer(&mut code).set_scroll_x(2);
    let buffer = draw(&code, 4, 1);
    assert_eq!(rows(&buffer)?, vec![" bcd"]);
    assert_ne!(cell(&buffer, 0, 0)?.content, CellContent::Char('漢'));
    assert_eq!(cell(&buffer, 1, 0)?.content, CellContent::Char('b'));
    Ok(())
}

#[test]
fn set_scroll_x_past_the_maximum_clamps() -> TestResult {
    let mut code = code("abcdefghij", 6, 1);
    assert_eq!(rows(&draw(&code, 6, 1))?, vec!["abcdef"]);
    let text = as_text_buffer(&mut code);
    text.set_scroll_x(100);
    assert_eq!(text.scroll_x(), 4);
    assert_eq!(text.max_scroll_x(), 4);
    assert_eq!(rows(&draw(&code, 6, 1))?, vec!["efghij"]);
    Ok(())
}

#[test]
fn a_wrap_mode_leaves_no_sideways_scroll() -> TestResult {
    let mut code = code("abcdefghij", 6, 2);
    assert_eq!(rows(&draw(&code, 6, 2))?, vec!["abcdef", "      "]);
    let text = as_text_buffer(&mut code);
    text.set_scroll_x(3);
    assert_eq!(text.scroll_x(), 3);
    text.set_wrap_mode(WrapMode::Char);
    assert_eq!(text.max_scroll_x(), 0);
    assert_eq!(text.scroll_x(), 0);
    assert_eq!(rows(&draw(&code, 6, 2))?, vec!["abcdef", "ghij  "]);
    Ok(())
}

#[test]
fn truncate_with_an_offset_marks_the_cut_at_the_visible_right_edge() -> TestResult {
    let mut code = code("abcdefghij", 6, 1);
    let text = as_text_buffer(&mut code);
    text.set_truncate(true);
    text.set_scroll_x(2);
    // Columns 2 to 7 show; the line goes on past the right edge.
    let buffer = draw(&code, 6, 1);
    assert_eq!(rows(&buffer)?, vec!["cdefg…"]);
    assert_eq!(cell(&buffer, 5, 0)?.content, CellContent::Char('…'));

    // At the maximum the line ends at the right edge: no ellipsis.
    as_text_buffer(&mut code).set_scroll_x(4);
    let buffer = draw(&code, 6, 1);
    assert_eq!(rows(&buffer)?, vec!["efghij"]);
    assert_eq!(cell(&buffer, 5, 0)?.content, CellContent::Char('j'));
    Ok(())
}

#[test]
fn tab_indicator_draws_on_wrapped_rows() -> TestResult {
    let mut code = code("a\tbcdefgh", 6, 2);
    let text = as_text_buffer(&mut code);
    text.set_wrap_mode(WrapMode::Char);
    text.set_tab_indicator(Some('→'));
    text.set_tab_indicator_color(Some(RED));
    // The tab runs from column 1 to the 4-column stop.
    let buffer = draw(&code, 6, 2);
    assert_eq!(rows(&buffer)?, vec!["a→  bc", "defgh "]);
    assert_eq!(cell(&buffer, 1, 0)?.fg, RED);
    // The rest of the tab stays undrawn, as before.
    assert_eq!(cell(&buffer, 2, 0)?.content, CellContent::Empty);
    Ok(())
}
