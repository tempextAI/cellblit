#![allow(clippy::uninlined_format_args)]
use super::super::{EditBuffer, EditorView, Extmark, ExtmarkSet, OptimizedBuffer, Style, WrapMode};
use crate::text::{ExtmarkId, ExtmarkKind};

/// Upstream PR #1190, wrapped variant: the clamp applies at the first and
/// last VISUAL line of a soft-wrapped buffer.
#[test]
fn test_vertical_movement_clamps_at_buffer_ends_wrapped() {
    let mut edit = EditBuffer::with_text("abcdefghij");
    edit.set_cursor_by_offset(2);
    let mut view = EditorView::new(edit);
    view.set_wrap_mode(WrapMode::Char);

    // Width 4 wraps to "abcd" / "efgh" / "ij".
    view.move_up_visual(4, 24);
    assert_eq!(view.edit_buffer().cursor().offset, 0);

    view.edit_buffer_mut().set_cursor_by_offset(9); // last visual line
    view.move_down_visual(4, 24);
    assert_eq!(
        view.edit_buffer().cursor().offset,
        10,
        "down clamps to buffer end"
    );
}

/// Upstream PR #1190: shift+up at the first line must extend the
/// selection to the buffer start rather than leaving it empty.
#[test]
fn test_shift_up_at_first_line_extends_selection_to_start() {
    let mut edit = EditBuffer::with_text("hello\nworld");
    edit.move_to(0, 3);
    let mut view = EditorView::new(edit);

    view.start_selection();
    view.move_up_visual(80, 24);
    view.extend_selection_to_cursor();

    assert_eq!(view.selected_text().unwrap(), "hel");
}

/// Upstream #452: the line-number gutter stopped rendering numbers beyond
/// line 99. Numbers must render for all lines (here 100..=109).
#[test]
fn test_line_numbers_render_beyond_99() {
    let text = (1..=120)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let edit = EditBuffer::with_text(&text);
    let mut view = EditorView::new(edit);
    view.set_line_numbers(true);
    view.set_scroll(0, 99); // first visible row shows line 100

    assert_eq!(view.gutter_width(), 5, "3 digits + 2 padding");

    let mut output = OptimizedBuffer::new(20, 10);
    view.render_to(&mut output, 0, 0, 20, 10);

    let gutter_row = |y: u32| -> String {
        (0..5)
            .map(|x| {
                output
                    .get(x, y)
                    .and_then(|cell| cell.content.as_char())
                    .unwrap_or(' ')
            })
            .collect()
    };

    assert_eq!(gutter_row(0), " 100 ");
    assert_eq!(gutter_row(9), " 109 ");
}

// =============================================
// Screen cell to text offset, and click selection
// (upstream #74 / PR #1229)
// =============================================

/// The base case the rest of the mouse path depends on: a cell in the text
/// area names the character drawn there.
#[test]
fn test_offset_at_cell_maps_column_to_offset() {
    let view = EditorView::new(EditBuffer::with_text("hello world"));

    assert_eq!(view.offset_at_cell(0, 0, 20, 5), Some(0));
    assert_eq!(view.offset_at_cell(6, 0, 20, 5), Some(6));
}

/// Rows map to logical lines when nothing is wrapped, so a click on the
/// third row edits the third line and not a wrapped fragment of the first.
#[test]
fn test_offset_at_cell_maps_row_to_line() {
    let view = EditorView::new(EditBuffer::with_text("one\ntwo\nthree"));

    assert_eq!(view.offset_at_cell(0, 1, 20, 5), Some(4));
    assert_eq!(view.offset_at_cell(2, 2, 20, 5), Some(10));
}

/// The gutter holds line numbers, not text. Mapping it to column 0 would
/// silently move the cursor whenever a user clicked a line number.
#[test]
fn test_offset_at_cell_in_gutter_returns_none() {
    let mut view = EditorView::new(EditBuffer::with_text("one\ntwo\nthree"));
    view.set_line_numbers(true);
    assert_eq!(view.gutter_width(), 3);

    assert_eq!(view.offset_at_cell(0, 0, 20, 5), None);
    assert_eq!(view.offset_at_cell(2, 0, 20, 5), None);
    assert_eq!(
        view.offset_at_cell(3, 0, 20, 5),
        Some(0),
        "the first text column is just past the gutter"
    );
    assert_eq!(view.offset_at_cell(5, 0, 20, 5), Some(2));
}

