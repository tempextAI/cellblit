//! Behaviour tests for the wrap mode of `CodeRenderable` and the row count
//! that `measure` reports while lines wrap.
//!
//! Upstream `CodeRenderable` (`src/renderables/Code.ts` of
//! `anomalyco/opentui`) exposes `wrapMode` from `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts`): lines wrap at the node width,
//! and the measured height is the wrapped row count at that width. The
//! line-number gutter sits beside the content, so it takes columns from the
//! wrap width. This crate keeps `WrapMode::None` as the default, so a long
//! line is truncated until a caller sets a mode. These tests read row counts
//! and drawn rows as fixed literals.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{CodeOptions, CodeRenderable, Renderable, RenderableOptions};
use cellblit::text::WrapMode;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Twenty-five cells, no spaces.
const LONG: &str = "abcdefghijklmnopqrstuvwxy";

/// Nineteen cells with a space every fourth cell.
const WORDS: &str = "aaa bbb ccc ddd eee";

/// A plain code renderable, `width` by `height` cells at the origin.
fn code(content: &str, line_numbers: bool, width: u32, height: u32) -> CodeRenderable {
    CodeRenderable::new(
        "code",
        CodeOptions {
            content: content.to_owned(),
            show_line_numbers: line_numbers,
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

#[test]
fn the_default_mode_is_none_and_measure_is_the_line_count() -> TestResult {
    let block = code(&format!("{LONG}\nxy"), true, 10, 4);
    assert_eq!(block.wrap_mode(), WrapMode::None);
    assert_eq!(block.line_count(), 2);
    assert_eq!(block.measure(5), 2);
    assert_eq!(block.measure(13), 2);
    assert_eq!(block.measure(200), 2);
    Ok(())
}

#[test]
fn char_wrap_measure_depends_on_the_width() -> TestResult {
    let mut block = code(LONG, false, 10, 4);
    block.set_wrap_mode(WrapMode::Char);
    assert_eq!(block.wrap_mode(), WrapMode::Char);
    // No gutter: 25 cells in rows of 13 and of 8.
    assert_eq!(block.measure(13), 2);
    assert_eq!(block.measure(8), 4);
    assert_eq!(block.measure(25), 1);
    Ok(())
}

#[test]
fn measure_takes_the_gutter_from_the_wrap_width() -> TestResult {
    let mut numbered = code(LONG, true, 10, 4);
    numbered.set_wrap_mode(WrapMode::Char);
    // Gutter " 1 " is three columns: 25 cells in rows of 10 and of 5.
    assert_eq!(numbered.measure(13), 3);
    assert_eq!(numbered.measure(8), 5);

    let mut plain = code(LONG, false, 10, 4);
    plain.set_wrap_mode(WrapMode::Char);
    assert_eq!(plain.measure(13), 2);
    assert_eq!(plain.measure(8), 4);
    Ok(())
}

#[test]
fn word_and_char_wrap_measure_differently() -> TestResult {
    let mut block = code(WORDS, false, 10, 4);
    block.set_wrap_mode(WrapMode::Word);
    assert_eq!(block.wrap_mode(), WrapMode::Word);
    assert_eq!(block.measure(6), 5);
    block.set_wrap_mode(WrapMode::Char);
    assert_eq!(block.measure(6), 4);
    assert_eq!(block.measure(19), 1);
    Ok(())
}

#[test]
fn a_wrapped_block_draws_continuation_rows_with_a_blank_gutter() -> TestResult {
    let mut block = code(&format!("{LONG}\nxy"), true, 10, 5);
    block.set_wrap_mode(WrapMode::Char);
    let buffer = draw(&block, 10, 5);
    // Gutter: three columns; content: seven columns.
    assert_eq!(row_text(&buffer, 0, 10)?, " 1 abcdefg");
    assert_eq!(row_text(&buffer, 1, 10)?, "   hijklmn");
    assert_eq!(row_text(&buffer, 2, 10)?, "   opqrstu");
    assert_eq!(row_text(&buffer, 3, 10)?, "   vwxy   ");
    assert_eq!(row_text(&buffer, 4, 10)?, " 2 xy     ");
    Ok(())
}

#[test]
fn setting_none_again_restores_the_line_count_and_truncation() -> TestResult {
    let mut block = code(&format!("{LONG}\nxy"), true, 10, 3);
    block.set_wrap_mode(WrapMode::Char);
    assert_eq!(block.measure(10), 5);
    let _ = draw(&block, 10, 3);
    block.set_wrap_mode(WrapMode::None);
    assert_eq!(block.wrap_mode(), WrapMode::None);
    assert_eq!(block.measure(10), 2);
    let buffer = draw(&block, 10, 3);
    assert_eq!(row_text(&buffer, 0, 10)?, " 1 abcdefg");
    assert_eq!(row_text(&buffer, 1, 10)?, " 2 xy     ");
    assert_eq!(row_text(&buffer, 2, 10)?, "          ");
    Ok(())
}
