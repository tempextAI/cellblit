use super::super::{Cell, CellContent, ClipRect, GraphemePool, OptimizedBuffer, Rgba};
use super::basics::transferred_grapheme_cell;
use crate::grapheme_pool;
use crate::style::Style;

#[test]
fn local_pool_same_id_blend_discard_is_balanced_by_set_blended_with_pool() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(2, 1);
    let first = pool
        .try_intern_with_width("v\u{301}\u{302}", 1)
        .expect("first local reference should allocate");
    buf.set_blended_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(first, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    assert_eq!(pool.refcount(first), 1);

    let second = pool
        .try_intern_with_width("v\u{301}\u{302}", 1)
        .expect("second local reference should allocate");
    assert_eq!(pool.refcount(first), 2);
    buf.set_blended_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(second, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    assert_eq!(pool.refcount(first), 1);

    buf.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.refcount(first), 0);
}

#[test]
fn local_pool_transparent_rejection_releases_transferred_reference() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(2, 1);
    let anchor = pool
        .try_intern_with_width("w\u{301}\u{302}", 1)
        .expect("anchor local reference should allocate");
    let incoming = pool
        .try_intern_with_width("w\u{301}\u{302}", 1)
        .expect("incoming local reference should allocate");
    assert_eq!(pool.refcount(anchor), 2);

    buf.set_blended_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(incoming, Rgba::TRANSPARENT, Rgba::TRANSPARENT),
    );
    assert!(buf.get(0, 0).is_some_and(|cell| cell.content.is_empty()));
    assert_eq!(pool.refcount(anchor), 1);
    assert!(!pool.decref(anchor));
    assert_eq!(pool.refcount(anchor), 0);
}

#[test]
fn local_pool_blend_discard_preserves_existing_reference() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(2, 1);
    let id = pool
        .try_intern_with_width("x\u{301}\u{302}", 1)
        .expect("local reference should allocate");
    buf.set_blended_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(id, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    assert_eq!(pool.refcount(id), 1);

    buf.set_blended_with_pool(&mut pool, 0, 0, Cell::clear(Rgba::new(0.0, 0.0, 1.0, 0.5)));
    assert_eq!(
        buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(id))
    );
    assert_eq!(pool.refcount(id), 1);

    buf.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.refcount(id), 0);
}

#[test]
fn local_pool_transparent_foreground_discards_incoming_grapheme_reference() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(2, 1);
    let a = pool
        .try_intern_with_width("a\u{301}\u{302}", 1)
        .expect("local grapheme A should allocate");
    buf.set_blended_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(a, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    assert_eq!(pool.refcount(a), 1);

    let b = pool
        .try_intern_with_width("b\u{301}\u{302}", 1)
        .expect("local grapheme B should allocate");
    buf.set_blended_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(b, Rgba::TRANSPARENT, Rgba::BLUE),
    );

    assert_eq!(
        buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(a))
    );
    assert_eq!(pool.refcount(a), 1);
    assert_eq!(pool.refcount(b), 0);

    buf.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.refcount(a), 0);
}

#[test]
fn profile_global_same_cell_overwrite_keeps_the_duplicate_reference() {
    let profile = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
    let text = "q\u{301}\u{302}\u{303}\u{304}";
    let mut buf = OptimizedBuffer::new(24, 1);
    let mut cleanup_pool = GraphemePool::new();

    crate::unicode::with_width_profile(&profile, || {
        buf.draw_text(0, 0, text, Style::NONE);
        buf.draw_text(0, 0, text, Style::NONE);
    });
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("profile text should be pooled");
    assert!(id.is_global());
    // A global id equal to the stored one is kept, so the second draw
    // leaks one reference instead of risking an early free.
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 2);

    grapheme_pool::incref_managed(&mut cleanup_pool, id);
    buf.clear_with_pool(&mut cleanup_pool, Rgba::BLACK);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, id), 2);
    grapheme_pool::decref_global(id);
    grapheme_pool::decref_global(id);
}

