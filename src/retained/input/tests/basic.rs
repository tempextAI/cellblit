use std::cell::Cell;
use std::rc::Rc;

use super::super::{
    InputOptions, InputRenderable, TextareaOptions, TextareaRenderable, is_input_renderable,
    is_textarea_renderable,
};
use super::{input, row_text, textarea};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::RenderableEvent;
use crate::retained::base::{EditorKind, Renderable, RenderableOptions};
use crate::text::WrapMode;

#[test]
fn input_draws_its_value() {
    let mut buffer = OptimizedBuffer::new(20, 1);
    let field = input(
        20,
        InputOptions {
            value: "hello".into(),
            ..Default::default()
        },
    );
    field.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "hello");
}

#[test]
fn empty_input_draws_the_placeholder_and_the_value_replaces_it() {
    let mut buffer = OptimizedBuffer::new(20, 1);
    let mut field = input(
        20,
        InputOptions {
            placeholder: "your name".into(),
            ..Default::default()
        },
    );
    field.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "your name");

    field.insert("Ada");
    let mut buffer = OptimizedBuffer::new(20, 1);
    field.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "Ada");
}

/// The caret is the one thing focus changes, and it is drawn as a styled
/// cell rather than as a character, so the text is identical either way.
#[test]
fn focus_adds_a_caret_cell_and_blur_removes_it() -> Result<(), &'static str> {
    let mut field = input(
        20,
        InputOptions {
            value: "hi".into(),
            cursor_color: Some(Rgba::from_rgb_u8(255, 0, 0)),
            ..Default::default()
        },
    );
    field.set_cursor_offset(0);

    let mut blurred_buffer = OptimizedBuffer::new(20, 1);
    field.render(&mut blurred_buffer, 0.0);
    let blurred = blurred_buffer.get(0, 0).ok_or("blurred cell present")?.bg;

    field.focus();
    let mut focused_buffer = OptimizedBuffer::new(20, 1);
    field.render(&mut focused_buffer, 0.0);
    let focused = focused_buffer.get(0, 0).ok_or("focused cell present")?.bg;

    field.blur();
    let mut after_blur_buffer = OptimizedBuffer::new(20, 1);
    field.render(&mut after_blur_buffer, 0.0);
    let after_blur = after_blur_buffer
        .get(0, 0)
        .ok_or("after-blur cell present")?
        .bg;

    assert_ne!(
        focused, blurred,
        "a focused caret must differ from an unfocused cell"
    );
    assert_eq!(
        after_blur, blurred,
        "blurring must remove the caret styling"
    );
    assert_eq!(row_text(&focused_buffer, 0), "hi");
    assert_eq!(row_text(&after_blur_buffer, 0), "hi");
    Ok(())
}

#[test]
fn focus_and_blur_are_reported_and_idempotent() {
    let mut field = input(10, InputOptions::default());
    assert!(!field.is_focused());
    field.focus();
    assert!(field.is_focused());
    field.mark_clean();
    field.focus();
    assert!(!field.is_dirty(), "focusing twice must not redraw");
    field.blur();
    assert!(!field.is_focused());
}

#[test]
fn plain_text_round_trips_through_set_text() {
    let mut field = input(10, InputOptions::default());
    assert_eq!(field.plain_text(), "");
    field.set_text("written");
    assert_eq!(field.plain_text(), "written");
}

#[test]
fn editing_inserts_and_deletes_at_the_cursor() {
    let mut field = input(20, InputOptions::default());
    field.insert("abc");
    assert_eq!(field.plain_text(), "abc");
    field.delete_backward();
    assert_eq!(field.plain_text(), "ab");
    field.move_left();
    field.insert("X");
    assert_eq!(field.plain_text(), "aXb");
    field.delete_forward();
    assert_eq!(field.plain_text(), "aX");
}

#[test]
fn goto_line_end_reports_whether_it_moved() {
    let mut field = input(
        20,
        InputOptions {
            value: "abcdef".into(),
            ..Default::default()
        },
    );
    field.set_cursor_offset(0);
    assert!(field.goto_line_end(), "moving to the end must report true");
    assert_eq!(field.cursor_offset(), 6);
    assert!(
        !field.goto_line_end(),
        "already at the end must report false"
    );
}

#[test]
fn goto_line_start_reports_whether_it_moved() {
    let mut field = input(
        20,
        InputOptions {
            value: "abcdef".into(),
            ..Default::default()
        },
    );
    field.set_cursor_offset(3);
    assert!(field.goto_line_start());
    assert_eq!(field.cursor_offset(), 0);
    assert!(!field.goto_line_start());
}

