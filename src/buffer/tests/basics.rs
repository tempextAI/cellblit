use super::super::{Cell, CellContent, ClipRect, GraphemeId, GraphemePool, OptimizedBuffer, Rgba};
use crate::style::Style;

// =========================================================================
// Buffer Creation & Sizing
// =========================================================================

#[test]
fn test_buffer_creation() {
    let buf = OptimizedBuffer::new(80, 24);
    assert_eq!(buf.width(), 80);
    assert_eq!(buf.height(), 24);
}

#[test]
fn test_buffer_create_dimensions() {
    let buf = OptimizedBuffer::new(120, 40);
    assert_eq!(buf.size(), (120, 40));
    assert_eq!(buf.cells().len(), 120 * 40);
}

#[test]
fn test_buffer_pathological_dimensions_do_not_over_allocate() {
    // Allocation guard: garbage from a bad size query can produce absurd
    // w*h products (e.g. u32::MAX/2 * 2 -> ~4.3B cells -> ~200 GiB for Cell).
    // The backing Vec must stay within budget, cells.len() must equal
    // width*height (direct-index invariant), and normal sizes must be untouched.
    for (w, h) in [
        (u32::MAX / 2, 2),
        (2, u32::MAX / 2),
        (u32::MAX, u32::MAX),
        (u32::MAX, 1),
        (0, 0),
    ] {
        let buf = OptimizedBuffer::new(w, h);
        let (cw, ch) = buf.size();
        assert!(cw >= 1 && ch >= 1, "dims bounded to >= 1 for {w}x{h}");
        assert!(
            (cw as usize).saturating_mul(ch as usize) <= OptimizedBuffer::MAX_CELLS,
            "backing {cw}x{ch} exceeds MAX_CELLS for input {w}x{h}"
        );
        assert_eq!(buf.cells().len(), cw as usize * ch as usize);
        let mut buf = buf;
        buf.fill_rect(0, 0, cw, ch, Rgba::RED);
    }

    let normal = OptimizedBuffer::new(80, 24);
    assert_eq!(normal.size(), (80, 24));
    assert_eq!(normal.cells().len(), 80 * 24);
}

#[test]
fn test_buffer_resize_larger() {
    let mut buf = OptimizedBuffer::new(10, 10);
    buf.set(5, 5, Cell::new('X', Style::NONE));

    // Resize larger
    buf.resize(20, 20);

    assert_eq!(buf.width(), 20);
    assert_eq!(buf.height(), 20);
    // Contents are cleared on resize
    let cell = buf.get(5, 5).unwrap();
    assert!(cell.content.is_empty());
}

#[test]
fn test_buffer_resize_smaller() {
    let mut buf = OptimizedBuffer::new(20, 20);
    buf.set(15, 15, Cell::new('X', Style::NONE));

    // Resize smaller
    buf.resize(10, 10);

    assert_eq!(buf.width(), 10);
    assert_eq!(buf.height(), 10);
    // Cell at (15, 15) is now out of bounds
    assert!(buf.get(15, 15).is_none());
}

/// R1 (cwsr0l): `resize` clears every cell and the scissor stack, at the
/// same size and after a shrink and a grow.
#[test]
fn resize_clears_every_cell_at_any_size() {
    let cleared = |cell: &Cell| {
        cell.content == crate::cell::CellContent::Empty && cell.bg == Rgba::TRANSPARENT
    };
    let mut buf = OptimizedBuffer::new(4, 3);
    buf.set(0, 0, Cell::new('X', Style::NONE));
    buf.set(3, 2, Cell::new('X', Style::NONE));
    buf.push_scissor(ClipRect::new(0, 0, 1, 1));

    buf.resize(4, 3);
    buf.set(3, 2, Cell::new('Y', Style::NONE));

    assert_eq!((buf.width(), buf.height()), (4, 3));
    assert!(buf.get(0, 0).is_some_and(cleared));
    assert!(
        buf.get(3, 2)
            .is_some_and(|cell| cell.content == crate::cell::CellContent::Char('Y'))
    );

    buf.set(0, 0, Cell::new('X', Style::NONE));
    buf.resize(2, 2);
    buf.resize(4, 3);

    assert_eq!((buf.width(), buf.height()), (4, 3));
    assert!((0..3).all(|y| (0..4).all(|x| buf.get(x, y).is_some_and(cleared))));
}

