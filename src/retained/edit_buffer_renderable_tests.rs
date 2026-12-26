//! Behaviour tests for the read accessors of [`EditBufferRenderable`].
//!
//! Each expected value follows upstream's definition in
//! `renderables/EditBufferRenderable.ts` (lines 185-264), worked out by hand.

use std::error::Error;
use std::sync::mpsc::{Receiver, channel};

use super::*;
use crate::buffer::OptimizedBuffer;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};
use crate::text::{VisualCursor, WrapMode};

type TestResult = Result<(), Box<dyn Error>>;

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn input_with(value: &str) -> InputRenderable {
    InputRenderable::new(
        "input",
        sized(20, 1),
        InputOptions {
            value: value.into(),
            ..Default::default()
        },
    )
}

fn area_with(width: u32, height: u32, value: &str, wrap_mode: WrapMode) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(width, height),
        TextareaOptions {
            common: InputOptions {
                value: value.into(),
                ..Default::default()
            },
            wrap_mode,
            ..Default::default()
        },
    )
}

fn visual(visual_row: u32, visual_col: u32, row: u32, col: u32, offset: u32) -> VisualCursor {
    VisualCursor {
        visual_row,
        visual_col,
        logical_row: row,
        logical_col: col,
        offset,
    }
}

#[test]
fn wrapped_text_area_counts_logical_and_virtual_lines() -> TestResult {
    // "alpha beta gamma" breaks into "alpha beta" and "gamma" at width 10.
    // "xy" is the second logical line. Two logical lines, three rows.
    let area = area_with(10, 4, "alpha beta gamma\nxy", WrapMode::Word);
    let editor: &dyn EditBufferRenderable = &area;
    assert_eq!(editor.line_count(), 2);
    assert_eq!(editor.virtual_line_count(), 3);
    Ok(())
}

#[test]
fn input_is_one_logical_line_and_one_row() -> TestResult {
    let field = input_with("hello world");
    let editor: &dyn EditBufferRenderable = &field;
    assert_eq!(editor.line_count(), 1);
    assert_eq!(editor.virtual_line_count(), 1);
    assert_eq!(editor.scroll_y(), 0);
    Ok(())
}

#[test]
fn text_area_cursors_follow_set_cursor_offset() -> TestResult {
    let mut area = area_with(10, 4, "alpha beta gamma\nxy", WrapMode::Word);
    let editor: &mut dyn EditBufferRenderable = &mut area;

    // Offset 13 is the "m" of "gamma": logical column 13 of line 0.
    // Under upstream PR #2316 (`fb91cd32`), the space at offset 10 wraps onto
    // row 1 (`" gamma"`), so row 1 starts at offset 10 and visual column is 3.
    editor.set_cursor_offset(13);
    let logical = editor.logical_cursor();
    assert_eq!((logical.row, logical.col, logical.offset), (0, 13, 13));
    assert_eq!(editor.visual_cursor(), visual(1, 3, 0, 13, 13));

    // Offset 17 is the "x" after the line break at offset 16.
    editor.set_cursor_offset(17);
    let logical = editor.logical_cursor();
    assert_eq!((logical.row, logical.col, logical.offset), (1, 0, 17));
    assert_eq!(editor.visual_cursor(), visual(2, 0, 1, 0, 17));
    Ok(())
}

#[test]
fn input_cursors_follow_set_cursor_offset() -> TestResult {
    let mut field = input_with("hello");
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(3);
    let logical = editor.logical_cursor();
    assert_eq!((logical.row, logical.col, logical.offset), (0, 3, 3));
    assert_eq!(editor.visual_cursor(), visual(0, 3, 0, 3, 3));
    Ok(())
}

#[test]
fn text_area_character_offset_follows_upstream_rules() -> TestResult {
    let mut area = area_with(10, 4, "", WrapMode::None);
    let editor: &mut dyn EditBufferRenderable = &mut area;
    // Empty text: upstream returns undefined.
    assert_eq!(editor.cursor_character_offset(), None);

    editor.set_text("ab\ncd");
    // On "a": the offset itself.
    editor.set_cursor_offset(0);
    assert_eq!(editor.cursor_character_offset(), Some(0));
    // On the line break at offset 2, with column 2 > 0: one before it.
    editor.set_cursor_offset(2);
    assert_eq!(editor.cursor_character_offset(), Some(1));
    // On "c" at column 0: the offset itself.
    editor.set_cursor_offset(3);
    assert_eq!(editor.cursor_character_offset(), Some(3));
    // At the end (offset 5 = length), with column 2 > 0: length - 1.
    editor.set_cursor_offset(5);
    assert_eq!(editor.cursor_character_offset(), Some(4));

    // At the end after a final line break, the column is 0: result 0.
    editor.set_text("ab\n");
    editor.set_cursor_offset(3);
    assert_eq!(editor.cursor_character_offset(), Some(0));
    Ok(())
}

