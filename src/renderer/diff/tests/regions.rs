use super::super::{BufferDiff, DirtyRegion};
use crate::ansi::AnsiWriter;
use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::error::Error;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::Renderer;
use crate::renderer::row_shift::{self, RowOp};
use crate::style::Style;

#[test]
fn compute_into_rejects_mismatched_buffer_sizes() {
    let old = OptimizedBuffer::new(1, 1);
    let new = OptimizedBuffer::new(2, 1);
    let mut diff = BufferDiff::with_capacity(0);
    assert!(matches!(
        diff.compute_into(&old, &new),
        Err(Error::BufferSizeMismatch {
            old_size: (1, 1),
            new_size: (2, 1),
        })
    ));
}

// ============================================
// Row shift (ICH/DCH/ECH/EL) Tests
//
// Every case pins the frame's bytes twice: once with the row plan applied
// and once with the cell rewrite the plan replaces. The same buffers
// without the capability must emit the rewrite bytes unchanged.
// ============================================

/// One row of `width` cells drawn from `text`, on the buffer's blanks.
fn row_frame(width: u32, text: &str) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, 1);
    buffer.draw_text(0, 0, text, Style::NONE);
    buffer
}

/// The bytes an incremental frame emits for `front` and `back` with no row
/// plan accepted: the cursor home, the cell diff's regions, the reset.
fn rewrite_bytes(front: &OptimizedBuffer, back: &OptimizedBuffer) -> Vec<u8> {
    let regions = match BufferDiff::compute(front, back) {
        Ok(diff) => diff.dirty_regions,
        Err(_) => Vec::new(),
    };
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_str("\x1b[H");
    Renderer::emit_diff_cells(
        &mut writer,
        &regions,
        back,
        &GraphemePool::new(),
        &LinkPool::new(),
    );
    writer.reset();
    writer.buffer().to_vec()
}

/// The bytes an incremental frame emits for `front` and `back` with the
/// accepted `plans` in place of the cell rewrites they cover: the plans,
/// then every cell the plan's row still owes. This is what
/// `Renderer::present_diff` writes.
fn planned_bytes(
    front: &mut OptimizedBuffer,
    back: &OptimizedBuffer,
    plans: &[row_shift::RowPlan],
) -> Vec<u8> {
    let mut regions = match BufferDiff::compute(front, back) {
        Ok(diff) => diff.dirty_regions,
        Err(_) => Vec::new(),
    };
    let width = front.width() as usize;
    let blank = Cell::clear(Rgba::BLACK);
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_str("\x1b[H");
    for plan in plans {
        plan.write(&mut writer);
        let base = plan.row as usize * width;
        let front_cells = front.cells_mut();
        let back_cells = back.cells();
        plan.apply(
            &mut front_cells[base..base + width],
            &back_cells[base..base + width],
            blank,
            &mut GraphemePool::new(),
        );
        let rebuilt = row_shift::regions(
            &front_cells[base..base + width],
            &back_cells[base..base + width],
            plan,
        );
        regions.retain(|region| region.y != plan.row);
        regions.extend(rebuilt);
    }
    Renderer::emit_diff_cells(
        &mut writer,
        &regions,
        back,
        &GraphemePool::new(),
        &LinkPool::new(),
    );
    writer.reset();
    writer.buffer().to_vec()
}

/// The row's dirty regions after its plan is applied.
fn residual_regions(
    front: &OptimizedBuffer,
    back: &OptimizedBuffer,
    plan: &row_shift::RowPlan,
) -> Vec<DirtyRegion> {
    let width = front.width() as usize;
    row_shift::regions(&front.cells()[..width], &back.cells()[..width], plan)
}

/// One row of a typed character: an insertion at column 10 whose tail runs
/// to the margin, worth one ICH against a rewrite of the whole tail.
fn typed_row() -> (OptimizedBuffer, OptimizedBuffer) {
    (
        row_frame(24, "0123456789abcdefghijklmn"),
        row_frame(24, "0123456789Xabcdefghijklm"),
    )
}