/// Clicking in the empty space to the right of a short line must put the
/// cursor at the end of that line, not on the newline or the line below.
#[test]
fn test_offset_at_cell_past_end_of_line_clamps_to_line_end() {
    let view = EditorView::new(EditBuffer::with_text("hi\nthere"));

    assert_eq!(view.offset_at_cell(10, 0, 20, 5), Some(2));
    assert_eq!(view.offset_at_cell(19, 1, 20, 5), Some(8));
}

/// Most of an editor's viewport is usually empty. A click below the last
/// line has to resolve to a real offset rather than falling off the end of
/// the virtual line list.
#[test]
fn test_offset_at_cell_below_last_line_clamps_to_last_line() {
    let view = EditorView::new(EditBuffer::with_text("one\ntwo"));

    assert_eq!(view.offset_at_cell(0, 9, 20, 12), Some(4));
    assert_eq!(
        view.offset_at_cell(15, 11, 20, 12),
        Some(7),
        "past the end of the last line is the end of the buffer"
    );
}

/// A wide (CJK) grapheme occupies two cells. A click on its second cell
/// must resolve to the grapheme start; an offset between the two cells
/// would split the character and corrupt any edit made there.
#[test]
fn test_offset_at_cell_on_wide_grapheme_second_column_resolves_to_start() {
    let view = EditorView::new(EditBuffer::with_text("日本"));

    assert_eq!(
        view.offset_at_cell(0, 0, 20, 5),
        Some(0),
        "first cell of 日"
    );
    assert_eq!(
        view.offset_at_cell(1, 0, 20, 5),
        Some(0),
        "second cell of 日"
    );
    assert_eq!(
        view.offset_at_cell(2, 0, 20, 5),
        Some(1),
        "first cell of 本"
    );
    assert_eq!(
        view.offset_at_cell(3, 0, 20, 5),
        Some(1),
        "second cell of 本"
    );
    assert_eq!(
        view.offset_at_cell(4, 0, 20, 5),
        Some(2),
        "past the line end"
    );
}

/// A tab is drawn as several cells but is one character. Every cell it
/// covers has to name the tab itself.
#[test]
fn test_offset_at_cell_inside_a_tab_resolves_to_the_tab() {
    let view = EditorView::new(EditBuffer::with_text("\tx"));
    let tab_width = view.edit_buffer().buffer().tab_width() as u32;
    assert!(tab_width > 1, "the test needs a multi-cell tab");

    assert_eq!(view.offset_at_cell(0, 0, 20, 5), Some(0));
    assert_eq!(view.offset_at_cell(tab_width - 1, 0, 20, 5), Some(0));
    assert_eq!(view.offset_at_cell(tab_width, 0, 20, 5), Some(1));
}

/// The caller passes the cell it sees on screen, so scroll position has to
/// be added back in or every click in a scrolled view is wrong.
#[test]
fn test_offset_at_cell_accounts_for_scroll() {
    let mut view = EditorView::new(EditBuffer::with_text("abcdefghij\nsecond\nthird"));
    view.set_scroll(3, 1);

    // Row 0 shows line 1 ("second") from its fourth character.
    assert_eq!(view.offset_at_cell(0, 0, 20, 5), Some(14));
    // Row 1 shows line 2 ("third"), also scrolled three columns.
    assert_eq!(view.offset_at_cell(0, 1, 20, 5), Some(21));
}

/// With wrapping on, a screen row is a wrapped fragment rather than a
/// logical line, so the mapping must go through the same virtual lines the
/// renderer draws.
#[test]
fn test_offset_at_cell_with_wrap_maps_visual_rows() {
    let mut view = EditorView::new(EditBuffer::with_text("abcdefgh"));
    view.set_wrap_mode(WrapMode::Char);

    assert_eq!(view.offset_at_cell(0, 0, 4, 5), Some(0));
    assert_eq!(
        view.offset_at_cell(0, 1, 4, 5),
        Some(4),
        "second visual row"
    );
    assert_eq!(view.offset_at_cell(2, 1, 4, 5), Some(6));
}

/// The double-click action: the whole word is selected no matter which of
/// its cells was clicked.
#[test]
fn test_select_word_at_cell_selects_the_clicked_word() {
    let mut view = EditorView::new(EditBuffer::with_text("hello world"));

    assert_eq!(view.select_word_at_cell(8, 0, 20, 5), Some((6, 11)));
    assert_eq!(view.selected_text().as_deref(), Some("world"));
    assert_eq!(
        view.edit_buffer().cursor().offset,
        11,
        "the cursor ends at the selection end, as after a drag"
    );
}