#[test]
fn input_character_offset_follows_upstream_rules() -> TestResult {
    let mut field = input_with("");
    let editor: &mut dyn EditBufferRenderable = &mut field;
    assert_eq!(editor.cursor_character_offset(), None);
    editor.set_text("hello");
    editor.set_cursor_offset(2);
    assert_eq!(editor.cursor_character_offset(), Some(2));
    editor.set_cursor_offset(5);
    assert_eq!(editor.cursor_character_offset(), Some(4));
    Ok(())
}

#[test]
fn scroll_y_follows_the_cursor_past_a_short_view() -> TestResult {
    // Six rows in a three-row view. The scroll margin is 10 percent of the
    // height, rounded up: one row. The view keeps the cursor row (5) one row
    // above its bottom edge, so the vertical offset is 5 - (3 - 1 - 1) = 4.
    let mut area = area_with(10, 3, "l0\nl1\nl2\nl3\nl4\nl5", WrapMode::None);
    area.focus();
    {
        let editor: &dyn EditBufferRenderable = &area;
        assert_eq!(editor.scroll_y(), 0);
    }
    area.set_cursor_offset(area.plain_text().chars().count());
    let mut buffer = OptimizedBuffer::new(12, 3);
    area.render(&mut buffer, 0.0);
    let editor: &dyn EditBufferRenderable = &area;
    assert_eq!(editor.scroll_y(), 4);

    // A direct scroll shows through the accessor too.
    area.set_scroll(0, 2);
    let editor: &dyn EditBufferRenderable = &area;
    assert_eq!(editor.scroll_y(), 2);
    Ok(())
}

#[test]
fn color_getters_return_what_the_setters_set() -> TestResult {
    let cursor = Rgba::from_rgb_u8(10, 200, 30);
    let selection = Rgba::from_rgb_u8(40, 50, 220);

    let mut area = area_with(10, 3, "x", WrapMode::None);
    let mut field = input_with("x");
    let editors: [&mut dyn EditBufferRenderable; 2] = [&mut area, &mut field];
    for editor in editors {
        assert_eq!(editor.cursor_color(), None);
        assert_eq!(editor.selection_color(), None);
        editor.set_cursor_color(Some(cursor));
        editor.set_selection_color(Some(selection));
        assert_eq!(editor.cursor_color(), Some(cursor));
        assert_eq!(editor.selection_color(), Some(selection));
        editor.set_cursor_color(None);
        editor.set_selection_color(None);
        assert_eq!(editor.cursor_color(), None);
        assert_eq!(editor.selection_color(), None);
    }
    Ok(())
}

// Selecting moves. Upstream `moveCursorLeft/Right/Up/Down({ select: true })`
// starts a selection at the cursor, moves, and extends the selection to the
// new cursor. The selection covers the characters between the two offsets.

fn selection(editor: &dyn EditBufferRenderable) -> Option<String> {
    editor.selected_text()
}

fn record_cursor(editor: &mut dyn EditBufferRenderable) -> Receiver<(usize, usize)> {
    let (sender, receiver) = channel();
    editor.set_on_cursor_change(Some(Box::new(move |event: &CursorChangeEvent| {
        // The receiver lives for the whole test, so a failed send cannot matter.
        let _ = sender.send((event.line, event.visual_column));
    })));
    receiver
}

fn drain(seen: &Receiver<(usize, usize)>) -> Vec<(usize, usize)> {
    seen.try_iter().collect()
}