#[test]
fn row_shift_insert_is_one_ich_and_beats_the_cell_rewrite() {
    let (mut front, back) = typed_row();
    let rewrite = rewrite_bytes(&front, &back);
    assert_eq!(
        rewrite, b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[49mXabcdefghijklm\x1b[0m",
        "the fallback rewrites every cell the insertion displaced"
    );

    let plans = row_shift::detect(&front, &back, &[0], true);
    assert_eq!(plans.len(), 1, "one transform per row");
    let Some(plan) = plans.first().copied() else {
        return;
    };
    assert_eq!(plan.op, RowOp::Insert { count: 1 });
    assert_eq!((plan.col, plan.background), (10, None));

    let planned = planned_bytes(&mut front, &back, &plans);
    assert_eq!(
        planned, b"\x1b[H\x1b[10C\x1b[1@\x1b[38;2;255;255;255m\x1b[49mX\x1b[0m",
        "the frame is one ICH plus the inserted cell"
    );
    let rewrite_len = rewrite.len();
    assert!(
        plan.cost() < rewrite_len && planned.len() < rewrite_len,
        "the predicted cost and the emitted bytes both beat the rewrite: {} and {} against {}",
        plan.cost(),
        planned.len(),
        rewrite_len
    );

    // The shifted tail is on the terminal; only the inserted cell, which
    // the terminal filled with a blank of its own, still needs a rewrite.
    let residual = residual_regions(&front, &back, &plan);
    assert_eq!(residual.len(), 1, "one residual region");
    assert_eq!((residual[0].x, residual[0].width), (10, 1));
}

/// The same row with the typed character removed: a deletion at column 10.
#[test]
fn row_shift_delete_is_one_dch_and_beats_the_cell_rewrite() {
    let (front, back) = typed_row();
    let (mut front, back) = (back, front);
    let rewrite = rewrite_bytes(&front, &back);
    assert_eq!(
        rewrite, b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[49mabcdefghijklmn\x1b[0m",
        "the fallback rewrites every cell the deletion pulled left"
    );

    let plans = row_shift::detect(&front, &back, &[0], true);
    assert_eq!(plans.len(), 1, "one transform per row");
    let Some(plan) = plans.first().copied() else {
        return;
    };
    assert_eq!(plan.op, RowOp::Delete { count: 1 });
    assert_eq!((plan.col, plan.background), (10, None));

    let planned = planned_bytes(&mut front, &back, &plans);
    assert_eq!(
        planned, b"\x1b[H\x1b[10C\x1b[1P\x1b[13C\x1b[38;2;255;255;255m\x1b[49mn\x1b[0m",
        "the frame is one DCH plus the cell the terminal blanked at the margin"
    );
    let rewrite_len = rewrite.len();
    assert!(
        plan.cost() < rewrite_len && planned.len() < rewrite_len,
        "the predicted cost and the emitted bytes both beat the rewrite: {} and {} against {}",
        plan.cost(),
        planned.len(),
        rewrite_len
    );

    let residual = residual_regions(&front, &back, &plan);
    assert_eq!(residual.len(), 1, "one residual region");
    assert_eq!((residual[0].x, residual[0].width), (23, 1));
}

/// Six cells of a line cleared in place, with the tail unchanged: one ECH.
fn cleared_run() -> (OptimizedBuffer, OptimizedBuffer) {
    let mut back = row_frame(24, "0123456789");
    back.draw_text(16, 0, "ghijklmn", Style::NONE);
    back.draw_text(10, 0, "      ", Style::bg(Rgba::BLUE));
    (row_frame(24, "0123456789abcdefghijklmn"), back)
}

#[test]
fn row_shift_erase_chars_is_one_ech_and_sets_the_erase_background() {
    let (mut front, back) = cleared_run();
    let rewrite = rewrite_bytes(&front, &back);
    assert_eq!(
        rewrite, b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[48;2;0;0;255m      \x1b[0m",
        "the fallback rewrites the cleared run cell by cell"
    );

    let plans = row_shift::detect(&front, &back, &[0], true);
    assert_eq!(plans.len(), 1, "one transform per row");
    let Some(plan) = plans.first().copied() else {
        return;
    };
    assert_eq!(plan.op, RowOp::EraseChars { count: 6 });
    assert_eq!(plan.col, 10);
    assert_eq!(plan.background, Some(Rgba::BLUE));

    let planned = planned_bytes(&mut front, &back, &plans);
    assert_eq!(
        planned, b"\x1b[H\x1b[10C\x1b[48;2;0;0;255m\x1b[6X\x1b[0m",
        "the frame is the erase background then one ECH"
    );
    let rewrite_len = rewrite.len();
    assert!(
        plan.cost() < rewrite_len && planned.len() < rewrite_len,
        "the predicted cost and the emitted bytes both beat the rewrite: {} and {} against {}",
        plan.cost(),
        planned.len(),
        rewrite_len
    );

    // The erase leaves the blanks the back buffer holds, so the row owes
    // the diff nothing at all.
    assert!(residual_regions(&front, &back, &plan).is_empty());
}

/// The rest of a line cleared: one EL from the first blank to the margin.
fn cleared_tail() -> (OptimizedBuffer, OptimizedBuffer) {
    (
        row_frame(24, "0123456789abcdefghijklmn"),
        row_frame(24, "0123456789              "),
    )
}

#[test]
fn row_shift_erase_to_end_is_one_el_and_uses_the_default_background() {
    let (mut front, back) = cleared_tail();
    let rewrite = rewrite_bytes(&front, &back);
    assert_eq!(
        rewrite, b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[49m              \x1b[0m",
        "the fallback rewrites the cleared tail cell by cell"
    );

    let plans = row_shift::detect(&front, &back, &[0], true);
    assert_eq!(plans.len(), 1, "one transform per row");
    let Some(plan) = plans.first().copied() else {
        return;
    };
    assert_eq!(plan.op, RowOp::EraseToEnd);
    assert_eq!(plan.col, 10);
    assert_eq!(plan.background, Some(Rgba::TRANSPARENT));

    let planned = planned_bytes(&mut front, &back, &plans);
    assert_eq!(
        planned, b"\x1b[H\x1b[10C\x1b[49m\x1b[K\x1b[0m",
        "the frame is the default background then one EL"
    );
    let rewrite_len = rewrite.len();
    assert!(
        plan.cost() < rewrite_len && planned.len() < rewrite_len,
        "the predicted cost and the emitted bytes both beat the rewrite: {} and {} against {}",
        plan.cost(),
        planned.len(),
        rewrite_len
    );

    assert!(residual_regions(&front, &back, &plan).is_empty());
}

#[test]
fn cell_intent_erase_preserves_named_background_instead_of_its_rgb_fallback() {
    use crate::cell::Ansi16Color;

    let (mut front, mut back) = cleared_tail();
    for cell in &mut back.cells_mut()[10..] {
        cell.set_bg_named(Ansi16Color::Red, Rgba::BLUE);
    }
    let plans = row_shift::detect(&front, &back, &[0], true);
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].op, RowOp::EraseToEnd);
    let emitted = planned_bytes(&mut front, &back, &plans);
    assert_eq!(emitted, b"\x1b[H\x1b[10C\x1b[41m\x1b[K\x1b[0m");
    assert!(residual_regions(&front, &back, &plans[0]).is_empty());
}

/// Without the capability the same rows are detected but no plan is
/// applied, and the frame is the cell rewrite byte for byte.
#[test]
fn row_shift_without_the_capability_keeps_the_byte_identical_cell_rewrite() {
    type Frames = fn() -> (OptimizedBuffer, OptimizedBuffer);
    let cases: [(Frames, &[u8]); 4] = [
        (
            typed_row,
            b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[49mXabcdefghijklm\x1b[0m",
        ),
        (
            || {
                let (front, back) = typed_row();
                (back, front)
            },
            b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[49mabcdefghijklmn\x1b[0m",
        ),
        (
            cleared_run,
            b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[48;2;0;0;255m      \x1b[0m",
        ),
        (
            cleared_tail,
            b"\x1b[H\x1b[10C\x1b[38;2;255;255;255m\x1b[49m              \x1b[0m",
        ),
    ];
    for (frames, golden) in cases {
        let (mut front, back) = frames();
        let detected = row_shift::detect(&front, &back, &[0], false);
        assert_eq!(detected.len(), 1, "the row is still a single transform");
        for plan in &detected {
            assert!(!plan.supports_line_edit, "the plan carries the gate");
        }
        // The renderer applies only plans whose flag is set, so a terminal
        // outside the table reaches the bytes below unchanged.
        let accepted: Vec<row_shift::RowPlan> = detected
            .iter()
            .filter(|plan| plan.supports_line_edit)
            .copied()
            .collect();
        assert!(accepted.is_empty(), "nothing is applied without support");
        let emitted = planned_bytes(&mut front, &back, &accepted);
        assert_eq!(emitted, rewrite_bytes(&front, &back));
        assert_eq!(emitted, golden, "the fallback is byte-identical");
    }
    // Only the rows the diff reports, once each.
    assert_eq!(
        row_shift::changed_rows(&[(3, 1), (7, 1), (0, 2)]),
        vec![1, 2]
    );
}

/// A shift whose tail is too short to pay for the sequence stays a cell
/// rewrite: the prediction is what refuses it.
#[test]
fn row_shift_refuses_a_shift_that_costs_more_than_the_cell_rewrite() {
    let mut front = row_frame(24, "0123456789abcdefghijklmn");
    let back = row_frame(24, "0123456789abcdefghijXklm");
    assert!(
        row_shift::detect(&front, &back, &[0], true).is_empty(),
        "a three-cell tail does not pay for an ICH and a cell rewrite"
    );
    let emitted = planned_bytes(&mut front, &back, &[]);
    assert_eq!(
        emitted, b"\x1b[H\x1b[20C\x1b[38;2;255;255;255m\x1b[49mXklm\x1b[0m",
        "the refused row keeps today's bytes"
    );
    assert_eq!(emitted, rewrite_bytes(&front, &back));
}

/// A shift that would cut a double-width cell is not a plan: the discard
/// boundary lands on the wide cell's continuation.
#[test]
fn row_shift_refuses_a_shift_that_would_split_a_wide_cell() {
    let mut front = row_frame(4, "ab日");
    let back = row_frame(4, "Xab日");
    assert!(
        front.cells()[3].is_continuation(),
        "the wide cell's continuation sits at the margin"
    );
    assert!(
        row_shift::detect(&front, &back, &[0], true).is_empty(),
        "an insertion that discards half a wide cell stays a cell rewrite"
    );
    let emitted = planned_bytes(&mut front, &back, &[]);
    assert_eq!(emitted, rewrite_bytes(&front, &back));
}

/// Apply `op` at column 10 of the typed 24-cell row after putting a
/// grapheme carrying two references in the cell at `column`. Returns the
/// grapheme's id, its reference count before and after, and the row's
/// cell contents after the shift.
fn apply_over_grapheme(
    op: RowOp,
    column: usize,
) -> (
    crate::cell::GraphemeId,
    u32,
    u32,
    Vec<crate::cell::CellContent>,
) {
    let (mut front, back) = typed_row();
    let mut pool = GraphemePool::new();
    let id = pool.alloc("👩\u{200d}💻");
    pool.incref(id);
    front.cells_mut()[column].content = crate::cell::CellContent::Grapheme(id);
    let before = crate::grapheme_pool::managed_refcount(&pool, id);
    let plan = row_shift::RowPlan {
        row: 0,
        col: 10,
        op,
        background: None,
        background_intent: crate::cell::CellColorIntent::Rgba,
        supports_line_edit: true,
    };
    let width = front.width() as usize;
    let front_cells = front.cells_mut();
    plan.apply(
        &mut front_cells[..width],
        &back.cells()[..width],
        Cell::clear(Rgba::BLACK),
        &mut pool,
    );
    let after = crate::grapheme_pool::managed_refcount(&pool, id);
    let row = front.cells()[..width].iter().map(|c| c.content).collect();
    (id, before, after, row)
}

/// An insert at column 10 pushes the margin cell, which holds the
/// grapheme, off the row: the grapheme loses that cell's reference, no
/// cell holds it any more, and the typed text moves right by one.
#[test]
fn row_shift_insert_releases_the_grapheme_pushed_off_the_row() {
    use crate::cell::CellContent;
    let (id, before, after, row) = apply_over_grapheme(RowOp::Insert { count: 1 }, 23);
    assert_eq!(
        (before, after),
        (2, 1),
        "the pushed-off cell's reference is released"
    );
    assert!(
        !row.contains(&CellContent::Grapheme(id)),
        "no cell in the row still holds the pushed-off grapheme"
    );
    assert_eq!(
        (row[11], row[23]),
        (CellContent::Char('a'), CellContent::Char('m')),
        "the cells after the insertion moved right by one"
    );
}

/// A delete at column 10 removes the cell that holds the grapheme: the
/// grapheme loses that cell's reference, no cell holds it any more, and
/// the typed text moves left by one.
#[test]
fn row_shift_delete_releases_the_grapheme_it_removes() {
    use crate::cell::CellContent;
    let (id, before, after, row) = apply_over_grapheme(RowOp::Delete { count: 1 }, 10);
    assert_eq!(
        (before, after),
        (2, 1),
        "the deleted cell's reference is released"
    );
    assert!(
        !row.contains(&CellContent::Grapheme(id)),
        "no cell in the row still holds the deleted grapheme"
    );
    assert_eq!(
        (row[10], row[22]),
        (CellContent::Char('b'), CellContent::Char('n')),
        "the cells after the deletion moved left by one"
    );
}

// ============================================
// DirtyRegion Tests
// ============================================

#[test]
fn test_dirty_region_new() {
    let region = DirtyRegion::new(5, 10, 20, 30);
    assert_eq!(region.x, 5);
    assert_eq!(region.y, 10);
    assert_eq!(region.width, 20);
    assert_eq!(region.height, 30);
}

#[test]
fn test_dirty_region_cell() {
    let region = DirtyRegion::cell(7, 12);
    assert_eq!(region.x, 7);
    assert_eq!(region.y, 12);
    assert_eq!(region.width, 1);
    assert_eq!(region.height, 1);
}

#[test]
fn test_dirty_region_merge() {
    let a = DirtyRegion::new(0, 0, 5, 5);
    let b = DirtyRegion::new(3, 3, 5, 5);
    let merged = a.merge(&b);

    assert_eq!(merged.x, 0);
    assert_eq!(merged.y, 0);
    assert_eq!(merged.width, 8);
    assert_eq!(merged.height, 8);
}

#[test]
fn test_dirty_region_merge_non_overlapping() {
    let a = DirtyRegion::new(0, 0, 5, 5);
    let b = DirtyRegion::new(10, 10, 5, 5);
    let merged = a.merge(&b);

    // Should create bounding box
    assert_eq!(merged.x, 0);
    assert_eq!(merged.y, 0);
    assert_eq!(merged.width, 15);
    assert_eq!(merged.height, 15);
}

#[test]
fn test_dirty_region_merge_contained() {
    let outer = DirtyRegion::new(0, 0, 20, 20);
    let inner = DirtyRegion::new(5, 5, 5, 5);
    let merged = outer.merge(&inner);

    // Inner is contained, result should be outer
    assert_eq!(merged.x, 0);
    assert_eq!(merged.y, 0);
    assert_eq!(merged.width, 20);
    assert_eq!(merged.height, 20);
}

// ============================================
// BufferDiff Tests - Basic Operations
// ============================================

#[test]
fn test_buffer_diff_empty() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let b = OptimizedBuffer::new(10, 10);
    let diff = BufferDiff::compute(&a, &b)?;

    assert!(diff.is_empty());
    assert_eq!(diff.change_count, 0);
    assert_eq!(diff.changed_cells, Vec::new());
    assert!(
        diff.dirty_regions.is_empty(),
        "equal buffers should produce no dirty regions"
    );
    assert!(!diff.should_full_redraw(100));

    // Differential control: mutating one cell yields a non-empty diff.
    let mut changed = OptimizedBuffer::new(10, 10);
    changed.set(0, 0, Cell::clear(Rgba::RED));
    let non_empty = BufferDiff::compute(&a, &changed)?;
    assert_ne!(diff.change_count, non_empty.change_count);
    assert_eq!(non_empty.changed_cells, vec![(0, 0)]);
    Ok(())
}

#[test]
fn test_buffer_diff_single_cell_change() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);
    b.set(5, 5, Cell::clear(Rgba::RED));

    let diff = BufferDiff::compute(&a, &b)?;

    assert!(!diff.is_empty());
    assert_eq!(diff.change_count, 1);
    assert!(diff.changed_cells.contains(&(5, 5)));
    assert_eq!(diff.dirty_regions.len(), 1);
    Ok(())
}

#[test]
fn test_buffer_diff_multiple_cells() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);
    b.set(0, 0, Cell::clear(Rgba::RED));
    b.set(5, 5, Cell::clear(Rgba::GREEN));
    b.set(9, 9, Cell::clear(Rgba::BLUE));

    let diff = BufferDiff::compute(&a, &b)?;

    assert_eq!(diff.change_count, 3);
    assert!(diff.changed_cells.contains(&(0, 0)));
    assert!(diff.changed_cells.contains(&(5, 5)));
    assert!(diff.changed_cells.contains(&(9, 9)));
    Ok(())
}

#[test]
fn test_buffer_diff_changes() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);
    b.set(5, 5, Cell::clear(Rgba::RED));

    let diff = BufferDiff::compute(&a, &b)?;

    assert!(!diff.is_empty());
    assert_eq!(diff.change_count, 1);
    assert!(diff.changed_cells.contains(&(5, 5)));
    Ok(())
}

// ============================================
// BufferDiff Tests - Row Grouping
// ============================================

#[test]
fn test_buffer_diff_consecutive_cells_same_row() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    // Three consecutive cells on same row
    b.set(2, 5, Cell::clear(Rgba::RED));
    b.set(3, 5, Cell::clear(Rgba::RED));
    b.set(4, 5, Cell::clear(Rgba::RED));

    let diff = BufferDiff::compute(&a, &b)?;

    assert_eq!(diff.change_count, 3);
    // Should be merged into one region
    assert_eq!(diff.dirty_regions.len(), 1);
    assert_eq!(diff.dirty_regions[0].x, 2);
    assert_eq!(diff.dirty_regions[0].y, 5);
    assert_eq!(diff.dirty_regions[0].width, 3);
    Ok(())
}

#[test]
fn test_buffer_diff_non_consecutive_cells_same_row() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    // Two separate groups on same row with gap
    b.set(0, 5, Cell::clear(Rgba::RED));
    b.set(1, 5, Cell::clear(Rgba::RED));
    // Gap at x=2,3
    b.set(4, 5, Cell::clear(Rgba::RED));
    b.set(5, 5, Cell::clear(Rgba::RED));

    let diff = BufferDiff::compute(&a, &b)?;

    assert_eq!(diff.change_count, 4);
    // Should be two separate regions
    assert_eq!(diff.dirty_regions.len(), 2);
    Ok(())
}

#[test]
fn test_buffer_diff_multiple_rows() -> Result<(), Error> {
    let a = OptimizedBuffer::new(10, 10);
    let mut b = OptimizedBuffer::new(10, 10);

    // Changes on different rows
    b.set(5, 0, Cell::clear(Rgba::RED));
    b.set(5, 5, Cell::clear(Rgba::GREEN));
    b.set(5, 9, Cell::clear(Rgba::BLUE));

    let diff = BufferDiff::compute(&a, &b)?;

    assert_eq!(diff.change_count, 3);
    // Should be three separate regions (different rows)
    assert_eq!(diff.dirty_regions.len(), 3);
    Ok(())
}

// ============================================
// BufferDiff Tests - Full Redraw Threshold
// ============================================

#[test]
fn test_buffer_diff_should_full_redraw_below_threshold() {
    let total_cells = 100;
    let diff = BufferDiff {
        changed_cells: vec![(0, 0); 40], // 40% changed
        dirty_regions: vec![],
        change_count: 40,
    };

    assert!(!diff.should_full_redraw(total_cells));
}

#[test]
fn test_buffer_diff_should_full_redraw_above_threshold() {
    let total_cells = 100;
    let diff = BufferDiff {
        changed_cells: vec![(0, 0); 60], // 60% changed
        dirty_regions: vec![],
        change_count: 60,
    };

    assert!(diff.should_full_redraw(total_cells));
}

#[test]
fn test_buffer_diff_should_full_redraw_at_threshold() {
    let total_cells = 100;
    let diff = BufferDiff {
        changed_cells: vec![(0, 0); 50], // Exactly 50%
        dirty_regions: vec![],
        change_count: 50,
    };

    // At 50%, not > 50%, so should not trigger
    assert!(!diff.should_full_redraw(total_cells));
}

#[test]
fn test_buffer_diff_should_full_redraw_just_above() {
    let total_cells = 100;
    let diff = BufferDiff {
        changed_cells: vec![(0, 0); 51], // 51% changed
        dirty_regions: vec![],
        change_count: 51,
    };

    assert!(diff.should_full_redraw(total_cells));
}

// ============================================
// BufferDiff Tests - Color Change Detection
// ============================================
