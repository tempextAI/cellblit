use super::*;
#[test]
fn test_edit_basic() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    assert_eq!(edit.text(), "Hello");
    assert_eq!(edit.cursor().offset, 5);
}

#[test]
fn test_edit_delete() {
    let mut edit = EditBuffer::with_text("Hello");
    edit.move_to(0, 5);
    edit.delete_backward();
    assert_eq!(edit.text(), "Hell");
}

#[test]
fn test_edit_undo() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    edit.insert(" World");
    edit.commit();
    assert_eq!(edit.text(), "Hello World");

    edit.undo();
    assert_eq!(edit.text(), "Hello");

    edit.undo();
    assert_eq!(edit.text(), "");
}

#[test]
fn test_edit_redo() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();

    edit.undo();
    assert_eq!(edit.text(), "");

    edit.redo();
    assert_eq!(edit.text(), "Hello");
}

#[test]
fn test_cursor_movement() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");
    edit.move_to(0, 0);
    assert_eq!(edit.cursor().row, 0);

    edit.move_down();
    assert_eq!(edit.cursor().row, 1);

    edit.move_up();
    assert_eq!(edit.cursor().row, 0);
}

#[test]
fn test_history_depth_limit() {
    let mut edit = EditBuffer::with_max_history_depth(3);
    assert_eq!(edit.max_history_depth(), 3);

    // Add 5 undo groups
    for i in 0..5 {
        edit.insert(&format!("{i}"));
        edit.commit();
    }
    assert_eq!(edit.text(), "01234");

    // Should only be able to undo 3 times (depth limit)
    assert!(edit.undo()); // undo "4"
    assert!(edit.undo()); // undo "3"
    assert!(edit.undo()); // undo "2"
    assert!(!edit.undo()); // no more undo available

    // Text should be "01" (groups 0 and 1 were pruned)
    assert_eq!(edit.text(), "01");
}

#[test]
fn test_set_max_history_depth() {
    let mut edit = EditBuffer::new();
    assert_eq!(edit.max_history_depth(), 1000); // default

    edit.set_max_history_depth(50);
    assert_eq!(edit.max_history_depth(), 50);
}

#[test]
fn test_delete_range_offsets() {
    let mut edit = EditBuffer::with_text("Hello, world!");
    // Deleting positions 5-6 removes "," and " "
    edit.delete_range_offsets(5, 6);
    assert_eq!(edit.text(), "Hello world!");
}

#[test]
fn test_delete_line() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    edit.move_to(1, 0);
    edit.delete_line();
    assert_eq!(edit.text(), "Line 1\nLine 3");
}

#[test]
fn test_word_boundaries() {
    let mut edit = EditBuffer::with_text("hello world");
    edit.set_cursor_by_offset(0);
    assert_eq!(edit.get_next_word_boundary(), 5);
    edit.set_cursor_by_offset(6);
    assert_eq!(edit.get_prev_word_boundary(), 0);
}

#[test]
fn test_move_word_right() {
    let mut edit = EditBuffer::with_text("hello world test");
    edit.set_cursor_by_offset(0);
    edit.move_word_right();
    assert_eq!(edit.cursor().offset, 5);
    edit.move_word_right();
    assert_eq!(edit.cursor().offset, 11);
}

#[test]
fn test_move_word_left() {
    let mut edit = EditBuffer::with_text("hello world test");
    edit.set_cursor_by_offset(16);
    edit.move_word_left();
    assert_eq!(edit.cursor().offset, 12);
    edit.move_word_left();
    assert_eq!(edit.cursor().offset, 6);
}

#[test]
fn test_delete_word_forward() {
    let mut edit = EditBuffer::with_text("hello world");
    edit.set_cursor_by_offset(0);
    edit.delete_word_forward();
    assert_eq!(edit.text(), " world");
}

#[test]
fn test_delete_word_backward() {
    let mut edit = EditBuffer::with_text("hello world");
    edit.set_cursor_by_offset(11);
    edit.delete_word_backward();
    assert_eq!(edit.text(), "hello ");
}

#[test]
fn test_goto_line() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    edit.goto_line(2);
    assert_eq!(edit.cursor().row, 2);
    assert_eq!(edit.cursor().col, 0);
}

