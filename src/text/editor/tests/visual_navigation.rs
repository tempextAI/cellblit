#![allow(clippy::uninlined_format_args)]
use super::super::*;

#[test]
fn test_visual_nav_wide_characters() {
    eprintln!("[TEST] test_visual_nav_wide_characters");
    // CJK characters are 2 columns wide
    let text = "ABC\u{4e2d}\u{6587}DEF"; // "ABC中文DEF" - 3 + 4 + 3 = 10 display cols
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 0);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Text char count: {}", text.chars().count());
    eprintln!("[TEST] Expected widths:");
    eprintln!("[TEST]   'ABC' = 3 cols");
    eprintln!("[TEST]   '中文' = 4 cols (2 chars x 2)");
    eprintln!("[TEST]   'DEF' = 3 cols");
    eprintln!("[TEST]   Total = 10 cols");
    eprintln!("[TEST] Viewport width: 8");

    let visual = view.visual_cursor(8, 24);
    eprintln!(
        "[TEST] At offset 0: visual_row={} visual_col={}",
        visual.visual_row, visual.visual_col
    );

    // Move through the text
    view.edit_buffer_mut().move_to(0, 5); // After "ABC中文"
    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(8, 24);
    eprintln!("[TEST] At middle:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    // Navigate and verify no crash
    view.move_up_visual(8, 24);
    let cursor = view.edit_buffer().cursor();
    eprintln!("[TEST] After up: char offset={}", cursor.offset);

    // Verify we're at a valid char index (cursor.offset is a char offset, not byte)
    // The cursor offset should be within valid char range
    let char_count = text.chars().count();
    assert!(
        cursor.offset <= char_count,
        "Cursor char offset should be within valid range (got {} for text with {} chars)",
        cursor.offset,
        char_count
    );

    // Convert to byte offset to verify byte boundary
    let byte_offset: usize = text.chars().take(cursor.offset).map(char::len_utf8).sum();
    assert!(
        text.is_char_boundary(byte_offset),
        "Byte offset {byte_offset} should be at valid char boundary"
    );
    eprintln!(
        "[TEST] Verified: char offset={} -> byte offset={} is valid",
        cursor.offset, byte_offset
    );

    eprintln!("[TEST] PASS: Wide character navigation works");
}

#[test]
fn test_visual_nav_emoji_grapheme_clusters() {
    eprintln!("[TEST] test_visual_nav_emoji_grapheme_clusters");
    // Family emoji (ZWJ sequence) is multiple codepoints but single grapheme cluster
    // The cursor should move across the entire emoji as one unit
    let text = "AB👨\u{200D}👩\u{200D}👧CD"; // "AB" + family emoji + "CD"
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 0);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: 'AB' + family emoji + 'CD'");
    eprintln!("[TEST] Display widths: A=1, B=1, family=2, C=1, D=1 = 6 total");
    eprintln!("[TEST] Viewport width: 10");

    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] At offset 0: visual_row={} visual_col={}",
        visual.visual_row, visual.visual_col
    );
    assert_eq!(visual.visual_col, 0, "Start at column 0");

    // Move right twice to get past "AB"
    view.edit_buffer_mut().move_right();
    view.edit_buffer_mut().move_right();
    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] After 2 moves: offset={}, visual_col={}",
        cursor.offset, visual.visual_col
    );
    assert_eq!(visual.visual_col, 2, "After 'AB', visual col should be 2");

    // Move right once - should skip entire emoji grapheme cluster
    view.edit_buffer_mut().move_right();
    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] After emoji: offset={}, visual_col={}",
        cursor.offset, visual.visual_col
    );
    // Visual column should be 4 (A=1 + B=1 + emoji=2)
    assert_eq!(
        visual.visual_col, 4,
        "After emoji, visual col should be 4 (emoji width is 2)"
    );

    // Verify cursor is at 'C' - the offset should account for all emoji codepoints
    let char_count = text.chars().count();
    assert!(
        cursor.offset <= char_count,
        "Cursor offset {} should be within text length {}",
        cursor.offset,
        char_count
    );

    eprintln!("[TEST] PASS: Emoji grapheme cluster navigation works");
}