#[test]
fn test_buffer_clear() {
    let mut buf = OptimizedBuffer::new(10, 10);
    buf.clear(Rgba::BLUE);

    let cells = buf.cells();
    assert_eq!(cells.len(), 100);
    for cell in cells {
        assert_eq!(cell.bg, Rgba::BLUE);
    }
}

#[test]
fn test_buffer_with_id() {
    let buf = OptimizedBuffer::new(10, 10).with_id("main");
    assert_eq!(buf.id(), "main");
}

#[test]
fn test_buffer_byte_size() {
    let buf = OptimizedBuffer::new(10, 10);
    let expected = 100 * std::mem::size_of::<Cell>();
    assert_eq!(buf.byte_size(), expected);
}

// =========================================================================
// Cell Access
// =========================================================================

type BasicsTestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_buffer_get_set() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);
    let cell = Cell::new('X', Style::fg(Rgba::RED));
    buf.set(5, 5, cell);

    let retrieved = buf.get(5, 5).ok_or("missing cell (5, 5)")?;
    assert_eq!(retrieved.fg, Rgba::RED);
    assert_eq!(retrieved.content, CellContent::Char('X'));
    assert!(
        buf.get(0, 0)
            .ok_or("missing cell (0, 0)")?
            .content
            .is_empty()
    );
    Ok(())
}

#[test]
fn test_buffer_get_set_cell() {
    let mut buf = OptimizedBuffer::new(10, 10);

    // Set various cells
    buf.set(0, 0, Cell::new('A', Style::NONE));
    buf.set(9, 9, Cell::new('Z', Style::NONE));
    buf.set(5, 5, Cell::new('M', Style::NONE));

    // Verify
    assert!(matches!(
        buf.get(0, 0).unwrap().content,
        CellContent::Char('A')
    ));
    assert!(matches!(
        buf.get(9, 9).unwrap().content,
        CellContent::Char('Z')
    ));
    assert!(matches!(
        buf.get(5, 5).unwrap().content,
        CellContent::Char('M')
    ));
}

#[test]
fn test_buffer_bounds() {
    let buf = OptimizedBuffer::new(10, 10);
    assert!(buf.get(0, 0).is_some());
    assert!(buf.get(9, 9).is_some());
    assert!(buf.get(10, 10).is_none());
}

#[test]
fn test_buffer_bounds_check() {
    let mut buf = OptimizedBuffer::new(10, 10);

    // Out-of-bounds set should be silently ignored
    buf.set(100, 100, Cell::new('X', Style::NONE));

    // Out-of-bounds get returns None
    assert!(buf.get(100, 100).is_none());
    assert!(buf.get(10, 0).is_none());
    assert!(buf.get(0, 10).is_none());
}

#[test]
fn test_cell_index_overflow_protection() {
    // Test that cell_index() uses checked arithmetic to prevent overflow
    let buf = OptimizedBuffer::new(100, 100);

    // Normal coordinates work
    assert!(buf.get(50, 50).is_some());
    assert!(buf.get(0, 0).is_some());
    assert!(buf.get(99, 99).is_some());

    // Out of bounds returns None
    assert!(buf.get(100, 0).is_none());
    assert!(buf.get(0, 100).is_none());

    // Very large coordinates that would overflow u32 multiplication
    // should return None instead of wrapping around
    assert!(buf.get(u32::MAX, 0).is_none());
    assert!(buf.get(0, u32::MAX).is_none());
    assert!(buf.get(u32::MAX, u32::MAX).is_none());

    // Large y values are rejected by bounds check before arithmetic
    // This tests that even values close to u32::MAX are handled safely
    let large_y = u32::MAX - 1;
    assert!(buf.get(0, large_y).is_none());
}

#[test]
fn test_buffer_get_mut() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);

    if let Some(cell) = buf.get_mut(5, 5) {
        cell.fg = Rgba::GREEN;
    }

    assert_eq!(buf.get(5, 5).ok_or("missing (5, 5)")?.fg, Rgba::GREEN);
    assert_ne!(buf.get(0, 0).ok_or("missing (0, 0)")?.fg, Rgba::GREEN);
    assert!(buf.get_mut(10, 10).is_none());
    Ok(())
}