#[test]
fn test_duplicate_line() {
    eprintln!("[TEST] test_duplicate_line: Testing line duplication");
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    edit.goto_line(1);
    eprintln!("[TEST] Before duplicate: {:?}", edit.text());
    eprintln!("[TEST] Cursor at row: {}", edit.cursor().row);

    edit.duplicate_line();

    eprintln!("[TEST] After duplicate: {:?}", edit.text());
    eprintln!("[TEST] Cursor at row: {}", edit.cursor().row);
    assert_eq!(edit.text(), "Line 1\nLine 2\nLine 2\nLine 3");
    assert_eq!(
        edit.cursor().row,
        2,
        "Cursor should move to duplicated line"
    );
    eprintln!("[TEST] SUCCESS: Line duplication works correctly");
}

#[test]
fn test_duplicate_last_line() {
    eprintln!(
        "[TEST] test_duplicate_last_line: Testing last line duplication (no trailing newline)"
    );
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");
    edit.goto_line(1);
    eprintln!("[TEST] Before duplicate: {:?}", edit.text());

    edit.duplicate_line();

    eprintln!("[TEST] After duplicate: {:?}", edit.text());
    assert_eq!(edit.text(), "Line 1\nLine 2\nLine 2");
    eprintln!("[TEST] SUCCESS: Last line duplication works correctly");
}

#[test]
fn test_move_line_up() {
    eprintln!("[TEST] test_move_line_up: Testing moving line up");
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    edit.goto_line(1);
    eprintln!("[TEST] Before move: {:?}", edit.text());
    eprintln!("[TEST] Cursor at row: {}", edit.cursor().row);

    edit.move_line_up();

    eprintln!("[TEST] After move: {:?}", edit.text());
    eprintln!("[TEST] Cursor at row: {}", edit.cursor().row);
    assert_eq!(edit.text(), "Line 2\nLine 1\nLine 3");
    assert_eq!(edit.cursor().row, 0, "Cursor should follow the moved line");
    eprintln!("[TEST] SUCCESS: Move line up works correctly");
}

#[test]
fn test_move_line_up_at_top() {
    eprintln!("[TEST] test_move_line_up_at_top: Testing move line up at first line (no-op)");
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");
    edit.goto_line(0);

    edit.move_line_up();

    assert_eq!(edit.text(), "Line 1\nLine 2", "Should be unchanged");
    assert_eq!(edit.cursor().row, 0);
    eprintln!("[TEST] SUCCESS: Move line up at top is a no-op");
}

#[test]
fn test_move_line_down() {
    eprintln!("[TEST] test_move_line_down: Testing moving line down");
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    edit.goto_line(1);
    eprintln!("[TEST] Before move: {:?}", edit.text());
    eprintln!("[TEST] Cursor at row: {}", edit.cursor().row);

    edit.move_line_down();

    eprintln!("[TEST] After move: {:?}", edit.text());
    eprintln!("[TEST] Cursor at row: {}", edit.cursor().row);
    assert_eq!(edit.text(), "Line 1\nLine 3\nLine 2");
    assert_eq!(edit.cursor().row, 2, "Cursor should follow the moved line");
    eprintln!("[TEST] SUCCESS: Move line down works correctly");
}

#[test]
fn test_move_line_down_at_bottom() {
    eprintln!("[TEST] test_move_line_down_at_bottom: Testing move line down at last line (no-op)");
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");
    edit.goto_line(1);

    edit.move_line_down();

    assert_eq!(edit.text(), "Line 1\nLine 2", "Should be unchanged");
    assert_eq!(edit.cursor().row, 1);
    eprintln!("[TEST] SUCCESS: Move line down at bottom is a no-op");
}

#[test]
fn test_line_operations_with_undo() {
    eprintln!("[TEST] test_line_operations_with_undo: Testing undo for line operations");
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    let original = edit.text().clone();
    edit.goto_line(1);

    // Duplicate and undo
    edit.duplicate_line();
    assert_ne!(edit.text(), original);
    edit.undo();
    assert_eq!(
        edit.text(),
        original,
        "Undo should restore original after duplicate"
    );

    // Move up and undo
    edit.goto_line(1);
    edit.move_line_up();
    assert_ne!(edit.text(), original);
    edit.undo();
    edit.undo(); // Need two undos - one for delete, one for insert
    assert_eq!(
        edit.text(),
        original,
        "Undo should restore original after move up"
    );

    eprintln!("[TEST] SUCCESS: Undo works for line operations");
}

// =========================================================================
// Additional Text Editing Buffer Tests
// =========================================================================

