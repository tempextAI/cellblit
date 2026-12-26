#![allow(clippy::uninlined_format_args)]
use super::super::*;

/// `Cursor::col` counts characters; the visual column counts cells. After
/// two wide glyphs the cursor sits at display column 4 in both wrap modes,
/// and a combining mark adds no width.
#[test]
fn visual_cursor_uses_display_columns_in_both_wrap_modes() {
    for wrap in [WrapMode::None, WrapMode::Word] {
        let mut edit = EditBuffer::with_text("世界hello");
        edit.set_cursor_by_offset(2);
        let mut view = EditorView::new(edit);
        view.set_wrap_mode(wrap);
        let visual = view.visual_cursor(80, 24);
        assert_eq!(visual.logical_col, 2, "{wrap:?}");
        assert_eq!(
            visual.visual_col, 4,
            "{wrap:?}: cursor after two wide glyphs"
        );

        let mut edit = EditBuffer::with_text("e\u{301}x");
        edit.set_cursor_by_offset(2);
        let mut view = EditorView::new(edit);
        view.set_wrap_mode(wrap);
        let visual = view.visual_cursor(80, 24);
        assert_eq!(visual.logical_col, 2, "{wrap:?}");
        assert_eq!(
            visual.visual_col, 1,
            "{wrap:?}: combining mark has no width"
        );
    }
}

/// The plain `render_to` path keeps multi-codepoint clusters readable: a
/// host that builds a fresh buffer and reads it back with `cell_text`
/// gets each cluster, not a placeholder that draws as U+FFFD
///.
#[test]
fn render_to_keeps_multi_codepoint_clusters_readable() -> Result<(), std::num::TryFromIntError> {
    use unicode_segmentation::UnicodeSegmentation;

    let lines = [
        "x",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}",
        "\u{1F44D}\u{1F3FD}",
        "\u{1F1FA}\u{1F1F8}",
        "\u{915}\u{94D}\u{937}\u{93F}",
    ];
    let mut view = EditorView::new(EditBuffer::with_text(&lines.join("\n")));
    let mut out = OptimizedBuffer::new(20, 8);
    view.render_to(&mut out, 0, 0, 20, 8);

    let mut checked_clusters = 0usize;
    for (row, line) in lines.iter().enumerate().skip(1) {
        let row = u32::try_from(row)?;
        let mut col = 0u32;
        for cluster in line.graphemes(true) {
            let text = out.cell_text(col, row, None);
            assert_eq!(
                text.as_deref(),
                Some(cluster),
                "row {row} col {col}: cluster {cluster:?}"
            );
            col += u32::try_from(crate::unicode::display_width(cluster))?;
            checked_clusters += 1;
        }
    }
    assert_eq!(out.cell_text(0, 0, None).as_deref(), Some("x"));
    assert!(checked_clusters >= lines.len() - 1);
    Ok(())
}

/// The layout cache survives from one frame to the next and is dropped
/// when the document changes, so an idle frame costs the viewport, not
/// the document.

#[test]
fn test_editor_view_basic() {
    let edit = EditBuffer::with_text("Hello\nWorld");
    let view = EditorView::new(edit);
    assert_eq!(view.edit_buffer().text(), "Hello\nWorld");
}

#[test]
fn test_editor_scroll_to_cursor() {
    let mut edit = EditBuffer::with_text("Line 1\nLine 2\nLine 3\nLine 4\nLine 5");
    edit.move_to(4, 0);
    let mut view = EditorView::new(edit);
    assert_eq!(view.scroll_y.get(), 0);
    assert_eq!(view.scroll_x.get(), 0);

    view.scroll_to_cursor(80, 3);
    assert_eq!(view.scroll_y.get(), 3);
    assert_eq!(view.scroll_x.get(), 0);

    view.edit_buffer_mut().move_to(0, 0);
    view.scroll_to_cursor(80, 3);
    assert_eq!(view.scroll_y.get(), 0);
}

#[test]
fn test_gutter_width() {
    let edit = EditBuffer::with_text(&"x\n".repeat(100));
    let mut view = EditorView::new(edit);
    view.set_line_numbers(true);

    // 100 lines = 3 digits + 2 padding = 5
    assert_eq!(view.gutter_width(), 5);
}

// =========================================================================
// Visual Navigation Tests with Detailed Logging ( requirements)
// =========================================================================

