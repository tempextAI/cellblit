//! Behaviour tests for [`EditBufferRenderable::submit`],
//! [`EditBufferRenderable::set_on_submit`] and
//! [`EditBufferRenderable::handle_paste`], after `submit`, `onSubmit` and
//! `handlePaste` in `src/renderables/Textarea.ts` and
//! `src/renderables/Input.ts` of `anomalyco/opentui`.

use std::cell::Cell;
use std::error::Error;
use std::rc::Rc;

use super::*;
use crate::input::PasteEvent;
use crate::retained::{InputOptions, RenderableOptions, TextareaAction, TextareaOptions};

type TestResult = Result<(), Box<dyn Error>>;

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn textarea(text: &str) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(30, 4),
        TextareaOptions {
            common: InputOptions {
                value: text.into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

fn field(value: &str, max_length: Option<usize>) -> InputRenderable {
    InputRenderable::new(
        "field",
        sized(30, 1),
        InputOptions {
            value: value.into(),
            max_length,
            ..Default::default()
        },
    )
}

/// A submit callback that adds one to the returned counter for each call.
fn counting_submit(editor: &mut dyn EditBufferRenderable) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0u32));
    let sink = Rc::clone(&count);
    editor.set_on_submit(Some(Box::new(move |_event: &SubmitEvent| {
        sink.set(sink.get() + 1);
    })));
    count
}

/// A content-change callback that adds one to the returned counter for each
/// call.
fn counting_content(editor: &mut dyn EditBufferRenderable) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0u32));
    let sink = Rc::clone(&count);
    editor.set_on_content_change(Some(Box::new(move |_event: &ContentChangeEvent| {
        sink.set(sink.get() + 1);
    })));
    count
}

fn paste(content: &str) -> PasteEvent {
    PasteEvent {
        content: content.to_owned(),
    }
}

#[test]
fn textarea_submit_returns_true_and_calls_the_callback_once_per_call() -> TestResult {
    let mut editor = textarea("note");
    let count = counting_submit(&mut editor);
    assert_eq!(count.get(), 0, "setting the callback does not call it");
    assert!(editor.submit());
    assert_eq!(count.get(), 1);
    assert!(editor.submit());
    assert_eq!(count.get(), 2);
    assert_eq!(editor.plain_text(), "note", "submit leaves the text");
    Ok(())
}

#[test]
fn textarea_submit_without_a_callback_returns_true() -> TestResult {
    let mut editor = textarea("note");
    editor.set_cursor_offset(2);
    assert!(editor.submit());
    assert_eq!(editor.plain_text(), "note");
    assert_eq!(editor.cursor_offset(), 2);
    Ok(())
}

#[test]
fn apply_action_submit_on_a_textarea_calls_the_callback() -> TestResult {
    let mut editor = textarea("note");
    let count = counting_submit(&mut editor);
    assert!(editor.apply_action(TextareaAction::Submit));
    assert_eq!(count.get(), 1);
    assert_eq!(editor.plain_text(), "note");
    Ok(())
}

#[test]
fn input_submit_returns_true_and_does_not_call_the_submit_callback() -> TestResult {
    let mut input = field("name", None);
    let count = counting_submit(&mut input);
    assert!(input.submit());
    assert!(input.apply_action(TextareaAction::Submit));
    assert_eq!(
        count.get(),
        0,
        "an input's submit skips the submit callback"
    );
    assert_eq!(input.plain_text(), "name");
    Ok(())
}

#[test]
fn set_on_submit_none_removes_the_callback() -> TestResult {
    let mut editor = textarea("note");
    let count = counting_submit(&mut editor);
    assert!(editor.submit());
    assert_eq!(count.get(), 1);
    editor.set_on_submit(None);
    assert!(
        editor.submit(),
        "submit still returns true without a callback"
    );
    assert_eq!(count.get(), 1, "the removed callback is not called");
    Ok(())
}

#[test]
fn textarea_paste_strips_escape_sequences_and_keeps_line_breaks() -> TestResult {
    let mut editor = textarea("[]");
    editor.set_cursor_offset(1);
    let changes = counting_content(&mut editor);
    editor.handle_paste(&paste("a\x1b[31mb\x1b[0m\nc"));
    assert_eq!(editor.plain_text(), "[ab\nc]");
    assert_eq!(editor.cursor_offset(), 5, "the cursor follows the paste");
    assert_eq!(changes.get(), 1);
    Ok(())
}

