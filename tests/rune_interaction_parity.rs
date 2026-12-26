//! End-to-end behavioral tests and negative controls for Rune-class retained
//! interaction primitives owned by `cellblit`:
//! - Frame-paced drag edge auto-scroll in `ScrollBoxRenderable`
//! - IME preedit composition, cancellation, visual overlay, and external
//!   `insertText` commit in `InputRenderable` and `TextareaRenderable`

use std::cell::Cell;
use std::rc::Rc;

use cellblit::buffer::ClipRect;
use cellblit::retained::{
    CliRenderer, EdgeAutoScrollConfig, ImePreedit, InputOptions, InputRenderable, RenderContext,
    Renderable, RenderableMouseEvent, RenderableMouseEventType, RenderableOptions, RenderableState,
    ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility, TextareaOptions,
    TextareaRenderable,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::{CellContent, OptimizedBuffer, Style, TextAttributes};

#[test]
fn r1_scrollbox_edge_auto_scroll_frame_paced_and_negative_controls() {
    let mut scroll = ScrollBoxRenderable::new(
        "list",
        RenderableOptions {
            left: 10,
            top: 5,
            width: Some(20),
            height: Some(10),
            ..RenderableOptions::default()
        },
        ScrollBoxOptions {
            content_width: 60,
            content_height: 100,
            ..ScrollBoxOptions::default()
        },
    );
    scroll.set_edge_auto_scroll_config(
        EdgeAutoScrollConfig::new()
            .with_edge_margin(2)
            .with_speed_range(10.0, 40.0),
    );

    // Negative control 1: pointer in the safe interior produces zero motion.
    assert_eq!(scroll.step_edge_auto_scroll(20, 10, 0.25), (0, 0));
    assert_eq!(scroll.scroll_top(), 0);
    assert_eq!(scroll.scroll_left(), 0);

    // Negative control 2: zero, negative, or NaN delta_time produces zero motion.
    assert_eq!(scroll.step_edge_auto_scroll(20, 20, 0.0), (0, 0));
    assert_eq!(scroll.step_edge_auto_scroll(20, 20, -0.5), (0, 0));
    assert_eq!(scroll.step_edge_auto_scroll(20, 20, f64::NAN), (0, 0));
    assert_eq!(scroll.step_edge_auto_scroll(20, 20, f64::INFINITY), (0, 0));
    assert_eq!(scroll.scroll_top(), 0);

    // Frame-paced 120 FPS ticks (8.33 ms each) while dragging below the bottom edge
    // accumulate fractional steps smoothly without losing motion.
    let mut total_dy = 0_i32;
    for _ in 0..12 {
        let (_dx, dy) = scroll.step_edge_auto_scroll(20, 18, 1.0 / 120.0);
        total_dy += dy;
    }
    assert!(
        total_dy >= 3 && scroll.scroll_top() == total_dy as u32,
        "expected smooth 120 FPS accumulation, got total_dy={total_dy}, scroll_top={}",
        scroll.scroll_top()
    );

    // Dragging back above the top edge scrolls upward smoothly back toward 0.
    let mid_top = scroll.scroll_top();
    let (_dx, up_dy) = scroll.step_edge_auto_scroll(20, 2, 0.25);
    assert!(up_dy < 0);
    assert!(scroll.scroll_top() < mid_top);

    // Horizontal axis scrolls right when dragging past right edge, and respects axis disable.
    let (right_dx, _) = scroll.step_edge_auto_scroll(35, 10, 0.25);
    assert!(right_dx > 0);
    assert!(scroll.scroll_left() > 0);

    // Disabling horizontal axis prevents further horizontal auto-scroll.
    let before_left = scroll.scroll_left();
    scroll.set_edge_auto_scroll_config(
        EdgeAutoScrollConfig::new()
            .with_edge_margin(2)
            .with_speed_range(10.0, 40.0)
            .with_axes(false, true),
    );
    assert_eq!(scroll.step_edge_auto_scroll(35, 10, 0.25), (0, 0));
    assert_eq!(scroll.scroll_left(), before_left);

    // Clamping at bottom boundary drops overshoot remainder cleanly (no stuck momentum).
    let max_top = scroll.max_scroll_top();
    scroll.set_scroll_top(max_top);
    assert_eq!(scroll.step_edge_auto_scroll(20, 25, 1.0), (0, 0));
    assert_eq!(scroll.scroll_top(), max_top);
    scroll.reset_edge_auto_scroll();
    assert!(scroll.step_edge_auto_scroll_local(10, -3, 0.25).1 < 0);
}

#[test]
fn r2_input_ime_preedit_render_cancel_and_commit_semantics() {
    let mut input = InputRenderable::new(
        "search",
        RenderableOptions {
            width: Some(24),
            ..RenderableOptions::default()
        },
        InputOptions {
            placeholder: "Search...".into(),
            max_length: Some(12),
            ..InputOptions::default()
        },
    );
    input.focus();

    // Composing into an empty field keeps plain_text() empty (not committed),
    // but renders the underlined preedit instead of placeholder text.
    input.set_ime_preedit(ImePreedit::with_cursor_range("にほん", 0, 2));
    assert_eq!(input.plain_text(), "");
    assert_eq!(input.ime_preedit().map(|p| p.text.as_str()), Some("にほん"));

    let mut frame = OptimizedBuffer::new(24, 1);
    input.render_recursive(&mut frame, 0.0);
    let cell0 = frame.get(0, 0).expect("cell (0,0)");
    assert!(
        cell0.attributes.contains(TextAttributes::UNDERLINE),
        "active IME preedit must render with underline attribute"
    );
    assert!(
        cell0.attributes.contains(TextAttributes::INVERSE),
        "highlighted IME clause range [0..2) must render with inverse emphasis"
    );

    // Negative control: cancelling IME preedit leaves buffer text untouched and removes underline.
    assert!(input.cancel_ime_preedit());
    assert!(!input.cancel_ime_preedit());
    assert!(input.ime_preedit().is_none());
    assert_eq!(input.plain_text(), "");

    let mut frame_after_cancel = OptimizedBuffer::new(24, 1);
    input.render_recursive(&mut frame_after_cancel, 0.0);
    let placeholder_cell = frame_after_cancel.get(0, 0).expect("cell (0,0)");
    assert!(
        !placeholder_cell
            .attributes
            .contains(TextAttributes::UNDERLINE),
        "cancelled preedit must not leave underline artifacts"
    );

    // Composing after existing text, then committing replaces preedit with committed text
    // (stripping newlines and honoring max_length) in one clean undoable edit.
    input.insert("Hi ");
    input.set_ime_preedit(ImePreedit::new("せかい"));
    assert_eq!(input.plain_text(), "Hi ");

    let committed = input.commit_ime_text("世界\n!");
    assert_eq!(committed, 3);
    assert!(input.ime_preedit().is_none());
    assert_eq!(input.plain_text(), "Hi 世界!");

    // Direct external insertText commit without prior preedit also works and enforces max_length.
    let extra = input.commit_ime_text("1234567890");
    assert_eq!(extra, 6);
    assert_eq!(input.plain_text().chars().count(), 12);
}

#[test]
fn r3_textarea_ime_preedit_multiline_commit_and_empty_preedit_negative_control() {
    let mut area = TextareaRenderable::new(
        "notes",
        RenderableOptions {
            width: Some(24),
            height: Some(4),
            ..RenderableOptions::default()
        },
        TextareaOptions::default(),
    );
    area.focus();
    area.insert("Line1\n");

    // Empty preedit acts as cancellation (never leaves an active empty composition).
    area.set_ime_preedit(ImePreedit::new(""));
    assert!(area.ime_preedit().is_none());

    // Preedit renders underlined at the cursor's visual row (row 1).
    area.set_ime_preedit(ImePreedit::new("abc"));
    assert_eq!(area.plain_text(), "Line1\n");

    let mut frame = OptimizedBuffer::new(24, 4);
    area.render_recursive(&mut frame, 0.0);
    let row1_cell = frame.get(0, 1).expect("row 1 col 0");
    assert!(
        row1_cell.attributes.contains(TextAttributes::UNDERLINE),
        "textarea IME preedit must render underlined at visual cursor row"
    );

    // Committing multiline IME/dictation text preserves newlines in TextareaRenderable.
    let inserted = area.commit_ime_text("Line2\nLine3");
    assert_eq!(inserted, 11);
    assert!(area.ime_preedit().is_none());
    assert_eq!(area.plain_text(), "Line1\nLine2\nLine3");
}

#[test]
fn r2_input_ime_preedit_tracks_the_scrolled_caret() {
    let value = "abcdefghijkl";
    let mut input = InputRenderable::new(
        "search",
        RenderableOptions {
            left: 2,
            width: Some(8),
            ..RenderableOptions::default()
        },
        InputOptions {
            value: value.into(),
            ..InputOptions::default()
        },
    );
    input.focus();
    input.set_ime_preedit(ImePreedit::new("語X"));
    let mut frame = OptimizedBuffer::new(12, 1);
    frame.draw_text(10, 0, "!", Style::default());
    input.render_recursive(&mut frame, 0.0);

    assert_eq!(frame.get(7, 0).unwrap().content, CellContent::Char('l'));
    let head = frame.get(8, 0).unwrap();
    assert_eq!(head.content, CellContent::Char('語'));
    assert!(head.attributes.contains(TextAttributes::UNDERLINE));
    assert_eq!(frame.get(9, 0).unwrap().content, CellContent::Continuation);
    assert_eq!(frame.get(10, 0).unwrap().content, CellContent::Char('!'));
    assert_eq!(input.plain_text(), value);
}

#[test]
fn r2_input_ime_preedit_remaps_clause_after_removing_cr_and_lf() {
    let mut input = InputRenderable::new(
        "search",
        RenderableOptions {
            width: Some(12),
            ..RenderableOptions::default()
        },
        InputOptions::default(),
    );
    input.set_ime_preedit(ImePreedit::with_cursor_range("é\r\nA\nBz", 3, 6));
    let preedit = input.ime_preedit().unwrap();
    assert_eq!(preedit.text, "éABz");
    assert_eq!(preedit.cursor_range, Some((1, 3)));
    let mut frame = OptimizedBuffer::new(12, 1);
    input.render_recursive(&mut frame, 0.0);
    let inverse = |x| {
        frame
            .get(x, 0)
            .unwrap()
            .attributes
            .contains(TextAttributes::INVERSE)
    };
    assert!(!inverse(0));
    assert!(inverse(1));
    assert!(inverse(2));
    assert!(!inverse(3));
}

#[test]
fn r3_textarea_ime_preedit_uses_scrolled_row_and_number_gutter() {
    let mut area = TextareaRenderable::new(
        "notes",
        RenderableOptions {
            left: 2,
            top: 1,
            width: Some(8),
            height: Some(2),
            ..RenderableOptions::default()
        },
        TextareaOptions {
            line_numbers: true,
            ..TextareaOptions::default()
        },
    );
    area.focus();
    area.set_ime_preedit(ImePreedit::new("XY"));
    let mut empty = OptimizedBuffer::new(12, 4);
    area.render_recursive(&mut empty, 0.0);
    assert_eq!(empty.get(5, 1).unwrap().content, CellContent::Char('X'));
    assert_eq!(empty.get(3, 1).unwrap().content, CellContent::Char('1'));

    area.insert("one\ntwo\nabc");
    let mut frame = OptimizedBuffer::new(12, 4);
    area.render_recursive(&mut frame, 0.0);
    assert_eq!(frame.get(3, 1).unwrap().content, CellContent::Char('3'));
    assert_eq!(frame.get(7, 1).unwrap().content, CellContent::Char('c'));
    assert_eq!(frame.get(8, 1).unwrap().content, CellContent::Char('X'));
    assert_eq!(frame.get(9, 1).unwrap().content, CellContent::Char('Y'));
    assert!(
        !frame
            .get(8, 2)
            .unwrap()
            .attributes
            .contains(TextAttributes::UNDERLINE)
    );
}

#[test]
fn r3_textarea_ime_preedit_does_not_split_tab_or_wide_cluster_at_edge() {
    let mut area = TextareaRenderable::new(
        "notes",
        RenderableOptions {
            left: 2,
            width: Some(3),
            height: Some(1),
            ..RenderableOptions::default()
        },
        TextareaOptions::default(),
    );
    for composition in ["AB\t", "AB語"] {
        area.set_ime_preedit(ImePreedit::new(composition));
        let mut frame = OptimizedBuffer::new(6, 1);
        frame.draw_text(4, 0, "?!", Style::default());
        area.render_recursive(&mut frame, 0.0);
        assert_eq!(frame.get(3, 0).unwrap().content, CellContent::Char('B'));
        assert_eq!(frame.get(4, 0).unwrap().content, CellContent::Char('?'));
        assert_eq!(frame.get(5, 0).unwrap().content, CellContent::Char('!'));

        let mut clipped = OptimizedBuffer::new(8, 1);
        clipped.draw_text(4, 0, "?!", Style::default());
        clipped.push_scissor(ClipRect::new(2, 0, 3, 1));
        area.set_width(Some(5));
        area.render_recursive(&mut clipped, 0.0);
        clipped.pop_scissor();
        area.set_width(Some(3));
        assert_eq!(clipped.get(4, 0).unwrap().content, CellContent::Char('?'));
        assert_eq!(clipped.get(5, 0).unwrap().content, CellContent::Char('!'));
    }
}

#[test]
fn r1_nested_edge_auto_scroll_uses_dispatched_pointer_coordinates() {
    #[derive(Debug)]
    struct DragBox {
        scroll: ScrollBoxRenderable,
        delta: Rc<Cell<(i32, i32)>>,
    }

    impl Renderable for DragBox {
        fn state(&self) -> &RenderableState {
            self.scroll.state()
        }

        fn state_mut(&mut self) -> &mut RenderableState {
            self.scroll.state_mut()
        }

        fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
            self.scroll.render(buffer, delta_time);
        }

        fn on_mouse_event(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
            if event.kind == RenderableMouseEventType::Drag {
                self.delta
                    .set(self.scroll.step_edge_auto_scroll_for_event(event, 0.25));
            }
        }
    }

    let opts = ScrollBoxOptions {
        content_width: 60,
        content_height: 80,
        vertical_scrollbar: ScrollbarVisibility::Never,
        horizontal_scrollbar: ScrollbarVisibility::Never,
        ..ScrollBoxOptions::default()
    };
    let mut outer = ScrollBoxRenderable::new(
        "outer",
        RenderableOptions {
            left: 2,
            top: 3,
            width: Some(25),
            height: Some(20),
            ..RenderableOptions::default()
        },
        opts.clone(),
    );
    outer.set_scroll_left(5);
    outer.set_scroll_top(10);
    outer.set_viewport_padding(3, 0);
    let mut scroll = ScrollBoxRenderable::new(
        "inner",
        RenderableOptions {
            left: 10,
            top: 15,
            width: Some(10),
            height: Some(8),
            ..RenderableOptions::default()
        },
        opts,
    );
    scroll.set_edge_auto_scroll_config(EdgeAutoScrollConfig::new().with_speed_range(8.0, 8.0));
    scroll.set_scroll_left(5);
    scroll.set_scroll_top(5);
    let delta = Rc::new(Cell::new((0, 0)));
    let child = DragBox {
        scroll,
        delta: Rc::clone(&delta),
    };
    let handle = child.handle();
    outer.add(Box::new(child));
    let mut renderer = CliRenderer::new(30, 25);
    renderer.root().add(Box::new(outer));
    renderer.render_frame_headless();

    // The inner viewport starts at (7, 11) on screen, not (10, 15).
    assert_eq!(renderer.hit_test(12, 14), Some(handle));
    renderer.dispatch_mouse(&MouseEvent::press(12, 14, MouseButton::Left));
    renderer.dispatch_mouse(&MouseEvent::new(
        12,
        14,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    assert_eq!(delta.get(), (0, 0), "the interior must not scroll");
    renderer.dispatch_mouse(&MouseEvent::new(
        16,
        18,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    assert_eq!(delta.get(), (2, 2), "the bottom-right edge must scroll");
}