#[test]
fn test_buffer_fill_rect() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(20, 20);
    buf.fill_rect(5, 5, 10, 10, Rgba::RED);

    // Inside filled region
    assert_eq!(buf.get(5, 5).ok_or("missing (5, 5)")?.bg, Rgba::RED);
    assert_eq!(buf.get(14, 14).ok_or("missing (14, 14)")?.bg, Rgba::RED);
    assert_eq!(buf.get(10, 10).ok_or("missing (10, 10)")?.bg, Rgba::RED);

    // Outside filled region
    assert_eq!(buf.get(0, 0).ok_or("missing (0, 0)")?.bg, Rgba::TRANSPARENT);
    assert_eq!(buf.get(4, 4).ok_or("missing (4, 4)")?.bg, Rgba::TRANSPARENT);
    assert_eq!(
        buf.get(15, 15).ok_or("missing (15, 15)")?.bg,
        Rgba::TRANSPARENT
    );
    Ok(())
}

#[test]
fn test_buffer_fill_rect_edge_cases() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);

    // Zero width/height should do nothing
    buf.fill_rect(5, 5, 0, 5, Rgba::RED);
    buf.fill_rect(5, 5, 5, 0, Rgba::RED);
    assert_eq!(buf.get(5, 5).ok_or("missing (5, 5)")?.bg, Rgba::TRANSPARENT);

    // Fill extends past buffer edge (should be clipped)
    buf.fill_rect(8, 8, 10, 10, Rgba::BLUE);
    assert_eq!(buf.get(8, 8).ok_or("missing (8, 8)")?.bg, Rgba::BLUE);
    assert_eq!(buf.get(9, 9).ok_or("missing (9, 9)")?.bg, Rgba::BLUE);
    assert_eq!(buf.get(7, 7).ok_or("missing (7, 7)")?.bg, Rgba::TRANSPARENT);
    Ok(())
}

// =========================================================================
// Scissor Stack
// =========================================================================

#[test]
fn test_scissor_push_pop() {
    let mut buf = OptimizedBuffer::new(20, 20);

    // Initially all visible
    buf.set(0, 0, Cell::new('A', Style::NONE));
    buf.set(19, 19, Cell::new('B', Style::NONE));
    assert!(matches!(
        buf.get(0, 0).unwrap().content,
        CellContent::Char('A')
    ));
    assert!(matches!(
        buf.get(19, 19).unwrap().content,
        CellContent::Char('B')
    ));

    // Push scissor to restrict to center region
    buf.push_scissor(ClipRect::new(5, 5, 10, 10));

    // Set inside scissor should work
    buf.set(10, 10, Cell::new('C', Style::NONE));
    assert!(matches!(
        buf.get(10, 10).unwrap().content,
        CellContent::Char('C')
    ));

    // Set outside scissor should be ignored
    buf.set(0, 0, Cell::new('X', Style::NONE));
    // Should still be 'A' from before
    assert!(matches!(
        buf.get(0, 0).unwrap().content,
        CellContent::Char('A')
    ));

    // Pop scissor
    buf.pop_scissor();

    // Now (0, 0) should be writable again
    buf.set(0, 0, Cell::new('Y', Style::NONE));
    assert!(matches!(
        buf.get(0, 0).unwrap().content,
        CellContent::Char('Y')
    ));
}

#[test]
fn test_scissor_intersection() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(30, 30);

    // Push outer scissor (5, 5) to (25, 25)
    buf.push_scissor(ClipRect::new(5, 5, 20, 20));

    // Push inner scissor (10, 10) to (20, 20)
    buf.push_scissor(ClipRect::new(10, 10, 10, 10));

    // Set inside inner scissor should work
    buf.set(15, 15, Cell::new('I', Style::NONE));
    assert!(matches!(
        buf.get(15, 15).ok_or("missing (15, 15)")?.content,
        CellContent::Char('I')
    ));

    // Set outside inner but inside outer should be ignored
    buf.set(7, 7, Cell::new('O', Style::NONE));
    // Should remain empty
    assert!(buf.get(7, 7).ok_or("missing (7, 7)")?.content.is_empty());

    // Pop inner scissor
    buf.pop_scissor();

    // Now (7, 7) should be writable
    buf.set(7, 7, Cell::new('O', Style::NONE));
    assert!(matches!(
        buf.get(7, 7).ok_or("missing (7, 7)")?.content,
        CellContent::Char('O')
    ));
    Ok(())
}

