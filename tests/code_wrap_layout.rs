//! Behaviour tests for the wrap layout of `CodeView`.
//!
//! Upstream `CodeRenderable` extends `TextBufferRenderable`
//! (`src/renderables/TextBufferRenderable.ts` of `anomalyco/opentui`): when
//! the wrap mode is not `"none"`, lines wrap at the node width, and a
//! continuation row keeps the source line of its first row
//! (`src/types.ts`, `lineSources` and `lineWraps`). These tests check the
//! row count of the code view against fixed counts, and check that it
//! matches the text view for the same text, width and mode. One test also
//! checks that the drawn rows follow the layout.

use cellblit::OptimizedBuffer;
use cellblit::TextBuffer;
use cellblit::cell::CellContent;
use cellblit::renderer::Rect;
use cellblit::text::{CodeView, TextBufferView, WrapMode};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Twenty-five cells, no spaces.
const LONG: &str = "abcdefghijklmnopqrstuvwxy";
/// Nineteen cells with a space every four cells.
const WORDS: &str = "aaa bbb ccc ddd eee";

fn plain_view(content: &str, width: u32, mode: WrapMode) -> CodeView {
    let mut view = CodeView::new(content, Rect::new(0, 0, width, 10));
    view.set_show_line_numbers(false);
    view.set_wrap_mode(mode);
    view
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
fn none_gives_one_row_per_line_at_any_width() -> TestResult {
    let content = format!("{LONG}\nshort");
    let default_view = CodeView::new(&content, Rect::new(0, 0, 10, 10));
    assert_eq!(default_view.wrap_mode(), WrapMode::None);
    assert_eq!(
        plain_view(&content, 10, WrapMode::None).visual_row_count(),
        2
    );
    assert_eq!(
        plain_view(&content, 5, WrapMode::None).visual_row_count(),
        2
    );
    assert_eq!(
        plain_view(&content, 1, WrapMode::None).visual_row_count(),
        2
    );
    Ok(())
}

#[test]
fn char_wraps_a_long_line_at_the_content_width() -> TestResult {
    let view = plain_view(LONG, 10, WrapMode::Char);
    assert_eq!(view.wrap_mode(), WrapMode::Char);
    assert_eq!(view.visual_row_count(), 3);
    assert_eq!(plain_view(LONG, 5, WrapMode::Char).visual_row_count(), 5);
    assert_eq!(plain_view(LONG, 25, WrapMode::Char).visual_row_count(), 1);
    Ok(())
}

#[test]
fn word_breaks_at_a_space_where_char_does_not() -> TestResult {
    let word = plain_view(WORDS, 6, WrapMode::Word);
    assert_eq!(word.wrap_mode(), WrapMode::Word);
    // "aaa " / "bbb " / "ccc " / "ddd " / "eee".
    assert_eq!(word.visual_row_count(), 5);
    // "aaa bb" / "b ccc " / "ddd ee" / "e".
    assert_eq!(plain_view(WORDS, 6, WrapMode::Char).visual_row_count(), 4);
    assert_eq!(plain_view(WORDS, 19, WrapMode::Word).visual_row_count(), 1);
    Ok(())
}

#[test]
fn an_empty_line_is_one_row() -> TestResult {
    assert_eq!(
        plain_view("abc\n\nxyz", 2, WrapMode::Char).visual_row_count(),
        5
    );
    assert_eq!(
        plain_view("abc\n\nxyz", 2, WrapMode::None).visual_row_count(),
        3
    );
    assert_eq!(plain_view("\n\n", 4, WrapMode::Word).visual_row_count(), 2);
    Ok(())
}

#[test]
fn the_gutter_width_is_taken_from_the_wrap_width() -> TestResult {
    let mut view = CodeView::new(LONG, Rect::new(0, 0, 13, 10));
    view.set_wrap_mode(WrapMode::Char);
    assert_eq!(view.gutter_width(), 3);
    // 13 columns less a 3-column gutter leaves 10: three rows.
    assert_eq!(view.visual_row_count(), 3);
    view.set_show_line_numbers(false);
    assert_eq!(view.gutter_width(), 0);
    // All 13 columns hold content: two rows.
    assert_eq!(view.visual_row_count(), 2);
    Ok(())
}

#[test]
fn a_zero_content_width_counts_one_row_per_line() -> TestResult {
    let content = format!("{LONG}\n{LONG}");
    let mut view = CodeView::new(&content, Rect::new(0, 0, 3, 10));
    view.set_wrap_mode(WrapMode::Char);
    assert_eq!(view.gutter_width(), 3);
    assert_eq!(view.visual_row_count(), 2);
    view.set_viewport(Rect::new(0, 0, 0, 10));
    assert_eq!(view.visual_row_count(), 2);
    Ok(())
}

#[test]
fn a_wide_character_is_not_split_across_rows() -> TestResult {
    // Widths 1, 1, 2, 1, 1: six cells.
    let text = "ab\u{4e2d}cd";
    // "ab" / "\u{4e2d}c" / "d": splitting the wide character would give two.
    assert_eq!(plain_view(text, 3, WrapMode::Char).visual_row_count(), 3);
    // "ab" / "\u{4e2d}" / "cd".
    assert_eq!(plain_view(text, 2, WrapMode::Char).visual_row_count(), 3);
    // One cell: the wide character takes a row of its own.
    assert_eq!(plain_view(text, 1, WrapMode::Char).visual_row_count(), 5);
    Ok(())
}

#[test]
fn rows_match_the_text_view_for_the_same_text_width_and_mode() -> TestResult {
    let buffer = TextBuffer::with_text(WORDS);
    let text_word = TextBufferView::new(&buffer)
        .viewport(0, 0, 6, 10)
        .wrap_mode(WrapMode::Word);
    let text_char = TextBufferView::new(&buffer)
        .viewport(0, 0, 6, 10)
        .wrap_mode(WrapMode::Char);
    assert_eq!(text_word.virtual_line_count(), 5);
    assert_eq!(plain_view(WORDS, 6, WrapMode::Word).visual_row_count(), 5);
    assert_eq!(text_char.virtual_line_count(), 4);
    assert_eq!(plain_view(WORDS, 6, WrapMode::Char).visual_row_count(), 4);
    Ok(())
}

#[test]
fn setting_a_wrap_mode_draws_the_wrapped_rows() -> TestResult {
    let content = "abcdefghijkl";
    let mut buffers = Vec::new();
    for mode in [WrapMode::None, WrapMode::Word] {
        let mut view = CodeView::new(content, Rect::new(0, 0, 8, 3));
        view.set_show_line_numbers(false);
        view.set_wrap_mode(mode);
        let mut buffer = OptimizedBuffer::new(8, 3);
        view.render(&mut buffer);
        buffers.push((view.visual_row_count(), buffer));
    }
    let [(none_rows, none_buffer), (word_rows, word_buffer)] = buffers.as_slice() else {
        return Err("expected two rendered buffers".into());
    };
    assert_eq!(*none_rows, 1);
    assert_eq!(*word_rows, 2);
    // Without wrapping the long row clips; with wrapping its rest is drawn
    // on the next row.
    assert_eq!(row_text(none_buffer, 0, 8)?, "abcdefgh");
    assert_eq!(row_text(none_buffer, 1, 8)?, "        ");
    assert_eq!(row_text(word_buffer, 0, 8)?, "abcdefgh");
    assert_eq!(row_text(word_buffer, 1, 8)?, "ijkl    ");
    assert_eq!(row_text(word_buffer, 2, 8)?, "        ");
    Ok(())
}
