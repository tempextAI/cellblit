use super::*;

#[test]
fn test_multiple_commit_groups() {
    let mut edit = EditBuffer::new();
    edit.insert("First");
    edit.commit();
    edit.insert(" Second");
    edit.commit();
    edit.insert(" Third");
    edit.commit();

    assert_eq!(edit.text(), "First Second Third");

    edit.undo(); // Removes " Third"
    assert_eq!(edit.text(), "First Second");
    edit.undo(); // Removes " Second"
    assert_eq!(edit.text(), "First");
    edit.undo(); // Removes "First"
    assert_eq!(edit.text(), "");
}

// --- can_undo / can_redo ---

#[test]
fn test_can_undo_after_commit() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    assert!(edit.can_undo());
}

#[test]
fn test_can_redo_after_undo() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    assert!(!edit.can_redo());

    assert!(edit.undo());
    assert_eq!(edit.text(), "");
    assert!(edit.can_redo());

    assert!(edit.redo());
    assert_eq!(edit.text(), "Hello");
    assert!(!edit.can_redo());
}

#[test]
fn test_cannot_redo_after_new_edit() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    edit.undo();
    assert!(edit.can_redo());

    // New edit clears redo stack
    edit.insert("World");
    edit.commit();
    assert!(!edit.can_redo());
}

// --- Edge cases ---

#[test]
fn test_undo_returns_false_on_empty_history() {
    let mut edit = EditBuffer::new();
    assert!(!edit.undo());
    assert_eq!(edit.text(), "");
}

#[test]
fn test_redo_returns_false_on_empty_redo_stack() {
    let mut edit = EditBuffer::new();
    assert!(!edit.redo());
}

#[test]
fn test_new_edit_clears_redo_stack() {
    let mut edit = EditBuffer::new();
    edit.insert("A");
    edit.commit();
    edit.insert("B");
    edit.commit();

    edit.undo(); // Back to "A"
    assert!(edit.can_redo());

    edit.insert("C");
    edit.commit();
    assert!(!edit.can_redo());
    assert_eq!(edit.text(), "AC");
}

#[test]
fn test_undo_multiline_delete() {
    let mut edit = EditBuffer::with_text("Line1\nLine2\nLine3");
    // Select and delete "Line2\n"
    edit.set_cursor_by_offset(6); // Start of "Line2"
    edit.delete_forward(); // L
    edit.delete_forward(); // i
    edit.delete_forward(); // n
    edit.delete_forward(); // e
    edit.delete_forward(); // 2
    edit.delete_forward(); // \n
    edit.commit();
    assert_eq!(edit.text(), "Line1\nLine3");

    edit.undo();
    assert_eq!(edit.text(), "Line1\nLine2\nLine3");
}

// --- History depth limits ---

#[test]
fn test_history_depth_limit_extended() {
    let mut edit = EditBuffer::with_max_history_depth(3);

    edit.insert("A");
    edit.commit();
    edit.insert("B");
    edit.commit();
    edit.insert("C");
    edit.commit();
    edit.insert("D");
    edit.commit();
    assert_eq!(edit.text(), "ABCD");

    // With max depth 3, oldest entry should be pruned
    // We should only be able to undo 3 times
    assert!(edit.undo()); // "ABC"
    assert!(edit.undo()); // "AB"
    assert!(edit.undo()); // "A"
    // Fourth undo should fail (oldest entry pruned)
    assert!(!edit.undo());
    assert_eq!(edit.text(), "A");
}

#[test]
fn test_set_max_history_depth_and_verify() {
    let mut edit = EditBuffer::new();
    edit.set_max_history_depth(2);
    assert_eq!(edit.max_history_depth(), 2);

    edit.insert("A");
    edit.commit();
    edit.insert("B");
    edit.commit();
    edit.insert("C");
    edit.commit();

    // Only 2 undos should work
    assert!(edit.undo());
    assert!(edit.undo());
    assert!(!edit.undo());
}