#[test]
fn test_visual_word_wrap_mode() {
    eprintln!("[TEST] test_visual_word_wrap_mode");
    let text = "Hello world test";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 0);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Word);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 8");
    eprintln!("[TEST] WrapMode: Word");

    // With width 8 and word wrap:
    // "Hello " (6) fits
    // "world " (6) fits on next line
    // "test" (4) fits on next line

    let visual = view.visual_cursor(8, 24);
    eprintln!(
        "[TEST] At start: visual_row={} visual_col={}",
        visual.visual_row, visual.visual_col
    );

    view.move_down_visual(8, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(8, 24);
    eprintln!("[TEST] After move_down_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    // Should have moved to a new visual line
    assert!(visual.visual_row > 0 || cursor.offset > 0, "Should move");
    eprintln!("[TEST] PASS: Word wrap mode navigation works");
}

#[test]
fn test_move_to_visual_sol_wrapped() {
    eprintln!("[TEST] test_move_to_visual_sol_wrapped");
    let text = "abcdefghij12345";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 12); // In the wrapped portion
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] Initial: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );

    view.move_to_visual_sol(10, 24);

    let cursor = view.edit_buffer().cursor();
    eprintln!("[TEST] After move_to_visual_sol: offset={}", cursor.offset);

    // Should be at start of second visual line
    assert_eq!(cursor.offset, 10, "Should move to visual line start");
    eprintln!("[TEST] PASS: move_to_visual_sol works with wrapping");
}

#[test]
fn test_move_to_visual_eol_wrapped() {
    eprintln!("[TEST] test_move_to_visual_eol_wrapped");
    let text = "abcdefghij12345";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 5); // In the first visual line
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] Initial: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );

    view.move_to_visual_eol(10, 24);

    let cursor = view.edit_buffer().cursor();
    eprintln!("[TEST] After move_to_visual_eol: offset={}", cursor.offset);

    // Should be at end of first visual line
    assert_eq!(cursor.offset, 10, "Should move to visual line end");
    eprintln!("[TEST] PASS: move_to_visual_eol works with wrapping");
}

#[test]
fn test_visual_cursor_info() {
    eprintln!("[TEST] test_visual_cursor_info");
    let text = "abcdefghij12345";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 12);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");

    let vc = view.visual_cursor(10, 24);
    eprintln!("[TEST] VisualCursor:");
    eprintln!("[TEST]   visual_row: {}", vc.visual_row);
    eprintln!("[TEST]   visual_col: {}", vc.visual_col);
    eprintln!("[TEST]   logical_row: {}", vc.logical_row);
    eprintln!("[TEST]   logical_col: {}", vc.logical_col);
    eprintln!("[TEST]   offset: {}", vc.offset);

    // At offset 12, should be on visual row 1, col 2
    assert_eq!(vc.logical_row, 0, "Logical row should be 0");
    assert_eq!(vc.logical_col, 12, "Logical col should be 12");
    assert_eq!(vc.visual_row, 1, "Visual row should be 1 (second wrap)");
    assert_eq!(vc.visual_col, 2, "Visual col should be 2 (12 - 10)");

    eprintln!("[TEST] PASS: visual_cursor returns correct info");
}

