use super::super::{BufferDiff, DirtyRegion};
use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::error::Error;
use crate::style::Style;

#[test]
fn cell_intent_only_changes_dirty_foreground_and_background_independently() -> Result<(), Error> {
    use crate::cell::Ansi16Color;
    use crate::color::ThemedColor;

    let plain = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
    let mut named_fg = plain;
    named_fg.set_fg_named(Ansi16Color::Red, Rgba::RED);
    let mut named_bg = plain;
    named_bg.set_bg_named(Ansi16Color::Red, Rgba::RED);
    let mut indexed_fg = plain;
    indexed_fg.set_fg_themed(ThemedColor::from_index(1, Rgba::RED));
    let mut indexed_bg = plain;
    indexed_bg.set_bg_themed(ThemedColor::from_index(1, Rgba::RED));
    let mut default_fg = plain;
    default_fg.set_fg_themed(ThemedColor::default_foreground(Rgba::RED));
    let mut default_bg = plain;
    default_bg.set_bg_themed(ThemedColor::default_background(Rgba::RED));

    let mut before = OptimizedBuffer::new(1, 1);
    before.set(0, 0, plain);
    for cell in [
        named_fg, named_bg, indexed_fg, indexed_bg, default_fg, default_bg,
    ] {
        assert_eq!(cell.fg, plain.fg);
        assert_eq!(cell.bg, plain.bg);
        let mut after = OptimizedBuffer::new(1, 1);
        after.set(0, 0, cell);
        let changed = BufferDiff::compute(&before, &after)?;
        assert_eq!(changed.changed_cells, vec![(0, 0)], "{cell:?}");
        assert_eq!(changed.change_count, 1, "{cell:?}");

        let mut identical = OptimizedBuffer::new(1, 1);
        identical.set(0, 0, cell);
        let unchanged = BufferDiff::compute(&after, &identical)?;
        assert_eq!(unchanged.change_count, 0, "{cell:?}");
        assert!(unchanged.dirty_regions.is_empty(), "{cell:?}");
    }
    Ok(())
}

#[test]
fn test_buffer_diff_detects_fg_color_change() -> Result<(), Error> {
    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    a.set(5, 5, Cell::new('A', Style::fg(Rgba::RED)));
    b.set(5, 5, Cell::new('A', Style::fg(Rgba::BLUE)));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert!(diff.changed_cells.contains(&(5, 5)));
    Ok(())
}

#[test]
fn test_buffer_diff_detects_bg_color_change() -> Result<(), Error> {
    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    a.set(5, 5, Cell::new('A', Style::bg(Rgba::RED)));
    b.set(5, 5, Cell::new('A', Style::bg(Rgba::BLUE)));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(5, 5)]);
    Ok(())
}

#[test]
fn test_buffer_diff_detects_content_change() -> Result<(), Error> {
    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    a.set(5, 5, Cell::new('A', Style::NONE));
    b.set(5, 5, Cell::new('B', Style::NONE));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(5, 5)]);
    Ok(())
}

#[test]
fn test_buffer_diff_identical_cells_no_change() -> Result<(), Error> {
    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    let cell = Cell::new('X', Style::fg(Rgba::GREEN));
    a.set(5, 5, cell);
    b.set(5, 5, cell);

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 0);
    assert_eq!(diff.changed_cells, Vec::<(u32, u32)>::new());
    assert_eq!(diff.dirty_regions.len(), 0);
    assert!(diff.is_empty());
    Ok(())
}

// ============================================
// BufferDiff Tests - Edge Cases
// ============================================

#[test]
fn test_buffer_diff_single_cell_buffer() -> Result<(), Error> {
    let a = OptimizedBuffer::new(1, 1);
    let mut b = OptimizedBuffer::new(1, 1);
    b.set(0, 0, Cell::clear(Rgba::RED));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(0, 0)]);
    Ok(())
}