#[test]
fn test_shrinking_max_depth_prunes_multiple_entries_in_one_commit() {
    // set_max_history_depth only takes effect on the next commit, so
    // shrinking it well below the current stack size forces commit()
    // to drop several oldest groups in a single call — exercising the
    // saturated-stack pop loop (VecDeque::pop_front) past a single
    // excess entry, not just the steady-state excess-of-one case the
    // other depth-limit tests cover.
    let mut edit = EditBuffer::new();
    for ch in ["A", "B", "C", "D", "E"] {
        edit.insert(ch);
        edit.commit();
    }
    assert_eq!(edit.text(), "ABCDE");

    edit.set_max_history_depth(2);
    edit.insert("F");
    edit.commit(); // stack was 5 deep, now capped to 2: drops 4 at once
    assert_eq!(edit.text(), "ABCDEF");

    assert!(edit.undo()); // "ABCDE"
    assert!(edit.undo()); // "ABCD"
    assert!(!edit.undo(), "only the 2 most recent groups should survive");
    assert_eq!(edit.text(), "ABCD");
}

#[test]
fn test_clear_history_preserves_text() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    assert!(edit.can_undo());

    edit.clear_history();
    assert!(!edit.can_undo());
    assert!(!edit.can_redo());
    assert_eq!(edit.text(), "Hello"); // Text preserved
}

#[test]
fn test_clear_history_clears_redo() {
    let mut edit = EditBuffer::new();
    edit.insert("Hello");
    edit.commit();
    edit.undo();
    assert!(edit.can_redo());

    edit.clear_history();
    assert!(!edit.can_redo());
}

// --- Undo with different edit types ---

#[test]
fn test_undo_delete_backward() {
    let mut edit = EditBuffer::with_text("ABC");
    edit.set_cursor_by_offset(3); // End
    edit.delete_backward();
    edit.commit();
    assert_eq!(edit.text(), "AB");

    edit.undo();
    assert_eq!(edit.text(), "ABC");
}

#[test]
fn test_undo_delete_forward() {
    let mut edit = EditBuffer::with_text("ABC");
    edit.set_cursor_by_offset(0); // Start
    edit.delete_forward();
    edit.commit();
    assert_eq!(edit.text(), "BC");

    edit.undo();
    assert_eq!(edit.text(), "ABC");
}

#[test]
fn test_undo_redo_complex_sequence() {
    let mut edit = EditBuffer::new();

    edit.insert("Hello");
    edit.commit();
    edit.insert(" World");
    edit.commit();
    assert_eq!(edit.text(), "Hello World");

    edit.undo();
    assert_eq!(edit.text(), "Hello");

    // Insert something new (clears redo)
    edit.insert(" Rust");
    edit.commit();
    assert_eq!(edit.text(), "Hello Rust");

    // Can't redo " World" anymore
    assert!(!edit.can_redo());

    // Can still undo
    edit.undo();
    assert_eq!(edit.text(), "Hello");
    edit.undo();
    assert_eq!(edit.text(), "");
}

#[test]
fn test_undo_redo_preserves_text_integrity() {
    let mut edit = EditBuffer::new();
    let text = "The quick brown fox";
    edit.insert(text);
    edit.commit();

    // Undo and redo multiple times
    for _ in 0..5 {
        edit.undo();
        assert_eq!(edit.text(), "");
        edit.redo();
        assert_eq!(edit.text(), text);
    }
}

// =========================================================================
// Edge Case and Stress Tests
// =========================================================================

// --- Large Document Handling ---

#[test]
fn test_large_document_line_count() -> std::fmt::Result {
    // Create a document with 1000 lines
    let mut lines = String::new();
    for i in 0..1000 {
        writeln!(&mut lines, "Line {i}")?;
    }
    let mut edit = EditBuffer::with_text(&lines);

    assert_eq!(edit.buffer().len_lines(), 1001); // 1000 lines + trailing empty line from \n

    // Navigate to middle
    edit.goto_line(500);
    assert_eq!(edit.cursor().row, 500);

    // Insert at middle
    edit.insert("INSERTED");
    assert!(edit.text().contains("INSERTED"));
    Ok(())
}