fn check_horizontal_selection(editor: &mut dyn EditBufferRenderable) -> TestResult {
    editor.set_cursor_offset(2);
    assert!(editor.move_right_select());
    assert_eq!(selection(editor).as_deref(), Some("l"));
    assert!(editor.move_right_select());
    assert_eq!(selection(editor).as_deref(), Some("ll"));
    assert_eq!(editor.cursor_offset(), 4);
    // A move back shrinks the selection.
    assert!(editor.move_left_select());
    assert_eq!(selection(editor).as_deref(), Some("l"));
    // A move back to the anchor leaves an empty selection.
    assert!(editor.move_left_select());
    assert_eq!(selection(editor), None);
    // Past the anchor, the selection grows to the left.
    assert!(editor.move_left_select());
    assert_eq!(selection(editor).as_deref(), Some("e"));
    Ok(())
}

#[test]
fn input_selecting_moves_extend_and_shrink_the_selection() -> TestResult {
    let mut field = input_with("hello world");
    check_horizontal_selection(&mut field)
}

#[test]
fn text_area_selecting_moves_extend_and_shrink_the_selection() -> TestResult {
    let mut area = area_with(20, 3, "hello world", WrapMode::None);
    check_horizontal_selection(&mut area)
}

fn check_edges_return_false(editor: &mut dyn EditBufferRenderable) -> TestResult {
    editor.set_cursor_offset(0);
    assert!(!editor.move_left_select());
    assert_eq!(selection(editor), None);
    editor.set_cursor_offset(11);
    assert!(!editor.move_right_select());
    assert_eq!(selection(editor), None);
    // At the end, a selection that exists does not change either.
    editor.set_cursor_offset(9);
    assert!(editor.move_right_select());
    assert!(editor.move_right_select());
    assert!(!editor.move_right_select());
    assert_eq!(selection(editor).as_deref(), Some("ld"));
    Ok(())
}

#[test]
fn input_selecting_moves_return_false_when_nothing_changes() -> TestResult {
    let mut field = input_with("hello world");
    check_edges_return_false(&mut field)
}

#[test]
fn text_area_selecting_moves_return_false_when_nothing_changes() -> TestResult {
    let mut area = area_with(20, 3, "hello world", WrapMode::None);
    check_edges_return_false(&mut area)
}

#[test]
fn select_all_selects_the_whole_text_in_both_editors() -> TestResult {
    let mut field = input_with("hello world");
    let mut area = area_with(20, 3, "ab\ncd\nef", WrapMode::None);
    field.set_cursor_offset(4);
    area.set_cursor_offset(4);
    assert!(EditBufferRenderable::select_all(&mut field));
    assert!(EditBufferRenderable::select_all(&mut area));
    assert_eq!(selection(&field).as_deref(), Some("hello world"));
    assert_eq!(selection(&area).as_deref(), Some("ab\ncd\nef"));
    assert_eq!(field.cursor_offset(), 11);
    assert_eq!(area.cursor_offset(), 8);
    // Selecting everything again changes nothing.
    assert!(!EditBufferRenderable::select_all(&mut field));
    // Empty text has nothing to select.
    let mut empty = input_with("");
    assert!(!EditBufferRenderable::select_all(&mut empty));
    assert_eq!(selection(&empty), None);
    Ok(())
}

#[test]
fn text_area_selecting_moves_cross_lines() -> TestResult {
    // Offsets: a0 b1 newline2 c3 d4 newline5 e6 f7.
    let mut area = area_with(10, 4, "ab\ncd\nef", WrapMode::None);
    area.set_cursor_offset(1);
    assert!(area.move_down_select());
    assert_eq!(area.cursor_offset(), 4);
    assert_eq!(selection(&area).as_deref(), Some("b\nc"));
    assert!(area.move_down_select());
    assert_eq!(area.cursor_offset(), 7);
    assert_eq!(selection(&area).as_deref(), Some("b\ncd\ne"));
    // Up shrinks the selection.
    assert!(area.move_up_select());
    assert_eq!(selection(&area).as_deref(), Some("b\nc"));
    assert!(area.move_up_select());
    assert_eq!(selection(&area), None);
    // At the very start, up cannot move.
    area.set_cursor_offset(0);
    assert!(!area.move_up_select());
    Ok(())
}

#[test]
fn an_input_has_no_other_row_to_select_through() -> TestResult {
    let mut field = input_with("hello");
    field.set_cursor_offset(2);
    assert!(!field.move_up_select());
    assert!(!field.move_down_select());
    assert_eq!(selection(&field), None);
    assert_eq!(field.cursor_offset(), 2);
    Ok(())
}

