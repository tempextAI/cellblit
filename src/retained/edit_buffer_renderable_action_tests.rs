//! Behaviour tests for [`EditBufferRenderable::apply_action`], after
//! upstream's `buildActionHandlers` in `src/renderables/Textarea.ts` of
//! `anomalyco/opentui`.
//!
//! The text area holds `abcdefgh` and `xy` on two logical lines. At a width of
//! four with character wrap, the first line shows as the rows `abcd` and
//! `efgh`. Offsets count characters: the line break is offset 8, and `xy`
//! takes offsets 9 and 10, so the text ends at 11.

use std::error::Error;

use super::*;
use crate::retained::{InputOptions, RenderableOptions, TextareaAction, TextareaOptions};
use crate::text::WrapMode;

type TestResult = Result<(), Box<dyn Error>>;

const TWO_LINES: &str = "abcdefgh\nxy";
const PHRASE: &str = "hello brave world";

/// The 36 upstream action names, in the order of upstream's table.
const UPSTREAM_NAMES: [&str; 36] = [
    "move-left",
    "move-right",
    "move-up",
    "move-down",
    "select-left",
    "select-right",
    "select-up",
    "select-down",
    "line-home",
    "line-end",
    "select-line-home",
    "select-line-end",
    "visual-line-home",
    "visual-line-end",
    "select-visual-line-home",
    "select-visual-line-end",
    "select-buffer-home",
    "select-buffer-end",
    "buffer-home",
    "buffer-end",
    "delete-line",
    "delete-to-line-end",
    "delete-to-line-start",
    "backspace",
    "delete",
    "newline",
    "undo",
    "redo",
    "word-forward",
    "word-backward",
    "select-word-forward",
    "select-word-backward",
    "delete-word-forward",
    "delete-word-backward",
    "select-all",
    "submit",
];

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn textarea(text: &str, width: u32) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(width, 4),
        TextareaOptions {
            common: InputOptions {
                value: text.into(),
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

/// One row: start text, editor width, start cursor, action, and the expected
/// result, text, cursor and selected text.
type Row = (
    &'static str,
    u32,
    usize,
    TextareaAction,
    bool,
    &'static str,
    usize,
    Option<&'static str>,
);

const ROWS: [Row; 18] = [
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::MoveLeft,
        true,
        TWO_LINES,
        1,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::MoveRight,
        true,
        TWO_LINES,
        3,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::SelectRight,
        true,
        TWO_LINES,
        3,
        Some("c"),
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::SelectLeft,
        true,
        TWO_LINES,
        1,
        Some("b"),
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::LineEnd,
        true,
        TWO_LINES,
        8,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::VisualLineEnd,
        true,
        TWO_LINES,
        4,
        None,
    ),
    (
        TWO_LINES,
        4,
        6,
        TextareaAction::LineHome,
        true,
        TWO_LINES,
        0,
        None,
    ),
    (
        TWO_LINES,
        4,
        6,
        TextareaAction::VisualLineHome,
        true,
        TWO_LINES,
        4,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::SelectLineEnd,
        true,
        TWO_LINES,
        8,
        Some("cdefgh"),
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::SelectVisualLineEnd,
        true,
        TWO_LINES,
        4,
        Some("cd"),
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::BufferEnd,
        true,
        TWO_LINES,
        11,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::SelectBufferHome,
        true,
        TWO_LINES,
        0,
        Some("ab"),
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::Backspace,
        true,
        "acdefgh\nxy",
        1,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::Delete,
        true,
        "abdefgh\nxy",
        2,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::Newline,
        true,
        "ab\ncdefgh\nxy",
        3,
        None,
    ),
    (
        TWO_LINES,
        4,
        2,
        TextareaAction::SelectAll,
        true,
        TWO_LINES,
        11,
        Some(TWO_LINES),
    ),
    (
        PHRASE,
        30,
        6,
        TextareaAction::WordForward,
        true,
        PHRASE,
        11,
        None,
    ),
    (
        PHRASE,
        30,
        6,
        TextareaAction::SelectWordForward,
        true,
        PHRASE,
        11,
        Some("brave"),
    ),
];

#[test]
fn each_action_gives_the_literal_text_cursor_and_selection() -> TestResult {
    for (text, width, start, action, result, after, cursor, selected) in ROWS {
        let mut editor = textarea(text, width);
        editor.set_cursor_offset(start);
        let name = action.as_str();
        assert_eq!(editor.apply_action(action), result, "result of {name}");
        assert_eq!(editor.plain_text(), after, "text after {name}");
        assert_eq!(editor.cursor_offset(), cursor, "cursor after {name}");
        assert_eq!(
            editor.selected_text().as_deref(),
            selected,
            "selection after {name}"
        );
    }
    Ok(())
}

#[test]
fn an_action_and_its_method_give_the_same_literal_result() -> TestResult {
    let mut by_action = textarea(TWO_LINES, 4);
    let mut by_method = textarea(TWO_LINES, 4);
    by_action.set_cursor_offset(2);
    by_method.set_cursor_offset(2);
    assert!(by_action.apply_action(TextareaAction::LineEnd));
    assert!(by_method.goto_logical_line_end());
    assert_eq!(by_action.cursor_offset(), 8, "line-end by action");
    assert_eq!(by_method.cursor_offset(), 8, "line-end by method");
    by_action.set_cursor_offset(2);
    by_method.set_cursor_offset(2);
    assert!(by_action.apply_action(TextareaAction::VisualLineEnd));
    assert!(by_method.goto_line_end());
    assert_eq!(by_action.cursor_offset(), 4, "visual-line-end by action");
    assert_eq!(by_method.cursor_offset(), 4, "visual-line-end by method");
    assert!(by_action.apply_action(TextareaAction::Delete));
    by_method.delete_forward();
    assert_eq!(by_action.plain_text(), "abcdfgh\nxy", "delete by action");
    assert_eq!(by_method.plain_text(), "abcdfgh\nxy", "delete by method");
    Ok(())
}

#[test]
fn undo_and_redo_actions_restore_and_repeat_an_edit() -> TestResult {
    let mut editor = textarea(TWO_LINES, 4);
    editor.set_cursor_offset(2);
    assert!(editor.apply_action(TextareaAction::Backspace));
    assert_eq!(editor.plain_text(), "acdefgh\nxy");
    assert!(editor.apply_action(TextareaAction::Undo));
    assert_eq!(editor.plain_text(), TWO_LINES, "undo restores the text");
    assert!(editor.apply_action(TextareaAction::Redo));
    assert_eq!(editor.plain_text(), "acdefgh\nxy", "redo repeats the edit");
    Ok(())
}

#[test]
fn submit_returns_true_and_changes_no_text() -> TestResult {
    let mut editor = textarea(TWO_LINES, 4);
    editor.set_cursor_offset(2);
    assert!(editor.apply_action(TextareaAction::Submit));
    assert_eq!(editor.plain_text(), TWO_LINES);
    assert_eq!(editor.cursor_offset(), 2);
    assert_eq!(editor.selected_text(), None);
    let mut input = field("hello");
    input.set_cursor_offset(2);
    assert!(input.apply_action(TextareaAction::Submit));
    assert_eq!(input.plain_text(), "hello");
    Ok(())
}

#[test]
fn input_refuses_newline_and_both_line_ends_reach_the_end() -> TestResult {
    let mut input = field("hello");
    input.set_cursor_offset(2);
    assert!(!input.apply_action(TextareaAction::Newline));
    assert_eq!(
        input.plain_text(),
        "hello",
        "the input refuses a line break"
    );
    assert_eq!(input.cursor_offset(), 2);
    assert!(input.apply_action(TextareaAction::LineEnd));
    assert_eq!(input.cursor_offset(), 5, "line-end on an input");
    input.set_cursor_offset(2);
    assert!(input.apply_action(TextareaAction::VisualLineEnd));
    assert_eq!(input.cursor_offset(), 5, "visual-line-end on an input");
    Ok(())
}

#[test]
fn every_upstream_action_name_applies_to_a_text_area() -> TestResult {
    assert_eq!(UPSTREAM_NAMES.len(), 36);
    for name in UPSTREAM_NAMES {
        let action = TextareaAction::from_name(name).ok_or(name)?;
        assert_eq!(action.as_str(), name);
        let mut editor = textarea(TWO_LINES, 4);
        editor.set_cursor_offset(2);
        let _changed = editor.apply_action(action);
        let length = editor.plain_text().chars().count();
        assert!(
            editor.cursor_offset() <= length,
            "cursor in the text after {name}"
        );
    }
    Ok(())
}