#[test]
fn max_length_clips_the_insertion_instead_of_rejecting_it() {
    let mut field = input(
        20,
        InputOptions {
            max_length: Some(4),
            ..Default::default()
        },
    );
    assert_eq!(field.insert("ab"), 2);
    assert_eq!(field.insert("cdef"), 2, "only what fits is taken");
    assert_eq!(field.plain_text(), "abcd");
    assert_eq!(field.insert("z"), 0, "a full field takes nothing");
    assert_eq!(field.plain_text(), "abcd");
}

#[test]
fn a_single_line_input_refuses_to_grow_a_second_line() {
    let mut field = input(20, InputOptions::default());
    field.insert("one\ntwo");
    assert_eq!(
        field.plain_text(),
        "onetwo",
        "a one-row field removes newlines, as upstream Input does"
    );
}

#[test]
fn selection_reports_the_selected_text_and_clears() {
    let mut field = input(
        20,
        InputOptions {
            value: "hello world".into(),
            ..Default::default()
        },
    );
    field.set_selection(0, 5);
    assert_eq!(field.selected_text().as_deref(), Some("hello"));
    field.clear_selection();
    assert_eq!(field.selected_text(), None);
}

/// The placeholder is clipped by display width, so a double-width grapheme
/// that would straddle the right edge is dropped rather than torn in half.
#[test]
fn placeholder_clips_wide_graphemes_by_display_width() {
    let mut buffer = OptimizedBuffer::new(10, 1);
    let field = input(
        5,
        InputOptions {
            placeholder: "日本語".into(),
            ..Default::default()
        },
    );
    field.render(&mut buffer, 0.0);
    // Two wide graphemes fill four columns; the third needs a fifth and a
    // sixth and cannot fit in five. The gaps in the row are the
    // continuation cells of each wide grapheme, which hold no character of
    // their own.
    let row = row_text(&buffer, 0);
    assert!(
        row.contains('日') && row.contains('本'),
        "the graphemes that fit must be drawn, got {row:?}"
    );
    assert!(
        !row.contains('語'),
        "a wide grapheme that would straddle the edge must be dropped, got {row:?}"
    );
}

#[test]
fn a_zero_width_input_draws_nothing_without_panicking() {
    let mut buffer = OptimizedBuffer::new(10, 1);
    let field = InputRenderable::new(
        "zero",
        RenderableOptions::default(),
        InputOptions {
            value: "invisible".into(),
            ..Default::default()
        },
    );
    field.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "");
}

#[test]
fn destroy_marks_the_input_destroyed() {
    let mut field = input(10, InputOptions::default());
    let destroyed_events = Rc::new(Cell::new(0_u32));
    let counter = Rc::clone(&destroyed_events);
    field.on(
        RenderableEvent::Destroyed,
        Box::new(move || counter.set(counter.get() + 1)),
    );

    assert_eq!(field.id(), "input");
    assert!(!field.is_destroyed());
    assert_eq!(destroyed_events.get(), 0);

    field.destroy();
    assert!(field.is_destroyed());
    assert_eq!(destroyed_events.get(), 1);

    field.destroy();
    assert!(field.is_destroyed());
    assert_eq!(destroyed_events.get(), 1);
}

#[test]
fn the_two_editors_are_distinguishable_without_downcasting() {
    let field = input(10, InputOptions::default());
    let area = textarea(10, 4, TextareaOptions::default());
    let plain = crate::retained::TextRenderable::new("t", "x", RenderableOptions::default());

    assert_eq!(field.editor_kind(), Some(EditorKind::Input));
    assert_eq!(area.editor_kind(), Some(EditorKind::Textarea));
    assert_eq!(plain.editor_kind(), None);

    assert!(is_input_renderable(&field));
    assert!(!is_textarea_renderable(&field));
    assert!(is_textarea_renderable(&area));
    assert!(!is_input_renderable(&area));
    assert!(!is_input_renderable(&plain));
    assert!(!is_textarea_renderable(&plain));
}

#[test]
fn textarea_wraps_a_long_line_across_rows() {
    let mut buffer = OptimizedBuffer::new(12, 4);
    let area = textarea(
        10,
        4,
        TextareaOptions {
            common: InputOptions {
                value: "alpha beta gamma".into(),
                ..Default::default()
            },
            wrap_mode: WrapMode::Word,
            ..Default::default()
        },
    );
    area.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "alpha beta");
    // Upstream PR #2316 (`fb91cd32`): overflowing space after a full row wraps
    // onto the continuation row in editable views.
    assert_eq!(row_text(&buffer, 1), " gamma");
}

#[test]
fn textarea_keeps_its_own_lines() {
    let mut buffer = OptimizedBuffer::new(12, 4);
    let mut area = textarea(10, 4, TextareaOptions::default());
    area.insert("one\ntwo");
    assert_eq!(area.plain_text(), "one\ntwo");
    area.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "one");
    assert_eq!(row_text(&buffer, 1), "two");
}

