//! Behaviour tests for the line and buffer moves and deletes of
//! [`EditBufferRenderable`]. Each expected value is worked out by hand from
//! upstream's `renderables/EditBufferRenderable.ts`.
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

fn input_with(value: &str, max_length: Option<usize>) -> InputRenderable {
    InputRenderable::new(
        "input",
        sized(20, 1),
        InputOptions {
            value: value.into(),
            max_length,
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
fn the_text_area_goes_to_a_line_and_to_both_ends_of_the_text() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(6);
    assert!(editor.goto_line(1));
    assert_eq!(editor.cursor_offset(), 4);
    assert!(editor.goto_line(2));
    assert_eq!(editor.cursor_offset(), 8);
    // A line past the last one puts the cursor at the end of the text.
    assert!(editor.goto_line(99));
    assert_eq!(editor.cursor_offset(), 13);
    assert!(editor.goto_buffer_home());
    assert_eq!(editor.cursor_offset(), 0);
    assert!(editor.goto_buffer_end());
    assert_eq!(editor.cursor_offset(), 13);
    // Already there, so nothing moved.
    assert!(!editor.goto_buffer_end());
    Ok(())
}

#[test]
fn buffer_home_and_end_collapse_a_selection_instead_of_jumping() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_selection(2, 6);
    assert!(editor.goto_buffer_home());
    assert_eq!(editor.cursor_offset(), 2);
    assert_eq!(editor.selected_text(), None);
    editor.set_selection(2, 6);
    assert!(editor.goto_buffer_end());
    assert_eq!(editor.cursor_offset(), 6);
    assert_eq!(editor.selected_text(), None);
    Ok(())
}

#[test]
fn the_input_has_only_line_zero() -> TestResult {
    let mut field = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(5);
    assert!(!editor.goto_line(3));
    assert_eq!(editor.cursor_offset(), 5);
    assert!(editor.goto_line(0));
    assert_eq!(editor.cursor_offset(), 0);
    assert!(editor.goto_buffer_end());
    assert_eq!(editor.cursor_offset(), 11);
    assert!(editor.goto_buffer_home());
    assert_eq!(editor.cursor_offset(), 0);
    Ok(())
}

#[test]
fn deletes_to_the_line_edges_in_the_text_area() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(6);
    assert!(editor.delete_to_line_start());
    assert_eq!(editor.plain_text(), "one\no\nthree");
    // At column 0 of a later line, the line break before the cursor goes.
    editor.set_cursor_offset(4);
    assert!(editor.delete_to_line_start());
    assert_eq!(editor.plain_text(), "oneo\nthree");
    editor.set_cursor_offset(0);
    assert!(!editor.delete_to_line_start());
    editor.set_cursor_offset(1);
    assert!(editor.delete_to_line_end());
    assert_eq!(editor.plain_text(), "o\nthree");
    // The cursor is at the end of the line already.
    assert!(!editor.delete_to_line_end());
    assert_eq!(editor.plain_text(), "o\nthree");
    Ok(())
}

#[test]
fn deletes_to_the_line_edges_in_the_input() -> TestResult {
    let mut field = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(5);
    assert!(editor.delete_to_line_start());
    assert_eq!(editor.plain_text(), " world");
    assert!(!editor.delete_to_line_start());
    editor.set_cursor_offset(3);
    assert!(editor.delete_to_line_end());
    assert_eq!(editor.plain_text(), " wo");
    assert!(!editor.delete_to_line_end());
    Ok(())
}

#[test]
fn delete_line_removes_the_line_and_its_break() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(5);
    assert!(editor.delete_line());
    assert_eq!(editor.plain_text(), "one\nthree");
    editor.set_cursor_offset(6);
    assert!(editor.delete_line());
    assert_eq!(editor.plain_text(), "one\n");
    let mut single = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut single;
    assert!(editor.delete_line());
    assert_eq!(editor.plain_text(), "");
    assert!(!editor.delete_line());
    Ok(())
}

#[test]
fn insert_char_replaces_a_selection_and_the_input_refuses_a_line_break() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(3);
    assert!(editor.insert_char("X"));
    assert_eq!(editor.plain_text(), "oneX\ntwo\nthree");
    editor.set_selection(0, 4);
    assert!(editor.insert_char("Z"));
    assert_eq!(editor.plain_text(), "Z\ntwo\nthree");
    assert!(editor.insert_char("\n"));
    assert_eq!(editor.line_count(), 4);
    let mut single = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut single;
    assert!(!editor.insert_char("\n"));
    assert_eq!(editor.plain_text(), HELLO);
    let mut full = input_with("abc", Some(3));
    let editor: &mut dyn EditBufferRenderable = &mut full;
    assert!(!editor.insert_char("x"));
    assert_eq!(editor.plain_text(), "abc");
    Ok(())
}

#[test]
fn delete_selection_returns_false_without_a_selection() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    assert!(!editor.delete_selection());
    assert_eq!(editor.plain_text(), LINES);
    editor.set_selection(4, 7);
    assert!(editor.delete_selection());
    assert_eq!(editor.plain_text(), "one\n\nthree");
    assert_eq!(editor.selected_text(), None);
    let mut single = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut single;
    editor.set_selection(0, 6);
    assert!(editor.delete_selection());
    assert_eq!(editor.plain_text(), "world");
    Ok(())
}

#[test]
fn new_line_splits_the_text_area_and_the_input_refuses() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(3);
    assert!(editor.new_line());
    assert_eq!(editor.plain_text(), "one\n\ntwo\nthree");
    assert_eq!(editor.cursor_offset(), 4);
    assert_eq!(editor.line_count(), 4);
    let mut single = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut single;
    assert!(!editor.new_line());
    assert_eq!(editor.plain_text(), HELLO);
    assert_eq!(editor.line_count(), 1);
    Ok(())
}

#[test]
fn moves_report_the_cursor_and_edits_report_the_cursor_then_the_content() -> TestResult {
    let mut field = area();
    let editor: &mut dyn EditBufferRenderable = &mut field;
    let (cursors, contents) = record(editor);
    assert!(editor.goto_line(1));
    assert_eq!(seen(&cursors, &contents), (vec![(1, 0)], 0));
    assert!(editor.goto_buffer_end());
    assert_eq!(seen(&cursors, &contents), (vec![(2, 5)], 0));
    editor.set_cursor_offset(5);
    seen(&cursors, &contents);
    assert!(editor.delete_to_line_end());
    assert_eq!(seen(&cursors, &contents), (vec![(1, 1)], 1));
    // An edit that changes nothing reports nothing.
    assert!(!editor.delete_to_line_end());
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    assert!(!editor.delete_selection());
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    editor.set_cursor_offset(0);
    seen(&cursors, &contents);
    assert!(!editor.delete_to_line_start());
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    assert!(editor.new_line());
    assert_eq!(seen(&cursors, &contents), (vec![(1, 0)], 1));
    Ok(())
}

#[test]
fn the_input_reports_nothing_for_a_refused_line_break_or_a_refused_line() -> TestResult {
    let mut field = input_with(HELLO, None);
    let editor: &mut dyn EditBufferRenderable = &mut field;
    editor.set_cursor_offset(4);
    let (cursors, contents) = record(editor);
    assert!(!editor.new_line());
    assert!(!editor.insert_char("\n"));
    assert!(!editor.goto_line(2));
    assert_eq!(seen(&cursors, &contents), (vec![], 0));
    assert!(editor.delete_line());
    assert_eq!(seen(&cursors, &contents), (vec![(0, 0)], 1));
    Ok(())
}
