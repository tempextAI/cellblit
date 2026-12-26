use super::super::{BlendMode, CellLayer, SurfaceStack};
use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::cell::{Cell, CellContent};
use crate::color::Rgba;
use crate::grapheme_pool::{self, GraphemePool};
use crate::style::{Style, TextAttributes};
use crate::unicode::{WidthMethod, WidthProfile};

#[test]
fn colour_intent_surface_composition_tracks_opacity_and_blend_modes() {
    use crate::cell::{Ansi16Color, CellColorIntent};
    let dst = Cell {
        fg_intent: CellColorIntent::Indexed(46),
        bg_intent: CellColorIntent::Default,
        ..Cell::new('D', Style::fg(Rgba::GREEN).with_bg(Rgba::BLACK))
    };
    let src = Cell {
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Indexed(21),
        ..Cell::new('S', Style::fg(Rgba::RED).with_bg(Rgba::BLUE))
    };
    for mode in [
        BlendMode::Normal,
        BlendMode::Alpha,
        BlendMode::Add,
        BlendMode::Multiply,
    ] {
        let mut base = CellLayer::new(1, 1);
        base.set_cell(0, 0, dst);
        let mut overlay = CellLayer::new(1, 1).with_blend_mode(mode);
        overlay.set_cell(0, 0, src);
        let mut stack = SurfaceStack::new(base);
        stack.push_overlay_layer(overlay);
        let result = stack.composite()[0];
        if matches!(mode, BlendMode::Normal | BlendMode::Alpha) {
            assert!(result.bits_eq(&src));
        } else {
            assert_eq!(
                (result.fg_intent, result.bg_intent),
                (CellColorIntent::Rgba, CellColorIntent::Rgba)
            );
        }
    }
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, dst);
    let mut overlay = CellLayer::new(1, 1)
        .with_blend_mode(BlendMode::Alpha)
        .with_opacity(0.5);
    overlay.set_cell(0, 0, src);
    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);
    let result = stack.composite()[0];
    assert!(
        result
            .fg
            .bits_eq(src.fg.multiply_alpha(0.5).blend_over(dst.fg))
    );
    assert_eq!(
        (result.fg_intent, result.bg_intent),
        (CellColorIntent::Rgba, CellColorIntent::Rgba)
    );
}

/// The pre-optimization `composite_to_buffer` algorithm: clear the
/// target, build the full composited frame with [`SurfaceStack::composite`],
/// then scatter it into the target one cell at a time through
/// `OptimizedBuffer::set`. Kept here as the equivalence oracle for the
/// row-based rewrite.
fn old_composite_to_buffer(stack: &SurfaceStack, target: &mut OptimizedBuffer) {
    target.clear(Rgba::TRANSPARENT);

    let cells = stack.composite();
    let (width, _height) = stack.dimensions();
    for (i, cell) in cells.into_iter().enumerate() {
        let x = (i % usize::from(width)) as u32;
        let y = (i / usize::from(width)) as u32;
        target.set(x, y, cell);
    }
}

/// Intern a grapheme into a pool the calling test owns, rather than the
/// process-global default pool.
///
/// This matters for correctness of the tests, not just for tidiness. A
/// cell write that cannot be stored — clipped away by a scissor, or off
/// the end of a smaller target — releases the reference the incoming
/// cell carried. For a global id that release decrefs the shared pool
/// immediately, and these tests hand out more references than they
/// acquire, so the shared slot would reach zero, be freed, and be handed
/// to whatever another test in this process interned next. For a
/// non-global id the release is queued on the target buffer's orphan
/// list instead, so nothing outside this test can see it and the
/// refcounts asserted below move only when the test moves them.
fn intern_local(pool: &mut GraphemePool, grapheme: &str) -> crate::cell::GraphemeId {
    pool.intern(grapheme)
}

