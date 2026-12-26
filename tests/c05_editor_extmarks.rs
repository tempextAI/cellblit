use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use cellblit::{
    EditBuffer, EditorView, ExtmarkOptions, WidthMethod, create_extmarks_controller,
    measure_edit_text,
};

/// A cursor change records one pending scroll. It does not reflow the editor
/// until a visual read needs the result, so a burst of edits settles once.
#[test]
fn cursor_changes_defer_scroll_until_a_visual_read() {
    let view = editor_at_last_line();
    assert_eq!(view.scroll(), (0, 0), "the edit must not scroll eagerly");

    let cursor = view.visual_cursor(5, 3);
    assert_eq!(cursor.logical_row, 8);
    assert_settled(&view);
}

fn editor_at_last_line() -> EditorView {
    let mut view = EditorView::new(EditBuffer::with_text(
        "0 line\n1 line\n2 line\n3 line\n4 line\n5 line\n6 line\n7 line\n8 line",
    ));
    view.set_viewport(0, 0, 5, 3);
    view.edit_buffer_mut().set_cursor_by_offset(8 * 7 + 3);
    view
}

fn assert_settled(view: &EditorView) {
    assert!(
        view.scroll().1 >= 6,
        "the layout read must settle the pending scroll"
    );
}

/// Every layout-facing read uses the same pending scroll. The first one
/// settles it, so later reads use the viewport that the cursor made visible.
#[test]
fn viewport_and_line_info_reads_settle_a_pending_scroll() {
    let view = editor_at_last_line();
    let _ = view.viewport();
    assert_settled(&view);

    let view = editor_at_last_line();
    let _ = view.line_info(5, 3);
    assert_settled(&view);
}

/// Pure measurement uses an edit buffer's control notation and fixed tab
/// cells, but it does not allocate, mutate, or require a live editor.
#[test]
fn pure_edit_measurement_matches_a_buffer_without_changing_it() {
    let cases = [
        ("", 0),
        ("a\u{c}b\0c\u{7f}", 9),
        ("\u{85}\u{9f}", 8),
        ("a\tb", 10),
        ("a\r\nb\rc\n", 6),
    ];

    let mut buffer = EditBuffer::with_text("kept");
    buffer.buffer_mut().set_tab_width(8);
    for (text, expected) in cases {
        assert_eq!(
            measure_edit_text(text, WidthMethod::WcWidth, Some(8)),
            expected,
            "pure {text:?}"
        );
        assert_eq!(buffer.measure_text(text), expected, "buffer {text:?}");
    }
    assert_eq!(buffer.text(), "kept");
}

/// Extmark edits inspect cursor boundaries and the buffer end without cursor
/// moves. One backspace therefore emits one cursor and one content callback.
#[test]
fn extmark_edit_does_not_emit_extra_cursor_callbacks() {
    let cursor_events = Arc::new(AtomicUsize::new(0));
    let content_events = Arc::new(AtomicUsize::new(0));
    let mut buffer = EditBuffer::with_text("abcdef");
    buffer.set_cursor_by_offset(3);
    {
        let cursor_events = Arc::clone(&cursor_events);
        buffer.set_on_cursor_change(Some(Box::new(move |_| {
            cursor_events.fetch_add(1, Ordering::Relaxed);
        })));
    }
    {
        let content_events = Arc::clone(&content_events);
        buffer.set_on_content_change(Some(Box::new(move || {
            content_events.fetch_add(1, Ordering::Relaxed);
        })));
    }

    let mut marks = create_extmarks_controller(EditorView::new(buffer));
    marks.create(ExtmarkOptions::new(1, 5));
    marks.delete_char_backward();

    assert_eq!(marks.view().edit_buffer().text(), "abdef");
    assert_eq!(cursor_events.load(Ordering::Relaxed), 1);
    assert_eq!(content_events.load(Ordering::Relaxed), 1);
}
