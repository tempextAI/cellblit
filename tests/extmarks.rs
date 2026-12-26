//! Integration tests for the extmark API on `TextBuffer`.
//!
//! Extmark anchors are plain integers stored exactly as given. The buffer
//! never interprets a column as a byte, character, or display offset, never
//! clamps an anchor to the current text bounds, and never adjusts an anchor
//! when the text changes. Views never draw extmarks; consumers project them
//! onto rendered output themselves. These tests pin that contract.

use cellblit::text::StyledChunk;
use cellblit::unicode::display_width_with_method;
use cellblit::{
    CellContent, Extmark, ExtmarkId, ExtmarkKind, OptimizedBuffer, Rgba, Style, TextBuffer,
    TextBufferView,
};

/// A family emoji joined with zero-width joiners: five codepoints, one
/// grapheme cluster.
const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}";

fn mark_col(buffer: &TextBuffer, id: ExtmarkId) -> usize {
    buffer
        .extmarks()
        .find(|mark| mark.id() == id)
        .expect("mark exists")
        .col()
}

// ---------------------------------------------------------------------------
// Unicode anchors
// ---------------------------------------------------------------------------

#[test]
fn zwj_emoji_anchor_round_trips_in_caller_chosen_units() {
    let line = format!("ab{FAMILY}cd");
    let mut buffer = TextBuffer::with_text(&line);
    let method = buffer.width_method();

    // A caller may count in bytes, characters, or display columns. Each unit
    // gives a different number for "just after the emoji".
    let byte_col = 2 + FAMILY.len();
    let char_col = 2 + FAMILY.chars().count();
    let display_col = 2 + display_width_with_method(FAMILY, method);
    assert_eq!(byte_col, 20, "the cluster is eighteen bytes");
    assert_eq!(char_col, 7, "the cluster is five characters");

    let byte_id = buffer.add_extmark(0, byte_col, "bytes", ExtmarkKind::Info, Style::NONE, 0);
    let char_id = buffer.add_extmark(0, char_col, "chars", ExtmarkKind::Info, Style::NONE, 0);
    let display_id =
        buffer.add_extmark(0, display_col, "columns", ExtmarkKind::Info, Style::NONE, 0);

    // Each anchor is stored verbatim; the buffer applies no unit conversion.
    assert_eq!(mark_col(&buffer, byte_id), byte_col);
    assert_eq!(mark_col(&buffer, char_id), char_col);
    assert_eq!(mark_col(&buffer, display_id), display_col);
}

#[test]
fn anchor_inside_a_grapheme_cluster_is_not_snapped_to_a_boundary() {
    let line = format!("a{FAMILY}b");
    let mut buffer = TextBuffer::with_text(&line);

    // Character index 3 lands between codepoints inside the emoji cluster.
    let id = buffer.add_extmark(0, 3, "mid-cluster", ExtmarkKind::Note, Style::NONE, 0);

    assert_eq!(
        mark_col(&buffer, id),
        3,
        "the anchor is not moved to a grapheme boundary"
    );
    assert_eq!(
        buffer.to_string(),
        line,
        "adding a mark never edits the text"
    );
}

#[test]
fn combining_mark_anchor_is_stored_without_normalization() {
    // A base letter followed by a combining acute accent: two characters,
    // one grapheme cluster.
    let line = "e\u{301}x";
    let mut buffer = TextBuffer::with_text(line);

    // One anchor between the base letter and its combining mark (character
    // 1), one on the character after the cluster (character 2).
    let inside = buffer.add_extmark(0, 1, "inside", ExtmarkKind::Info, Style::NONE, 0);
    let after = buffer.add_extmark(0, 2, "after", ExtmarkKind::Info, Style::NONE, 0);

    assert_eq!(mark_col(&buffer, inside), 1);
    assert_eq!(mark_col(&buffer, after), 2);
    // The buffer neither normalizes the text nor merges the two anchors.
    assert_eq!(buffer.to_string(), line);
    assert_eq!(buffer.extmarks_for_line(0).count(), 2);
}