/// Build a stack with a base layer (including one pooled multi-codepoint
/// grapheme cell), a diorama layer, and two overlay layers — one of them
/// scissored — matching the scenario the task asked the equivalence test
/// to cover.
fn layered_stack_with_pooled_grapheme(grapheme_id: crate::cell::GraphemeId) -> SurfaceStack {
    let mut base = CellLayer::new(5, 3);
    for y in 0..3u16 {
        for x in 0..5u16 {
            let ch = if (x + y) % 2 == 0 { '.' } else { '#' };
            base.set_cell(x, y, Cell::new(ch, Style::fg(Rgba::WHITE)));
        }
    }
    base.set_cell(
        0,
        0,
        Cell {
            content: CellContent::Grapheme(grapheme_id),
            fg: Rgba::WHITE,
            bg: Rgba::TRANSPARENT,
            attributes: TextAttributes::default(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        },
    );

    let mut diorama = CellLayer::new(5, 3).with_blend_mode(BlendMode::Alpha);
    diorama.set_cell(1, 1, Cell::new('D', Style::fg(Rgba::GREEN.with_alpha(0.6))));

    let mut overlay_normal = CellLayer::new(5, 3)
        .with_blend_mode(BlendMode::Normal)
        .with_opacity(0.7);
    for x in 0..5u16 {
        overlay_normal.set_cell(x, 2, Cell::new('O', Style::fg(Rgba::BLUE)));
    }

    let mut overlay_scissored = CellLayer::new(5, 3)
        .with_blend_mode(BlendMode::Add)
        .with_scissor(Some(super::super::super::layer::ScissorRect::new(
            2, 0, 2, 2,
        )));
    for y in 0..3u16 {
        for x in 0..5u16 {
            overlay_scissored.set_cell(x, y, Cell::new('S', Style::fg(Rgba::RED.with_alpha(0.4))));
        }
    }

    let mut stack = SurfaceStack::new(base);
    stack.set_diorama_layer(diorama);
    stack.push_overlay_layer(overlay_normal);
    stack.push_overlay_layer(overlay_scissored);
    stack
}

#[test]
fn composite_to_buffer_keeps_default_pool_grapheme_alive_across_frames() {
    // A cluster no other test draws, so parallel tests do not share
    // its slot in the default pool.
    let grapheme = "\u{1F469}\u{200D}\u{1F692}";
    let empty_pool = GraphemePool::new();

    for with_overlay in [false, true] {
        // `draw_text` without a pool interns into the default pool and
        // acquires one reference. The source buffer is never used again
        // and releases nothing on drop, so that reference is the layer's.
        let mut source = OptimizedBuffer::new(4, 1);
        source.draw_text(0, 0, grapheme, Style::default());
        let id = source
            .get(0, 0)
            .and_then(|cell| cell.content.grapheme_id())
            .expect("draw_text should store a pooled grapheme");
        assert!(
            id.is_global(),
            "draw_text without a pool uses the default pool"
        );

        let mut base = CellLayer::new(4, 1);
        for x in 0..4u16 {
            base.set_cell(x, 0, *source.get(u32::from(x), 0).unwrap());
        }
        let mut stack = SurfaceStack::new(base);
        if with_overlay {
            stack.push_overlay_layer(CellLayer::new(4, 1));
        }

        let refcount_before = grapheme_pool::managed_refcount(&empty_pool, id);
        assert!(refcount_before >= 1, "the layer cell holds one reference");

        // The layer cell and the target cell both hold the id.
        let expected = refcount_before + 1;
        let mut target = OptimizedBuffer::new(4, 1);
        for frame in 1..=2 {
            stack.composite_to_buffer(&mut target);
            let refcount = grapheme_pool::managed_refcount(&empty_pool, id);
            assert!(
                refcount >= expected,
                "frame {frame} (overlay: {with_overlay}): refcount {refcount} does not cover \
                     the layer cell and the target cell (expected at least {expected})"
            );
            assert_eq!(
                target.cell_text(0, 0, None).as_deref(),
                Some(grapheme),
                "frame {frame} (overlay: {with_overlay}): target lost the grapheme text"
            );
        }
    }
}

#[test]
fn composite_to_clipped_or_smaller_target_leaves_no_grapheme_reference() {
    // Man factory worker. No other test uses this cluster, so its count
    // in the shared default pool belongs to this test alone.
    let cluster = "\u{1F468}\u{200D}\u{1F3ED}";
    let probe = GraphemePool::new();
    let mut source = OptimizedBuffer::new(4, 2);
    source.draw_text(0, 0, "ab", Style::default());
    source.draw_text(0, 1, cluster, Style::default());
    let id = source
        .get(0, 1)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("draw_text should pool the cluster");
    let count = || grapheme_pool::managed_refcount(&probe, id);
    // The source keeps its one reference; it stands for the layer cell
    // copied from it below.
    assert_eq!(count(), 1);

    let mut base = CellLayer::new(4, 2);
    for y in 0..2u16 {
        for x in 0..4u16 {
            base.set_cell(x, y, *source.get(u32::from(x), u32::from(y)).unwrap());
        }
    }
    let stack = SurfaceStack::new(base);

    // Before the row is written, a visible target cell gets one
    // reference and keeps it, which gives 2. A clipped or out-of-bounds
    // target cell gets no reference, and the write neither stores it nor
    // releases one, so the count stays at the layer's 1.
    let mut clipped = OptimizedBuffer::new(4, 2);
    clipped.push_scissor(ClipRect::new(0, 0, 4, 1));
    for frame in 1..=3 {
        stack.composite_to_buffer(&mut clipped);
        assert_eq!(count(), 1, "clipped frame {frame} left a reference behind");
        assert_eq!(clipped.get(0, 0).unwrap().content, CellContent::Char('a'));
        assert_eq!(clipped.get(1, 0).unwrap().content, CellContent::Char('b'));
        assert_eq!(clipped.get(0, 1).unwrap().content.grapheme_id(), None);
    }

    // One row tall: the cluster's row falls below the target.
    let mut smaller = OptimizedBuffer::new(4, 1);
    for frame in 1..=3 {
        stack.composite_to_buffer(&mut smaller);
        assert_eq!(count(), 1, "smaller frame {frame} left a reference behind");
        assert_eq!(smaller.get(0, 0).unwrap().content, CellContent::Char('a'));
        assert_eq!(smaller.get(1, 0).unwrap().content, CellContent::Char('b'));
    }

    // Control: a full-size target with no scissor stores the same id and
    // keeps the second reference.
    let mut visible = OptimizedBuffer::new(4, 2);
    stack.composite_to_buffer(&mut visible);
    assert_eq!(visible.get(0, 1).unwrap().content.grapheme_id(), Some(id));
    assert_eq!(count(), 2);

    for buf in [&mut source, &mut clipped, &mut smaller, &mut visible] {
        buf.clear_with_pool(&mut GraphemePool::new(), Rgba::BLACK);
    }
}

/// Opacity below 1.0 on the target is the branch where the store path
/// blends the incoming cell instead of copying it. The row path reads
/// the opacity once per row rather than once per cell, so a skipped or
/// stale read shows up as a divergence from the old per-cell scatter.
#[test]
fn composite_to_buffer_honours_target_opacity() {
    let mut pool = GraphemePool::new();
    let grapheme_id = intern_local(&mut pool, "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}");
    let stack = layered_stack_with_pooled_grapheme(grapheme_id);
    let (width, height) = stack.dimensions();
    let (width, height) = (u32::from(width), u32::from(height));

    let mut old_target = OptimizedBuffer::new(width, height);
    let mut new_target = OptimizedBuffer::new(width, height);
    old_target.push_opacity(0.5);
    new_target.push_opacity(0.5);

    old_composite_to_buffer(&stack, &mut old_target);
    stack.composite_to_buffer(&mut new_target);

    assert_eq!(
        new_target.cells(),
        old_target.cells(),
        "composite_to_buffer diverged from the old per-cell scatter with opacity 0.5 pushed \
             on the target"
    );

    // Guard the guard: if the pushed opacity were ignored by both paths
    // the comparison above would pass on identical wrong output.
    let mut opaque_target = OptimizedBuffer::new(width, height);
    stack.composite_to_buffer(&mut opaque_target);
    assert_ne!(
        new_target.cells(),
        opaque_target.cells(),
        "opacity 0.5 must actually change the written cells, or this test proves nothing"
    );
}

/// A scissor rect on the target that does not contain the whole row is
/// the case `composite_row` cannot take its fast path for: it falls back
/// to `set` per cell. Both a partially overlapping clip and a fully
/// disjoint one must land exactly where the old scatter landed. A fresh
/// `OptimizedBuffer` is already filled with `Cell::clear(TRANSPARENT)`,
/// so the old algorithm's leading `clear` is a no-op here and the two
/// paths are comparable cell for cell.
#[test]
fn composite_to_buffer_honours_target_scissor() {
    let mut pool = GraphemePool::new();
    let grapheme_id = intern_local(&mut pool, "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}");
    let stack = layered_stack_with_pooled_grapheme(grapheme_id);
    let (width, height) = stack.dimensions();
    let (width, height) = (u32::from(width), u32::from(height));

    for (label, clip) in [
        ("partial", ClipRect::new(1, 1, 3, 1)),
        ("disjoint", ClipRect::new(40, 40, 4, 4)),
    ] {
        let mut old_target = OptimizedBuffer::new(width, height);
        let mut new_target = OptimizedBuffer::new(width, height);
        old_target.push_scissor(clip);
        new_target.push_scissor(clip);

        old_composite_to_buffer(&stack, &mut old_target);
        stack.composite_to_buffer(&mut new_target);

        assert_eq!(
            new_target.cells(),
            old_target.cells(),
            "composite_to_buffer diverged from the old per-cell scatter under a {label} \
                 scissor rect"
        );
    }

    // The disjoint clip must write nothing at all, and the partial clip
    // must write something — otherwise the comparison above is between
    // two empty buffers and proves nothing.
    let mut disjoint_target = OptimizedBuffer::new(width, height);
    disjoint_target.push_scissor(ClipRect::new(40, 40, 4, 4));
    stack.composite_to_buffer(&mut disjoint_target);
    assert_eq!(
        disjoint_target.cells(),
        OptimizedBuffer::new(width, height).cells(),
        "a scissor rect disjoint from the target must leave every cell untouched"
    );

    let mut partial_target = OptimizedBuffer::new(width, height);
    partial_target.push_scissor(ClipRect::new(1, 1, 3, 1));
    stack.composite_to_buffer(&mut partial_target);
    assert_ne!(
        partial_target.cells(),
        OptimizedBuffer::new(width, height).cells(),
        "a scissor rect overlapping the target must still write the cells inside it"
    );
}

/// The restricted clear has to be complete: on a target larger than the
/// stack in both axes, every cell to the right of the stack's width and
/// every cell below its height must come back blank after a frame that
/// previously wrote them — including the bottom-right corner, which is
/// outside the stack on both axes and is only covered if the two cleared
/// strips between them reach it.
///
/// Pooled content out there must be released too, not merely
/// overwritten: `clear_rect_orphaning` exists because `clear` would drop
/// the reference with no bookkeeping at all.
#[test]
fn composite_to_buffer_clears_every_cell_outside_the_stack_footprint() {
    let mut pool = GraphemePool::new();
    let outside_id = intern_local(&mut pool, "\u{1F9EC}\u{200D}\u{1F9EC}");

    let mut base = CellLayer::new(2, 2);
    for y in 0..2u16 {
        for x in 0..2u16 {
            base.set_cell(x, y, Cell::new('A', Style::fg(Rgba::WHITE)));
        }
    }
    let stack = SurfaceStack::new(base);

    // 4x3 target against a 2x2 stack: a right strip (x in 2..4, y in
    // 0..2), a bottom strip (y = 2, x in 0..4), and the corner where
    // they meet.
    let mut target = OptimizedBuffer::new(4, 3);
    let stale = Cell::new('Z', Style::fg(Rgba::RED));
    for y in 0..3u32 {
        for x in 0..4u32 {
            target.set(x, y, stale);
        }
    }
    // One pooled cell in the right strip, so the release is observable.
    target.set(
        3,
        0,
        Cell {
            content: CellContent::Grapheme(outside_id),
            fg: Rgba::WHITE,
            bg: Rgba::TRANSPARENT,
            attributes: TextAttributes::default(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        },
    );

    let before = pool.refcount(outside_id);
    assert_eq!(
        before, 1,
        "interning acquires exactly one reference, which the write above handed to the target"
    );

    stack.composite_to_buffer(&mut target);

    let blank = Cell::clear(Rgba::TRANSPARENT);
    for &(x, y) in &[
        (2, 0),
        (3, 0),
        (2, 1),
        (3, 1),
        (0, 2),
        (1, 2),
        (2, 2),
        (3, 2),
    ] {
        assert_eq!(
            target.get(x, y),
            Some(&blank),
            "cell ({x}, {y}) is outside the 2x2 stack footprint and must be blanked"
        );
    }
    for &(x, y) in &[(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert_eq!(
            target.get(x, y).and_then(|cell| cell.content.as_char()),
            Some('A'),
            "cell ({x}, {y}) is inside the stack footprint and must carry the stack's content"
        );
    }

    target.drain_orphaned_graphemes(&mut pool);
    assert_eq!(
        pool.refcount(outside_id),
        before - 1,
        "blanking the region outside the stack must release the pooled grapheme it \
             displaced, not drop the reference"
    );
}

/// With a width profile active, the store path freezes a plain `Char`
/// cell into a pooled grapheme carrying that profile's width. The row
/// path reads "is a profile active" once per row instead of once per
/// cell, so it has to reach the same result as the old per-cell scatter.
#[test]
fn composite_to_buffer_matches_old_scatter_under_an_active_width_profile() {
    let profile = WidthProfile::new(WidthMethod::WcWidth);

    let mut base = CellLayer::new(4, 2);
    base.set_cell(0, 0, Cell::new('\u{65E5}', Style::fg(Rgba::WHITE)));
    base.set_cell(2, 0, Cell::new('\u{672C}', Style::fg(Rgba::WHITE)));
    base.set_cell(0, 1, Cell::new('A', Style::fg(Rgba::WHITE)));
    let mut overlay = CellLayer::new(4, 2).with_blend_mode(BlendMode::Normal);
    overlay.set_cell(2, 1, Cell::new('\u{4E2D}', Style::fg(Rgba::GREEN)));
    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let (old_cells, new_cells) = crate::unicode::with_width_profile(&profile, || {
        let mut old_target = OptimizedBuffer::new(4, 2);
        let mut new_target = OptimizedBuffer::new(4, 2);
        old_composite_to_buffer(&stack, &mut old_target);
        stack.composite_to_buffer(&mut new_target);
        (old_target.cells().to_vec(), new_target.cells().to_vec())
    });

    assert_eq!(
        new_cells, old_cells,
        "composite_to_buffer diverged from the old per-cell scatter with a width profile \
             active"
    );
    assert!(
        matches!(new_cells[0].content, CellContent::Grapheme(_)),
        "the active profile must have frozen the wide character into a pooled grapheme, or \
             this test never entered the branch it exists for"
    );
}

#[test]
fn composite_base_only_returns_base_cells() {
    let mut base = CellLayer::new(2, 1);
    base.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));
    base.set_cell(1, 0, Cell::new('B', Style::fg(Rgba::WHITE)));

    let stack = SurfaceStack::new(base);
    let out = stack.composite();

    assert_eq!(out[0].content.as_char(), Some('A'));
    assert_eq!(out[1].content.as_char(), Some('B'));
}

#[test]
fn composite_alpha_overlay_replaces_non_empty_content() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(1, 1);
    overlay.set_cell(0, 0, Cell::new('B', Style::fg(Rgba::RED.with_alpha(0.5))));

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('B'));
}

