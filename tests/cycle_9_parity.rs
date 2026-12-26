//! Behavioral parity tests for Cycle 9 (GH #80 / upstream PRs #2094, #2104, #2111, #2113):
//! - `EditBuffer` natively owns offset-based extmarks (`add_mark`, `remove_mark`, `clear_marks`,
//!   `marks`, `mark`, `virtual_marks`, `marks_at_offset`, `marks_for_type_id`, `get_highlights`).
//! - Undo and redo restore deleted marks with their original IDs and ranges; IDs are monotonic
//!   and never reused.
//! - Offsets past the text end clamp to the text end; malformed ranges (`start > end`) return
//!   `ExtmarkId::new(0)` without storing a mark.
//! - Queries return `(start, id)` order.
//! - Partial edits (insert strictly inside or partial overlapping delete) drop virtual marks
//!   while plain marks shrink/grow, and undo restores dropped virtual marks.
//! - Atomic mark cursor rules (`EditCursorFlags::ATOMIC`, `KEEP_OUTSIDE`, `CURSOR_OFFSET_ATOMIC`).
//! - `ExtmarksController::destroy()` leaves marks in `EditBuffer`, and plain edits with no marks
//!   skip mark highlight work.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cellblit::Style;
use cellblit::highlight::SyntaxStyleRegistry;
use cellblit::text::{
    EditBuffer, EditCursorFlags, EditorView, ExtmarkId, ExtmarkOptions, WrapMode,
    create_extmarks_controller,
};

#[test]
fn edit_buffer_owns_marks_and_undo_redo_restores_deleted_mention_with_original_id() {
    let mut registry = SyntaxStyleRegistry::new();
    let mention_style = registry.register("mention", Style::bold());

    let mut buf = EditBuffer::with_text("hello @alice world");
    buf.buffer_mut().set_syntax_styles(Arc::new(registry));

    let mention_id = buf.add_mark(
        ExtmarkOptions::new(6, 12)
            .virtual_mark(true)
            .style_id(mention_style)
            .priority(5)
            .metadata("user:alice"),
    );
    assert_eq!(mention_id, ExtmarkId::new(1));
    assert!(buf.has_marks());

    // Styled mark appears as one range highlight in `get_highlights()` and paints on line 0.
    let range_hls = buf.get_highlights();
    assert_eq!(range_hls.len(), 1);
    assert_eq!((range_hls[0].start, range_hls[0].end), (6, 12));
    assert_eq!(range_hls[0].style_id, mention_style);
    assert_eq!(range_hls[0].priority, Some(5));
    assert_eq!(buf.buffer().line_highlights(0).len(), 1);

    // Backspace at the end of the virtual mention deletes the whole "@alice" atomically.
    buf.set_cursor_by_offset(12);
    buf.delete_backward();
    buf.commit();
    assert_eq!(buf.text(), "hello  world");
    assert!(buf.mark(mention_id).is_none());
    assert_eq!(buf.get_highlights().len(), 0);
    assert_eq!(buf.buffer().line_highlights(0).len(), 0);

    // Undo restores both "@alice" and the mention mark with its ORIGINAL id, range, and metadata.
    assert!(buf.undo());
    assert_eq!(buf.text(), "hello @alice world");
    let restored = buf
        .mark(mention_id)
        .expect("undo must restore deleted mention mark with original id");
    assert_eq!(restored.id, mention_id);
    assert_eq!((restored.start, restored.end), (6, 12));
    assert!(restored.is_virtual);
    assert_eq!(restored.metadata.as_deref(), Some("user:alice"));
    assert_eq!(buf.get_highlights().len(), 1);
    assert_eq!(buf.buffer().line_highlights(0).len(), 1);

    // Redo deletes the mention and mark again; second undo restores both again.
    assert!(buf.redo());
    assert_eq!(buf.text(), "hello  world");
    assert!(buf.mark(mention_id).is_none());
    assert!(buf.undo());
    assert_eq!(buf.text(), "hello @alice world");
    assert_eq!(
        buf.mark(mention_id).map(|m| (m.id, m.start, m.end)),
        Some((mention_id, 6, 12))
    );

    // Negative control (PR #2104): IDs are monotonic and NEVER reused after undo/clear.
    let mut id_buf = EditBuffer::with_text("abc");
    id_buf.set_cursor_by_offset(0);
    id_buf.insert("x");
    id_buf.commit();
    let first = id_buf.add_mark(ExtmarkOptions::new(0, 1));
    assert_eq!(first, ExtmarkId::new(1));
    assert!(id_buf.undo());
    assert_eq!(id_buf.marks(), []);
    let next = id_buf.add_mark(ExtmarkOptions::new(0, 1));
    assert_eq!(
        next,
        ExtmarkId::new(2),
        "new mark after undo must not reuse id 1"
    );
}