/// A double click on a space selects nothing, and it must not disturb a
/// selection that is already there.
#[test]
fn test_select_word_at_cell_on_whitespace_selects_nothing() {
    let mut view = EditorView::new(EditBuffer::with_text("hello world"));
    view.set_selection(0, 5);

    assert_eq!(view.select_word_at_cell(5, 0, 20, 5), None);
    assert_eq!(view.selected_text().as_deref(), Some("hello"));
}

/// Clicking a line number is not a word click; the gutter must not be
/// mistaken for column 0 of the text.
#[test]
fn test_select_word_at_cell_in_gutter_selects_nothing() {
    let mut view = EditorView::new(EditBuffer::with_text("hello world"));
    view.set_line_numbers(true);

    assert_eq!(view.select_word_at_cell(0, 0, 20, 5), None);
    assert_eq!(view.selected_text(), None);
}

/// Double clicking a wide grapheme must select the CJK run it belongs to,
/// which only works if the second cell resolved to the grapheme start.
#[test]
fn test_select_word_at_cell_on_wide_grapheme_selects_the_cjk_run() {
    let mut view = EditorView::new(EditBuffer::with_text("日本語 x"));

    assert_eq!(view.select_word_at_cell(3, 0, 20, 5), Some((0, 3)));
    assert_eq!(view.selected_text().as_deref(), Some("日本語"));
}

/// The triple-click action: the clicked line is selected, without its
/// terminator.
#[test]
fn test_select_line_at_cell_selects_the_clicked_line() {
    let mut view = EditorView::new(EditBuffer::with_text("first\nsecond\nthird"));

    assert_eq!(view.select_line_at_cell(2, 1, 20, 5), Some((6, 12)));
    assert_eq!(view.selected_text().as_deref(), Some("second"));
}

/// The last line has no newline to stop at, so its selection has to end at
/// the buffer end. This is where an off-by-one shows up as a panic or a
/// truncated selection.
#[test]
fn test_select_line_at_cell_on_last_line_without_trailing_newline() {
    let mut view = EditorView::new(EditBuffer::with_text("first\nlast"));

    assert_eq!(view.select_line_at_cell(1, 1, 20, 5), Some((6, 10)));
    assert_eq!(view.selected_text().as_deref(), Some("last"));
}

/// A triple click in the empty area below the text still selects a line —
/// the last one — rather than doing nothing.
#[test]
fn test_select_line_at_cell_below_last_line_selects_last_line() {
    let mut view = EditorView::new(EditBuffer::with_text("first\nlast"));

    assert_eq!(view.select_line_at_cell(0, 8, 20, 12), Some((6, 10)));
}

// =============================================
// Clickable extmarks (upstream #809 / PR #810)
// =============================================

/// Build a mark covering `span` characters from `col` on `line`.
fn spanning_mark(
    marks: &mut ExtmarkSet,
    line: usize,
    col: usize,
    span: usize,
    text: &str,
    priority: u8,
) -> ExtmarkId {
    let id = marks.add(line, col, text, ExtmarkKind::Info, Style::NONE, priority);
    marks.set_span(id, span);
    id
}

/// The point of the feature: a cell inside a mark's range names that mark,
/// so a consumer can act on the click.
#[test]
fn test_extmark_at_cell_finds_the_mark_under_the_click() {
    let view = EditorView::new(EditBuffer::with_text("let x = 1;\nlet y = 2;"));
    let mut marks = ExtmarkSet::new();
    spanning_mark(&mut marks, 1, 4, 1, "unused", 0);

    assert_eq!(
        view.extmark_at_cell(&marks, 4, 1, 20, 5).map(Extmark::text),
        Some("unused")
    );
    assert_eq!(
        view.extmark_at_cell(&marks, 5, 1, 20, 5),
        None,
        "the column after the range is outside it"
    );
    assert_eq!(
        view.extmark_at_cell(&marks, 4, 0, 20, 5),
        None,
        "a mark belongs to its own line"
    );
}