#[test]
fn composite_to_larger_buffer_clears_stale_cells_outside_stack() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));
    let stack = SurfaceStack::new(base);

    let mut target = OptimizedBuffer::new(3, 2);
    target.set(2, 1, Cell::new('Z', Style::fg(Rgba::RED)));

    stack.composite_to_buffer(&mut target);

    assert_eq!(
        target.get(0, 0).and_then(|cell| cell.content.as_char()),
        Some('A')
    );
    assert!(target.get(2, 1).is_some_and(|cell| cell.content.is_empty()));
}

#[test]
fn composite_to_smaller_buffer_writes_overlapping_region() {
    let mut base = CellLayer::new(2, 1);
    base.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));
    base.set_cell(1, 0, Cell::new('B', Style::fg(Rgba::WHITE)));
    let stack = SurfaceStack::new(base);

    let mut target = OptimizedBuffer::new(1, 1);
    stack.composite_to_buffer(&mut target);

    assert_eq!(
        target.get(0, 0).and_then(|cell| cell.content.as_char()),
        Some('A')
    );
}

#[test]
fn composite_scissor_clips_overlay_cells() {
    let mut base = CellLayer::new(2, 1);
    base.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));
    base.set_cell(1, 0, Cell::new('B', Style::fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(2, 1).with_scissor(Some(
        super::super::super::layer::ScissorRect::new(1, 0, 1, 1),
    ));
    overlay.set_cell(0, 0, Cell::new('X', Style::fg(Rgba::GREEN)));
    overlay.set_cell(1, 0, Cell::new('Y', Style::fg(Rgba::GREEN)));

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('A'));
    assert_eq!(out[1].content.as_char(), Some('Y'));
}

