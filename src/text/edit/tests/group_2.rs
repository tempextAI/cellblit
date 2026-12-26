use super::*;

// --- Word and line ranges at an offset (upstream #74, PR #1229) ---

/// A double click anywhere in a word must select the whole word, so the
/// range has to grow in both directions from the clicked offset rather
/// than starting there.
#[test]
fn test_word_range_at_word_start_and_mid_word_agree() {
    let edit = EditBuffer::with_text("hello world");

    assert_eq!(
        edit.word_range_at(0),
        Some((0, 5)),
        "clicked the first letter"
    );
    assert_eq!(edit.word_range_at(3), Some((0, 5)), "clicked mid-word");
    assert_eq!(
        edit.word_range_at(4),
        Some((0, 5)),
        "clicked the last letter"
    );
    assert_eq!(
        edit.word_range_at(6),
        Some((6, 11)),
        "clicked the second word"
    );
}

/// A double click on a gap must select nothing. Snapping to a neighbouring
/// word would select text the user never pointed at.
#[test]
fn test_word_range_at_whitespace_is_none() {
    let edit = EditBuffer::with_text("hello world");
    assert_eq!(edit.word_range_at(5), None);
}

/// Clicking past the last character of a line lands on the newline, and on
/// the buffer end for the last line. Neither is a word.
#[test]
fn test_word_range_at_end_of_line_is_none() {
    let edit = EditBuffer::with_text("hi\nthere");

    assert_eq!(edit.word_range_at(2), None, "the newline itself");
    assert_eq!(edit.word_range_at(8), None, "one past the buffer end");
}

/// The word rule is the crate's existing one, so `_` joins a word and
/// punctuation splits it. Selecting `foo_bar` as one identifier and `baz`
/// on its own is the behaviour a code editor needs.
#[test]
fn test_word_range_at_underscore_joins_punctuation_splits() {
    let edit = EditBuffer::with_text("foo_bar-baz");

    assert_eq!(edit.word_range_at(1), Some((0, 7)));
    assert_eq!(edit.word_range_at(7), None, "the hyphen is a boundary");
    assert_eq!(edit.word_range_at(9), Some((8, 11)));
}

/// CJK text has no spaces, so the alphanumeric rule is what makes a run of
/// Han characters selectable as a word at all.
#[test]
fn test_word_range_at_cjk_run() {
    let edit = EditBuffer::with_text("日本語 text");
    assert_eq!(edit.word_range_at(1), Some((0, 3)));
}

/// A triple click selects the line, and the terminator is left out so that
/// typing over the selection replaces the line instead of joining it with
/// the next one.
#[test]
fn test_line_range_at_excludes_the_newline() {
    let edit = EditBuffer::with_text("first\nsecond\nthird");

    assert_eq!(edit.line_range_at(2), (0, 5));
    assert_eq!(edit.line_range_at(6), (6, 12));
}

/// The last line has no terminator, so the range must stop at the buffer
/// end rather than running one character past it.
#[test]
fn test_line_range_at_last_line_without_trailing_newline() {
    let edit = EditBuffer::with_text("first\nlast");

    assert_eq!(edit.line_range_at(8), (6, 10));
    assert_eq!(edit.line_range_at(10), (6, 10), "offset at the buffer end");
    assert_eq!(
        edit.line_range_at(99),
        (6, 10),
        "offset past the buffer end"
    );
}

/// A buffer that ends in a newline has an empty final line; a click there
/// selects an empty range instead of the line above.
#[test]
fn test_line_range_at_empty_last_line() {
    let edit = EditBuffer::with_text("first\n");
    assert_eq!(edit.line_range_at(6), (6, 6));
}

/// Windows text keeps the carriage return out of the selection, or a
/// triple-click copy carries an invisible character into the clipboard.
#[test]
fn test_line_range_at_strips_carriage_return() {
    let edit = EditBuffer::with_text("first\r\nsecond");
    assert_eq!(edit.line_range_at(1), (0, 5));
}

