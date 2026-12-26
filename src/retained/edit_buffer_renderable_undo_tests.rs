//! Behaviour tests for undo, redo, the bulk edits and the range reads of
//! [`EditBufferRenderable`]. Each expected value is worked out by hand from
//! upstream's `renderables/EditBufferRenderable.ts` and `edit-buffer.ts`.
//!
//! The text area holds "one\ntwo\nthree": `o`0 `n`1 `e`2 `\n`3 `t`4 `w`5 `o`6
//! `\n`7 `t`8 `h`9 `r`10 `e`11 `e`12, so 13 characters on three lines.

use std::error::Error;
use std::sync::mpsc::{Receiver, channel};

use super::*;
use crate::retained::{InputOptions, RenderableOptions, TextareaOptions};

type TestResult = Result<(), Box<dyn Error>>;

const LINES: &str = "one\ntwo\nthree";
const HELLO: &str = "hello world";

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn input() -> InputRenderable {
    InputRenderable::new(
        "input",
        sized(20, 1),
        InputOptions {
            value: HELLO.into(),
            ..Default::default()
        },
    )
}

fn area() -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(20, 4),
        TextareaOptions {
            common: InputOptions {
                value: LINES.into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

/// Record each cursor event as (line, visual column) and count the content
/// events.
fn record(editor: &mut dyn EditBufferRenderable) -> (Receiver<(usize, usize)>, Receiver<()>) {
    let (cursor_sender, cursors) = channel();
    editor.set_on_cursor_change(Some(Box::new(move |event: &CursorChangeEvent| {
        // The receiver lives for the whole test, so a failed send cannot matter.
        let _ = cursor_sender.send((event.line, event.visual_column));
    })));
    let (content_sender, contents) = channel();
    editor.set_on_content_change(Some(Box::new(move |_event: &ContentChangeEvent| {
        let _ = content_sender.send(());
    })));
    (cursors, contents)
}

fn seen(
    cursors: &Receiver<(usize, usize)>,
    contents: &Receiver<()>,
) -> (Vec<(usize, usize)>, usize) {
    (cursors.try_iter().collect(), contents.try_iter().count())
}

#[test]
fn undo_and_redo_restore_the_text_and_always_return_true() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(13);
    editor.insert("!");
    assert_eq!(editor.plain_text(), "one\ntwo\nthree!");
    assert!(editor.undo());
    assert_eq!(editor.plain_text(), LINES);
    assert!(editor.redo());
    assert_eq!(editor.plain_text(), "one\ntwo\nthree!");
    // Upstream returns true also when the history has nothing to give.
    assert!(editor.redo());
    assert_eq!(editor.plain_text(), "one\ntwo\nthree!");
    assert!(editor.undo());
    assert!(editor.undo());
    assert_eq!(editor.plain_text(), LINES);
    Ok(())
}

#[test]
fn undo_clears_the_selection() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(13);
    editor.insert("!");
    editor.set_selection(0, 3);
    assert_eq!(editor.selected_text().as_deref(), Some("one"));
    assert!(editor.undo());
    assert_eq!(editor.selected_text(), None);
    Ok(())
}

#[test]
fn undo_and_redo_report_the_cursor_then_the_content_and_nothing_without_history() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    let (cursors, contents) = record(editor);
    assert!(editor.undo());
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    editor.set_cursor_offset(3);
    editor.insert("X");
    seen(&cursors, &contents);
    assert!(editor.undo());
    assert_eq!(seen(&cursors, &contents), (vec![(0, 3)], 1));
    assert!(editor.redo());
    assert_eq!(seen(&cursors, &contents), (vec![(0, 4)], 1));
    Ok(())
}

#[test]
fn the_input_undoes_and_redoes_its_own_edits() -> TestResult {
    let mut field = input();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(11);
    editor.insert("!");
    assert!(editor.undo());
    assert_eq!(editor.plain_text(), HELLO);
    assert!(editor.redo());
    assert_eq!(editor.plain_text(), "hello world!");
    Ok(())
}

#[test]
fn replace_text_keeps_the_undo_history_as_one_step() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    let (cursors, contents) = record(editor);
    editor.replace_text("new\ntext");
    assert_eq!(editor.plain_text(), "new\ntext");
    assert_eq!(editor.cursor_offset(), 0);
    assert_eq!(seen(&cursors, &contents), (vec![(0, 0)], 1));
    assert!(editor.undo());
    assert_eq!(editor.plain_text(), LINES);
    assert!(editor.redo());
    assert_eq!(editor.plain_text(), "new\ntext");
    Ok(())
}

#[test]
fn the_input_replace_text_drops_line_breaks_and_can_be_undone() -> TestResult {
    let mut field = input();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.replace_text("a\nb");
    assert_eq!(editor.plain_text(), "ab");
    assert_eq!(editor.line_count(), 1);
    assert!(editor.undo());
    assert_eq!(editor.plain_text(), HELLO);
    Ok(())
}

#[test]
fn clear_empties_the_text_and_reports_only_a_real_change() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(6);
    let (cursors, contents) = record(editor);
    editor.clear();
    assert_eq!(editor.plain_text(), "");
    assert_eq!(editor.line_count(), 1);
    assert_eq!(editor.cursor_offset(), 0);
    assert_eq!(seen(&cursors, &contents), (vec![(0, 0)], 1));
    editor.clear();
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    Ok(())
}

#[test]
fn delete_range_removes_text_and_puts_the_cursor_at_the_start() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(12);
    let (cursors, contents) = record(editor);
    // Line 0 column 1 is offset 1; line 1 column 2 is offset 6.
    editor.delete_range(0, 1, 1, 2);
    assert_eq!(editor.plain_text(), "oo\nthree");
    assert_eq!(editor.cursor_offset(), 1);
    assert_eq!(seen(&cursors, &contents), (vec![(0, 1)], 1));
    // An empty range changes nothing and reports nothing.
    editor.delete_range(1, 2, 1, 2);
    assert_eq!(editor.plain_text(), "oo\nthree");
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    Ok(())
}

#[test]
fn the_input_deletes_a_range_on_its_only_line() -> TestResult {
    let mut field = input();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.delete_range(0, 0, 0, 6);
    assert_eq!(editor.plain_text(), "world");
    assert_eq!(editor.cursor_offset(), 0);
    Ok(())
}

#[test]
fn text_range_reads_the_characters_between_two_offsets() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    assert_eq!(editor.text_range(2, 9), "e\ntwo\nt");
    assert_eq!(editor.text_range(0, 3), "one");
    // Upstream returns "" when the start is not before the end.
    assert_eq!(editor.text_range(5, 5), "");
    assert_eq!(editor.text_range(9, 2), "");
    // An end past the text stops at the end of the text.
    assert_eq!(editor.text_range(10, 100), "ree");
    let line = input();
    assert_eq!(line.text_range(6, 11), "world");
    Ok(())
}

#[test]
fn text_range_by_coords_reads_between_two_line_and_column_positions() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    // Line 0 column 1 is offset 1; line 2 column 2 is offset 10.
    assert_eq!(editor.text_range_by_coords(0, 1, 2, 2), "ne\ntwo\nth");
    assert_eq!(editor.text_range_by_coords(1, 0, 1, 3), "two");
    let mut line = input();
    assert_eq!(line.text_range_by_coords(0, 0, 0, 5), "hello");
    // Reading reports nothing and changes nothing.
    let (cursors, contents) = record(&mut line);
    assert_eq!(line.text_range(0, 5), "hello");
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    assert_eq!(line.plain_text(), HELLO);
    Ok(())
}