#[test]
fn test_visual_move_up_no_wrap() {
    eprintln!("[TEST] test_visual_move_up_no_wrap");
    let text = "Line 1\nLine 2\nLine 3";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(1, 3); // Middle of line 2
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::None);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] WrapMode: None");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(80, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );
    assert_eq!(cursor.row, 1);

    view.move_up_visual(80, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(80, 24);
    eprintln!("[TEST] After move_up_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    assert_eq!(cursor.row, 0, "Should move to line 0");
    eprintln!("[TEST] PASS: move_up_visual works without wrapping");
}

/// Upstream `getVirtualLineCount` counts rows after wrapping: at width 10
/// with character wrap, the 15-character line takes two rows, so three
/// logical lines are four rows. Without wrap they stay three. At width 15
/// the long line fits one row, until the line-number gutter takes part of
/// the width.
#[test]
fn virtual_line_count_counts_wrapped_rows_inside_the_gutter() {
    let mut view = EditorView::new(EditBuffer::with_text("Short\nabcdefghij12345\nEnd"));
    view.set_wrap_mode(WrapMode::None);
    assert_eq!(view.virtual_line_count(10, 24), 3);
    view.set_wrap_mode(WrapMode::Char);
    assert_eq!(view.virtual_line_count(10, 24), 4);
    assert_eq!(view.virtual_line_count(15, 24), 3);
    view.set_line_numbers(true);
    assert!(view.gutter_width() > 0, "line numbers take a gutter");
    assert_eq!(view.virtual_line_count(15, 24), 4);
}

#[test]
fn test_visual_move_up_with_wrap() {
    eprintln!("[TEST] test_visual_move_up_with_wrap");
    // Create text where second line wraps at width 10
    let text = "Short\nabcdefghij12345\nEnd";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(1, 12); // In the wrapped portion of line 1
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] WrapMode: Char");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    let initial_visual_row = visual.visual_row;

    view.move_up_visual(10, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] After move_up_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    assert!(
        visual.visual_row < initial_visual_row,
        "Visual row should decrease"
    );
    eprintln!("[TEST] PASS: move_up_visual works with wrapping");
}

#[test]
fn test_visual_move_up_within_wrapped_line() {
    eprintln!("[TEST] test_visual_move_up_within_wrapped_line");
    // Single line that wraps multiple times
    let text = "abcdefghijklmnopqrstuvwxyz";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 15); // In the middle, past first wrap
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Text length: {} chars", text.len());
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] WrapMode: Char");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    // Should be on visual line 1 (chars 10-19)
    assert_eq!(
        visual.visual_row, 1,
        "Should start on visual line 1 (second wrap segment)"
    );

    view.move_up_visual(10, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] After move_up_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    // Still on logical line 0, but visual line 0
    assert_eq!(cursor.row, 0, "Should stay on logical line 0");
    assert_eq!(visual.visual_row, 0, "Should move to visual line 0");
    eprintln!("[TEST] PASS: move_up_visual works within wrapped line");
}

#[test]
fn test_visual_move_down_no_wrap() {
    eprintln!("[TEST] test_visual_move_down_no_wrap");
    let text = "Line 1\nLine 2\nLine 3";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 3);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::None);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] WrapMode: None");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(80, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    view.move_down_visual(80, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(80, 24);
    eprintln!("[TEST] After move_down_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    assert_eq!(cursor.row, 1, "Should move to line 1");
    eprintln!("[TEST] PASS: move_down_visual works without wrapping");
}

#[test]
fn test_visual_move_down_with_wrap() {
    eprintln!("[TEST] test_visual_move_down_with_wrap");
    let text = "abcdefghij12345\nEnd";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 5); // In first wrap segment
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] WrapMode: Char");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );
    assert_eq!(visual.visual_row, 0);

    view.move_down_visual(10, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] After move_down_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    // Should move to visual line 1 (still logical line 0, wrapped portion)
    assert_eq!(visual.visual_row, 1, "Should move to visual line 1");
    assert_eq!(cursor.row, 0, "Should still be on logical line 0");
    eprintln!("[TEST] PASS: move_down_visual works with wrapping");
}

#[test]
fn test_visual_move_down_within_wrapped_line() {
    eprintln!("[TEST] test_visual_move_down_within_wrapped_line");
    let text = "abcdefghijklmnopqrstuvwxyz";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 5); // In the first visual line
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Text length: {} chars", text.len());
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] WrapMode: Char");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );
    assert_eq!(visual.visual_row, 0);

    view.move_down_visual(10, 24);

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] After move_down_visual:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    assert_eq!(cursor.row, 0, "Should stay on logical line 0");
    assert_eq!(
        visual.visual_row, 1,
        "Should move to visual line 1 (second wrap segment)"
    );
    eprintln!("[TEST] PASS: move_down_visual works within wrapped line");
}

