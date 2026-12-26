use super::super::{Cell, CellContent, GraphemePool, OptimizedBuffer, Rgba};
use super::basics::transferred_grapheme_cell;
use crate::grapheme_pool;
use crate::style::Style;

#[test]
fn colour_intent_copy_clipping_and_continuations_keep_paint() {
    use crate::cell::{Ansi16Color, CellColorIntent};
    let head = Cell {
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Indexed(21),
        ..Cell::new('東', Style::fg(Rgba::RED).with_bg(Rgba::BLUE))
    };
    let continuation = Cell {
        content: CellContent::Continuation,
        ..head
    };
    let mut src = OptimizedBuffer::new(2, 1);
    src.set(0, 0, head);
    src.set(1, 0, continuation);
    let mut dst = OptimizedBuffer::new(2, 1);
    dst.draw_buffer_region(0, 0, &src, 0, 0, 2, 1, false);
    assert!(dst.cells()[0].bits_eq(&head));
    assert!(dst.cells()[1].bits_eq(&continuation));
    let mut clipped = OptimizedBuffer::new(1, 1);
    clipped.draw_buffer_region(0, 0, &src, 0, 0, 1, 1, false);
    assert!(clipped.cells()[0].is_empty());
    assert_eq!(
        (clipped.cells()[0].fg_intent, clipped.cells()[0].bg_intent),
        (head.fg_intent, head.bg_intent)
    );
    let mut pool = GraphemePool::new();
    clipped.draw_buffer_region_with_pool(&mut pool, 0, 0, &src, 1, 0, 1, 1, false);
    assert!(clipped.cells()[0].is_empty());
    assert_eq!(
        (clipped.cells()[0].fg_intent, clipped.cells()[0].bg_intent),
        (head.fg_intent, head.bg_intent)
    );
}

#[test]
fn colour_intent_matrix_clears_selected_planes() {
    use crate::cell::{Ansi16Color, CellColorIntent};
    use crate::post::{INVERT_MATRIX, TargetChannel, color_matrix_uniform};
    let original = Cell {
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Default,
        ..Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::BLUE))
    };
    let mut buf = OptimizedBuffer::new(1, 1);
    buf.set(0, 0, original);
    color_matrix_uniform(&mut buf, &INVERT_MATRIX, 0.0, TargetChannel::Both);
    assert!(buf.cells()[0].bits_eq(&original));
    color_matrix_uniform(&mut buf, &INVERT_MATRIX, 1.0, TargetChannel::Fg);
    assert_eq!(
        (buf.cells()[0].fg_intent, buf.cells()[0].bg_intent),
        (CellColorIntent::Rgba, original.bg_intent)
    );
    color_matrix_uniform(&mut buf, &INVERT_MATRIX, 1.0, TargetChannel::Bg);
    assert_eq!(
        (buf.cells()[0].fg_intent, buf.cells()[0].bg_intent),
        (CellColorIntent::Rgba, CellColorIntent::Rgba)
    );
}

#[test]
fn drawing_a_grapheme_the_blend_drops_adds_no_reference() {
    // With alpha respected, an invisible foreground over an opaque
    // background stores only the background, so the count stays put.
    let text = "👨‍🔧";
    let mut buf = OptimizedBuffer::new(8, 1);
    buf.set_respect_alpha(true);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let background_only = Style::builder()
        .fg(Rgba::TRANSPARENT)
        .bg(Rgba::BLUE)
        .build();
    for pass in 0..3 {
        buf.draw_text(4, 0, text, background_only);
        assert_eq!(count(), 1, "dropped draw {pass} leaked a reference");
    }
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn profile_global_displaced_reference_is_released_by_orphan_cleanup() {
    let profile = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
    let text = "s\u{301}\u{302}\u{303}\u{304}";
    let mut buf = OptimizedBuffer::new(24, 1);
    let mut cleanup_pool = GraphemePool::new();

    crate::unicode::with_width_profile(&profile, || {
        buf.draw_text(0, 0, text, Style::NONE);
    });
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("profile text should be pooled");
    grapheme_pool::incref_managed(&mut cleanup_pool, id);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 2);

    buf.set(0, 0, Cell::new('X', Style::NONE));
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 2);
    assert_eq!(buf.orphaned_graphemes, vec![id]);
    buf.drain_orphaned_graphemes(&mut cleanup_pool);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 1);
    grapheme_pool::decref_global(id);
}