#[test]
fn composite_add_mode_brightens_destination() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(
        0,
        0,
        Cell::new('A', Style::fg(Rgba::from_rgb_u8(10, 10, 10))),
    );

    let mut overlay = CellLayer::new(1, 1)
        .with_blend_mode(BlendMode::Add)
        .with_opacity(1.0);
    overlay.set_cell(
        0,
        0,
        Cell::new('A', Style::fg(Rgba::from_rgb_u8(30, 30, 30))),
    );

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert!(out[0].fg.r > 10.0 / 255.0);
}

#[test]
fn composite_normal_mode_replaces_non_empty_content_and_attributes() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::bold().with_fg(Rgba::WHITE)));

    let source_fg = Rgba::RED.with_alpha(0.8);
    let mut overlay = CellLayer::new(1, 1)
        .with_blend_mode(BlendMode::Normal)
        .with_opacity(0.5);
    overlay.set_cell(0, 0, Cell::new('B', Style::italic().with_fg(source_fg)));

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('B'));
    assert_eq!(out[0].attributes, Style::italic().attributes);
    assert!(out[0].fg.bits_eq(source_fg.multiply_alpha(0.5)));
}

#[test]
fn composite_normal_mode_preserves_destination_content_for_empty_source() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::bold().with_fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(1, 1).with_blend_mode(BlendMode::Normal);
    let mut src = Cell::transparent();
    src.fg = Rgba::BLUE.with_alpha(0.5);
    src.attributes = Style::underline().attributes;
    overlay.set_cell(0, 0, src);

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('A'));
    assert_eq!(out[0].attributes, Style::bold().attributes);
    // The glyph that shows through is tinted by the overlay's BG, as
    // upstream `blendCells` does; a fully transparent BG leaves it as is.
    assert!(out[0].fg.bits_eq(Rgba::WHITE));
}