#[test]
fn test_scissor_outside_bounds() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(20, 20);

    // Push scissor that's completely outside buffer bounds
    buf.push_scissor(ClipRect::new(100, 100, 10, 10));

    // Any set should be ignored
    buf.set(5, 5, Cell::new('X', Style::NONE));
    assert!(buf.get(5, 5).ok_or("missing (5, 5)")?.content.is_empty());

    buf.pop_scissor();

    // Now set should work
    buf.set(5, 5, Cell::new('Y', Style::NONE));
    assert!(matches!(
        buf.get(5, 5).ok_or("missing (5, 5)")?.content,
        CellContent::Char('Y')
    ));
    Ok(())
}

#[test]
fn test_scissor_fill_rect_interaction() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(20, 20);

    // Restrict to center region
    buf.push_scissor(ClipRect::new(5, 5, 10, 10));

    // Fill entire buffer - should only fill scissor region
    buf.fill_rect(0, 0, 20, 20, Rgba::RED);

    // Inside scissor should be filled
    assert_eq!(buf.get(10, 10).ok_or("missing (10, 10)")?.bg, Rgba::RED);

    // Outside scissor should NOT be filled
    assert_eq!(buf.get(0, 0).ok_or("missing (0, 0)")?.bg, Rgba::TRANSPARENT);
    assert_eq!(
        buf.get(19, 19).ok_or("missing (19, 19)")?.bg,
        Rgba::TRANSPARENT
    );
    Ok(())
}

#[test]
fn test_scissor_clear_scissors() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(20, 20);

    buf.push_scissor(ClipRect::new(5, 5, 10, 10));
    buf.push_scissor(ClipRect::new(7, 7, 5, 5));
    buf.set(0, 0, Cell::new('B', Style::NONE));
    assert!(buf.get(0, 0).ok_or("missing (0, 0)")?.content.is_empty());

    // Clear all scissors
    buf.clear_scissors();

    // Now entire buffer should be visible
    buf.set(0, 0, Cell::new('X', Style::NONE));
    assert!(matches!(
        buf.get(0, 0).ok_or("missing (0, 0)")?.content,
        CellContent::Char('X')
    ));
    Ok(())
}

// =========================================================================
// Opacity Stack
// =========================================================================

#[test]
fn test_opacity_push_pop() {
    let mut buf = OptimizedBuffer::new(10, 10);

    assert_eq!(buf.current_opacity(), 1.0);

    buf.push_opacity(0.5);
    assert!((buf.current_opacity() - 0.5).abs() < 0.01);

    buf.push_opacity(0.5);
    // Should multiply: 0.5 * 0.5 = 0.25
    assert!((buf.current_opacity() - 0.25).abs() < 0.01);

    buf.pop_opacity();
    assert!((buf.current_opacity() - 0.5).abs() < 0.01);

    buf.pop_opacity();
    assert_eq!(buf.current_opacity(), 1.0);
}

#[test]
fn test_opacity_blending() {
    let mut buf = OptimizedBuffer::new(10, 10);

    // Set without opacity
    buf.set(0, 0, Cell::new('A', Style::fg(Rgba::RED)));
    let cell_no_opacity = *buf.get(0, 0).unwrap();
    assert_eq!(cell_no_opacity.fg.a, 1.0);

    // Set with 50% opacity
    buf.push_opacity(0.5);
    buf.set(1, 0, Cell::new('B', Style::fg(Rgba::GREEN)));
    let cell_with_opacity = *buf.get(1, 0).unwrap();
    // Alpha should be reduced
    assert!(cell_with_opacity.fg.a < 1.0);
    assert!((cell_with_opacity.fg.a - 0.5).abs() < 0.01);

    buf.pop_opacity();
}

#[test]
fn test_opacity_affects_fill_rect() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);

    buf.push_opacity(0.5);
    buf.fill_rect(0, 0, 5, 5, Rgba::RED);
    buf.pop_opacity();

    let cell = buf.get(2, 2).ok_or("missing (2, 2)")?;
    assert!((cell.bg.a - 0.5).abs() < 0.01);
    assert_eq!(cell.bg.r, 1.0);
    assert_eq!(buf.get(7, 7).ok_or("missing (7, 7)")?.bg, Rgba::TRANSPARENT);
    Ok(())
}

// =========================================================================
// Buffer Drawing / Compositing
// =========================================================================

