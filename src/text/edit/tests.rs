use super::*;
use std::fmt::Write;

mod group_0;
mod group_1;
mod group_2;

#[test]
fn replace_text_preserves_undo_history_unlike_set_text() -> Result<(), &'static str> {
    use std::sync::{Arc, Mutex};

    let mut eb = EditBuffer::with_text("initial");
    eb.move_to_line_end();
    eb.insert(" edit");
    assert_eq!(eb.text(), "initial edit");

    let events: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
    let cursor_events = Arc::clone(&events);
    eb.set_on_cursor_change(Some(Box::new(move |_| {
        if let Ok(mut guard) = cursor_events.lock() {
            guard.push("cursor");
            drop(guard);
        }
    })));
    let content_events = Arc::clone(&events);
    eb.set_on_content_change(Some(Box::new(move || {
        if let Ok(mut guard) = content_events.lock() {
            guard.push("content");
            drop(guard);
        }
    })));

    eb.replace_text("replaced\nline");
    assert_eq!(eb.text(), "replaced\nline");
    assert_eq!(eb.cursor(), Cursor::start());
    assert!(eb.can_undo());

    let seen = {
        let guard = events.lock().map_err(|_| "event lock poisoned")?;
        let copy = guard.clone();
        drop(guard);
        copy
    };
    assert_eq!(seen, vec!["cursor", "content"]);

    // First undo reverts replace_text in one step, preserving the earlier edit.
    assert!(eb.undo());
    assert_eq!(eb.text(), "initial edit");
    // Second undo reverts the earlier insert, proving prior history stayed intact.
    assert!(eb.undo());
    assert_eq!(eb.text(), "initial");
    assert!(!eb.can_undo());

    // Redo steps back through both edits.
    assert!(eb.redo());
    assert_eq!(eb.text(), "initial edit");
    assert!(eb.redo());
    assert_eq!(eb.text(), "replaced\nline");

    // Negative control: set_text resets history completely.
    eb.set_text("reset");
    assert_eq!(eb.text(), "reset");
    assert_eq!(eb.cursor(), Cursor::start());
    assert!(!eb.can_undo());
    assert!(!eb.can_redo());
    assert!(!eb.undo());
    Ok(())
}

#[test]
fn logical_cursor_round_trips_and_saturates_overflow() {
    let mut eb = EditBuffer::with_text("ab\ncde");
    eb.move_to(1, 2);

    let logical = LogicalCursor::from_edit_buffer(&eb);
    assert_eq!(logical, LogicalCursor::new(1, 2, 5));
    assert_eq!(Cursor::from(logical), eb.cursor());
    assert_eq!(CursorPosition::from(logical), eb.get_cursor_position());
    assert_eq!(LogicalCursor::from(eb.cursor()), logical);

    // Negative control: coordinates beyond u32::MAX saturate rather than wrapping.
    if usize::BITS > 32 {
        let huge = Cursor::new(usize::MAX, usize::MAX, usize::MAX);
        let saturated = LogicalCursor::from(huge);
        assert_eq!(saturated, LogicalCursor::new(u32::MAX, u32::MAX, u32::MAX));
    }
}