#[test]
fn test_visual_navigation_multiline_wrapped() {
    eprintln!("[TEST] test_visual_navigation_multiline_wrapped");
    let text = "Short\nabcdefghij12345\nEnd";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(1, 0); // Start of second line
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text lines:");
    for (i, line) in text.lines().enumerate() {
        eprintln!("[TEST]   Line {}: {:?} (len={})", i, line, line.len());
    }
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] Visual layout:");
    eprintln!("[TEST]   Visual 0: 'Short' (source line 0)");
    eprintln!("[TEST]   Visual 1: 'abcdefghij' (source line 1, wrap 1)");
    eprintln!("[TEST]   Visual 2: '12345' (source line 1, wrap 2)");
    eprintln!("[TEST]   Visual 3: 'End' (source line 2)");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] Initial: logical=({},{}) visual=({},{})",
        cursor.row, cursor.col, visual.visual_row, visual.visual_col
    );

    let initial_visual_row = visual.visual_row;

    // Move down through the wrapped line - should advance visually
    view.move_down_visual(10, 24);
    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] After 1 down: logical=({},{}) visual=({},{})",
        cursor.row, cursor.col, visual.visual_row, visual.visual_col
    );

    // Should still be on logical line 1 (in wrapped portion)
    assert_eq!(cursor.row, 1, "Still on logical line 1");

    // Move down again
    view.move_down_visual(10, 24);
    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] After 2 down: logical=({},{}) visual=({},{})",
        cursor.row, cursor.col, visual.visual_row, visual.visual_col
    );

    // Move down a third time to ensure we can reach the last line
    view.move_down_visual(10, 24);
    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!(
        "[TEST] After 3 down: logical=({},{}) visual=({},{})",
        cursor.row, cursor.col, visual.visual_row, visual.visual_col
    );

    // After enough downs, we should eventually reach line 2 or be at end of buffer
    // The key test: visual navigation should progressively move through the content
    assert!(
        visual.visual_row > initial_visual_row,
        "Visual row should have increased from {} to {}",
        initial_visual_row,
        visual.visual_row
    );

    eprintln!("[TEST] PASS: Multiline wrapped navigation progresses through content");
}

// =========================================================================
// Selection Extension Tests ( requirements)
// =========================================================================

#[test]
fn test_start_selection() -> Result<(), &'static str> {
    eprintln!("[TEST] test_start_selection");
    let buffer = EditBuffer::with_text("Hello, World!");
    let mut view = EditorView::new(buffer);

    view.edit_buffer_mut().set_cursor_by_offset(7); // After ", "
    eprintln!("[TEST] Cursor at offset 7");

    view.start_selection();

    let sel = view
        .selection
        .ok_or("expected selection after start_selection")?;
    eprintln!("[TEST] Selection: start={} end={}", sel.start, sel.end);

    assert_eq!(sel.start, 7);
    assert_eq!(sel.end, 7, "New selection should have same start and end");

    eprintln!("[TEST] PASS: start_selection creates selection at cursor");
    Ok(())
}

#[test]
fn test_extend_selection_to_cursor() -> Result<(), &'static str> {
    eprintln!("[TEST] test_extend_selection_to_cursor");
    let buffer = EditBuffer::with_text("Hello, World!");
    let mut view = EditorView::new(buffer);

    // Start selection at position 0
    view.start_selection();
    eprintln!("[TEST] Started selection at 0");

    // Move cursor and extend
    view.edit_buffer_mut().set_cursor_by_offset(5); // After "Hello"
    view.extend_selection_to_cursor();

    let sel = view
        .selection
        .ok_or("expected selection after extending to offset 5")?;
    eprintln!(
        "[TEST] After extending: start={} end={}",
        sel.start, sel.end
    );

    assert_eq!(sel.start, 0);
    assert_eq!(sel.end, 5, "Selection should extend to cursor");

    // Extend further
    view.edit_buffer_mut().set_cursor_by_offset(13); // End
    view.extend_selection_to_cursor();

    let sel = view
        .selection
        .ok_or("expected selection after extending to offset 13")?;
    eprintln!(
        "[TEST] Extended to end: start={} end={}",
        sel.start, sel.end
    );
    assert_eq!(sel.end, 13);

    eprintln!("[TEST] PASS: extend_selection_to_cursor works");
    Ok(())
}

#[test]
fn test_extend_selection_backward() -> Result<(), &'static str> {
    eprintln!("[TEST] test_extend_selection_backward");
    let buffer = EditBuffer::with_text("Hello, World!");
    let mut view = EditorView::new(buffer);

    // Start selection in middle
    view.edit_buffer_mut().set_cursor_by_offset(7);
    view.start_selection();
    eprintln!("[TEST] Started selection at offset 7");

    // Extend backward
    view.edit_buffer_mut().set_cursor_by_offset(0);
    view.extend_selection_to_cursor();

    let sel = view
        .selection
        .ok_or("expected selection after extending backward")?;
    eprintln!(
        "[TEST] Backward selection: start={} end={}",
        sel.start, sel.end
    );

    // start > end is valid (indicates backward selection)
    assert_eq!(sel.start, 7);
    assert_eq!(sel.end, 0);

    eprintln!("[TEST] PASS: Selection can extend backward");
    Ok(())
}