#[test]
fn test_draw_buffer_region() -> BasicsTestResult {
    let mut src = OptimizedBuffer::new(4, 4);
    src.set(1, 1, Cell::new('X', Style::fg(Rgba::RED)));

    let mut dst = OptimizedBuffer::new(4, 4);
    dst.draw_buffer_region(0, 0, &src, 1, 1, 1, 1, true);

    assert_eq!(
        dst.get(0, 0).ok_or("missing (0, 0)")?.content,
        crate::cell::CellContent::Char('X')
    );
    assert!(dst.get(1, 1).ok_or("missing (1, 1)")?.content.is_empty());
    Ok(())
}

#[test]
fn test_draw_buffer_negative_out_of_bounds() -> BasicsTestResult {
    let mut src = OptimizedBuffer::new(10, 10);
    src.fill_rect(0, 0, 10, 10, Rgba::RED);

    let mut dst = OptimizedBuffer::new(10, 10);
    // Draw src at -20, -20. Width is 10.
    // End x is -10.
    // Should draw nothing and definitely not crash/hang.
    dst.draw_buffer_region(-20, -20, &src, 0, 0, 10, 10, true);

    // Verify dst is still empty/transparent
    let cell = dst.get(0, 0).ok_or("missing (0, 0)")?;
    assert_eq!(cell.bg, Rgba::TRANSPARENT);
    assert_eq!(buf_bg_at(&dst, 9, 9)?, Rgba::TRANSPARENT);
    Ok(())
}

fn buf_bg_at(buf: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, &'static str> {
    buf.get(x, y)
        .map(|cell| cell.bg)
        .ok_or("cell out of bounds")
}

#[test]
fn test_draw_buffer() -> BasicsTestResult {
    let mut src = OptimizedBuffer::new(5, 5);
    src.fill_rect(0, 0, 5, 5, Rgba::BLUE);

    let mut dst = OptimizedBuffer::new(10, 10);
    dst.draw_buffer(2, 2, &src);

    // Check copied region
    assert_eq!(dst.get(2, 2).ok_or("missing (2, 2)")?.bg, Rgba::BLUE);
    assert_eq!(dst.get(6, 6).ok_or("missing (6, 6)")?.bg, Rgba::BLUE);

    // Check outside region
    assert_eq!(dst.get(0, 0).ok_or("missing (0, 0)")?.bg, Rgba::TRANSPARENT);
    Ok(())
}

// =========================================================================
// Alpha Blending
// =========================================================================

#[test]
fn test_set_blended() -> BasicsTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);

    // First, set a background
    buf.set(0, 0, Cell::clear(Rgba::RED));

    // Then blend a semi-transparent cell over it
    let overlay = Cell::clear(Rgba::new(0.0, 1.0, 0.0, 0.5)); // 50% green
    buf.set_blended(0, 0, overlay);

    let result = buf.get(0, 0).ok_or("missing (0, 0)")?;
    // Result should be a blend of red and green
    assert!(result.bg.g > 0.0); // Has some green
    assert!(result.bg.r > 0.0); // Has some red (from background)
    assert!((result.bg.a - 1.0).abs() < 0.01);
    Ok(())
}

#[test]
fn test_respect_alpha_flag() {
    let mut buf = OptimizedBuffer::new(10, 10);
    assert!(buf.respect_alpha());

    buf.set_respect_alpha(false);
    assert!(!buf.respect_alpha());

    // With respect_alpha disabled, blended operations should replace
    buf.set(0, 0, Cell::clear(Rgba::RED));
    let overlay = Cell::clear(Rgba::new(0.0, 1.0, 0.0, 0.5));
    buf.set_blended(0, 0, overlay);

    // Should be the overlay color directly, not blended
    let result = buf.get(0, 0).unwrap();
    assert_eq!(result.bg.g, 1.0);
    assert_eq!(result.bg.r, 0.0);
}

// =========================================================================
// Iterator
// =========================================================================

#[test]
fn test_iter_cells() {
    let buf = OptimizedBuffer::new(3, 3);
    let mut count = 0;

    for (x, y, _cell) in buf.iter_cells() {
        assert!(x < 3);
        assert!(y < 3);
        count += 1;
    }

    assert_eq!(count, 9);
}

// =========================================================================
// Edge Cases
// =========================================================================

#[test]
fn test_zero_size_buffer() {
    // Zero dimensions are clamped to 1 to prevent division by zero in iter_cells
    let buf = OptimizedBuffer::new(0, 0);
    assert_eq!(buf.width(), 1);
    assert_eq!(buf.height(), 1);
    assert_eq!(buf.cells().len(), 1);
}