/// The tags and cursor records the callbacks of one buffer send.
type EventLog = (
    std::sync::mpsc::Receiver<&'static str>,
    std::sync::mpsc::Receiver<CursorPosition>,
);

/// Set both callbacks on `edit`: each sends a tag to the log, and the
/// cursor callback also sends the record it saw.
fn record_events(edit: &mut EditBuffer) -> EventLog {
    let (tag_sender, tags) = std::sync::mpsc::channel();
    let (position_sender, positions) = std::sync::mpsc::channel();
    let cursor_tags = tag_sender.clone();
    edit.set_on_cursor_change(Some(Box::new(move |position: &CursorPosition| {
        // The receivers live for the whole test, so a failed send cannot matter.
        let _ = cursor_tags.send("cursor");
        let _ = position_sender.send(*position);
    })));
    edit.set_on_content_change(Some(Box::new(move || {
        let _ = tag_sender.send("content");
    })));
    (tags, positions)
}

/// An insert reports the cursor after the edit, then the content.
#[test]
fn test_edit_events_insert_reports_cursor_then_content() -> Result<(), String> {
    let mut edit = EditBuffer::with_text("ab");
    edit.set_cursor_by_offset(0);
    let (tags, positions) = record_events(&mut edit);
    edit.insert("x");
    let log: Vec<&str> = tags.try_iter().collect();
    let seen: Vec<CursorPosition> = positions.try_iter().collect();
    assert_eq!(log, ["cursor", "content"]);
    assert_eq!(edit.text(), "xab");
    let first = seen.first().ok_or("no cursor record")?;
    assert_eq!((first.row, first.col, first.offset), (0, 1, 1));
    assert_eq!(seen.len(), 1);
    Ok(())
}

/// A cursor move reports the cursor only.
#[test]
fn test_edit_events_move_right_reports_cursor_only() -> Result<(), String> {
    let mut edit = EditBuffer::with_text("ab");
    edit.set_cursor_by_offset(0);
    let (tags, positions) = record_events(&mut edit);
    edit.move_right();
    let log: Vec<&str> = tags.try_iter().collect();
    let seen: Vec<CursorPosition> = positions.try_iter().collect();
    assert_eq!(log, ["cursor"]);
    let first = seen.first().ok_or("no cursor record")?;
    assert_eq!(first.offset, 1);
    assert_eq!(edit.text(), "ab");
    Ok(())
}

/// An undo reports an edit; an undo with no history reports nothing.
#[test]
fn test_edit_events_undo_reports_an_edit() -> Result<(), String> {
    let mut edit = EditBuffer::with_text("ab");
    edit.set_cursor_by_offset(0);
    let (tags, _positions) = record_events(&mut edit);
    edit.insert("x");
    let before: Vec<&str> = tags.try_iter().collect();
    assert_eq!(before, ["cursor", "content"]);
    assert!(edit.undo());
    let after_undo: Vec<&str> = tags.try_iter().collect();
    assert_eq!(after_undo, ["cursor", "content"]);
    assert_eq!(edit.text(), "ab");
    assert!(!edit.undo());
    assert_eq!(tags.try_iter().count(), 0);
    Ok(())
}

/// With no callbacks an edit still works, and a removed content callback
/// no longer runs.
#[test]
fn test_edit_events_unset_and_removed_callbacks() -> Result<(), String> {
    let mut edit = EditBuffer::with_text("ab");
    edit.set_cursor_by_offset(0);
    edit.insert("x");
    assert_eq!(edit.text(), "xab");
    let (tags, _positions) = record_events(&mut edit);
    edit.set_on_content_change(None);
    edit.insert("y");
    let log: Vec<&str> = tags.try_iter().collect();
    assert_eq!(log, ["cursor"]);
    assert_eq!(edit.text(), "xyab");
    Ok(())
}