#[test]
fn wide_cjk_anchor_uses_the_unit_the_caller_chose() {
    let mut buffer = TextBuffer::with_text("你好x");
    let method = buffer.width_method();

    // Two CJK characters occupy four display columns.
    assert_eq!(display_width_with_method("你好", method), 4);

    // "Before the x" is character 2 in character units but display column 4
    // in screen units. The buffer stores either number verbatim and does not
    // convert between them.
    let char_anchor = buffer.add_extmark(0, 2, "char units", ExtmarkKind::Info, Style::NONE, 0);
    let display_anchor =
        buffer.add_extmark(0, 4, "display units", ExtmarkKind::Info, Style::NONE, 0);

    assert_eq!(mark_col(&buffer, char_anchor), 2);
    assert_eq!(mark_col(&buffer, display_anchor), 4);
}

#[test]
fn zero_width_cluster_anchor_is_preserved() {
    let mut buffer = TextBuffer::with_text("a\u{301}b");
    let method = buffer.width_method();

    // The combining acute accent is a zero-width cluster: it adds no display
    // columns, so display units cannot address it, but character units can.
    assert_eq!(display_width_with_method("\u{301}", method), 0);
    assert_eq!(
        display_width_with_method("a\u{301}", method),
        display_width_with_method("a", method)
    );

    let at_mark = buffer.add_extmark(0, 1, "at the accent", ExtmarkKind::Hint, Style::NONE, 0);
    let after = buffer.add_extmark(0, 2, "after the cluster", ExtmarkKind::Hint, Style::NONE, 0);

    // Both anchors map to the same display column, yet the buffer keeps them
    // distinct because it never converts units.
    assert_eq!(mark_col(&buffer, at_mark), 1);
    assert_eq!(mark_col(&buffer, after), 2);
    assert_eq!(buffer.extmarks_for_line(0).count(), 2);
}

// ---------------------------------------------------------------------------
// Clipping and bounds
// ---------------------------------------------------------------------------

#[test]
fn anchors_at_and_past_the_line_end_are_stored_not_clamped() {
    let mut buffer = TextBuffer::with_text("ab\ncd");
    let line_end = buffer.add_extmark(0, 2, "at end", ExtmarkKind::Info, Style::NONE, 0);
    let past_end = buffer.add_extmark(0, 99, "past end", ExtmarkKind::Info, Style::NONE, 0);

    assert_eq!(mark_col(&buffer, line_end), 2);
    assert_eq!(
        mark_col(&buffer, past_end),
        99,
        "out-of-range columns are kept, not clamped"
    );
    assert_eq!(buffer.extmarks_for_line(0).count(), 2);
    assert_eq!(buffer.extmarks_for_line(1).count(), 0);
}

#[test]
fn anchors_on_empty_lines_and_beyond_the_last_line_are_kept() {
    let mut buffer = TextBuffer::with_text("a\n\nb");
    assert_eq!(buffer.len_lines(), 3);

    buffer.add_extmark(1, 0, "empty line", ExtmarkKind::Note, Style::NONE, 0);
    buffer.add_extmark(
        1,
        5,
        "past the empty line",
        ExtmarkKind::Note,
        Style::NONE,
        0,
    );
    buffer.add_extmark(
        50,
        3,
        "beyond the last line",
        ExtmarkKind::Note,
        Style::NONE,
        0,
    );

    assert_eq!(buffer.extmarks_for_line(1).count(), 2);
    assert_eq!(
        buffer.extmarks_for_line(50).count(),
        1,
        "line queries match the stored line even when no such line exists"
    );
    assert_eq!(buffer.extmarks_for_line(2).count(), 0);
    assert_eq!(buffer.extmark_count(), 3);
    assert_eq!(
        buffer.len_lines(),
        3,
        "storing an out-of-range anchor does not grow the text"
    );
}