#[test]
fn mark_offsets_clamp_to_text_end_and_malformed_range_returns_zero_id() {
    let mut buf = EditBuffer::with_text("hello");
    assert_eq!(buf.buffer().len_chars(), 5);

    // Offsets past text end clamp to 5.
    let clamped = buf.add_mark(ExtmarkOptions::new(2, 999));
    assert_eq!(clamped, ExtmarkId::new(1));
    let m1 = buf.mark(clamped).expect("clamped mark exists");
    assert_eq!((m1.start, m1.end), (2, 5));

    let both_past = buf.add_mark(ExtmarkOptions::new(500, 999));
    assert_eq!(both_past, ExtmarkId::new(2));
    let m2 = buf.mark(both_past).expect("both-past mark exists");
    assert_eq!((m2.start, m2.end), (5, 5));

    // Negative control: malformed range (`start > end`) returns ExtmarkId(0),
    // stores nothing, and does not advance the id counter.
    let bad = buf.add_mark(ExtmarkOptions::new(4, 2));
    assert_eq!(bad, ExtmarkId::new(0));
    assert_eq!(buf.marks().len(), 2);

    // Next valid mark gets id 3 (not 4).
    let valid_after = buf.add_mark(ExtmarkOptions::new(0, 3));
    assert_eq!(valid_after, ExtmarkId::new(3));
}

#[test]
fn mark_queries_return_start_id_order_and_partial_edits_drop_virtual_marks() {
    let mut buf = EditBuffer::with_text("0123456789ab");

    // Add marks out of start-offset order (including tie on start = 2).
    let m1 = buf.add_mark(ExtmarkOptions::new(8, 10).type_id(7));
    let m2 = buf.add_mark(ExtmarkOptions::new(2, 5).type_id(7));
    let m3 = buf.add_mark(ExtmarkOptions::new(2, 6).type_id(7));
    let m4 = buf.add_mark(ExtmarkOptions::new(0, 1).type_id(7));

    let all_ids: Vec<u64> = buf.marks().iter().map(|m| m.id.raw()).collect();
    assert_eq!(
        all_ids,
        vec![m4.raw(), m2.raw(), m3.raw(), m1.raw()],
        "marks() must return (start, id) order"
    );
    let typed_ids: Vec<u64> = buf
        .marks_for_type_id(7)
        .iter()
        .map(|m| m.id.raw())
        .collect();
    assert_eq!(typed_ids, vec![m4.raw(), m2.raw(), m3.raw(), m1.raw()]);
    let at_3: Vec<u64> = buf.marks_at_offset(3).iter().map(|m| m.id.raw()).collect();
    assert_eq!(at_3, vec![m2.raw(), m3.raw()]);

    // Partial insert strictly inside a virtual mark drops the virtual mark,
    // while the same insert inside a plain mark grows the plain mark (negative control).
    let mut edit = EditBuffer::with_text("say @bob hi");
    let virt = edit.add_mark(ExtmarkOptions::new(4, 8).virtual_mark(true));
    let plain = edit.add_mark(ExtmarkOptions::new(4, 8).virtual_mark(false));
    edit.set_cursor_by_offset_with_flags(6, EditCursorFlags::empty());
    edit.insert("X");
    edit.commit();
    assert_eq!(edit.text(), "say @bXob hi");
    assert!(
        edit.mark(virt).is_none(),
        "insert strictly inside a virtual mark must drop it"
    );
    assert_eq!(
        edit.mark(plain).map(|m| (m.start, m.end)),
        Some((4, 9)),
        "negative control: insert inside a plain mark grows it"
    );
    // Undo restores the dropped virtual mark with its original id and range.
    assert!(edit.undo());
    assert_eq!(
        edit.mark(virt).map(|m| (m.id, m.start, m.end)),
        Some((virt, 4, 8))
    );

    // Partial overlapping delete drops a virtual mark while clipping a plain mark.
    edit.delete_range_offsets(2, 6);
    edit.commit();
    assert!(
        edit.mark(virt).is_none(),
        "partial delete overlapping a virtual mark must drop it"
    );
    assert_eq!(
        edit.mark(plain).map(|m| (m.start, m.end)),
        Some((2, 4)),
        "negative control: partial delete clips a plain mark"
    );
    assert!(edit.undo());
    assert_eq!(
        edit.mark(virt).map(|m| (m.id, m.start, m.end)),
        Some((virt, 4, 8))
    );
}