#[test]
fn profile_global_pool_free_fill_tracks_only_displaced_references() {
    let profile = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth)
        .try_with_override('q', 1)
        .and_then(|profile| profile.try_with_override('\u{301}', 1))
        .expect("test profile widths should be representable");
    let text = "q\u{301}";
    let mut buf = OptimizedBuffer::new(4, 1);
    let mut cleanup_pool = GraphemePool::new();

    crate::unicode::with_width_profile(&profile, || {
        buf.draw_text(0, 0, text, Style::NONE);
    });
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("profiled cluster should be pooled");
    assert_eq!(id.width(), 2);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 1);

    buf.fill_rect(0, 0, 2, 1, Rgba::new(0.0, 0.0, 1.0, 0.5));
    assert_eq!(
        buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(id))
    );
    assert!(buf.get(1, 0).is_some_and(Cell::is_continuation));
    assert!(
        buf.orphaned_graphemes.is_empty(),
        "expected empty, got {:?}",
        buf.orphaned_graphemes
    );
    buf.drain_orphaned_graphemes(&mut cleanup_pool);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 1);

    buf.fill_rect(0, 0, 2, 1, Rgba::RED);
    assert_eq!(
        buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );
    assert_eq!(
        buf.get(1, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );
    assert_eq!(buf.orphaned_graphemes, vec![id]);
    buf.drain_orphaned_graphemes(&mut cleanup_pool);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 0);
}

#[test]
fn pool_free_fill_repairs_and_releases_local_wide_spans_once() {
    for (label, fill_x, fill_width) in [
        ("head", 1, 1),
        ("middle", 2, 1),
        ("continuation", 3, 1),
        ("prefix", 1, 2),
    ] {
        let mut pool = GraphemePool::new();
        let mut buf = OptimizedBuffer::new(5, 1);
        let id = pool
            .try_intern_with_width(&format!("local-{label}"), 3)
            .expect("local width-three grapheme should allocate");
        buf.set_with_pool(
            &mut pool,
            1,
            0,
            transferred_grapheme_cell(id, Rgba::WHITE, Rgba::TRANSPARENT),
        );
        for x in 2..=3 {
            buf.set_with_pool(&mut pool, x, 0, Cell::continuation(Rgba::TRANSPARENT));
        }
        assert_eq!(pool.refcount(id), 1, "{label} setup refcount");

        buf.fill_rect(fill_x, 0, fill_width, 1, Rgba::RED);

        assert_eq!(buf.orphaned_graphemes, vec![id], "{label} orphan identity");
        for x in 1..=3 {
            assert_eq!(
                buf.get(x, 0).map(|cell| cell.content),
                Some(CellContent::Empty),
                "{label} left stale span cell {x}"
            );
        }
        for x in fill_x..fill_x + fill_width {
            assert_eq!(buf.get(x, 0).map(|cell| cell.bg), Some(Rgba::RED));
        }
        assert_eq!(pool.refcount(id), 1, "{label} released before drain");
        buf.drain_orphaned_graphemes(&mut pool);
        assert!(
            buf.orphaned_graphemes.is_empty(),
            "expected empty, got {:?}",
            buf.orphaned_graphemes
        );
        assert_eq!(pool.refcount(id), 0, "{label} did not release exactly once");
        buf.drain_orphaned_graphemes(&mut pool);
        assert_eq!(pool.refcount(id), 0, "{label} second drain released again");
    }
}