#[test]
fn input_paste_removes_carriage_returns_and_line_feeds() -> TestResult {
    let mut input = field("<>", None);
    input.set_cursor_offset(1);
    let changes = counting_content(&mut input);
    input.handle_paste(&paste("x\r\ny\nz"));
    assert_eq!(input.plain_text(), "<xyz>");
    assert_eq!(input.cursor_offset(), 4, "the cursor follows the paste");
    assert_eq!(changes.get(), 1);
    Ok(())
}

#[test]
fn input_paste_of_only_line_breaks_changes_nothing() -> TestResult {
    let mut input = field("ab", None);
    input.set_cursor_offset(1);
    let changes = counting_content(&mut input);
    input.handle_paste(&paste("\n\r"));
    assert_eq!(input.plain_text(), "ab");
    assert_eq!(input.cursor_offset(), 1);
    assert_eq!(changes.get(), 0, "an empty paste reports no content change");
    Ok(())
}

#[test]
fn input_paste_is_clipped_by_max_length() -> TestResult {
    let mut input = field("", Some(3));
    let changes = counting_content(&mut input);
    input.handle_paste(&paste("abcdef"));
    assert_eq!(input.plain_text(), "abc");
    assert_eq!(input.cursor_offset(), 3);
    assert_eq!(changes.get(), 1);
    Ok(())
}

#[test]
fn set_initial_value_applies_once_to_an_empty_textarea() -> TestResult {
    let mut editor = textarea("");
    assert_eq!(editor.plain_text(), "");
    editor.set_initial_value("abc");
    assert_eq!(editor.plain_text(), "abc", "the first call sets the text");
    editor.set_initial_value("xyz");
    assert_eq!(editor.plain_text(), "abc", "a second call does nothing");
    Ok(())
}

#[test]
fn set_initial_value_does_nothing_after_a_non_empty_value_in_new() -> TestResult {
    let mut editor = textarea("hi");
    assert_eq!(editor.plain_text(), "hi");
    let changes = counting_content(&mut editor);
    editor.set_initial_value("abc");
    assert_eq!(
        editor.plain_text(),
        "hi",
        "a non-empty value in new counts as the initial value"
    );
    assert_eq!(
        changes.get(),
        0,
        "the refused call reports no content change"
    );
    Ok(())
}

#[test]
fn set_text_does_not_use_up_the_initial_value() -> TestResult {
    let mut editor = textarea("");
    assert_eq!(editor.plain_text(), "");
    editor.set_text("q");
    assert_eq!(editor.plain_text(), "q");
    editor.set_initial_value("abc");
    assert_eq!(
        editor.plain_text(),
        "abc",
        "set_text leaves the initial value unused"
    );
    Ok(())
}

#[test]
fn an_empty_initial_value_uses_up_the_setter() -> TestResult {
    let mut editor = textarea("");
    let changes = counting_content(&mut editor);
    editor.set_initial_value("");
    assert_eq!(editor.plain_text(), "");
    assert_eq!(
        changes.get(),
        1,
        "the empty value is set, and set_text reports equal text"
    );
    editor.set_initial_value("x");
    assert_eq!(
        editor.plain_text(),
        "",
        "the empty value used up the setter"
    );
    assert_eq!(changes.get(), 1);
    Ok(())
}