#[test]
fn horizontal_selecting_moves_report_the_cursor_and_vertical_ones_do_not() -> TestResult {
    let mut field = input_with("hello");
    field.set_cursor_offset(2);
    let seen = record_cursor(&mut field);
    field.move_right_select();
    assert_eq!(drain(&seen), vec![(0, 3)]);
    field.move_left_select();
    assert_eq!(drain(&seen), vec![(0, 2)]);
    // At the end the cursor stays, and the move still reports it.
    field.set_cursor_offset(5);
    drain(&seen);
    assert!(!field.move_right_select());
    assert_eq!(drain(&seen), vec![(0, 5)]);
    // Selection moves that the view makes report nothing.
    drain(&seen);
    field.move_up_select();
    field.move_down_select();
    assert!(drain(&seen).is_empty(), "expected an empty value");

    let mut area = area_with(10, 4, "ab\ncd", WrapMode::None);
    area.set_cursor_offset(1);
    let seen = record_cursor(&mut area);
    assert!(area.move_down_select());
    assert!(drain(&seen).is_empty(), "expected an empty value");
    assert!(area.move_up_select());
    assert!(drain(&seen).is_empty(), "expected an empty value");
    Ok(())
}

#[test]
fn select_all_reports_the_cursor_at_the_start_and_then_at_the_end() -> TestResult {
    let mut area = area_with(10, 4, "ab\ncd", WrapMode::None);
    area.set_cursor_offset(1);
    let seen = record_cursor(&mut area);
    assert!(EditBufferRenderable::select_all(&mut area));
    assert_eq!(drain(&seen), vec![(0, 0), (1, 2)]);
    Ok(())
}

// Word rules, from `get_next_word_boundary` and `get_prev_word_boundary` in
// `src/text/edit.rs`: a word is letters, digits and `_`. "alpha beta  gamma"
// has `alpha` at 0..5, `beta` at 6..10 and `gamma` at 12..17, with a space
// at 5 and two spaces at 10 and 11. A forward move skips non-word characters,
// then a word, and stops after the word. A backward move does the reverse.
// Upstream `moveWordForward` and `moveWordBackward` call those boundaries.
const WORDS: &str = "alpha beta  gamma";
const WORD_STEPS: usize = 8;

fn offsets_after_word_moves(editor: &mut dyn EditBufferRenderable) -> (Vec<usize>, Vec<usize>) {
    editor.set_cursor_offset(0);
    let mut forward = Vec::new();
    for _ in 0..WORD_STEPS {
        editor.move_word_forward();
        forward.push(editor.cursor_offset());
    }
    let mut backward = Vec::new();
    for _ in 0..WORD_STEPS {
        editor.move_word_backward();
        backward.push(editor.cursor_offset());
    }
    (forward, backward)
}

fn check_word_moves(editor: &mut dyn EditBufferRenderable) -> TestResult {
    let (forward, backward) = offsets_after_word_moves(editor);
    // 0 -> end of alpha, end of beta, past the double space to the end.
    assert_eq!(forward, vec![5, 10, 17, 17, 17, 17, 17, 17]);
    // 17 -> start of gamma, beta, alpha, and then the start stays.
    assert_eq!(backward, vec![12, 6, 0, 0, 0, 0, 0, 0]);
    // From inside the double space a forward move skips the second space.
    editor.set_cursor_offset(11);
    assert!(editor.move_word_forward());
    assert_eq!(editor.cursor_offset(), 17);
    // A backward move from inside the double space lands at the start of beta.
    editor.set_cursor_offset(11);
    assert!(editor.move_word_backward());
    assert_eq!(editor.cursor_offset(), 6);
    Ok(())
}

#[test]
fn word_moves_follow_the_word_rules_in_both_editors() -> TestResult {
    check_word_moves(&mut input_with(WORDS))?;
    check_word_moves(&mut area_with(30, 3, WORDS, WrapMode::None))
}

fn check_word_move_returns(editor: &mut dyn EditBufferRenderable) -> TestResult {
    editor.set_cursor_offset(0);
    assert!(!editor.move_word_backward());
    assert!(editor.move_word_forward());
    editor.set_cursor_offset(17);
    assert!(!editor.move_word_forward());
    assert!(editor.move_word_backward());
    Ok(())
}