#[test]
fn pool_free_fill_repairs_and_releases_global_wide_spans_once() {
    for (label, fill_x, fill_width) in [
        ("head", 1, 1),
        ("middle", 2, 1),
        ("continuation", 3, 1),
        ("prefix", 1, 2),
    ] {
        let text = format!("global-fill-{label}-{}", std::process::id());
        let id = grapheme_pool::try_intern_default_with_width(&text, 3)
            .expect("global width-three grapheme should allocate");
        let mut cleanup_pool = GraphemePool::new();
        let mut buf = OptimizedBuffer::new(5, 1);
        buf.set(
            1,
            0,
            transferred_grapheme_cell(id, Rgba::WHITE, Rgba::TRANSPARENT),
        );
        for x in 2..=3 {
            buf.set(x, 0, Cell::continuation(Rgba::TRANSPARENT));
        }
        assert_eq!(
            grapheme_pool::managed_refcount(&cleanup_pool, id),
            1,
            "{label} setup refcount"
        );

        buf.fill_rect(fill_x, 0, fill_width, 1, Rgba::BLUE);

        assert_eq!(buf.orphaned_graphemes, vec![id], "{label} orphan identity");
        for x in 1..=3 {
            assert_eq!(
                buf.get(x, 0).map(|cell| cell.content),
                Some(CellContent::Empty),
                "{label} left stale span cell {x}"
            );
        }
        for x in fill_x..fill_x + fill_width {
            assert_eq!(buf.get(x, 0).map(|cell| cell.bg), Some(Rgba::BLUE));
        }
        assert_eq!(
            grapheme_pool::managed_refcount(&cleanup_pool, id),
            1,
            "{label} released before drain"
        );
        buf.drain_orphaned_graphemes(&mut cleanup_pool);
        assert!(
            buf.orphaned_graphemes.is_empty(),
            "expected empty, got {:?}",
            buf.orphaned_graphemes
        );
        assert_eq!(
            grapheme_pool::managed_refcount(&cleanup_pool, id),
            0,
            "{label} did not release exactly once"
        );
        buf.drain_orphaned_graphemes(&mut cleanup_pool);
        assert_eq!(
            grapheme_pool::managed_refcount(&cleanup_pool, id),
            0,
            "{label} second drain released again"
        );
    }
}