// ---------------------------------------------------------------------------
// Lifecycle under buffer edits
// ---------------------------------------------------------------------------

#[test]
fn set_text_clears_extmarks_and_bumps_the_revision() {
    let mut buffer = TextBuffer::with_text("old");
    buffer.add_extmark(0, 0, "mark", ExtmarkKind::Info, Style::NONE, 0);
    let revision = buffer.revision();

    buffer.set_text("new");

    assert_eq!(buffer.to_string(), "new");
    assert_eq!(buffer.extmark_count(), 0);
    assert_eq!(buffer.extmarks_for_line(0).count(), 0);
    assert!(buffer.revision() > revision);
}

#[test]
fn set_styled_text_clears_extmarks() {
    let mut buffer = TextBuffer::with_text("old");
    buffer.add_extmark(0, 1, "mark", ExtmarkKind::Warning, Style::NONE, 0);

    buffer.set_styled_text(&[
        StyledChunk::new("styled", Style::bold()),
        StyledChunk::plain(" text"),
    ]);

    assert_eq!(buffer.to_string(), "styled text");
    assert_eq!(buffer.extmark_count(), 0);
}

#[test]
fn clear_and_reset_remove_extmarks() {
    // set_text, set_styled_text, clear, and reset all discard the text the
    // marks were anchored to, so all four must discard the marks as well.
    let mut buffer = TextBuffer::with_text("some text");
    buffer.add_extmark(0, 4, "mark", ExtmarkKind::Info, Style::NONE, 0);
    buffer.clear();
    assert_eq!(
        buffer.extmark_count(),
        0,
        "clear removes extmarks along with the text"
    );

    buffer.set_text("more text");
    buffer.add_extmark(0, 0, "mark", ExtmarkKind::Info, Style::NONE, 0);
    buffer.reset();
    assert_eq!(
        buffer.extmark_count(),
        0,
        "reset removes extmarks along with the text"
    );
}

#[test]
fn append_keeps_extmarks() {
    let mut buffer = TextBuffer::with_text("line one");
    let id = buffer.add_extmark(0, 5, "keep me", ExtmarkKind::Info, Style::NONE, 0);
    let revision = buffer.revision();

    buffer.append("\nline two");

    assert!(buffer.revision() > revision);
    assert_eq!(
        mark_col(&buffer, id),
        5,
        "append leaves existing anchors alone"
    );
    assert_eq!(buffer.extmark_count(), 1);
}

#[test]
fn remove_and_clear_are_idempotent() {
    let mut buffer = TextBuffer::with_text("text");
    let id = buffer.add_extmark(0, 0, "mark", ExtmarkKind::Info, Style::NONE, 0);

    assert!(buffer.remove_extmark(id).is_some());
    assert_eq!(
        buffer.remove_extmark(id),
        None,
        "second removal finds nothing"
    );

    buffer.add_extmark(0, 1, "one", ExtmarkKind::Info, Style::NONE, 0);
    buffer.add_extmark(1, 2, "two", ExtmarkKind::Info, Style::NONE, 0);
    buffer.clear_extmarks();
    assert_eq!(buffer.extmark_count(), 0);
    buffer.clear_extmarks();
    assert_eq!(buffer.extmark_count(), 0);
    assert_eq!(
        buffer.remove_extmark(id),
        None,
        "removal after clear finds nothing"
    );
}