#[test]
fn word_moves_return_whether_the_cursor_moved() -> TestResult {
    check_word_move_returns(&mut input_with(WORDS))?;
    check_word_move_returns(&mut area_with(30, 3, WORDS, WrapMode::None))
}

fn check_word_deletes(editor: &mut dyn EditBufferRenderable) -> TestResult {
    // Forward from 0: "alpha", then " beta", then "  gamma".
    editor.set_cursor_offset(0);
    assert!(editor.delete_word_forward());
    assert_eq!(editor.plain_text(), " beta  gamma");
    assert!(editor.delete_word_forward());
    assert_eq!(editor.plain_text(), "  gamma");
    assert!(editor.delete_word_forward());
    assert_eq!(editor.plain_text(), "");
    assert!(!editor.delete_word_forward());
    // Backward from the end: "gamma", then "  beta" is not taken; the
    // boundary skips the two spaces and then "beta".
    editor.set_text(WORDS);
    editor.set_cursor_offset(17);
    assert!(editor.delete_word_backward());
    assert_eq!(editor.plain_text(), "alpha beta  ");
    assert_eq!(editor.cursor_offset(), 12);
    assert!(editor.delete_word_backward());
    assert_eq!(editor.plain_text(), "alpha ");
    assert_eq!(editor.cursor_offset(), 6);
    assert!(editor.delete_word_backward());
    assert_eq!(editor.plain_text(), "");
    assert!(!editor.delete_word_backward());
    Ok(())
}

#[test]
fn word_deletes_remove_up_to_the_boundary_in_both_editors() -> TestResult {
    check_word_deletes(&mut input_with(WORDS))?;
    check_word_deletes(&mut area_with(30, 3, WORDS, WrapMode::None))
}

fn record_both(editor: &mut dyn EditBufferRenderable) -> (Receiver<(usize, usize)>, Receiver<()>) {
    let cursors = record_cursor(editor);
    let (sender, contents) = channel();
    editor.set_on_content_change(Some(Box::new(move |_event: &ContentChangeEvent| {
        // The receiver lives for the whole test, so a failed send cannot matter.
        let _ = sender.send(());
    })));
    (cursors, contents)
}

fn check_word_callbacks(editor: &mut dyn EditBufferRenderable) -> TestResult {
    editor.set_cursor_offset(0);
    let (cursors, contents) = record_both(editor);
    // A move reports the cursor only, also when the cursor stays.
    editor.move_word_forward();
    assert_eq!(drain(&cursors), vec![(0, 5)]);
    assert_eq!(contents.try_iter().count(), 0);
    editor.set_cursor_offset(0);
    drain(&cursors);
    editor.move_word_backward();
    assert_eq!(drain(&cursors), vec![(0, 0)]);
    // A delete that removes text reports the cursor and then the content.
    editor.set_cursor_offset(17);
    drain(&cursors);
    editor.delete_word_backward();
    assert_eq!(drain(&cursors), vec![(0, 12)]);
    assert_eq!(contents.try_iter().count(), 1);
    editor.set_cursor_offset(12);
    drain(&cursors);
    editor.delete_word_forward();
    // Nothing is after the cursor, so nothing is reported.
    assert!(drain(&cursors).is_empty(), "expected an empty value");
    assert_eq!(contents.try_iter().count(), 0);
    editor.set_cursor_offset(0);
    drain(&cursors);
    editor.delete_word_backward();
    assert!(drain(&cursors).is_empty(), "expected an empty value");
    assert_eq!(contents.try_iter().count(), 0);
    Ok(())
}

#[test]
fn word_moves_and_deletes_report_through_the_callbacks() -> TestResult {
    check_word_callbacks(&mut input_with(WORDS))?;
    check_word_callbacks(&mut area_with(30, 3, WORDS, WrapMode::None))
}

#[test]
fn word_delete_in_a_full_input_still_works_and_insert_stays_refused() -> TestResult {
    let mut field = InputRenderable::new(
        "full",
        sized(20, 1),
        InputOptions {
            value: "alpha beta".into(),
            max_length: Some(10),
            ..Default::default()
        },
    );
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(10);
    assert_eq!(editor.insert("x"), 0);
    assert!(editor.delete_word_backward());
    assert_eq!(editor.plain_text(), "alpha ");
    Ok(())
}