#[test]
fn atomic_cursor_rules_and_controller_destroy_and_plain_edit_fast_path() {
    // 1. Direct EditBuffer atomic cursor rules (PR #2113).
    let mut buf = EditBuffer::with_text("a@foo@barz");
    // Adjacent virtual marks: "@foo" [1, 5) and "@bar" [5, 9).
    let _v1 = buf.add_mark(ExtmarkOptions::new(1, 5).virtual_mark(true));
    let _v2 = buf.add_mark(ExtmarkOptions::new(5, 9).virtual_mark(true));

    // Forward `set_cursor_by_offset(1)` from 0 enters [1, 5) from outside ->
    // `CURSOR_OFFSET_ATOMIC` jumps straight to outer end 5.
    buf.set_cursor_by_offset(1);
    assert_eq!(buf.cursor().offset, 5);
    // `move_right` from 5 jumps over [5, 9) to 9.
    buf.move_right();
    assert_eq!(buf.cursor().offset, 9);

    // Move left from 9 steps to char before [5,9) -> 4 (inside [1,5)) -> steps before [1,5) -> 0.
    buf.move_left();
    assert_eq!(buf.cursor().offset, 0);

    // Placing cursor at 1 with empty flags and calling `move_right` jumps over [1, 5) to 5.
    buf.set_cursor_by_offset_with_flags(1, EditCursorFlags::empty());
    assert_eq!(buf.cursor().offset, 1);
    buf.move_right();
    assert_eq!(buf.cursor().offset, 5);

    // Explicit empty flags allow landing strictly inside a virtual mark (negative control),
    // and `keep_cursor_outside` snaps back out.
    buf.set_cursor_by_offset_with_flags(3, EditCursorFlags::empty());
    assert_eq!(buf.cursor().offset, 3);
    buf.keep_cursor_outside(-1);
    assert_eq!(buf.cursor().offset, 1);
    buf.set_cursor_by_offset_with_flags(3, EditCursorFlags::empty());
    buf.keep_cursor_outside(1);
    assert_eq!(buf.cursor().offset, 5);

    // 2. ExtmarksController::destroy() leaves marks intact in EditBuffer; clear() drops them.
    let mut controller =
        create_extmarks_controller(EditorView::new(EditBuffer::with_text("hello @bob")));
    let id = controller.create(ExtmarkOptions::new(6, 10).virtual_mark(true));
    assert_eq!(id, ExtmarkId::new(1));
    let mut view = controller.destroy();
    assert_eq!(
        view.edit_buffer().mark(id).map(|m| (m.start, m.end)),
        Some((6, 10)),
        "ExtmarksController::destroy() must leave marks intact on EditBuffer"
    );
    view.edit_buffer_mut().clear_marks();
    assert_eq!(view.edit_buffer().marks(), []);

    // 3. Plain edit fast path (PR #2111): editing a buffer with no marks does not
    // add extra highlight-sync revision bumps compared to a buffer with a styled mark.
    let mut plain = EditBuffer::with_text("plain");
    assert!(!plain.has_marks());
    let plain_rev_before = plain.buffer().revision();
    plain.set_cursor_by_offset(5);
    plain.insert(" text");
    plain.commit();
    let plain_rev_delta = plain.buffer().revision() - plain_rev_before;
    assert_eq!(plain.text(), "plain text");
    assert_eq!(
        plain_rev_delta, 1,
        "plain insert with no marks must bump TextBuffer revision only once (no highlight sync)"
    );
    assert!(plain.undo());
    assert_eq!(plain.text(), "plain");
    assert!(plain.redo());
    assert_eq!(plain.text(), "plain text");

    // Negative control: inserting into a buffer with a styled mark also syncs highlights.
    let mut styled_buf = EditBuffer::with_text("plain");
    let mut reg = SyntaxStyleRegistry::new();
    let sid = reg.register("tag", Style::bold());
    styled_buf.buffer_mut().set_syntax_styles(Arc::new(reg));
    styled_buf.add_mark(ExtmarkOptions::new(0, 5).style_id(sid));
    let styled_rev_before = styled_buf.buffer().revision();
    styled_buf.set_cursor_by_offset(5);
    styled_buf.insert(" text");
    styled_buf.commit();
    assert!(
        styled_buf.buffer().revision() - styled_rev_before > plain_rev_delta,
        "negative control: styled-mark insert performs highlight sync revision bumps"
    );
}