#[test]
fn test_buffer_diff_large_buffer() -> Result<(), Error> {
    let a = OptimizedBuffer::new(200, 50);
    let mut b = OptimizedBuffer::new(200, 50);

    // Change a row in the middle
    for x in 0..200 {
        b.set(x, 25, Cell::clear(Rgba::RED));
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 200);
    // Should be one region for the whole row
    assert_eq!(diff.dirty_regions.len(), 1);
    Ok(())
}

#[test]
fn test_buffer_diff_all_cells_changed() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    for y in 0..10 {
        for x in 0..10 {
            b.set(x, y, Cell::clear(Rgba::RED));
        }
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 100);
    assert!(diff.should_full_redraw(100));
    Ok(())
}

#[test]
fn test_buffer_diff_corners_only() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    b.set(0, 0, Cell::clear(Rgba::RED)); // top-left
    b.set(9, 0, Cell::clear(Rgba::GREEN)); // top-right
    b.set(0, 9, Cell::clear(Rgba::BLUE)); // bottom-left
    b.set(9, 9, Cell::clear(Rgba::WHITE)); // bottom-right

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 4);
    // Four separate regions
    assert_eq!(diff.dirty_regions.len(), 4);
    Ok(())
}

// ============================================
// BufferDiff Tests - Attribute Change Detection
// ============================================

#[test]
fn test_buffer_diff_detects_attribute_change() -> Result<(), Error> {
    use crate::style::TextAttributes;

    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    let cell_a = Cell::new('A', Style::NONE);
    let mut cell_b = Cell::new('A', Style::NONE);
    cell_b.attributes = TextAttributes::BOLD;

    a.set(5, 5, cell_a);
    b.set(5, 5, cell_b);

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(5, 5)]);
    Ok(())
}

// ============================================
// Additional Tests
// ============================================

#[test]
fn test_buffer_diff_column_change() -> Result<(), Error> {
    // Test changing an entire column
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    // Change column x=5
    for y in 0..10 {
        b.set(5, y, Cell::clear(Rgba::RED));
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 10);
    // Each row has a single-cell change, so 10 separate regions
    assert_eq!(diff.dirty_regions.len(), 10);
    Ok(())
}

#[test]
fn test_buffer_diff_wide_buffer() -> Result<(), Error> {
    // Test very wide buffer (1000x1)
    let a = OptimizedBuffer::new(1000, 1);
    let mut b = OptimizedBuffer::new(1000, 1);

    // Change cells at various positions
    b.set(0, 0, Cell::clear(Rgba::RED));
    b.set(500, 0, Cell::clear(Rgba::GREEN));
    b.set(999, 0, Cell::clear(Rgba::BLUE));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 3);
    // Three separate regions (far apart on same row)
    assert_eq!(diff.dirty_regions.len(), 3);
    Ok(())
}

#[test]
fn test_buffer_diff_tall_buffer() -> Result<(), Error> {
    // Test very tall buffer (1x1000)
    let a = OptimizedBuffer::new(1, 1000);
    let mut b = OptimizedBuffer::new(1, 1000);

    // Change cells at various positions
    b.set(0, 0, Cell::clear(Rgba::RED));
    b.set(0, 500, Cell::clear(Rgba::GREEN));
    b.set(0, 999, Cell::clear(Rgba::BLUE));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 3);
    // Three separate regions (different rows)
    assert_eq!(diff.dirty_regions.len(), 3);
    Ok(())
}

#[test]
fn test_buffer_diff_bits_eq_performance() {
    // Verify bits_eq is used for cell comparison (not float ==)
    // Create cells with identical values - they should compare equal
    let cell1 = Cell::new('A', Style::fg(Rgba::new(0.5, 0.5, 0.5, 1.0)));
    let cell2 = Cell::new('A', Style::fg(Rgba::new(0.5, 0.5, 0.5, 1.0)));

    // bits_eq should return true for identical cells
    assert_eq!(cell1, cell2);
    assert!(
        cell1.bits_eq(&cell2),
        "bits_eq should detect identical cells"
    );

    // Verify different cells are detected
    let cell3 = Cell::new('B', Style::fg(Rgba::new(0.5, 0.5, 0.5, 1.0)));
    assert_ne!(cell1, cell3);
    assert!(
        !cell1.bits_eq(&cell3),
        "bits_eq should detect different cells"
    );
    assert_ne!(cell1.bits_eq(&cell2), cell1.bits_eq(&cell3));

    let cell4 = Cell::new('A', Style::fg(Rgba::new(0.500_001, 0.5, 0.5, 1.0)));
    assert!(!cell1.bits_eq(&cell4));
}

