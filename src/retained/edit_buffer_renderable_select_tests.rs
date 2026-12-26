//! Behaviour tests for the selecting moves and the logical-line moves of
//! [`EditBufferRenderable`], after upstream's `gotoLineHome`, `gotoLineEnd`,
//! `gotoVisualLineHome`, `gotoVisualLineEnd`, `gotoBufferHome`,
//! `gotoBufferEnd`, `moveWordForward` and `moveWordBackward` with
//! `{ select: true }` in `renderables/EditBufferRenderable.ts`.
//!
//! The text area holds `abcdefgh` and `xy` on two logical lines. At a width of
//! four with character wrap, the first line shows as the rows `abcd` and
//! `efgh`. Offsets count characters: the line break is offset 8, and `xy`
//! takes offsets 9 and 10, so the text ends at 11.

use std::error::Error;

use super::*;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};
use crate::text::WrapMode;

type TestResult = Result<(), Box<dyn Error>>;

const TWO_LINES: &str = "abcdefgh\nxy";
const PHRASE: &str = "hello brave world";

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn area() -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(4, 4),
        TextareaOptions {
            common: InputOptions {
                value: TWO_LINES.into(),
                ..Default::default()
            },
            wrap_mode: WrapMode::Char,
            ..Default::default()
        },
    )
}

fn field(value: &str) -> InputRenderable {
    InputRenderable::new(
        "field",
        sized(30, 1),
        InputOptions {
            value: value.into(),
            ..Default::default()
        },
    )
}

#[test]
fn logical_line_end_passes_the_fold_where_the_visual_end_stops() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(0);
    assert!(editor.goto_line_end());
    assert_eq!(
        editor.cursor_offset(),
        4,
        "the visual end stops at the fold"
    );
    editor.set_cursor_offset(0);
    assert!(editor.goto_logical_line_end());
    assert_eq!(editor.cursor_offset(), 8, "the logical end is the line end");
    assert!(editor.goto_logical_line_start());
    assert_eq!(editor.cursor_offset(), 0);
    assert!(!editor.goto_logical_line_start(), "already at the start");
    assert_eq!(editor.cursor_offset(), 0);
    Ok(())
}

#[test]
fn logical_line_moves_cross_the_line_break_at_a_line_edge() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(8);
    // At the end of a line that is not the last, the end move goes to the
    // start of the next line, as upstream's `gotoLineEnd` does.
    assert!(editor.goto_logical_line_end());
    assert_eq!(editor.cursor_offset(), 9);
    // At column 0 of a later line, the start move goes to the end of the
    // line before, as upstream's `gotoLineHome` does.
    assert!(editor.goto_logical_line_start());
    assert_eq!(editor.cursor_offset(), 8);
    editor.set_cursor_offset(11);
    assert!(!editor.goto_logical_line_end(), "the last line end stays");
    assert_eq!(editor.cursor_offset(), 11);
    Ok(())
}

#[test]
fn logical_line_select_forms_select_to_the_logical_line_edges() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(2);
    assert!(editor.goto_logical_line_end_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "cdefgh");
    assert_eq!(editor.cursor_offset(), 8);
    let mut editor = area();
    editor.set_cursor_offset(5);
    assert!(editor.goto_logical_line_start_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "abcde");
    assert_eq!(editor.cursor_offset(), 0);
    Ok(())
}

#[test]
fn visual_line_select_forms_stop_at_the_fold() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(1);
    assert!(editor.goto_line_end_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "bcd");
    assert_eq!(editor.cursor_offset(), 4);
    let mut editor = area();
    editor.set_cursor_offset(6);
    assert!(editor.goto_line_start_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "ef");
    assert_eq!(editor.cursor_offset(), 4);
    Ok(())
}

#[test]
fn selecting_moves_extend_the_selection_from_its_anchor() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(2);
    assert!(editor.goto_logical_line_end_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "cdefgh");
    assert!(editor.goto_buffer_end_select());
    assert_eq!(
        editor.selected_text().ok_or("nothing selected")?,
        "cdefgh\nxy"
    );
    assert_eq!(editor.cursor_offset(), 11);
    // The anchor stays at 2, so a move back past it selects the other side.
    assert!(editor.goto_buffer_home_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "ab");
    assert_eq!(editor.cursor_offset(), 0);
    Ok(())
}

#[test]
fn word_select_moves_select_one_word() -> TestResult {
    let mut editor = field(PHRASE);
    editor.set_cursor_offset(6);
    assert!(editor.move_word_forward_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "brave");
    assert_eq!(editor.cursor_offset(), 11);
    let mut editor = area();
    editor.set_text(PHRASE);
    editor.set_cursor_offset(11);
    assert!(editor.move_word_backward_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "brave");
    assert_eq!(editor.cursor_offset(), 6);
    Ok(())
}

#[test]
fn buffer_select_moves_select_to_the_text_edges() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(3);
    assert!(editor.goto_buffer_end_select());
    assert_eq!(
        editor.selected_text().ok_or("nothing selected")?,
        "defgh\nxy"
    );
    assert_eq!(editor.cursor_offset(), 11);
    let mut editor = field(PHRASE);
    editor.set_cursor_offset(5);
    assert!(editor.goto_buffer_home_select());
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "hello");
    assert_eq!(editor.cursor_offset(), 0);
    Ok(())
}

#[test]
fn an_input_gives_the_same_logical_and_visual_line_results() -> TestResult {
    let mut logical = field(PHRASE);
    let mut visual = field(PHRASE);
    logical.set_cursor_offset(3);
    visual.set_cursor_offset(3);
    assert!(logical.goto_logical_line_end_select());
    assert!(visual.goto_line_end_select());
    assert_eq!(
        logical.selected_text().ok_or("nothing selected")?,
        "lo brave world"
    );
    assert_eq!(
        visual.selected_text().ok_or("nothing selected")?,
        "lo brave world"
    );
    assert!(logical.goto_logical_line_start_select());
    assert!(visual.goto_line_start_select());
    assert_eq!(logical.selected_text().ok_or("nothing selected")?, "hel");
    assert_eq!(visual.selected_text().ok_or("nothing selected")?, "hel");
    assert_eq!(logical.cursor_offset(), 0);
    assert_eq!(visual.cursor_offset(), 0);
    let mut plain = field(PHRASE);
    plain.set_cursor_offset(0);
    assert!(plain.goto_logical_line_end());
    assert_eq!(plain.cursor_offset(), 17);
    Ok(())
}

#[test]
fn selecting_moves_return_false_when_nothing_changes() -> TestResult {
    let mut editor = area();
    editor.set_cursor_offset(11);
    assert!(!editor.goto_buffer_end_select());
    assert!(!editor.goto_logical_line_end_select());
    assert!(!editor.move_word_forward_select());
    assert_eq!(editor.selected_text(), None);
    assert_eq!(editor.cursor_offset(), 11);
    let mut editor = field(PHRASE);
    editor.set_cursor_offset(0);
    assert!(!editor.goto_buffer_home_select());
    assert!(!editor.goto_line_start_select());
    assert!(!editor.move_word_backward_select());
    assert_eq!(editor.selected_text(), None);
    assert!(
        editor.move_word_forward_select(),
        "a move that changes reports true"
    );
    assert_eq!(editor.selected_text().ok_or("nothing selected")?, "hello");
    Ok(())
}