#[test]
fn test_delete_char_forward() {
    let mut edit = EditBuffer::with_text("Hello");
    edit.set_cursor_by_offset(0); // At start
    edit.delete_forward();
    assert_eq!(edit.text(), "ello");
    assert_eq!(edit.cursor().offset, 0);
}

#[test]
fn test_delete_forward_at_end() {
    let mut edit = EditBuffer::with_text("Hello");
    edit.set_cursor_by_offset(5); // At end
    edit.delete_forward(); // Should be no-op
    assert_eq!(edit.text(), "Hello");
}

#[test]
fn test_newline_insert_splits_line() {
    let mut edit = EditBuffer::with_text("HelloWorld");
    edit.set_cursor_by_offset(5); // Between Hello and World
    edit.insert("\n");
    assert_eq!(edit.text(), "Hello\nWorld");
    assert_eq!(edit.cursor().row, 1);
    assert_eq!(edit.cursor().col, 0);
}

#[test]
fn test_join_lines_backspace_at_start() {
    let mut edit = EditBuffer::with_text("Hello\nWorld");
    edit.goto_line(1);
    edit.move_to_line_start();
    edit.delete_backward(); // Removes the newline
    assert_eq!(edit.text(), "HelloWorld");
    assert_eq!(edit.cursor().offset, 5);
}

#[test]
fn test_insert_utf8_chars() {
    let mut edit = EditBuffer::new();
    edit.insert("日本語");
    assert_eq!(edit.text(), "日本語");
    assert_eq!(edit.cursor().offset, 3); // 3 characters
}

#[test]
fn test_delete_utf8_chars() {
    let mut edit = EditBuffer::with_text("日本語");
    edit.set_cursor_by_offset(3); // At end
    edit.delete_backward();
    assert_eq!(edit.text(), "日本");
    edit.delete_backward();
    assert_eq!(edit.text(), "日");
    edit.delete_backward();
    assert_eq!(edit.text(), "");
}

#[test]
fn test_insert_emoji() {
    let mut edit = EditBuffer::new();
    edit.insert("🎉🚀🔥");
    assert_eq!(edit.text(), "🎉🚀🔥");
    assert_eq!(edit.cursor().offset, 3);
}

#[test]
fn test_cursor_at_line_start() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");
    edit.move_to(1, 4);
    assert_eq!(edit.cursor().row, 1);
    assert_eq!(edit.cursor().col, 4);
    assert_eq!(edit.cursor().offset, 11);

    edit.move_to_line_start();
    assert_eq!(edit.cursor().row, 1);
    assert_eq!(edit.cursor().col, 0);
    assert_eq!(edit.cursor().offset, 7);

    // Calling move_to_line_start again while already at column 0 stays in place.
    edit.move_to_line_start();
    assert_eq!(edit.cursor().row, 1);
    assert_eq!(edit.cursor().col, 0);
    assert_eq!(edit.cursor().offset, 7);

    edit.move_to(0, 4);
    assert_eq!(edit.cursor().offset, 4);
    edit.move_to_line_start();
    assert_eq!(edit.cursor().row, 0);
    assert_eq!(edit.cursor().col, 0);
    assert_eq!(edit.cursor().offset, 0);
}

#[test]
fn test_cursor_at_line_end() {
    let mut edit = EditBuffer::with_text("Hello\nWorld");
    edit.move_to(0, 0);
    edit.move_to_line_end();
    assert_eq!(edit.cursor().col, 5); // "Hello" is 5 chars
}

#[test]
fn test_undo_delete_restores_text() {
    let mut edit = EditBuffer::with_text("Hello World");
    edit.set_cursor_by_offset(11);
    edit.delete_backward(); // Delete 'd'
    edit.commit();
    assert_eq!(edit.text(), "Hello Worl");

    edit.undo();
    assert_eq!(edit.text(), "Hello World");
}

#[test]
fn test_insert_at_middle() {
    let mut edit = EditBuffer::with_text("HelloWorld");
    edit.set_cursor_by_offset(5);
    edit.insert(" ");
    assert_eq!(edit.text(), "Hello World");
    assert_eq!(edit.cursor().offset, 6);
}

#[test]
fn test_multiple_inserts_single_undo() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.insert(" ");
    edit.insert("World");
    // No commit - all in same undo group
    edit.undo();
    assert_eq!(edit.text(), "");
}