/// The viewport follows the caret: a cursor below the last visible row
/// scrolls the view rather than drawing off the end.
#[test]
fn textarea_scrolls_the_viewport_to_keep_the_caret_visible() {
    let mut area = textarea(
        10,
        3,
        TextareaOptions {
            common: InputOptions {
                value: "l0\nl1\nl2\nl3\nl4\nl5".into(),
                ..Default::default()
            },
            wrap_mode: WrapMode::None,
            ..Default::default()
        },
    );
    area.focus();
    assert_eq!(area.scroll(), (0, 0));

    let mut buffer = OptimizedBuffer::new(12, 3);
    area.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "l0");

    // Put the caret on the last line and redraw.
    area.set_cursor_offset(area.plain_text().chars().count());
    let mut buffer = OptimizedBuffer::new(12, 3);
    area.render(&mut buffer, 0.0);
    let (_, scroll_y) = area.scroll();
    assert!(
        scroll_y > 0,
        "the caret on the last line must scroll the viewport, got {scroll_y}"
    );
    let rows: Vec<String> = (0..3).map(|y| row_text(&buffer, y)).collect();
    assert!(
        rows.iter().any(|row| row == "l5"),
        "the caret's own line must be visible, got {rows:?}"
    );
    assert!(
        !rows.iter().any(|row| row == "l0"),
        "the first line must have scrolled away, got {rows:?}"
    );
}

#[test]
fn textarea_visual_line_end_stops_at_the_wrap_not_the_paragraph_end() {
    let mut area = textarea(
        10,
        4,
        TextareaOptions {
            common: InputOptions {
                value: "alpha beta gamma".into(),
                ..Default::default()
            },
            wrap_mode: WrapMode::Word,
            ..Default::default()
        },
    );
    area.set_cursor_offset(0);
    assert_eq!(area.cursor_offset(), 0);
    assert!(area.goto_line_end());
    let fold_offset = area.cursor_offset();
    // Upstream PR #2316 (`fb91cd32`): row 0 ends at offset 10 (`"alpha beta"`)
    // and row 1 begins with the wrapped space (`" gamma"`).
    assert_eq!(fold_offset, 10);
    assert_ne!(fold_offset, area.plain_text().len());

    // Moving to line end again from the wrapped segment reaches the paragraph end.
    assert!(area.goto_line_end());
    assert_eq!(area.cursor_offset(), 16);
    assert!(!area.goto_line_end());

    // Visual line start returns to the start of the wrapped segment, not offset 0.
    assert!(area.goto_line_start());
    assert_eq!(area.cursor_offset(), 10);
}

#[test]
fn empty_textarea_draws_the_placeholder() {
    let mut buffer = OptimizedBuffer::new(20, 3);
    let area = textarea(
        20,
        3,
        TextareaOptions {
            common: InputOptions {
                placeholder: "say something".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "say something");
}

#[test]
fn a_zero_sized_textarea_draws_nothing_without_panicking() {
    let mut buffer = OptimizedBuffer::new(10, 3);
    let area = TextareaRenderable::new(
        "zero",
        RenderableOptions::default(),
        TextareaOptions {
            common: InputOptions {
                value: "invisible".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "");
    // The visual movers must also refuse a zero viewport rather than
    // dividing by it.
    let mut area = area;
    assert!(!area.goto_line_end());
    assert!(!area.goto_line_start());
}

#[test]
fn destroy_marks_the_textarea_destroyed() {
    let mut area = textarea(10, 3, TextareaOptions::default());
    let destroyed_events = Rc::new(Cell::new(0_u32));
    let counter = Rc::clone(&destroyed_events);
    area.on(
        RenderableEvent::Destroyed,
        Box::new(move || counter.set(counter.get() + 1)),
    );

    assert_eq!(area.id(), "area");
    assert!(!area.is_destroyed());
    assert_eq!(destroyed_events.get(), 0);

    area.destroy();
    assert!(area.is_destroyed());
    assert_eq!(destroyed_events.get(), 1);

    area.destroy();
    assert!(area.is_destroyed());
    assert_eq!(destroyed_events.get(), 1);
}

#[test]
fn wrap_mode_is_readable_and_settable() {
    let mut area = textarea(10, 3, TextareaOptions::default());
    assert_eq!(area.wrap_mode(), WrapMode::Word);
    area.set_wrap_mode(WrapMode::Char);
    assert_eq!(area.wrap_mode(), WrapMode::Char);
}

#[test]
fn an_invisible_editor_draws_nothing() {
    let mut buffer = OptimizedBuffer::new(20, 1);
    let mut field = input(
        20,
        InputOptions {
            value: "hidden".into(),
            ..Default::default()
        },
    );
    field.set_visible(false);
    field.render_recursive(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "");
}