#[test]
fn vertical_navigation_visual_sol_selection_collapse_and_single_cursor_event() {
    // 1. Unwrapped adjacent virtual marks: move_up_visual / move_down_visual must NOT
    // double-run `leave_virtual_mark` and throw cursor backwards across v1.
    let mut up_buf = EditBuffer::with_text("0123@a@bc\n012345678");
    up_buf.add_mark(ExtmarkOptions::new(4, 6).virtual_mark(true));
    up_buf.add_mark(ExtmarkOptions::new(6, 9).virtual_mark(true));
    up_buf.set_cursor_by_offset_with_flags(15, EditCursorFlags::empty());
    let mut up_ctrl = create_extmarks_controller(EditorView::new(up_buf));
    up_ctrl.move_up_visual(80, 24);
    assert_eq!(
        up_ctrl.view().edit_buffer().cursor().offset,
        6,
        "move_up_visual into v1=[4,6) must settle at 6, not jump backwards across v1 to 3"
    );

    let mut down_buf = EditBuffer::with_text("012345678\n0123@a@bc");
    down_buf.add_mark(ExtmarkOptions::new(14, 16).virtual_mark(true));
    down_buf.add_mark(ExtmarkOptions::new(16, 19).virtual_mark(true));
    down_buf.set_cursor_by_offset_with_flags(5, EditCursorFlags::empty());
    let mut down_ctrl = create_extmarks_controller(EditorView::new(down_buf));
    down_ctrl.move_down_visual(80, 24);
    assert_eq!(
        down_ctrl.view().edit_buffer().cursor().offset,
        16,
        "move_down_visual into v1=[14,16) must settle at 16, not jump backwards to 13"
    );

    // 2. Wrapped vertical navigation uses nearer-edge `leave_virtual_mark`, not CURSOR_OFFSET_ATOMIC.
    let mut wrap_down = EditBuffer::with_text("0123456789012@abcdef");
    wrap_down.add_mark(ExtmarkOptions::new(13, 20).virtual_mark(true));
    wrap_down.set_cursor_by_offset_with_flags(4, EditCursorFlags::empty());
    let mut wrap_down_view = EditorView::new(wrap_down);
    wrap_down_view.set_wrap_mode(WrapMode::Char);
    wrap_down_view.move_down_visual(10, 5);
    assert_eq!(
        wrap_down_view.edit_buffer().cursor().offset,
        12,
        "wrapped move_down_visual landing at 14 in [13,20) must leave to nearer edge 12, not 20"
    );

    let mut wrap_up = EditBuffer::with_text("01@abcdef90123456789");
    wrap_up.add_mark(ExtmarkOptions::new(2, 9).virtual_mark(true));
    wrap_up.set_cursor_by_offset_with_flags(18, EditCursorFlags::empty());
    let mut wrap_up_view = EditorView::new(wrap_up);
    wrap_up_view.set_wrap_mode(WrapMode::Char);
    wrap_up_view.move_up_visual(10, 5);
    assert_eq!(
        wrap_up_view.edit_buffer().cursor().offset,
        9,
        "wrapped move_up_visual landing at 8 in [2,9) must leave to nearer edge 9, not 1"
    );

    // 3. Active selection bypasses virtual-mark skipping on vertical moves (negative control).
    let mut sel_buf = EditBuffer::with_text("ab\n@foo\nef");
    sel_buf.add_mark(ExtmarkOptions::new(3, 7).virtual_mark(true));
    sel_buf.set_cursor_by_offset_with_flags(9, EditCursorFlags::empty());
    let mut sel_view = EditorView::new(sel_buf);
    sel_view.set_selection(8, 10);
    let mut sel_ctrl = create_extmarks_controller(sel_view);
    sel_ctrl.move_up_visual(80, 24);
    assert_eq!(
        sel_ctrl.view().edit_buffer().cursor().offset,
        4,
        "vertical move while selecting must stay at raw offset 4 inside virtual mark"
    );

    // 4. Visual Home (`move_to_visual_sol`) on a line starting with a virtual mark stays on line 1.
    let mut sol_buf = EditBuffer::with_text("012345678\n@foo bar");
    sol_buf.add_mark(ExtmarkOptions::new(10, 14).virtual_mark(true));
    sol_buf.set_cursor_by_offset_with_flags(16, EditCursorFlags::empty());
    let mut sol_view = EditorView::new(sol_buf);
    sol_view.move_to_visual_sol(80, 24);
    assert_eq!(
        sol_view.edit_buffer().cursor().offset,
        10,
        "move_to_visual_sol must stop at line 1 start (10), not jump across newline to 9"
    );

    // 5. Boundary landing with KEEP_OUTSIDE (used by selection collapse and visual Home/End)
    // does not overshoot virtual marks when targeting their exact start edge.
    let mut edge_buf = EditBuffer::with_text("a@foo b");
    edge_buf.add_mark(ExtmarkOptions::new(1, 5).virtual_mark(true));
    edge_buf.set_cursor_by_offset_with_flags(0, EditCursorFlags::empty());
    edge_buf.set_cursor_by_offset_with_flags(1, EditCursorFlags::KEEP_OUTSIDE);
    assert_eq!(
        edge_buf.cursor().offset,
        1,
        "landing at mark start 1 with KEEP_OUTSIDE from 0 must stay at 1, not overshoot to 5"
    );
    edge_buf.set_cursor_by_offset_with_flags(6, EditCursorFlags::empty());
    edge_buf.set_cursor_by_offset_with_flags(1, EditCursorFlags::KEEP_OUTSIDE);
    assert_eq!(
        edge_buf.cursor().offset,
        1,
        "landing at mark start 1 with KEEP_OUTSIDE from 6 must stay at 1, not jump to 0"
    );

    // 6. Single/zero `on_cursor_change` emission on vertical and KEEP_OUTSIDE moves.
    let mut ev_buf = EditBuffer::with_text("a@foo b\n0123456");
    ev_buf.add_mark(ExtmarkOptions::new(1, 5).virtual_mark(true));
    ev_buf.set_cursor_by_offset_with_flags(1, EditCursorFlags::empty());
    let count = Arc::new(AtomicUsize::new(0));
    let count_cb = Arc::clone(&count);
    ev_buf.set_on_cursor_change(Some(Box::new(move |_| {
        count_cb.fetch_add(1, Ordering::SeqCst);
    })));

    // Net-zero move: starting at 1, setting offset 2 with KEEP_OUTSIDE snaps back to 1 -> 0 events.
    ev_buf.set_cursor_by_offset_with_flags(2, EditCursorFlags::KEEP_OUTSIDE);
    assert_eq!(ev_buf.cursor().offset, 1);
    assert_eq!(
        count.load(Ordering::SeqCst),
        0,
        "net-zero KEEP_OUTSIDE snap must emit 0 cursor-change events"
    );

    // Move down then up into [1,5): each move emits at most 1 event.
    ev_buf.set_cursor_by_offset_with_flags(10, EditCursorFlags::empty());
    count.store(0, Ordering::SeqCst);
    ev_buf.move_up();
    assert_eq!(
        count.load(Ordering::SeqCst),
        1,
        "move_up leaving a virtual mark must emit exactly 1 cursor-change event"
    );
}