#[test]
fn test_large_buffer() {
    // Test large buffer doesn't overflow
    let buf = OptimizedBuffer::new(1000, 1000);
    assert_eq!(buf.cells().len(), 1_000_000);
}

// =========================================================================
// Wide-character span repair (upstream #837 / PR #791 / PR #839)
// =========================================================================
//
// Overwriting one half of a double-width glyph must not leave the other
// half behind: a surviving continuation is never repainted by the diff
// path, and a surviving head still renders two columns wide, painting
// over the overlay that replaced its right half.

#[test]
fn test_overlay_over_left_half_blanks_orphaned_continuation() {
    let mut buf = OptimizedBuffer::new(10, 1);
    buf.draw_text(4, 0, "中", Style::NONE);
    assert!(buf.get(5, 0).unwrap().is_continuation());

    // Opaque overlay covers only the head cell (like a box border edge).
    buf.set_blended(4, 0, Cell::new('|', Style::fg(Rgba::WHITE)));

    assert_eq!(buf.get(4, 0).unwrap().content, CellContent::Char('|'));
    // The orphaned right half must become a plain blank, not a stale
    // continuation the renderer would silently skip.
    assert_eq!(buf.get(5, 0).unwrap().content, CellContent::Empty);
}

#[test]
fn test_overlay_over_right_half_blanks_torn_head() {
    let mut buf = OptimizedBuffer::new(10, 1);
    buf.draw_text(4, 0, "中", Style::NONE);

    // Opaque overlay covers only the continuation cell.
    buf.set_blended(5, 0, Cell::new('|', Style::fg(Rgba::WHITE)));

    assert_eq!(buf.get(5, 0).unwrap().content, CellContent::Char('|'));
    // The torn head must not survive: it would render two columns wide
    // and paint over the overlay cell.
    assert_eq!(buf.get(4, 0).unwrap().content, CellContent::Empty);
}

#[test]
fn test_plain_set_repairs_torn_span() {
    let mut buf = OptimizedBuffer::new(10, 1);
    buf.draw_text(2, 0, "字", Style::NONE);

    buf.set(3, 0, Cell::new('X', Style::NONE));
    assert_eq!(buf.get(2, 0).unwrap().content, CellContent::Empty);

    buf.draw_text(6, 0, "字", Style::NONE);
    buf.set(6, 0, Cell::new('Y', Style::NONE));
    assert_eq!(buf.get(7, 0).unwrap().content, CellContent::Empty);
}

#[test]
fn test_opaque_fill_rect_boundary_blanks_cut_spans() {
    // "中中" occupies columns 0-3. An opaque fill over columns 1-2 cuts
    // both glyphs: the first loses its continuation, the second its head.
    let mut buf = OptimizedBuffer::new(10, 1);
    buf.draw_text(0, 0, "中中", Style::NONE);

    buf.fill_rect(1, 0, 2, 1, Rgba::RED);

    assert_eq!(buf.get(0, 0).unwrap().content, CellContent::Empty);
    assert_eq!(buf.get(1, 0).unwrap().bg, Rgba::RED);
    assert_eq!(buf.get(2, 0).unwrap().bg, Rgba::RED);
    assert_eq!(buf.get(3, 0).unwrap().content, CellContent::Empty);
}

pub(super) fn transferred_grapheme_cell(id: GraphemeId, fg: Rgba, bg: Rgba) -> Cell {
    Cell {
        content: CellContent::Grapheme(id),
        fg,
        bg,
        attributes: crate::style::TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    }
}

#[test]
fn local_pool_same_id_replacement_is_balanced_by_set_with_pool() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(2, 1);
    let first = pool
        .try_intern_with_width("u\u{301}\u{302}", 1)
        .expect("first local reference should allocate");
    buf.set_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(first, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    assert_eq!(pool.refcount(first), 1);

    let second = pool
        .try_intern_with_width("u\u{301}\u{302}", 1)
        .expect("second local reference should allocate");
    assert_eq!(first, second);
    assert_eq!(pool.refcount(first), 2);
    buf.set_with_pool(
        &mut pool,
        0,
        0,
        transferred_grapheme_cell(second, Rgba::WHITE, Rgba::TRANSPARENT),
    );
    assert_eq!(pool.refcount(first), 1);

    buf.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.refcount(first), 0);
}