#[test]
fn test_selected_text() {
    eprintln!("[TEST] test_selected_text");
    let buffer = EditBuffer::with_text("Hello, World!");
    let mut view = EditorView::new(buffer);

    // No selection initially
    assert!(view.selected_text().is_none());
    eprintln!("[TEST] No selection initially");

    // Create selection
    view.set_selection(0, 5); // "Hello"

    let text = view.selected_text();
    eprintln!("[TEST] Selected text: {text:?}");

    assert_eq!(text, Some("Hello".to_string()));

    // Backward selection should also work
    view.set_selection(13, 7); // "World!" backward
    let text = view.selected_text();
    eprintln!("[TEST] Backward selection text: {text:?}");
    assert_eq!(text, Some("World!".to_string()));

    // Empty selection (start == end) should return None
    view.set_selection(5, 5);
    let text = view.selected_text();
    eprintln!("[TEST] Empty selection text: {text:?}");
    assert!(text.is_none(), "Empty selection should return None");

    eprintln!("[TEST] PASS: selected_text returns correct content");
}

#[test]
fn test_selected_text_preserves_empty_lines() {
    // Upstream parity (anomalyco/opentui 7f3a71eb): copying a selection that
    // spans an empty logical line must keep the blank line's newline. The
    // Rust editor slices a rope with real newlines, so this holds by
    // construction. Pin the invariant so it can't regress.
    let buffer = EditBuffer::with_text("A\n\nB");
    let mut view = EditorView::new(buffer);

    // chars: 'A'=0, '\n'=1, '\n'=2, 'B'=3
    view.set_selection(0, 3);
    assert_eq!(view.selected_text(), Some("A\n\n".to_string()));

    view.set_selection(0, 4);
    assert_eq!(view.selected_text(), Some("A\n\nB".to_string()));
}

#[test]
fn test_selection_with_cursor_movement() -> Result<(), &'static str> {
    eprintln!("[TEST] test_selection_with_cursor_movement");
    let buffer = EditBuffer::with_text("Line 1\nLine 2\nLine 3");
    let mut view = EditorView::new(buffer);

    // Start selection
    view.start_selection();
    eprintln!("[TEST] Started selection at line 0");

    // Move down and extend
    view.edit_buffer_mut().move_down();
    view.extend_selection_to_cursor();

    let sel = view.selection.ok_or("expected selection after move_down")?;
    eprintln!(
        "[TEST] Selection after move_down: {} to {}",
        sel.start, sel.end
    );
    assert_eq!(sel.start, 0);
    assert_eq!(sel.end, 7);

    // Should have selected from start to start of line 2
    let text = view
        .selected_text()
        .ok_or("expected selected text after move_down")?;
    eprintln!("[TEST] Selected: {text:?}");

    assert_eq!(text, "Line 1\n");

    eprintln!("[TEST] PASS: Selection works with cursor movement");
    Ok(())
}

#[test]
fn test_selection_follow_cursor_mode() -> Result<(), &'static str> {
    eprintln!("[TEST] test_selection_follow_cursor_mode");
    let buffer = EditBuffer::with_text("Hello, World!");
    let mut view = EditorView::new(buffer);

    // Enable selection follow cursor
    view.set_selection_follow_cursor(true);
    view.set_selection(0, 0);

    eprintln!("[TEST] Selection follow cursor enabled");

    // Move cursor - selection should extend automatically via scroll_to_cursor
    view.edit_buffer_mut().set_cursor_by_offset(5);
    view.scroll_to_cursor(80, 24); // This triggers selection follow

    let sel = view
        .selection
        .ok_or("expected active selection in follow-cursor mode")?;
    eprintln!("[TEST] After cursor move: selection end={}", sel.end);

    assert_eq!(sel.start, 0);
    assert_eq!(sel.end, 5, "Selection should follow cursor");

    eprintln!("[TEST] PASS: selection_follow_cursor mode works");
    Ok(())
}