#[test]
fn test_long_line_handling() {
    // Create a line with 1000 characters
    let long_line: String = "X".repeat(1000);
    let mut edit = EditBuffer::with_text(&long_line);

    assert_eq!(edit.text().len(), 1000);

    // Move to middle of long line
    edit.move_to(0, 500);
    assert_eq!(edit.cursor().col, 500);

    // Insert in middle
    edit.insert("Y");
    assert_eq!(edit.text().len(), 1001);
}

#[test]
fn test_rapid_insert_delete_cycles() {
    let mut edit = EditBuffer::new();

    // Rapid insert/delete cycle
    for _ in 0..100 {
        edit.insert("test");
        edit.delete_backward();
        edit.delete_backward();
        edit.delete_backward();
        edit.delete_backward();
    }

    // Should end up empty
    assert_eq!(edit.text(), "");
}

// --- Undo/Redo Edge Cases ---

#[test]
fn test_many_undo_operations() {
    let mut edit = EditBuffer::with_max_history_depth(100);

    // Create 50 commits
    for i in 0..50 {
        edit.insert(&format!("{i} "));
        edit.commit();
    }

    // Undo all within an explicit upper bound
    let mut undo_count = 0usize;
    for _ in 0..64 {
        if !edit.undo() {
            break;
        }
        undo_count += 1;
    }

    assert!(!edit.can_undo());
    assert_eq!(undo_count, 50);
    assert_eq!(edit.text(), "");
}

#[test]
fn test_undo_after_clear() {
    let mut edit = EditBuffer::with_text("Hello World");
    edit.commit();

    // Clear by deleting the full range
    let len = edit.text().len();
    edit.delete_range_offsets(0, len);
    edit.commit();

    assert_eq!(edit.text(), "");

    // Undo should restore
    edit.undo();
    assert_eq!(edit.text(), "Hello World");
}

#[test]
fn test_redo_invalidated_by_new_edit() {
    let mut edit = EditBuffer::new();
    edit.insert("A");
    edit.commit();
    edit.insert("B");
    edit.commit();

    edit.undo(); // Undo "B"
    assert!(edit.can_redo());

    edit.insert("C"); // New edit invalidates redo
    assert!(!edit.can_redo());

    assert_eq!(edit.text(), "AC");
}

// --- Unicode Edge Cases ---

#[test]
fn test_cursor_through_emoji() {
    let mut edit = EditBuffer::with_text("A👨‍👩‍👧B");

    edit.set_cursor_by_offset(0);
    assert_eq!(edit.cursor().offset, 0);

    edit.move_right(); // Past 'A'
    let offset_after_a = edit.cursor().offset;
    assert_eq!(offset_after_a, 1);

    edit.move_right(); // Past emoji (should skip whole grapheme cluster)
    let offset_after_emoji = edit.cursor().offset;
    assert!(
        offset_after_emoji > offset_after_a,
        "Should have moved past emoji"
    );

    edit.move_right(); // Past 'B'
    // Should be at end
}

#[test]
fn test_delete_in_grapheme_cluster() {
    // Family emoji is a grapheme cluster
    let mut edit = EditBuffer::with_text("👨‍👩‍👧");
    assert_eq!(edit.text(), "👨‍👩‍👧");

    let len = edit.text().len();
    edit.set_cursor_by_offset(len); // Move to end
    edit.delete_backward(); // Should delete entire grapheme

    // Text should be empty (whole grapheme deleted)
    assert_eq!(
        edit.text(),
        "",
        "Grapheme cluster should be deleted as unit"
    );
    assert_eq!(edit.cursor().offset, 0);
}

#[test]
fn test_unicode_combining_characters() {
    // e + combining acute accent
    let mut edit = EditBuffer::with_text("e\u{0301}"); // é as base + combining
    assert_eq!(edit.text(), "e\u{0301}");

    let end_offset = edit.text().len();
    edit.set_cursor_by_offset(end_offset); // Move to end

    edit.delete_backward();

    // Should delete as grapheme unit
    assert_eq!(edit.text(), "", "Should have deleted combining sequence");
    assert_eq!(edit.cursor().offset, 0);
}