#[test]
fn pool_aware_opaque_fill_repairs_width_three_prefix() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(5, 1);
    let id = pool
        .try_intern_with_width("local-pool-aware-prefix", 3)
        .expect("local width-three grapheme should allocate");
    buf.set_with_pool(
        &mut pool,
        1,
        0,
        transferred_grapheme_cell(id, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    for x in 2..=3 {
        buf.set_with_pool(&mut pool, x, 0, Cell::continuation(Rgba::TRANSPARENT));
    }
    assert_eq!(pool.refcount(id), 1);

    buf.fill_rect_with_pool(&mut pool, 1, 0, 2, 1, Rgba::GREEN);

    for x in 1..=3 {
        assert_eq!(
            buf.get(x, 0).map(|cell| cell.content),
            Some(CellContent::Empty),
            "left stale span cell {x}"
        );
    }
    for x in 1..=2 {
        assert_eq!(buf.get(x, 0).map(|cell| cell.bg), Some(Rgba::GREEN));
    }
    assert!(
        buf.orphaned_graphemes.is_empty(),
        "expected empty, got {:?}",
        buf.orphaned_graphemes
    );
    assert_eq!(pool.refcount(id), 0);
}

#[test]
fn test_translucent_set_blended_does_not_orphan_kept_grapheme() {
    // Regression: set_blended used to mark the destination grapheme as
    // orphaned even when blending preserved it, so a later pool-aware call
    // released a reference still held by the cell (premature free under
    // translucent overlays; upstream #837 class).
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(10, 1);
    buf.draw_text_with_pool(&mut pool, 2, 0, "👨‍👩‍👧", Style::NONE);
    let id = buf
        .get(2, 0)
        .unwrap()
        .content
        .grapheme_id()
        .expect("emoji should be pooled");

    // Pure tint: empty content, translucent bg, keeps dest content.
    buf.set_blended(2, 0, Cell::clear(Rgba::new(1.0, 0.0, 0.0, 0.4)));

    assert!(buf.get(2, 0).unwrap().content.is_grapheme());
    assert!(
        buf.orphaned_graphemes.is_empty(),
        "kept grapheme must not be queued for release"
    );
    // Reference survives a pool-aware drain.
    buf.drain_orphaned_graphemes(&mut pool);
    assert_eq!(pool.refcount(id), 1);
}

#[test]
fn test_draw_buffer_region_cut_copies_blank_not_torn_head() {
    // Copying a region that ends in the middle of a wide glyph must not
    // deposit a torn head at the copy edge (upstream PR #1006).
    let mut src = OptimizedBuffer::new(10, 1);
    src.draw_text(4, 0, "中", Style::NONE);

    let mut dst = OptimizedBuffer::new(10, 1);
    // Copy columns 0..5: head at 4 included, continuation at 5 cut off.
    dst.draw_buffer_region(0, 0, &src, 0, 0, 5, 1, false);

    assert_eq!(dst.get(4, 0).unwrap().content, CellContent::Empty);
}

#[test]
fn test_draw_buffer_region_starting_mid_span_writes_blank_not_orphan() {
    // Copying a region that starts in the middle of a wide glyph must not
    // deposit a head-less continuation at the copy edge.
    let mut src = OptimizedBuffer::new(10, 1);
    src.draw_text(4, 0, "中", Style::NONE);
    assert!(src.get(5, 0).unwrap().is_continuation());

    let mut dst = OptimizedBuffer::new(10, 1);
    // Copy src columns 5..8: the continuation arrives without its head.
    dst.draw_buffer_region(0, 0, &src, 5, 0, 3, 1, false);

    assert_eq!(dst.get(0, 0).unwrap().content, CellContent::Empty);
}

#[test]
fn test_draw_buffer_region_overwrite_repairs_destination_span() {
    // A composite that lands on one half of an existing wide glyph must
    // blank the surviving half in the destination.
    let mut dst = OptimizedBuffer::new(10, 1);
    dst.draw_text(4, 0, "中", Style::NONE);

    let mut src = OptimizedBuffer::new(1, 1);
    src.set(0, 0, Cell::new('X', Style::NONE));
    dst.draw_buffer_region(5, 0, &src, 0, 0, 1, 1, false);

    assert_eq!(dst.get(5, 0).unwrap().content, CellContent::Char('X'));
    assert_eq!(dst.get(4, 0).unwrap().content, CellContent::Empty);
}

// =========================================================================
// Box fills across wide glyphs (fill_box_rect, upstream PR #791)
// =========================================================================

/// The translucent tint of the upstream box probe.
const BOX_TINT: Rgba = Rgba::new(0.0, 136.0 / 255.0, 1.0, 24.0 / 255.0);

/// An 11x4 buffer cleared to black with `text` drawn in white on every
/// row. For "ab東c漢字x": a0 b1 東2-3 c4 漢5-6 字7-8 x9.
fn box_probe_buffer(text: &str) -> OptimizedBuffer {
    let mut buf = OptimizedBuffer::new(11, 4);
    buf.clear(Rgba::BLACK);
    for row in 0..4 {
        buf.draw_text(0, row, text, Style::fg(Rgba::WHITE));
    }
    buf
}

fn is_blank(buf: &OptimizedBuffer, x: u32, y: u32) -> bool {
    matches!(
        buf.get(x, y).unwrap().content,
        CellContent::Empty | CellContent::Char(' ')
    )
}

#[test]
fn test_fill_box_rect_translucent_edges_never_cut_wide_glyphs() {
    let text = "ab東c漢字x";
    let mut boxed = box_probe_buffer(text);
    boxed.fill_box_rect(3, 0, 5, 3, BOX_TINT);
    let mut plain = box_probe_buffer(text);
    plain.fill_rect(3, 0, 5, 3, BOX_TINT);
    let untouched = box_probe_buffer(text);
    let tinted = plain.get(3, 0).unwrap().bg.to_rgb_u8();
    assert_ne!(tinted, Rgba::BLACK.to_rgb_u8());

    for row in 0..3 {
        // The halves of 東 and 字 outside the box are blanked and keep
        // the old background.
        for col in [2, 8] {
            assert!(is_blank(&boxed, col, row), "({col},{row}) not blank");
            assert_eq!(boxed.get(col, row).unwrap().bg, Rgba::BLACK);
        }
        // Every ring cell is blank and tinted.
        let ring_cols: &[u32] = if row == 1 { &[3, 7] } else { &[3, 4, 5, 6, 7] };
        for &col in ring_cols {
            assert!(is_blank(&boxed, col, row), "ring ({col},{row}) not blank");
            assert_eq!(boxed.get(col, row).unwrap().bg.to_rgb_u8(), tinted);
        }
    }
    // Glyphs wholly inside the box stay, painted as a plain fill paints
    // them: c, and both halves of 漢.
    assert_eq!(boxed.cell_text(4, 1, None).as_deref(), Some("c"));
    assert_eq!(boxed.cell_text(5, 1, None).as_deref(), Some("漢"));
    assert!(boxed.get(6, 1).unwrap().is_continuation());
    for col in 4..=6 {
        assert_eq!(boxed.get(col, 1), plain.get(col, 1), "interior ({col},1)");
    }
    // Cells outside the box are unchanged.
    for col in 0..boxed.width() {
        assert_eq!(boxed.get(col, 3), untouched.get(col, 3), "({col},3)");
        for row in 0..3 {
            if !(2..=8).contains(&col) {
                assert_eq!(boxed.get(col, row), untouched.get(col, row));
            }
        }
    }
}

#[test]
fn test_fill_box_rect_without_wide_glyph_ring_matches_fill_rect() {
    let wide = "ab東c漢字x";
    let opaque = Rgba::new(0.0, 0.5, 1.0, 1.0);
    let cases = [
        (wide, (3, 0, 5, 2), BOX_TINT),         // two rows high
        (wide, (3, 0, 2, 3), BOX_TINT),         // two columns wide
        (wide, (3, 0, 5, 3), opaque),           // opaque fill
        ("abcdefghij", (3, 0, 5, 3), BOX_TINT), // narrow text only
    ];
    for (text, (x, y, w, h), bg) in cases {
        let mut boxed = box_probe_buffer(text);
        boxed.fill_box_rect(x, y, w, h, bg);
        let mut plain = box_probe_buffer(text);
        plain.fill_rect(x, y, w, h, bg);
        assert_eq!(
            boxed.cells(),
            plain.cells(),
            "{text:?} rect {:?} bg {bg:?}",
            (x, y, w, h)
        );
    }
}

#[test]
fn test_fill_rect_clip_wide_graphemes_leaves_no_half_glyph() {
    // 東 at 2-3, 字 at 7-8. Fill one cell over each half in turn.
    for target in [2, 3, 7, 8] {
        let mut buf = OptimizedBuffer::new(11, 1);
        buf.clear(Rgba::BLACK);
        buf.draw_text(0, 0, "ab東c漢字x", Style::fg(Rgba::WHITE));
        buf.fill_rect_clip_wide_graphemes(target, 0, 1, 1, BOX_TINT);

        // The fill landed, and the whole glyph under it is gone.
        assert_ne!(buf.get(target, 0).unwrap().bg, Rgba::BLACK);
        let head = if target < 7 { 2 } else { 7 };
        assert!(is_blank(&buf, head, 0), "target {target}: head kept");
        assert!(is_blank(&buf, head + 1, 0), "target {target}: half kept");

        for col in 0..buf.width() {
            let cell = buf.get(col, 0).unwrap();
            if cell.is_continuation() {
                let prev = col.checked_sub(1).and_then(|c| buf.get(c, 0));
                assert!(
                    prev.is_some_and(|p| p.display_width() > 1),
                    "target {target}: continuation at {col} without its head"
                );
            }
            if cell.display_width() > 1 {
                assert!(
                    buf.get(col + 1, 0).is_some_and(Cell::is_continuation),
                    "target {target}: head at {col} without its continuation"
                );
            }
        }
    }
}

#[test]
fn draw_at_signed_origin_propagates_has_graphemes_for_pool_cleanup() {
    let mut pool = GraphemePool::new();
    let emoji = "👨‍👩‍👧";

    // Case A: an existing pooled grapheme in `buf` overwritten by an opaque
    // fill inside `draw_at_signed_origin` must still be orphaned and released.
    let mut buf = OptimizedBuffer::new(10, 4);
    buf.draw_text_with_pool(&mut pool, 1, 0, emoji, Style::fg(Rgba::WHITE));
    assert_eq!(pool.active_count(), 1);
    buf.draw_at_signed_origin(-1, 0, 8, 2, |scratch, x, y| {
        scratch.fill_rect(x, y, 8, 2, Rgba::BLACK);
    });
    buf.drain_orphaned_graphemes(&mut pool);
    assert_eq!(
        pool.active_count(),
        0,
        "overwritten grapheme inside draw_at_signed_origin must not leak"
    );

    // Case B: a pooled grapheme written into a previously grapheme-free buffer
    // via `draw_at_signed_origin` must propagate `has_graphemes` back to `buf`
    // so `clear_with_pool` decrefs it.
    let mut clean = OptimizedBuffer::new(10, 4);
    clean.draw_at_signed_origin(-1, 0, 8, 2, |scratch, x, y| {
        scratch.draw_text_with_pool(&mut pool, x + 2, y, emoji, Style::fg(Rgba::WHITE));
    });
    assert_eq!(pool.active_count(), 1);
    clean.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(
        pool.active_count(),
        0,
        "grapheme copied out of draw_at_signed_origin must be released by clear_with_pool"
    );
}