#[test]
fn profile_global_fully_transparent_draw_releases_acquired_reference() {
    let profile = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
    let text = "r\u{301}\u{302}\u{303}\u{304}";
    let mut buf = OptimizedBuffer::new(24, 1);
    let cleanup_pool = GraphemePool::new();
    let anchor = grapheme_pool::try_intern_default_with_width(text, 1)
        .expect("global anchor should allocate");
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, anchor), 1);

    crate::unicode::with_width_profile(&profile, || {
        buf.draw_text(
            0,
            0,
            text,
            Style::fg(Rgba::TRANSPARENT).with_bg(Rgba::TRANSPARENT),
        );
    });

    assert!(buf.get(0, 0).is_some_and(|cell| cell.content.is_empty()));
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, anchor), 1);
    grapheme_pool::decref_global(anchor);
}

#[test]
fn clipped_setter_leaves_unstored_global_reference_with_the_caller() {
    let text = "t\u{301}\u{302}\u{303}\u{304}";
    let mut buf = OptimizedBuffer::new(4, 1);
    let cleanup_pool = GraphemePool::new();
    let anchor = grapheme_pool::try_intern_default_with_width(text, 1)
        .expect("global anchor should allocate");
    let incoming = grapheme_pool::try_intern_default_with_width(text, 1)
        .expect("transferred reference should allocate");
    assert_eq!(anchor, incoming);
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, anchor), 2);

    buf.push_scissor(ClipRect::new(1, 0, 1, 1));
    buf.set_blended(
        0,
        0,
        Cell {
            content: CellContent::Grapheme(incoming),
            fg: Rgba::WHITE,
            bg: Rgba::TRANSPARENT,
            attributes: crate::style::TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        },
    );
    buf.pop_scissor();

    // n0qfaj: a global id that is not stored stays with the caller.
    assert!(buf.get(0, 0).is_some_and(|cell| cell.content.is_empty()));
    assert_eq!(grapheme_pool::managed_refcount(&cleanup_pool, anchor), 2);
    grapheme_pool::decref_global(incoming);
    grapheme_pool::decref_global(anchor);
}