// --- Cursor Edge Cases ---

#[test]
fn test_cursor_at_document_end() {
    let mut edit = EditBuffer::with_text("Hello");

    edit.set_cursor_by_offset(edit.text().len()); // Move to end
    assert_eq!(edit.cursor().offset, 5);

    // Moving right at end should be no-op
    edit.move_right();
    assert_eq!(edit.cursor().offset, 5);

    // Moving right again should still be no-op
    edit.move_right();
    assert_eq!(edit.cursor().offset, 5);
}

#[test]
fn test_cursor_at_document_start() {
    let mut edit = EditBuffer::with_text("Hello");

    edit.set_cursor_by_offset(0);
    assert_eq!(edit.cursor().offset, 0);

    // Moving backward at start should be no-op
    edit.move_left();
    assert_eq!(edit.cursor().offset, 0);

    // Moving left at start should be no-op
    edit.move_left();
    assert_eq!(edit.cursor().offset, 0);
}

#[test]
fn test_cursor_through_empty_lines() {
    let mut edit = EditBuffer::with_text("Line1\n\n\nLine4");

    edit.goto_line(0);
    edit.move_down(); // To empty line 1
    assert_eq!(edit.cursor().row, 1);
    assert_eq!(edit.cursor().col, 0);

    edit.move_down(); // To empty line 2
    assert_eq!(edit.cursor().row, 2);
    assert_eq!(edit.cursor().col, 0);

    edit.move_down(); // To Line4
    assert_eq!(edit.cursor().row, 3);
}

#[test]
fn test_move_up_at_first_line() {
    let mut edit = EditBuffer::with_text("First line\nSecond line");

    edit.goto_line(0);
    edit.move_up(); // Should be no-op at first line

    assert_eq!(edit.cursor().row, 0);
}

#[test]
fn test_move_down_at_last_line() {
    let mut edit = EditBuffer::with_text("First line\nLast line");

    edit.goto_line(1);
    edit.move_down(); // Should be no-op at last line

    assert_eq!(edit.cursor().row, 1);
}

// --- Selection Edge Cases ---

#[test]
fn test_delete_empty_selection() {
    let mut edit = EditBuffer::with_text("Hello");

    // Delete range of zero length should be no-op
    edit.delete_range_offsets(2, 2);
    assert_eq!(edit.text(), "Hello");
}

#[test]
fn test_selection_across_line_boundaries() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3");

    // Delete from middle of line 1 to middle of line 3
    edit.delete_range_offsets(3, 17); // "e 1\nLine 2\nLin"

    assert_eq!(edit.text(), "Line 3");
}

// --- Empty Buffer Edge Cases ---

#[test]
fn test_operations_on_empty_buffer() {
    let mut edit = EditBuffer::new();

    // All these should be safe no-ops
    edit.delete_backward();
    edit.delete_forward();
    edit.move_right();
    edit.move_left();
    edit.move_up();
    edit.move_down();
    edit.move_word_left();
    edit.move_word_right();

    assert_eq!(edit.text(), "");
    assert_eq!(edit.cursor().offset, 0);
}

#[test]
fn test_undo_on_empty_buffer() {
    let mut edit = EditBuffer::new();

    // Undo on empty buffer should return false
    assert!(!edit.undo());
    assert!(!edit.redo());
}

// --- Line Boundary Edge Cases ---

#[test]
fn test_delete_at_line_start() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");

    edit.goto_line(1);
    edit.move_to_line_start();
    edit.delete_backward(); // Should join lines

    assert_eq!(edit.text(), "Line 1Line 2");
}

#[test]
fn test_delete_at_line_end() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2");

    edit.goto_line(0);
    edit.move_to_line_end();
    edit.delete_forward(); // Should delete newline and join lines

    assert_eq!(edit.text(), "Line 1Line 2");
}