#[test]
fn composite_alpha_mode_preserves_destination_content_for_empty_source() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::bold().with_fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(1, 1).with_blend_mode(BlendMode::Alpha);
    let mut src = Cell::transparent();
    src.fg = Rgba::GREEN.with_alpha(0.5);
    src.attributes = Style::underline().attributes;
    overlay.set_cell(0, 0, src);

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('A'));
    assert_eq!(out[0].attributes, Style::bold().attributes);
    // The glyph that shows through is tinted by the overlay's BG, as
    // upstream `blendCells` does; a fully transparent BG leaves it as is.
    assert!(out[0].fg.bits_eq(Rgba::WHITE));
}

#[test]
fn composite_add_mode_preserves_destination_content_for_empty_source() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::bold().with_fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(1, 1).with_blend_mode(BlendMode::Add);
    let mut src = Cell::transparent();
    src.fg = Rgba::from_rgb_u8(20, 20, 20).with_alpha(1.0);
    src.attributes = Style::underline().attributes;
    overlay.set_cell(0, 0, src);

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('A'));
    assert_eq!(out[0].attributes, Style::bold().attributes);
}

#[test]
fn composite_multiply_mode_uses_source_content_when_present() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::bold().with_fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(1, 1).with_blend_mode(BlendMode::Multiply);
    overlay.set_cell(0, 0, Cell::new('M', Style::italic().with_fg(Rgba::RED)));

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('M'));
    assert_eq!(out[0].attributes, Style::italic().attributes);
}

#[test]
fn composite_empty_scissor_rect_hides_overlay_layer() {
    let mut base = CellLayer::new(1, 1);
    base.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));

    let mut overlay = CellLayer::new(1, 1).with_scissor(Some(
        super::super::super::layer::ScissorRect::new(0, 0, 0, 1),
    ));
    overlay.set_cell(0, 0, Cell::new('X', Style::fg(Rgba::RED)));

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    let out = stack.composite();
    assert_eq!(out[0].content.as_char(), Some('A'));
}