#[test]
fn pool_free_buffer_copy_owns_its_global_references() {
    // No other test interns this cluster, so its count is not shared.
    let text = "🧑‍🚀";
    let mut src = OptimizedBuffer::new(4, 1);
    let mut dst = OptimizedBuffer::new(4, 1);
    let probe = GraphemePool::new();
    src.draw_text(0, 0, text, Style::NONE);
    let id = src
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1, "the source holds the only reference");

    dst.draw_buffer_region(0, 0, &src, 0, 0, 4, 1, true);
    assert_eq!(count(), 2, "the copy owns a reference of its own");
    dst.draw_buffer_region(0, 0, &src, 0, 0, 4, 1, true);
    assert_eq!(count(), 2, "copying the same cell again adds nothing");

    let mut plain = OptimizedBuffer::new(4, 1);
    plain.draw_text(0, 0, "ab", Style::NONE);
    dst.draw_buffer_region(0, 0, &plain, 0, 0, 4, 1, true);
    dst.draw_buffer_region(0, 0, &src, 0, 0, 4, 1, true);

    // The renderer releases its back buffer this way after each frame.
    dst.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
    assert_eq!(
        count(),
        1,
        "clearing the copy gives back only its references"
    );
    assert_eq!(src.cell_text(0, 0, None).as_deref(), Some(text));

    src.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn rewriting_a_global_grapheme_cell_with_a_new_background_keeps_it_alive() {
    // No other test interns this cluster, so its count is not shared.
    let text = "🧑‍🌾";
    let mut buf = OptimizedBuffer::new(4, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let before = grapheme_pool::managed_refcount(&probe, id);

    // An overlay reads the cell, changes only the background and writes
    // it back, as demo_showcase does for modals and toasts.
    for pass in 0..3 {
        let mut cell = *buf.get(0, 0).expect("cell should be in bounds");
        cell.bg = Rgba::BLUE;
        buf.set(0, 0, cell);
        assert!(
            grapheme_pool::managed_refcount(&probe, id) >= before,
            "overlay pass {pass} dropped a reference the buffer never gained"
        );
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "overlay pass {pass} lost the grapheme"
        );
    }

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn copied_global_cell_written_with_set_to_a_clipped_or_out_of_bounds_cell_keeps_its_reference() {
    // A copy read with `get` holds no reference of its own, so a `set`
    // that stores nothing must not give a reference back for it.
    let text = "👨‍🚀";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let copy = *buf.get(0, 0).expect("cell should be in bounds");
    buf.push_scissor(ClipRect::new(0, 0, 2, 1));
    for pass in 0..3 {
        buf.set(4, 0, copy);
        assert_eq!(count(), 1, "clipped write {pass} took away a reference");
    }
    buf.pop_scissor();
    for pass in 0..3 {
        buf.set(100, 0, copy);
        assert_eq!(
            count(),
            1,
            "out-of-bounds write {pass} took away a reference"
        );
    }
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn copied_global_cell_written_with_set_blended_to_a_clipped_cell_keeps_its_reference() {
    // The same as the `set` case, through the blending write.
    let text = "👩‍🔬";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let copy = *buf.get(0, 0).expect("cell should be in bounds");
    buf.push_scissor(ClipRect::new(0, 0, 2, 1));
    for pass in 0..3 {
        buf.set_blended(4, 0, copy);
        assert_eq!(count(), 1, "clipped write {pass} took away a reference");
    }
    buf.pop_scissor();
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn copied_global_cell_written_fully_transparent_keeps_its_reference() {
    // A fully transparent blending write stores nothing, so the target
    // cell stays as it was and the source keeps its reference.
    let text = "🧑‍🍳";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let target_before = *buf.get(4, 0).expect("cell should be in bounds");
    let mut copy = *buf.get(0, 0).expect("cell should be in bounds");
    copy.fg = Rgba::TRANSPARENT;
    copy.bg = Rgba::TRANSPARENT;
    for pass in 0..3 {
        buf.set_blended(4, 0, copy);
        assert_eq!(count(), 1, "transparent write {pass} took away a reference");
    }
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(buf.get(4, 0).copied(), Some(target_before));

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn copied_global_cell_dropped_by_the_blend_keeps_its_reference() {
    // With alpha respected, a cell with an invisible foreground over an
    // opaque background keeps only the background, so its grapheme is
    // not stored and the source keeps its reference.
    let text = "👨‍🎤";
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

    let mut copy = *buf.get(0, 0).expect("cell should be in bounds");
    copy.fg = Rgba::TRANSPARENT;
    copy.bg = Rgba::BLUE;
    for pass in 0..3 {
        buf.set_blended(4, 0, copy);
        assert_eq!(count(), 1, "dropped write {pass} took away a reference");
    }
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn pool_aware_write_of_a_copied_global_cell_to_a_clipped_or_out_of_bounds_cell_keeps_its_reference()
{
    // A copy read with `get` holds no reference of its own, so a
    // pool-aware write that stores nothing must not give one back.
    let text = "👩‍🎓";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let copy = *buf.get(0, 0).expect("cell should be in bounds");
    buf.push_scissor(ClipRect::new(0, 0, 2, 1));
    for pass in 0..3 {
        buf.set_with_pool(&mut GraphemePool::new(), 4, 0, copy);
        assert_eq!(count(), 1, "clipped write {pass} took away a reference");
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "clipped write {pass} lost the source grapheme"
        );
    }
    buf.pop_scissor();
    for pass in 0..3 {
        buf.set_with_pool(&mut GraphemePool::new(), 100, 0, copy);
        assert_eq!(
            count(),
            1,
            "out-of-bounds write {pass} took away a reference"
        );
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "out-of-bounds write {pass} lost the source grapheme"
        );
    }
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn pool_aware_write_of_a_copied_global_cell_back_over_itself_keeps_its_reference() {
    // Writing the same content back stores nothing new, so the one
    // reference the cell already holds must stay.
    let text = "👨‍🌾";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let copy = *buf.get(0, 0).expect("cell should be in bounds");
    for pass in 0..3 {
        buf.set_with_pool(&mut GraphemePool::new(), 0, 0, copy);
        assert_eq!(count(), 1, "rewrite {pass} took away a reference");
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "rewrite {pass} lost the grapheme"
        );
    }
    assert_eq!(
        buf.get(0, 0).and_then(|cell| cell.content.grapheme_id()),
        Some(id)
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn pool_aware_write_of_a_copied_global_cell_blended_into_a_clipped_cell_keeps_its_reference() {
    let text = "🧑‍🎤";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let copy = *buf.get(0, 0).expect("cell should be in bounds");
    buf.push_scissor(ClipRect::new(0, 0, 2, 1));
    for pass in 0..3 {
        buf.set_blended_with_pool(&mut GraphemePool::new(), 4, 0, copy);
        assert_eq!(count(), 1, "clipped write {pass} took away a reference");
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "clipped write {pass} lost the source grapheme"
        );
    }
    buf.pop_scissor();
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn pool_aware_write_of_a_fully_transparent_copied_global_cell_keeps_its_reference() {
    // A fully transparent write stores nothing, so the target cell stays
    // as it was and the source keeps its reference.
    let text = "👩‍🔧";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let target_before = *buf.get(4, 0).expect("cell should be in bounds");
    let mut copy = *buf.get(0, 0).expect("cell should be in bounds");
    copy.fg = Rgba::TRANSPARENT;
    copy.bg = Rgba::TRANSPARENT;
    for pass in 0..3 {
        buf.set_blended_with_pool(&mut GraphemePool::new(), 4, 0, copy);
        assert_eq!(count(), 1, "transparent write {pass} took away a reference");
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "transparent write {pass} lost the source grapheme"
        );
    }
    assert_eq!(buf.get(4, 0).copied(), Some(target_before));

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn pool_aware_write_of_a_copied_global_cell_dropped_by_the_blend_keeps_its_reference() {
    // With alpha respected, an invisible foreground over an opaque
    // background keeps only the background, so the grapheme is not
    // stored and the source keeps its reference.
    let text = "👨‍🍳";
    let mut buf = OptimizedBuffer::new(8, 1);
    buf.set_respect_alpha(true);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    assert!(id.is_global());
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let mut copy = *buf.get(0, 0).expect("cell should be in bounds");
    copy.fg = Rgba::TRANSPARENT;
    copy.bg = Rgba::BLUE;
    for pass in 0..3 {
        buf.set_blended_with_pool(&mut GraphemePool::new(), 4, 0, copy);
        assert_eq!(count(), 1, "dropped write {pass} took away a reference");
        assert_eq!(
            buf.cell_text(0, 0, None).as_deref(),
            Some(text),
            "dropped write {pass} lost the source grapheme"
        );
    }
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn pool_aware_write_of_a_caller_pool_grapheme_to_a_clipped_cell_releases_it() {
    // A caller-pool id hands its reference to the buffer, so a write
    // that stores nothing gives it back to that pool.
    let text = "🧑‍💻";
    let mut buf = OptimizedBuffer::new(8, 1);
    let mut pool = GraphemePool::new();
    let id = pool.intern(text);
    assert!(!id.is_global());
    assert_eq!(pool.refcount(id), 1);
    assert_eq!(pool.active_count(), 1);

    buf.push_scissor(ClipRect::new(0, 0, 2, 1));
    buf.set_with_pool(
        &mut pool,
        4,
        0,
        Cell {
            content: CellContent::Grapheme(id),
            fg: Rgba::WHITE,
            bg: Rgba::BLACK,
            attributes: crate::style::TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        },
    );
    buf.pop_scissor();

    assert_eq!(pool.refcount(id), 0);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn drawing_a_grapheme_into_a_clipped_cell_adds_no_reference() {
    // A clipped draw stores nothing, so it must leave the count alone.
    let text = "👩‍🏭";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    buf.push_scissor(ClipRect::new(0, 0, 2, 1));
    for pass in 0..3 {
        buf.draw_text(4, 0, text, Style::NONE);
        assert_eq!(count(), 1, "clipped draw {pass} leaked a reference");
    }
    buf.pop_scissor();
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}

#[test]
fn drawing_a_grapheme_fully_transparent_adds_no_reference() {
    // A fully transparent draw stores nothing, so it must leave the
    // count alone.
    let text = "🧑‍🎨";
    let mut buf = OptimizedBuffer::new(8, 1);
    let probe = GraphemePool::new();
    buf.draw_text(0, 0, text, Style::NONE);
    let id = buf
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("ZWJ sequence should be pooled");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let invisible = Style::builder()
        .fg(Rgba::TRANSPARENT)
        .bg(Rgba::TRANSPARENT)
        .build();
    for pass in 0..3 {
        buf.draw_text(4, 0, text, invisible);
        assert_eq!(count(), 1, "transparent draw {pass} leaked a reference");
    }
    assert_eq!(buf.cell_text(0, 0, None).as_deref(), Some(text));
    assert_eq!(
        buf.get(4, 0).and_then(|cell| cell.content.grapheme_id()),
        None
    );

    buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
}