#[test]
fn paste_follows_upstream_conformance_vectors() -> TestResult {
    // Upstream packages/core/src/renderables/paste.conformance.json (GH #87 / PR #2162).
    const ROWS: [(&str, &str, &str, &str); 18] = [
        ("nothing", "", "x", "x"),
        ("plain text", " World", "x World", "x World"),
        (
            "lines",
            "\nLine 2\nLine 3",
            "x\nLine 2\nLine 3",
            "xLine 2Line 3",
        ),
        ("wide characters", " 🌟世界👍", "x 🌟世界👍", "x 🌟世界👍"),
        (
            "control sequences, one cut off",
            "a \x1b[31mred\x1b[0m\x1b[2 q\x1b[31",
            "xa red",
            "xa red",
        ),
        ("form feed and NUL", "a\x0cb\x00c", "xabc", "xabc"),
        (
            "C1 control strings",
            "\x1b]0;title\x07y\u{009d}0;t\u{009c}z\u{0090}q\u{009c}\u{0098}s\u{009c}\u{009e}p\u{009c}\u{009f}a\x07w",
            "xyzw",
            "xyzw",
        ),
        ("a lone ESC", "\x1b", "x", "x"),
        (
            "escapes with a digit or = final byte (DECSC, DECKPAM)",
            "a\x1b7b\x1b=c",
            "xabc",
            "xabc",
        ),
        (
            "ESC-form strings, CSI in C1 form, and a BEL after ESC",
            "a\x1bP1$r\x1b\\b\x1bXs\x1b\\c\x1b(Bd\u{009b}1me\x1b^p\x1b\\\x1b_a\x1b\\\x1b\x07",
            "xabcde",
            "xabcde",
        ),
        (
            "hyperlinks and a cut-off OSC",
            "\x1b]8;;http://x\x1b\\link\x1b]8;;\x1b\\\x1b]0;cut",
            "xlink",
            "xlink",
        ),
        ("NEL and DEL", "p\u{0085}q\x7f", "xpq", "xpq"),
        ("tab and CR LF", "\ty\r\nz", "x\ty\nz", "x\tyz"),
        (
            "every other C0 control",
            "a\x00\x01\x02\x03\x04\x05\x06\x07\x08\x0b\x0c\x0e\x0f\x10\x11\x12\x13\x14\x15\x16\x17\x18\x19\x1a\x1c\x1d\x1e\x1fb",
            "xab",
            "xab",
        ),
        (
            "C1 controls that open no sequence",
            "a\u{0080}\u{0081}\u{0082}\u{0083}\u{0084}\u{0085}\u{0086}\u{0087}\u{0088}\u{0089}\u{008a}\u{008b}\u{008c}\u{008d}\u{008e}\u{008f}\u{0091}\u{0092}\u{0093}\u{0094}\u{0095}\u{0096}\u{0097}\u{0099}\u{009a}\u{009c}b",
            "xab",
            "xab",
        ),
        (
            "a control character ends an escape before it goes",
            "\x1b\x00[31m",
            "x[31m",
            "x[31m",
        ),
        (
            "U+200B, U+FEFF and U+00AD (format characters) stay",
            "a\u{200b}b\u{feff}c\u{00ad}d",
            "xa\u{200b}b\u{feff}c\u{00ad}d",
            "xa\u{200b}b\u{feff}c\u{00ad}d",
        ),
        (
            "lone CRs end lines, U+2028 and U+2029 stay",
            "a\rb\u{2028}c\u{2029}d\re\r\r\nf",
            "xa\nb\u{2028}c\u{2029}d\ne\n\nf",
            "xab\u{2028}c\u{2029}def",
        ),
    ];

    for (name, pasted, expected_textarea, expected_input) in ROWS {
        let mut area = textarea("x");
        area.set_cursor_offset(1);
        area.handle_paste(&paste(pasted));
        assert_eq!(
            area.plain_text(),
            expected_textarea,
            "textarea paste row `{name}` mismatch"
        );

        let mut input = field("x", None);
        input.set_cursor_offset(1);
        input.handle_paste(&paste(pasted));
        assert_eq!(
            input.plain_text(),
            expected_input,
            "input paste row `{name}` mismatch"
        );
    }

    // Negative control: bracketed paste drops a leading UTF-8 BOM while keeping
    // raw bytes in PasteRecord.
    let record = crate::input::PasteRecord::from_bytes(b"\xef\xbb\xbfok".to_vec(), None)?;
    assert_eq!(record.bytes, b"\xef\xbb\xbfok");
    let mut input = field("x", None);
    input.set_cursor_offset(1);
    input.handle_paste(&record.event);
    assert_eq!(input.plain_text(), "xok");
    Ok(())
}

