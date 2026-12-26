use super::*;
use crate::cell::CellContent;
use crate::retained::TextRenderable;

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect()
}

/// A viewport of `height` rows onto `rows` numbered lines, no scrollbar.
fn numbered(height: u32, rows: u32) -> ScrollBoxRenderable {
    let mut scroll = ScrollBoxRenderable::new(
        "scroll",
        RenderableOptions {
            width: Some(10),
            height: Some(height),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: rows,
            vertical_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    for row in 0..rows {
        scroll.add(Box::new(TextRenderable::new(
            format!("r{row}"),
            format!("row{row}"),
            RenderableOptions {
                top: row as i32,
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
    }
    scroll
}

/// Piece 1: a box that grows re-clamps its offset at once. Upstream
/// re-clamps 24 to 18 when a 6-row box over 30 rows grows to 12 rows
/// (oracle case D).
#[test]
fn a_box_that_grows_reclamps_its_offset() {
    let mut scroll = numbered(6, 30);
    scroll.set_scroll_top(24);
    assert_eq!(scroll.scroll_top(), 24, "the start state");

    scroll.set_height(Some(12));

    assert_eq!(scroll.scroll_top(), 18);
    let mut frame = OptimizedBuffer::new(10, 12);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(row_text(&frame, 0).trim_end(), "row18");
}

#[test]
fn the_viewport_shows_the_rows_at_the_offset() {
    let mut scroll = numbered(3, 10);
    let mut frame = OptimizedBuffer::new(10, 3);

    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(row_text(&frame, 0).trim_end(), "row0");

    scroll.set_scroll_top(4);
    let mut frame = OptimizedBuffer::new(10, 3);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(row_text(&frame, 0).trim_end(), "row4");
    assert_eq!(row_text(&frame, 2).trim_end(), "row6");
}

/// The reason a scroll box cannot be built from `left`/`top` alone: content
/// outside the window must not reach the frame at all, including the rows
/// above the offset.
#[test]
fn content_outside_the_window_never_reaches_the_frame() {
    let mut scroll = numbered(2, 10);
    scroll.set_scroll_top(5);
    // A frame taller than the box: rows below it must stay untouched.
    let mut frame = OptimizedBuffer::new(10, 8);
    scroll.render_recursive(&mut frame, 0.0);

    assert_eq!(row_text(&frame, 0).trim_end(), "row5");
    assert_eq!(row_text(&frame, 1).trim_end(), "row6");
    for y in 2..8 {
        assert_eq!(
            row_text(&frame, y).trim_end(),
            "",
            "row {y} is outside the scroll box and must be untouched"
        );
    }
}

#[test]
fn the_box_draws_at_its_own_position_on_the_frame() {
    let mut scroll = numbered(2, 10);
    scroll.state.left = 3;
    scroll.state.top = 1;
    scroll.set_scroll_top(2);

    let mut frame = OptimizedBuffer::new(16, 5);
    scroll.render_recursive(&mut frame, 0.0);

    assert_eq!(row_text(&frame, 0).trim_end(), "");
    assert_eq!(row_text(&frame, 1), "   row2         ");
    assert_eq!(row_text(&frame, 2), "   row3         ");
    assert_eq!(row_text(&frame, 3).trim_end(), "");
}

#[test]
fn offsets_clamp_at_both_ends_instead_of_wrapping() {
    let mut scroll = numbered(4, 10);
    assert_eq!(scroll.max_scroll_top(), 6);

    scroll.scroll_by(0, -5);
    assert_eq!(scroll.scroll_top(), 0, "scrolling up from the top stays");
    assert!(scroll.is_at_top());

    scroll.scroll_by(0, 99);
    assert_eq!(scroll.scroll_top(), 6, "scrolling past the end stops");
    assert!(scroll.is_at_bottom());

    scroll.set_scroll_top(u32::MAX);
    assert_eq!(scroll.scroll_top(), 6);
}

#[test]
fn content_that_fits_has_nowhere_to_scroll() {
    let mut scroll = numbered(10, 4);
    assert_eq!(scroll.max_scroll_top(), 0);
    scroll.scroll_by(0, 5);
    assert_eq!(scroll.scroll_top(), 0);
    assert!(scroll.is_at_top() && scroll.is_at_bottom());
}

#[test]
fn scroll_row_into_view_moves_the_least_it_can() {
    let mut scroll = numbered(3, 20);

    scroll.scroll_row_into_view(1);
    assert_eq!(
        scroll.scroll_top(),
        0,
        "a visible row does not move the view"
    );

    scroll.scroll_row_into_view(5);
    assert_eq!(scroll.scroll_top(), 3, "a row below comes to the last line");

    scroll.scroll_row_into_view(2);
    assert_eq!(
        scroll.scroll_top(),
        2,
        "a row above comes to the first line"
    );
}

/// Sticky scroll is the streaming-log case: follow the end while the reader
/// is at the end, and stop the moment they scroll up.
#[test]
fn sticky_scroll_follows_appended_content_only_while_at_the_end() {
    let mut scroll = ScrollBoxRenderable::new(
        "log",
        RenderableOptions {
            width: Some(10),
            height: Some(4),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 10,
            vertical_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: true,
            ..Default::default()
        },
    );

    scroll.scroll_to_bottom();
    assert_eq!(scroll.scroll_top(), 6);

    scroll.set_content_size(10, 20);
    assert_eq!(scroll.scroll_top(), 16, "at the end, the view follows");

    scroll.set_scroll_top(4);
    scroll.set_content_size(10, 30);
    assert_eq!(scroll.scroll_top(), 4, "scrolled up, the view holds still");
}

#[test]
fn without_sticky_scroll_a_shrinking_content_only_reclamps() {
    let mut scroll = numbered(4, 20);
    scroll.set_scroll_top(16);
    scroll.set_content_size(10, 8);
    assert_eq!(scroll.scroll_top(), 4);
}

#[test]
fn an_auto_scrollbar_appears_only_when_the_content_overflows() {
    let mut scroll = numbered(4, 20);
    scroll.set_vertical_scrollbar(ScrollbarVisibility::Auto);
    assert_eq!(scroll.viewport_width(), 9, "the bar reserves a column");

    scroll.set_content_size(10, 2);
    assert_eq!(scroll.viewport_width(), 10, "no overflow, no bar");
}

#[test]
fn a_reserved_scrollbar_column_narrows_the_visible_content() {
    let mut scroll = ScrollBoxRenderable::new(
        "scroll",
        RenderableOptions {
            width: Some(6),
            height: Some(2),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 6,
            content_height: 10,
            vertical_scrollbar: ScrollbarVisibility::Always,
            scrollbar_color: Some(Rgba::WHITE),
            ..Default::default()
        },
    );
    scroll.add(Box::new(TextRenderable::new(
        "wide",
        "ABCDEF",
        RenderableOptions {
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    let mut frame = OptimizedBuffer::new(6, 2);
    scroll.render_recursive(&mut frame, 0.0);

    assert_eq!(
        row_text(&frame, 0),
        "ABCDE\u{2580}",
        "the last column belongs to the scrollbar, not the content"
    );
}

#[test]
fn the_thumb_moves_down_as_the_view_moves_down() {
    let mut scroll = ScrollBoxRenderable::new(
        "scroll",
        RenderableOptions {
            width: Some(4),
            height: Some(4),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 3,
            content_height: 40,
            vertical_scrollbar: ScrollbarVisibility::Always,
            scrollbar_color: Some(Rgba::WHITE),
            ..Default::default()
        },
    );

    let mut frame = OptimizedBuffer::new(4, 4);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(
        frame.get(3, 0).map(|cell| cell.content),
        Some(CellContent::Char('\u{2580}')),
        "at the top the thumb is on the first row"
    );

    scroll.scroll_to_bottom();
    let mut frame = OptimizedBuffer::new(4, 4);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(
        frame.get(3, 3).map(|cell| cell.content),
        Some(CellContent::Char('\u{2584}')),
        "at the bottom the thumb is on the last row"
    );
}

/// A wide grapheme split by the viewport edge must not leave half of itself
/// on the frame. The buffer copy repairs the torn head; this locks it for
/// the scroll box, which is where a horizontal offset can split one.
#[test]
fn a_wide_grapheme_split_by_the_edge_lands_as_a_blank() {
    let mut scroll = ScrollBoxRenderable::new(
        "scroll",
        RenderableOptions {
            width: Some(3),
            height: Some(1),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 8,
            content_height: 1,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    scroll.add(Box::new(TextRenderable::new(
        "wide",
        "a\u{4f60}\u{597d}b",
        RenderableOptions {
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    // Offset 2 puts the second wide character's tail at the left edge.
    scroll.set_scroll_left(2);
    let mut frame = OptimizedBuffer::new(3, 1);
    scroll.render_recursive(&mut frame, 0.0);

    assert_eq!(
        frame.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty),
        "a continuation cell without its head must not be drawn"
    );
}

/// A box positioned off the left edge loses those columns. The background
/// fill must lose them too: clamping the fill to zero while the content
/// scrolls past it would paint cells no content can reach.
#[test]
fn a_box_off_the_left_edge_fills_only_what_it_can_reach() {
    let mut scroll = ScrollBoxRenderable::new(
        "offscreen",
        RenderableOptions {
            left: -3,
            width: Some(8),
            height: Some(1),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 8,
            content_height: 1,
            background_color: Some(Rgba::from_rgb_u8(9, 9, 9)),
            vertical_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    scroll.add(Box::new(TextRenderable::new(
        "text",
        "ABCDEFGH",
        RenderableOptions {
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));

    let mut frame = OptimizedBuffer::new(12, 1);
    scroll.render_recursive(&mut frame, 0.0);

    // Three columns ran off the edge, so five remain, starting at column 0.
    assert_eq!(row_text(&frame, 0), "DEFGH       ");
    assert_eq!(
        frame.get(4, 0).map(|cell| cell.bg),
        Some(Rgba::from_rgb_u8(9, 9, 9)),
        "the last reachable column is filled"
    );
    assert_ne!(
        frame.get(5, 0).map(|cell| cell.bg),
        Some(Rgba::from_rgb_u8(9, 9, 9)),
        "the fill must not run past what the content can reach"
    );
}

/// The mirror case for the scrollbar: a bar whose column is off the frame
/// is skipped, not clamped onto a column that is not its own.
#[test]
fn a_scrollbar_off_the_left_edge_is_skipped_not_clamped() {
    let scroll = ScrollBoxRenderable::new(
        "offscreen",
        RenderableOptions {
            left: -6,
            width: Some(4),
            height: Some(2),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 3,
            content_height: 20,
            vertical_scrollbar: ScrollbarVisibility::Always,
            scrollbar_color: Some(Rgba::WHITE),
            ..Default::default()
        },
    );

    let mut frame = OptimizedBuffer::new(8, 2);
    scroll.render_recursive(&mut frame, 0.0);

    // The bar's column is -3, entirely off the frame.
    assert_eq!(row_text(&frame, 0).trim_end(), "");
    assert_eq!(row_text(&frame, 1).trim_end(), "");
}

#[test]
fn a_hidden_scroll_box_draws_nothing() {
    let mut scroll = numbered(2, 10);
    scroll.set_visible(false);
    let mut frame = OptimizedBuffer::new(10, 2);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(row_text(&frame, 0).trim_end(), "");
}

#[test]
fn a_zero_sized_scroll_box_draws_nothing_and_does_not_panic() {
    let scroll = ScrollBoxRenderable::new(
        "empty",
        RenderableOptions::default(),
        ScrollBoxOptions::default(),
    );
    let mut frame = OptimizedBuffer::new(4, 2);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(row_text(&frame, 0).trim_end(), "");
    assert_eq!(scroll.max_scroll_top(), 0);
}

#[test]
fn nested_children_scroll_with_their_parent() {
    let mut scroll = ScrollBoxRenderable::new(
        "scroll",
        RenderableOptions {
            width: Some(10),
            height: Some(2),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 10,
            vertical_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    let mut group = crate::retained::RootRenderable::new("group");
    group.add(Box::new(TextRenderable::new(
        "deep",
        "nested",
        RenderableOptions {
            top: 5,
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
    )));
    scroll.add(Box::new(group));

    scroll.set_scroll_top(5);
    let mut frame = OptimizedBuffer::new(10, 2);
    scroll.render_recursive(&mut frame, 0.0);
    assert_eq!(row_text(&frame, 0).trim_end(), "nested");
}

#[test]
fn a_scroll_changes_the_dirty_mark_only_when_the_offset_moves() {
    let mut scroll = numbered(4, 10);
    scroll.mark_clean();
    scroll.scroll_by(0, -1);
    assert!(
        !scroll.is_dirty(),
        "a clamped no-op must not request a frame"
    );

    scroll.scroll_by(0, 1);
    assert!(scroll.is_dirty());
}