#[test]
fn test_buffer_diff_color_precision() -> Result<(), Error> {
    // Test that small color differences are detected
    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    // Very slight color difference
    a.set(
        5,
        5,
        Cell::new('A', Style::fg(Rgba::new(0.5, 0.5, 0.5, 1.0))),
    );
    b.set(
        5,
        5,
        Cell::new('A', Style::fg(Rgba::new(0.500_001, 0.5, 0.5, 1.0))),
    );

    let diff = BufferDiff::compute(&a, &b)?;
    // bits_eq uses bitwise comparison, so even tiny differences are detected
    // This verifies we're not using approximate float equality
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(5, 5)]);
    Ok(())
}

#[test]
fn test_buffer_diff_alpha_change() -> Result<(), Error> {
    // Test that alpha channel changes are detected
    let mut a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    a.set(5, 5, Cell::new('A', Style::fg(Rgba::RED)));
    b.set(5, 5, Cell::new('A', Style::fg(Rgba::RED.with_alpha(0.5))));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(5, 5)]);
    Ok(())
}

#[test]
fn test_buffer_diff_diagonal_changes() -> Result<(), Error> {
    // Test diagonal pattern of changes
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    // Diagonal from (0,0) to (9,9)
    for i in 0..10 {
        b.set(i, i, Cell::clear(Rgba::RED));
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 10);
    // Each diagonal cell is on a different row, so 10 regions
    assert_eq!(diff.dirty_regions.len(), 10);
    Ok(())
}

#[test]
fn test_buffer_diff_checkerboard() -> Result<(), Error> {
    // Test checkerboard pattern
    let a = OptimizedBuffer::new(8, 8);
    let mut b = OptimizedBuffer::new(8, 8);

    for y in 0..8 {
        for x in 0..8 {
            if (x + y) % 2 == 0 {
                b.set(x, y, Cell::clear(Rgba::RED));
            }
        }
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 32); // Half the cells
    assert!(!diff.should_full_redraw(64)); // 50% exactly
    Ok(())
}

#[test]
fn test_dirty_region_zero_dimensions() {
    // Edge case: zero-sized region (degenerate)
    let region = DirtyRegion::new(5, 5, 0, 0);
    assert_eq!(region.width, 0);
    assert_eq!(region.height, 0);

    // Merge with non-zero region
    let other = DirtyRegion::new(10, 10, 5, 5);
    let merged = region.merge(&other);
    // Should produce bounding box from (5,5) to (15,15)
    assert_eq!(merged.x, 5);
    assert_eq!(merged.y, 5);
    assert_eq!(merged.width, 10);
    assert_eq!(merged.height, 10);
}

#[test]
fn test_buffer_diff_first_row() -> Result<(), Error> {
    // Test changes only in first row
    let a = OptimizedBuffer::new(100, 50);
    let mut b = OptimizedBuffer::new(100, 50);

    for x in 0..100 {
        b.set(x, 0, Cell::clear(Rgba::RED));
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 100);
    // Whole row should be one region
    assert_eq!(diff.dirty_regions.len(), 1);
    assert_eq!(diff.dirty_regions[0].y, 0);
    assert_eq!(diff.dirty_regions[0].width, 100);
    Ok(())
}