#[test]
fn set_and_insert_keep_controls_as_notation_without_raw_frame_controls() -> TestResult {
    use crate::buffer::OptimizedBuffer;
    use crate::retained::Renderable;

    // Upstream packages/core/src/renderables/editor-controls.conformance.json (GH #87 / PR #2163).
    const ROWS: [(&str, &str, &str, &str, &str); 10] = [
        (
            "form feed and NEL",
            "input",
            "constructor",
            "a\x0cb\u{0085}c",
            "a\x0cb\u{0085}c!",
        ),
        (
            "form feed and NEL",
            "input",
            "value",
            "a\x0cb\u{0085}c",
            "a\x0cb\u{0085}c!",
        ),
        ("wide characters", "input", "constructor", "日本", "日本!"),
        (
            "NUL before wide characters",
            "input",
            "value",
            "\x00日本",
            "\x00日本!",
        ),
        (
            "controls fill maxLength",
            "input",
            "value",
            "a\x0cb\u{0085}c\x7f",
            "a\x0cb\u{0085}c\x7f",
        ),
        (
            "an escape sequence counts each character",
            "input",
            "value",
            "\x1b[31mred",
            "\x1b[31mr",
        ),
        (
            "an insert drops line breaks and keeps BEL",
            "input",
            "insert",
            "a\r\nb\x07",
            "ab\x07!",
        ),
        (
            "BEL, ESC, form feed and NEL",
            "textarea",
            "value",
            "A\x07B\x1bC\x0cD\u{0085}E",
            "A\x07B\x1bC\x0cD\u{0085}E!",
        ),
        (
            "BEL, ESC, form feed and NEL",
            "textarea",
            "insert",
            "A\x07B\x1bC\x0cD\u{0085}E",
            "A\x07B\x1bC\x0cD\u{0085}E!",
        ),
        (
            "an OSC sequence and a tab",
            "textarea",
            "insert",
            "\x1b]0;t\x07\tx",
            "\x1b]0;t\x07\tx!",
        ),
    ];

    for (name, widget, path, text, expected) in ROWS {
        let actual = match (widget, path) {
            ("input", "constructor") => {
                let mut input = field(text, Some(6));
                input.goto_buffer_end();
                input.insert("!");
                input.plain_text()
            }
            ("input", "value") => {
                let mut input = field("", Some(6));
                input.set_text(text);
                input.goto_buffer_end();
                input.insert("!");
                input.plain_text()
            }
            ("input", "insert") => {
                let mut input = field("", Some(6));
                input.insert(text);
                input.insert("!");
                input.plain_text()
            }
            ("textarea", "value") => {
                let mut area = textarea("");
                area.set_text(text);
                area.goto_buffer_end();
                area.insert("!");
                area.plain_text()
            }
            _ => {
                let mut area = textarea("");
                area.insert(text);
                area.insert("!");
                area.plain_text()
            }
        };
        assert_eq!(
            actual, expected,
            "editor-controls row `{name}` ({widget} {path})"
        );
    }

    // Rendered frame shows controls as notation (`^G`, `^[`, `^L`, `<85>`) and
    // emits zero raw control characters into cells.
    let mut area = TextareaRenderable::new(
        "ctrl_frame",
        RenderableOptions {
            width: Some(30),
            height: Some(2),
            ..Default::default()
        },
        TextareaOptions::default(),
    );
    area.set_text("A\x07B\x1bC\x0cD\u{0085}E");
    let mut buf = OptimizedBuffer::new(30, 2);
    area.render(&mut buf, 0.0);
    let mut row = String::new();
    for x in 0..30 {
        if let Some(cell) = buf.get(x, 0)
            && let Some(ch) = cell.content.as_char()
        {
            assert!(
                !ch.is_control(),
                "raw control character {ch:?} reached rendered cell at col {x}"
            );
            row.push(ch);
        }
    }
    assert!(
        row.contains("A^GB^[C^LD<85>E"),
        "expected control notation in rendered frame, got {row:?}"
    );
    Ok(())
}

#[test]
fn set_initial_value_reports_a_content_change_for_the_first_call_only() -> TestResult {
    let mut editor = textarea("");
    let changes = counting_content(&mut editor);
    assert_eq!(changes.get(), 0, "setting the callback does not call it");
    editor.set_initial_value("abc");
    assert_eq!(
        changes.get(),
        1,
        "the first call reports one content change"
    );
    editor.set_initial_value("xyz");
    assert_eq!(changes.get(), 1, "the second call reports nothing");
    assert_eq!(editor.plain_text(), "abc");
    Ok(())
}
