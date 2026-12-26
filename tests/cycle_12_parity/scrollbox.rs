use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    CliRenderer, Renderable, RenderableOptions, ScrollAlign, ScrollBoxOptions, ScrollBoxRenderable,
    ScrollChangeEvent, ScrollIntoViewOptions, ScrollbarVisibility, TextRenderable,
};

use crate::{DrivenScrollBox, ScrollBoxOp, push_op, row_string};

#[test]
fn t1_scrollbox_anchor_zero_shifted_frames_on_backfill() {
    let mut renderer = CliRenderer::new(20, 6);
    let mut scroll = ScrollBoxRenderable::new(
        "transcript",
        RenderableOptions {
            width: Some(20),
            height: Some(6),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 20,
            content_height: 10,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );

    let mut msg5_handle = None;
    for i in 0..10_i32 {
        let node = TextRenderable::new(
            format!("msg-{i}"),
            format!("msg-{i}"),
            RenderableOptions {
                top: i,
                width: Some(20),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        );
        let h = node.handle();
        if i == 5 {
            msg5_handle = Some(h);
        }
        scroll.add(Box::new(node));
    }
    let msg5_handle = msg5_handle.expect("msg-5 handle");
    scroll.set_scroll_top(4); // msg-5 is at viewport row 1 (top=5 - scroll_top=4)
    scroll.anchor(msg5_handle);
    assert_eq!(scroll.anchor_handle(), Some(msg5_handle));

    let ops: Arc<Mutex<Vec<ScrollBoxOp>>> = Arc::new(Mutex::new(Vec::new()));
    renderer.root().add(Box::new(DrivenScrollBox {
        inner: scroll,
        ops: Arc::clone(&ops),
    }));
    let frame1 = renderer.render_frame_headless();
    assert_eq!(row_string(frame1, 1, 20).trim_end(), "msg-5");

    // Prepend 8 backfill rows above existing messages in a single update before
    // the next frame paints: msg-5 moves from top=5 to top=13, content grows 10 -> 18.
    let observed_top = Arc::new(AtomicU32::new(0));
    let obs_clone = Arc::clone(&observed_top);
    push_op(
        &ops,
        Box::new(move |sb| {
            for child in &mut sb.state.children {
                let new_top = child.top() + 8;
                child.state_mut().top = new_top;
                child.mark_dirty();
            }
            for b in 0..8_i32 {
                sb.add(Box::new(TextRenderable::new(
                    format!("backfill-{b}"),
                    format!("backfill-{b}"),
                    RenderableOptions {
                        top: b,
                        width: Some(20),
                        height: Some(1),
                        fg: Some(Rgba::WHITE),
                        ..Default::default()
                    },
                )));
            }
            sb.set_content_size(20, 18);
            sb.after_layout(move |resolved| {
                obs_clone.store(resolved.scroll_top(), Ordering::SeqCst);
            });
        }),
    );

    // Zero shifted frames: the very first frame after backfill keeps msg-5 at row 1!
    let frame2 = renderer.render_frame_headless();
    assert_eq!(
        row_string(frame2, 1, 20).trim_end(),
        "msg-5",
        "anchored row must stay at viewport row 1 with zero shifted frames"
    );
    assert_eq!(observed_top.load(Ordering::SeqCst), 12);

    // Negative control: after release_anchor(), prepending 4 more rows shifts msg-5 down.
    push_op(
        &ops,
        Box::new(|sb| {
            sb.release_anchor();
            assert_eq!(sb.anchor_handle(), None);
            for child in &mut sb.state.children {
                let new_top = child.top() + 4;
                child.state_mut().top = new_top;
                child.mark_dirty();
            }
            sb.set_content_size(20, 22);
        }),
    );
    let frame3 = renderer.render_frame_headless();
    assert_eq!(
        row_string(frame3, 5, 20).trim_end(),
        "msg-5",
        "after release_anchor, prepending 4 rows must shift msg-5 from row 1 to row 5"
    );
}

// ---------------------------------------------------------------------------
// 2. GH #31 (#1811): after_layout(), scroll_child_into_view align/inset
// ---------------------------------------------------------------------------

#[test]
fn t2_scrollbox_after_layout_and_scroll_child_into_view_align_inset() {
    let mut scroll = ScrollBoxRenderable::new(
        "sb-align",
        RenderableOptions {
            width: Some(20),
            height: Some(6),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 20,
            content_height: 30,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    scroll.set_scroll_top(10);

    // Start + inset: child at top=15 lands at viewport row 1 -> scroll_top = 14.
    scroll.scroll_child_into_view_with(
        0,
        15,
        10,
        1,
        ScrollIntoViewOptions {
            align: ScrollAlign::Start,
            inset: 1,
        },
    );
    assert_eq!(scroll.scroll_top(), 14);

    // End + inset: child [top=15, end=16) lands 1 row above bottom (viewport_h=6 -> row 4)
    // -> scroll_top = 16 + 1 - 6 = 11.
    scroll.scroll_child_into_view_with(
        0,
        15,
        10,
        1,
        ScrollIntoViewOptions {
            align: ScrollAlign::End,
            inset: 1,
        },
    );
    assert_eq!(scroll.scroll_top(), 11);

    // Nearest + inset=1: child at row 13 is inside [11+1=12, 11+6-1=16) -> no move!
    scroll.scroll_child_into_view_with(
        0,
        13,
        10,
        1,
        ScrollIntoViewOptions {
            align: ScrollAlign::Nearest,
            inset: 1,
        },
    );
    assert_eq!(scroll.scroll_top(), 11);

    // Nearest + inset=1: child at row 11 violates top inset (11 < 12) -> scroll_top = 10.
    scroll.scroll_child_into_view_with(
        0,
        11,
        10,
        1,
        ScrollIntoViewOptions {
            align: ScrollAlign::Nearest,
            inset: 1,
        },
    );
    assert_eq!(scroll.scroll_top(), 10);

    // scroll_to(0, scroll_height) stays pinned to end when content grows before layout.
    scroll.scroll_to(0, scroll.scroll_height());
    scroll.set_content_size(20, 40);
    assert_eq!(
        scroll.scroll_top(),
        34,
        "scroll_to(scroll_height) must stay pinned to end when content grows"
    );

    // Post-layout resolution via CliRenderer: queue scroll_id_into_view BEFORE
    // content grows and child is added/repositioned -> zero in-between frames!
    let mut renderer = CliRenderer::new(20, 6);
    let mut post_sb = ScrollBoxRenderable::new(
        "post",
        RenderableOptions {
            width: Some(20),
            height: Some(6),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 20,
            content_height: 4,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    post_sb.scroll_id_into_view(
        "msg-18",
        ScrollIntoViewOptions {
            align: ScrollAlign::Start,
            inset: 1,
        },
    );

    // Add 25 messages and grow content before the frame paints.
    for i in 0..25_i32 {
        post_sb.add(Box::new(TextRenderable::new(
            format!("msg-{i}"),
            format!("msg-{i}"),
            RenderableOptions {
                top: i,
                width: Some(20),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
    }
    post_sb.set_content_size(20, 25);

    // Also attach a one-shot after_layout callback that observes resolved scroll_top.
    let callback_runs = Arc::new(Mutex::new(Vec::<u32>::new()));
    let cb_log = Arc::clone(&callback_runs);
    post_sb.after_layout(move |sb| {
        cb_log.lock().expect("cb_log").push(sb.scroll_top());
    });

    renderer.root().add(Box::new(post_sb));
    let frame1 = renderer.render_frame_headless();
    assert_eq!(
        row_string(frame1, 1, 20).trim_end(),
        "msg-18",
        "post-layout scroll_id_into_view must place msg-18 at inset row 1 on the first frame"
    );
    assert_eq!(*callback_runs.lock().expect("cb_log"), vec![17]);

    // Second frame: one-shot after_layout callback must NOT fire again.
    renderer.render_frame_headless();
    assert_eq!(
        callback_runs.lock().expect("cb_log").len(),
        1,
        "after_layout callback must be one-shot"
    );
}

// ---------------------------------------------------------------------------
// 3. GH #28 (#1798, #1805): 4 fixed cases + per-frame on_scroll_change
// ---------------------------------------------------------------------------

#[test]
fn t3_scrollbox_gh28_regression_checklist_and_per_frame_on_scroll_change() {
    let mut renderer = CliRenderer::new(20, 12);
    let events = Arc::new(Mutex::new(Vec::<ScrollChangeEvent>::new()));
    let events_cb = Arc::clone(&events);

    let mut sb = ScrollBoxRenderable::new(
        "gh28",
        RenderableOptions {
            width: Some(12),
            height: Some(6),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 30,
            vertical_scrollbar: ScrollbarVisibility::Auto,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    for i in 0..30_i32 {
        sb.add(Box::new(TextRenderable::new(
            format!("row-{i:02}"),
            format!("row-{i:02}"),
            RenderableOptions {
                top: i,
                width: Some(10),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
    }
    sb.set_on_scroll_change(move |ev| {
        events_cb.lock().expect("events").push(ev);
    });
    let ops: Arc<Mutex<Vec<ScrollBoxOp>>> = Arc::new(Mutex::new(Vec::new()));
    renderer.root().add(Box::new(DrivenScrollBox {
        inner: sb,
        ops: Arc::clone(&ops),
    }));

    // Case 3: Initial thumb size on first frame (6 of 30 rows -> full cell thumb at row 0).
    let frame1 = renderer.render_frame_headless();
    assert_eq!(
        frame1.get(11, 0).map(|c| c.content),
        Some(CellContent::Char('\u{2588}')),
        "initial vertical scrollbar thumb must be full proportional size on frame 1"
    );
    assert!(
        events.lock().expect("events").is_empty(),
        "no event should fire when nothing changed since registration"
    );

    // Case 1 + Case 4: Simultaneous box + content growth in the same frame preserves
    // scroll_top AND coalesces multiple scroll mutations into ONE per-frame event.
    let final_state = Arc::new(Mutex::new(None::<ScrollChangeEvent>));
    let fs_clone = Arc::clone(&final_state);
    push_op(
        &ops,
        Box::new(move |sb| {
            sb.set_scroll_top(8);
            sb.set_height(Some(9));
            sb.set_content_size(10, 40);
            sb.scroll_by(0, 2); // final scroll_top = 10
            sb.after_layout(move |resolved| {
                if let Ok(mut guard) = fs_clone.lock() {
                    *guard = Some(resolved.scroll_state());
                }
            });
        }),
    );
    renderer.render_frame_headless();
    let expected_state = final_state
        .lock()
        .ok()
        .and_then(|g| *g)
        .expect("resolved state");
    assert_eq!(
        expected_state.scroll_top, 10,
        "simultaneous box and content growth must not reset scroll_top to 0"
    );
    let log = events.lock().expect("events").clone();
    assert_eq!(
        log.len(),
        1,
        "multiple scroll/size changes in one frame must emit one coalesced event"
    );
    assert_eq!(log[0], expected_state);
    assert_eq!(log[0].viewport_height, 9);
    assert_eq!(log[0].content_height, 40);

    // Negative control: an unchanged frame emits ZERO scroll change events.
    events.lock().expect("events").clear();
    renderer.render_frame_headless();
    assert!(
        events.lock().expect("events").is_empty(),
        "unchanged frame must not emit a scroll change event"
    );

    // Case 2: Vertical viewport padding makes the last row reachable at scroll_to_bottom().
    let mut padded = ScrollBoxRenderable::new(
        "padded",
        RenderableOptions {
            width: Some(10),
            height: Some(5),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 10,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    for i in 0..10_i32 {
        padded.add(Box::new(TextRenderable::new(
            format!("p-{i}"),
            format!("p-{i}"),
            RenderableOptions {
                top: i,
                width: Some(10),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )));
    }
    padded.set_viewport_padding(1, 2);
    assert_eq!(padded.viewport_padding(), (1, 2));
    assert_eq!(
        padded.max_scroll_top(),
        8,
        "max_scroll_top must include top + bottom padding (10 + 1 + 2 - 5 = 8)"
    );
    padded.scroll_to_bottom();
    let mut padded_buf = OptimizedBuffer::new(10, 5);
    padded.render_recursive(&mut padded_buf, 0.0);
    // Content row 9 sits at padded content y = 1 + 9 = 10 -> viewport row 10 - 8 = 2;
    // rows 3 and 4 are the 2-row bottom padding.
    assert_eq!(row_string(&padded_buf, 2, 10).trim_end(), "p-9");
    assert_eq!(row_string(&padded_buf, 3, 10).trim_end(), "");
    assert_eq!(row_string(&padded_buf, 4, 10).trim_end(), "");
}

// ---------------------------------------------------------------------------
// 4. GH #32 (#1810): draw_buffer_region(..., false) + transparent space border
// ---------------------------------------------------------------------------