#[test]
fn test_buffer_diff_last_row() -> Result<(), Error> {
    // Test changes only in last row
    let a = OptimizedBuffer::new(100, 50);
    let mut b = OptimizedBuffer::new(100, 50);

    for x in 0..100 {
        b.set(x, 49, Cell::clear(Rgba::RED));
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 100);
    assert_eq!(diff.dirty_regions.len(), 1);
    assert_eq!(diff.dirty_regions[0].y, 49);
    Ok(())
}

#[test]
fn test_buffer_diff_sparse_changes() -> Result<(), Error> {
    // Test very sparse changes (1% of cells)
    let a = OptimizedBuffer::new(100, 100);
    let mut b = OptimizedBuffer::new(100, 100);

    // Change every 10th cell
    for y in (0..100).step_by(10) {
        for x in (0..100).step_by(10) {
            b.set(x, y, Cell::clear(Rgba::RED));
        }
    }

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 100); // 10x10 = 100 cells
    assert!(!diff.should_full_redraw(10000)); // Only 1%
    Ok(())
}

#[test]
fn test_buffer_diff_is_empty_consistency() -> Result<(), Error> {
    // Verify is_empty() is consistent with change_count
    let a = OptimizedBuffer::new(10, 10);
    let b = OptimizedBuffer::new(10, 10);
    let diff = BufferDiff::compute(&a, &b)?;

    assert_eq!(diff.change_count, 0);
    assert_eq!(diff.is_empty(), diff.change_count == 0);
    assert!(diff.is_empty());

    // Non-empty diff
    let mut c = OptimizedBuffer::new(10, 10);
    c.set(0, 0, Cell::clear(Rgba::RED));
    let diff2 = BufferDiff::compute(&a, &c)?;

    assert_eq!(diff2.change_count, 1);
    assert_eq!(diff2.changed_cells, vec![(0, 0)]);
    assert_eq!(diff2.is_empty(), diff2.change_count == 0);
    assert!(!diff2.is_empty());
    assert_ne!(diff.is_empty(), diff2.is_empty());
    Ok(())
}

// ============================================
// BufferDiff Tests - Fallible API
// ============================================

#[test]
fn test_compute_success() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let b = OptimizedBuffer::new(10, 10);

    let diff = BufferDiff::compute(&a, &b)?;
    assert!(diff.is_empty());
    assert_eq!(diff.change_count, 0);
    assert_eq!(diff.changed_cells, Vec::<(u32, u32)>::new());
    assert_eq!(diff.dirty_regions.len(), 0);
    Ok(())
}

#[test]
fn test_compute_size_mismatch() {
    let a = OptimizedBuffer::new(10, 10);
    let b = OptimizedBuffer::new(20, 20);

    let result = BufferDiff::compute(&a, &b);
    assert!(result.is_err());

    match result {
        Err(crate::error::Error::BufferSizeMismatch { old_size, new_size }) => {
            assert_eq!(old_size, (10, 10));
            assert_eq!(new_size, (20, 20));
        }
        other => {
            assert!(
                matches!(other, Err(crate::error::Error::BufferSizeMismatch { .. })),
                "expected BufferSizeMismatch error"
            );
        }
    }
}

#[test]
fn test_compute_width_mismatch() {
    let a = OptimizedBuffer::new(10, 10);
    let b = OptimizedBuffer::new(15, 10);

    let result = BufferDiff::compute(&a, &b);
    assert!(result.is_err());
}

#[test]
fn test_compute_height_mismatch() {
    let a = OptimizedBuffer::new(10, 10);
    let b = OptimizedBuffer::new(10, 15);

    let result = BufferDiff::compute(&a, &b);
    assert!(result.is_err());
}

#[test]
fn test_compute_accepts_matching_buffers() -> Result<(), Error> {
    // The plain name is the fallible one now; matching sizes succeed.
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);
    b.set(5, 5, Cell::clear(Rgba::RED));

    let diff = BufferDiff::compute(&a, &b)?;
    assert_eq!(diff.change_count, 1);
    assert_eq!(diff.changed_cells, vec![(5, 5)]);
    Ok(())
}