/// The gutter holds line numbers, not text, so a click there has no offset
/// and must not report a mark from column 0 of that line.
#[test]
fn test_extmark_at_cell_in_gutter_finds_nothing() {
    let mut view = EditorView::new(EditBuffer::with_text("one\ntwo"));
    view.set_line_numbers(true);
    assert_eq!(view.gutter_width(), 3);
    let mut marks = ExtmarkSet::new();
    spanning_mark(&mut marks, 0, 0, 3, "whole word", 0);

    assert_eq!(view.extmark_at_cell(&marks, 0, 0, 20, 5), None);
    assert_eq!(view.extmark_at_cell(&marks, 2, 0, 20, 5), None);
    assert_eq!(
        view.extmark_at_cell(&marks, 3, 0, 20, 5).map(Extmark::text),
        Some("whole word"),
        "the first text column is just past the gutter"
    );
}

/// A click in the empty space right of a short line resolves to the line
/// end. A mark that stops before the line end must not be dragged into
/// that click.
#[test]
fn test_extmark_at_cell_past_end_of_line_finds_nothing() {
    let view = EditorView::new(EditBuffer::with_text("hi\nthere"));
    let mut marks = ExtmarkSet::new();
    spanning_mark(&mut marks, 0, 0, 2, "hi", 0);

    assert_eq!(
        view.extmark_at_cell(&marks, 1, 0, 20, 5).map(Extmark::text),
        Some("hi")
    );
    assert_eq!(
        view.extmark_at_cell(&marks, 10, 0, 20, 5),
        None,
        "the click clamps to the line end, which is past the mark"
    );
}

/// A wide grapheme covers two cells and one character. Clicking its second
/// cell resolves to the grapheme start, so a mark on that character is hit
/// from either half.
#[test]
fn test_extmark_at_cell_on_wide_grapheme_second_column_finds_the_mark() {
    let view = EditorView::new(EditBuffer::with_text("日本語"));
    let mut marks = ExtmarkSet::new();
    spanning_mark(&mut marks, 0, 1, 1, "second character", 0);

    assert_eq!(view.extmark_at_cell(&marks, 1, 0, 20, 5), None);
    assert_eq!(
        view.extmark_at_cell(&marks, 2, 0, 20, 5).map(Extmark::text),
        Some("second character"),
        "the first cell of the second character"
    );
    assert_eq!(
        view.extmark_at_cell(&marks, 3, 0, 20, 5).map(Extmark::text),
        Some("second character"),
        "the second cell of the same character, not the one after it"
    );
    assert_eq!(view.extmark_at_cell(&marks, 4, 0, 20, 5), None);
}

/// A zero-span mark is an anchor, not a target. Returning it for the click
/// next to it would fire actions the user never aimed at.
#[test]
fn test_extmark_at_cell_never_finds_a_zero_span_mark() {
    let view = EditorView::new(EditBuffer::with_text("hello"));
    let mut marks = ExtmarkSet::new();
    marks.add(0, 2, "anchor", ExtmarkKind::Note, Style::NONE, 0);

    for cell_x in 0..5 {
        assert_eq!(view.extmark_at_cell(&marks, cell_x, 0, 20, 5), None);
    }
}

/// Overlapping marks are normal — a diagnostic under a hint. The click has
/// to pick one, and it picks the one drawn on top.
#[test]
fn test_extmark_at_cell_with_overlapping_marks_picks_highest_priority() {
    let view = EditorView::new(EditBuffer::with_text("hello world"));
    let mut marks = ExtmarkSet::new();
    spanning_mark(&mut marks, 0, 0, 11, "whole line", 1);
    spanning_mark(&mut marks, 0, 6, 5, "second word", 9);
    spanning_mark(&mut marks, 0, 6, 5, "same priority, added later", 9);

    assert_eq!(
        view.extmark_at_cell(&marks, 2, 0, 20, 5).map(Extmark::text),
        Some("whole line"),
        "outside the overlap the only covering mark wins"
    );
    assert_eq!(
        view.extmark_at_cell(&marks, 7, 0, 20, 5).map(Extmark::text),
        Some("same priority, added later"),
        "priority wins, and a tie goes to the mark drawn last"
    );
}

/// Scroll is applied to the click before the mark lookup, or every mark
/// found in a scrolled view is the wrong one.
#[test]
fn test_extmark_at_cell_accounts_for_scroll() {
    let mut view = EditorView::new(EditBuffer::with_text("one\ntwo\nthree\nfour"));
    let mut marks = ExtmarkSet::new();
    spanning_mark(&mut marks, 2, 0, 5, "third line", 0);

    view.set_scroll(0, 2);
    assert_eq!(
        view.extmark_at_cell(&marks, 0, 0, 20, 5).map(Extmark::text),
        Some("third line")
    );
    assert_eq!(view.extmark_at_cell(&marks, 0, 1, 20, 5), None);
}