#[test]
fn test_clear_history() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    edit.insert(" World");
    edit.commit();
    assert!(edit.can_undo());

    edit.clear_history();
    assert!(!edit.can_undo());
    assert!(!edit.can_redo());
    // Text should be preserved
    assert_eq!(edit.text(), "Hello World");
}

#[test]
fn test_get_eol() {
    let mut edit = EditBuffer::with_text("Hello\nWorld");
    edit.goto_line(0);
    assert_eq!(edit.get_eol(), 5); // "Hello" without newline

    edit.goto_line(1);
    assert_eq!(edit.get_eol(), 11); // Position after "World"
}

#[test]
fn test_move_left_right_boundaries() {
    let mut edit = EditBuffer::with_text("AB");
    edit.set_cursor_by_offset(0);

    // Move left at start should be no-op
    edit.move_left();
    assert_eq!(edit.cursor().offset, 0);

    // Move right through text
    edit.move_right();
    assert_eq!(edit.cursor().offset, 1);
    edit.move_right();
    assert_eq!(edit.cursor().offset, 2);

    // Move right at end should be no-op
    edit.move_right();
    assert_eq!(edit.cursor().offset, 2);
}

#[test]
fn test_empty_buffer_operations() {
    let mut edit = EditBuffer::new();
    assert_eq!(edit.text(), "");

    // Delete operations on empty buffer should be safe
    edit.delete_backward();
    edit.delete_forward();
    assert_eq!(edit.text(), "");

    // Cursor movement should be safe
    edit.move_left();
    edit.move_right();
    edit.move_up();
    edit.move_down();
    assert_eq!(edit.cursor().offset, 0);
}

#[test]
fn test_set_text_resets_cursor() {
    let mut edit = EditBuffer::with_text("Hello World");
    edit.set_cursor_by_offset(6);
    assert_eq!(edit.cursor().offset, 6);

    edit.set_text("New");
    assert_eq!(edit.text(), "New");
    assert_eq!(edit.cursor().offset, 0); // Reset to start
}

// =============================================
// Comprehensive Undo/Redo Tests
// =============================================

// --- Basic undo/redo ---

#[test]
fn test_undo_single_insert_restores_empty() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    assert_eq!(edit.text(), "Hello");

    assert!(edit.undo());
    assert_eq!(edit.text(), "");
}

#[test]
fn test_undo_single_delete_restores_text() {
    let mut edit = EditBuffer::with_text("Hello");
    edit.move_to(0, 5);
    edit.delete_backward();
    edit.commit();
    assert_eq!(edit.text(), "Hell");

    assert!(edit.undo());
    assert_eq!(edit.text(), "Hello");
}

#[test]
fn test_multiple_undos() {
    let mut edit = EditBuffer::new();
    edit.insert("A");
    edit.commit();
    edit.insert("B");
    edit.commit();
    edit.insert("C");
    edit.commit();
    assert_eq!(edit.text(), "ABC");

    assert!(edit.undo());
    assert_eq!(edit.text(), "AB");
    assert!(edit.undo());
    assert_eq!(edit.text(), "A");
    assert!(edit.undo());
    assert_eq!(edit.text(), "");
}

#[test]
fn test_multiple_redos() {
    let mut edit = EditBuffer::new();
    edit.insert("A");
    edit.commit();
    edit.insert("B");
    edit.commit();
    edit.insert("C");
    edit.commit();

    edit.undo();
    edit.undo();
    edit.undo();
    assert_eq!(edit.text(), "");

    assert!(edit.redo());
    assert_eq!(edit.text(), "A");
    assert!(edit.redo());
    assert_eq!(edit.text(), "AB");
    assert!(edit.redo());
    assert_eq!(edit.text(), "ABC");
}

// --- Commit behavior ---

#[test]
fn test_commit_groups_edits() {
    let mut edit = EditBuffer::new();
    // Multiple inserts before commit = one undo group
    edit.insert("H");
    edit.insert("e");
    edit.insert("l");
    edit.insert("l");
    edit.insert("o");
    edit.commit();
    assert_eq!(edit.text(), "Hello");

    // One undo should revert all five inserts
    assert!(edit.undo());
    assert_eq!(edit.text(), "");
}

#[test]
fn test_empty_commit_is_harmless() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();

    // Commit with no changes since last commit
    edit.commit();
    edit.commit();

    // Undo should still work
    assert!(edit.undo());
    assert_eq!(edit.text(), "");
}