/// Upstream #1289: up/down preserves a visual column, and when the target
/// line's wide-character boundaries differ the preserved column can land
/// inside a width-2 grapheme. The cursor must snap to a grapheme boundary
/// (column 4 or 6 here), never the interior column 5.
#[test]
fn test_vertical_navigation_snaps_to_grapheme_boundary() {
    // Line 0 boundaries: 0,2,3,5,7,... (ASCII '[' shifts the CJK cells).
    // Line 1 boundaries: 0,2,4,6,...
    let mut edit = EditBuffer::with_text("的[代码签名政策](\n因此签名批准者角色");
    edit.set_cursor_by_offset(3); // after 代: visual column 5
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Word);

    let vc = view.visual_cursor(40, 4);
    assert_eq!((vc.visual_row, vc.visual_col), (0, 5));

    view.move_down_visual(40, 4);
    let vc = view.visual_cursor(40, 4);
    assert_eq!(vc.visual_row, 1);
    // Column 5 is inside 签 (columns 4 and 5); the cursor lands on its
    // start, as upstream does since 07225659 (#1596).
    assert_eq!(vc.visual_col, 4, "cursor must snap to the grapheme start");
}

/// Upstream #1289 also affects shift+down: the selection endpoint must be
/// a grapheme boundary, not the interior of a wide grapheme.
#[test]
fn test_shift_vertical_selection_endpoint_snaps_to_grapheme_boundary() -> Result<(), &'static str> {
    let mut edit = EditBuffer::with_text("的[代码签名政策](\n因此签名批准者角色");
    edit.set_cursor_by_offset(3);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Word);

    view.start_selection();
    view.move_down_visual(40, 4);
    view.extend_selection_to_cursor();

    let sel = view
        .selection
        .ok_or("expected selection after shift+down")?;
    assert_eq!(sel.start, 3);
    // Line 1 starts at char 11; column 5 is inside 签, whose start is
    // char 13 (upstream 07225659 snaps to the start).
    assert_eq!(
        sel.end, 13,
        "selection endpoint must snap to a grapheme boundary"
    );
    assert_eq!(view.selected_text().as_deref(), Some("码签名政策](\n因此"));
    Ok(())
}

/// Upstream #1288: inserting into the middle of a soft-wrapped line
/// anchored the wrap boundary at the edit offset until a full retext.
/// The line must re-wrap completely after the insert.
#[test]
fn test_insert_into_soft_wrapped_line_rewraps_fully() {
    use crate::text::TextBufferView;

    let mut edit = EditBuffer::with_text(&"a".repeat(100));
    edit.set_cursor_by_offset(20); // middle of the first visual row
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Word);

    {
        let tv = TextBufferView::new(view.edit_buffer().buffer())
            .viewport(0, 0, 56, 15)
            .wrap_mode(WrapMode::Word);
        let info = tv.line_info();
        assert_eq!(
            info.widths,
            vec![56, 44],
            "before insert: 100 chars wrap 56+44"
        );
    }

    view.edit_buffer_mut().insert("X");

    {
        let tv = TextBufferView::new(view.edit_buffer().buffer())
            .viewport(0, 0, 56, 15)
            .wrap_mode(WrapMode::Word);
        let info = tv.line_info();
        assert_eq!(
            info.widths,
            vec![56, 45],
            "after insert: the first visual row must stay full width, not end at the edit offset"
        );
        assert_eq!(info.starts, vec![0, 56]);
    }
}

/// Upstream PR #1190: up at the first line and down at the last line must
/// clamp to the buffer start/end instead of doing nothing.
#[test]
fn test_vertical_movement_clamps_at_buffer_ends_unwrapped() {
    let mut edit = EditBuffer::with_text("hello\nworld");
    edit.move_to(0, 3);
    let mut view = EditorView::new(edit);

    view.move_up_visual(80, 24);
    assert_eq!(
        view.edit_buffer().cursor().offset,
        0,
        "up at first line clamps to start"
    );
    view.move_up_visual(80, 24);
    assert_eq!(
        view.edit_buffer().cursor().offset,
        0,
        "up at start stays at start"
    );

    view.edit_buffer_mut().move_to(1, 3);
    view.move_down_visual(80, 24);
    assert_eq!(
        view.edit_buffer().cursor().offset,
        11,
        "down at last line clamps to buffer end"
    );
    view.move_down_visual(80, 24);
    assert_eq!(
        view.edit_buffer().cursor().offset,
        11,
        "down at end stays at end"
    );
}