#[test]
fn per_line_queries_follow_moves() {
    let mut buffer = TextBuffer::with_text("one\ntwo\nthree");
    let a = buffer.add_extmark(0, 0, "a", ExtmarkKind::Info, Style::NONE, 0);
    let b = buffer.add_extmark(0, 1, "b", ExtmarkKind::Info, Style::NONE, 0);
    let c = buffer.add_extmark(2, 0, "c", ExtmarkKind::Info, Style::NONE, 0);

    assert!(buffer.move_extmark(b, 2, 5));

    let line0: Vec<ExtmarkId> = buffer.extmarks_for_line(0).map(Extmark::id).collect();
    let line2: Vec<ExtmarkId> = buffer.extmarks_for_line(2).map(Extmark::id).collect();
    assert_eq!(line0, [a]);
    assert_eq!(
        line2,
        [b, c],
        "per-line queries keep insertion order, not position order"
    );

    let all: Vec<ExtmarkId> = buffer.extmarks().map(Extmark::id).collect();
    assert_eq!(
        all,
        [a, b, c],
        "moving a mark does not change iteration order"
    );
}

// ---------------------------------------------------------------------------
// Rendering composition
// ---------------------------------------------------------------------------

#[test]
fn extmarks_never_change_rendered_output() {
    let text = "let total = missing;\n你好 wide";

    let plain = TextBuffer::with_text(text);
    let mut marked = TextBuffer::with_text(text);
    marked.add_extmark(
        0,
        12,
        "undefined name",
        ExtmarkKind::Error,
        Style::fg(Rgba::RED),
        10,
    );
    marked.add_extmark(1, 0, "note", ExtmarkKind::Note, Style::bold(), 1);

    let mut plain_out = OptimizedBuffer::new(40, 4);
    let mut marked_out = OptimizedBuffer::new(40, 4);
    TextBufferView::new(&plain)
        .viewport(0, 0, 40, 4)
        .render_to(&mut plain_out, 0, 0);
    TextBufferView::new(&marked)
        .viewport(0, 0, 40, 4)
        .render_to(&mut marked_out, 0, 0);

    for y in 0..4 {
        for x in 0..40 {
            assert_eq!(
                marked_out.get(x, y),
                plain_out.get(x, y),
                "cell ({x}, {y}) must not depend on extmark data: views never draw extmarks"
            );
        }
    }
}

#[test]
fn a_consumer_projects_extmarks_onto_the_rendered_frame() {
    // The intended composition: render the text through a view, then draw
    // each mark yourself using its stored anchor, kind, style, and priority.
    let mut buffer = TextBuffer::with_text("let total = missing;");
    let method = buffer.width_method();
    let col = display_width_with_method("let total = ", method);
    buffer.add_extmark(
        0,
        col,
        "undefined name",
        ExtmarkKind::Error,
        Style::fg(Rgba::RED),
        10,
    );

    let mut out = OptimizedBuffer::new(60, 2);
    TextBufferView::new(&buffer)
        .viewport(0, 0, 60, 2)
        .render_to(&mut out, 0, 0);

    // Project each mark on line 0: a pointer on the row below the anchor
    // column, and the marker glyph with the message after the line's end.
    let line_width = display_width_with_method("let total = missing;", method);
    for mark in buffer.extmarks_for_line(0) {
        out.draw_text(mark.col() as u32, 1, "^", mark.style());
        let message = format!("{} {}", mark.kind().marker(), mark.text());
        out.draw_text(line_width as u32 + 1, 0, &message, mark.style());
    }

    // The anchor column on row 0 still holds the source text.
    let source = out.get(col as u32, 0).expect("cell exists");
    assert_eq!(source.content, CellContent::Char('m'));

    // The pointer row carries the projected diagnostic at the anchor column.
    let pointer = out.get(col as u32, 1).expect("cell exists");
    assert_eq!(pointer.content, CellContent::Char('^'));
    assert_eq!(pointer.fg, Rgba::RED);

    // The message starts with the kind's marker glyph in the mark's style.
    assert_eq!(ExtmarkKind::Error.marker(), "✗");
    let marker = out.get(line_width as u32 + 1, 0).expect("cell exists");
    assert_eq!(marker.content, CellContent::Char('✗'));
    assert_eq!(marker.fg, Rgba::RED);
}