#[test]
fn test_visual_line_start() {
    eprintln!("[TEST] test_visual_line_start");
    let text = "abcdefghij12345";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 12); // In the wrapped portion
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] WrapMode: Char");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    let sol = view.get_visual_sol(10, 24);
    eprintln!("[TEST] Visual SOL offset: {sol}");
    eprintln!(
        "[TEST] Character at SOL: {:?}",
        text.chars().nth(sol).unwrap_or(' ')
    );

    // Cursor is at offset 12, which is in the second visual line (chars 10-14)
    // SOL should be 10 (start of second visual line)
    assert_eq!(
        sol, 10,
        "Visual line start should be 10 (start of wrap segment)"
    );
    eprintln!("[TEST] PASS: get_visual_sol returns correct offset");
}

#[test]
fn test_visual_line_end() {
    eprintln!("[TEST] test_visual_line_end");
    let text = "abcdefghij12345";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 5); // In the first visual line
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    eprintln!("[TEST] Text: {text:?}");
    eprintln!("[TEST] Viewport width: 10");
    eprintln!("[TEST] WrapMode: Char");

    let cursor = view.edit_buffer().cursor();
    let visual = view.visual_cursor(10, 24);
    eprintln!("[TEST] Initial position:");
    eprintln!(
        "[TEST]   Logical: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    eprintln!(
        "[TEST]   Visual: row={} col={}",
        visual.visual_row, visual.visual_col
    );

    let eol = view.get_visual_eol(10, 24);
    eprintln!("[TEST] Visual EOL offset: {eol}");
    eprintln!(
        "[TEST] Character before EOL: {:?}",
        text.chars().nth(eol.saturating_sub(1)).unwrap_or(' ')
    );

    // First visual line covers chars 0-9, so EOL should be 10
    assert_eq!(
        eol, 10,
        "Visual line end should be 10 (end of first wrap segment)"
    );
    eprintln!("[TEST] PASS: get_visual_eol returns correct offset");
}

#[test]
fn test_visual_nav_preserves_column() {
    eprintln!("[TEST] test_visual_nav_preserves_column");
    let text = "Short\nMedium line\nAnother short";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(1, 8); // Column 8 in "Medium line"
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::None);

    eprintln!("[TEST] Text:");
    for (i, line) in text.lines().enumerate() {
        eprintln!("[TEST]   Line {}: {:?} (len={})", i, line, line.len());
    }

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] Initial: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    assert_eq!(cursor.col, 8);

    // Move up - "Short" only has 5 chars, so col should clamp
    view.move_up_visual(80, 24);

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] After up: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    assert_eq!(cursor.row, 0);
    // In non-wrapped mode, move_up uses edit_buffer.move_up()
    // which preserves column as much as possible

    // Move down twice
    view.move_down_visual(80, 24);
    view.move_down_visual(80, 24);

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] After 2x down: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    assert_eq!(cursor.row, 2);

    eprintln!("[TEST] PASS: Column position handled correctly during navigation");
}

#[test]
fn test_visual_nav_at_buffer_start() {
    eprintln!("[TEST] test_visual_nav_at_buffer_start");
    let text = "Line 1\nLine 2";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(0, 0);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::None);

    eprintln!("[TEST] Text: {text:?}");

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] Initial: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );

    // At start, try to move up
    eprintln!("[TEST] At buffer start, calling move_up_visual");
    view.move_up_visual(80, 24);

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] After up at start: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    assert_eq!(cursor.row, 0, "Should stay at start row");
    assert_eq!(cursor.col, 0, "Should stay at start col");

    eprintln!("[TEST] PASS: Boundary condition at start handled (no crash)");
}

#[test]
fn test_visual_nav_at_buffer_end() {
    eprintln!("[TEST] test_visual_nav_at_buffer_end");
    let text = "Line 1\nLine 2";
    let mut edit = EditBuffer::with_text(text);
    edit.move_to(1, 6);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::None);

    eprintln!("[TEST] Text: {text:?}");

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] Initial: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );

    // At end, try to move down
    eprintln!("[TEST] At buffer end, calling move_down_visual");
    view.move_down_visual(80, 24);

    let cursor = view.edit_buffer().cursor();
    eprintln!(
        "[TEST] After down at end: row={} col={} offset={}",
        cursor.row, cursor.col, cursor.offset
    );
    assert_eq!(cursor.row, 1, "Should stay at end row");

    eprintln!("[TEST] PASS: Boundary condition at end handled (no crash)");
}
