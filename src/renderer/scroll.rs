//! Scroll detection for the incremental diff.
//!
//! Rows that moved vertically between the previous frame (the front buffer,
//! what the terminal shows) and the next one (the back buffer) are found by
//! hashing row content and matching hashes that are unique on both sides. A
//! run of matches sharing one delta is a hunk. The renderer applies the best
//! hunk as one DECSTBM-bracketed `SU`/`SD`, shifts the front buffer the same
//! way, marks the rows the terminal blanked as dirty, and lets the ordinary
//! cell diff patch whatever remains.
//!
//! Everything here is a pure function over two buffers; nothing touches the
//! terminal, so it is testable without a PTY. Technique reference:
//! aymanbagabas/uncurses `renderer/scroll` (MIT), ideas only.
//! (Phase 21,  and q3d6ha.3.2.)

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hash, Hasher};

/// A fast, non-cryptographic hasher for row hashes and the maps keyed by
/// them: one multiply and rotate per word, as rustc's `FxHasher` does.
/// SipHash (`DefaultHasher`) resists hash flooding, which nothing here needs;
/// the rows are the program's own frame.
#[derive(Clone, Copy, Default)]
struct RowHasher(u64);

/// The `FxHasher` multiplier.
const ROW_HASH_SEED: u64 = 0x51_7c_c1_b7_27_22_0a_95;

impl RowHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(ROW_HASH_SEED);
    }
}

impl Hasher for RowHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (chunks, rest) = bytes.as_chunks::<8>();
        for chunk in chunks {
            self.add(u64::from_le_bytes(*chunk));
        }
        if !rest.is_empty() {
            let mut word = [0u8; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    #[inline]
    fn write_u8(&mut self, value: u8) {
        self.add(u64::from(value));
    }

    #[inline]
    fn write_u16(&mut self, value: u16) {
        self.add(u64::from(value));
    }

    #[inline]
    fn write_u32(&mut self, value: u32) {
        self.add(u64::from(value));
    }

    #[inline]
    fn write_u64(&mut self, value: u64) {
        self.add(value);
    }

    #[inline]
    fn write_usize(&mut self, value: usize) {
        self.add(value as u64);
    }
}

type RowMap<K, V> = HashMap<K, V, BuildHasherDefault<RowHasher>>;

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;

/// A run of rows that moved as a block: front rows `src_top..src_top+height`
/// now sit at back rows `dst_top..dst_top+height`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    pub src_top: u32,
    pub dst_top: u32,
    pub height: u32,
}

impl Hunk {
    /// Positive when content moved down the screen, negative when it moved up.
    pub fn delta(self) -> i64 {
        i64::from(self.dst_top) - i64::from(self.src_top)
    }
}

/// The terminal operation that realises a [`Hunk`]: scroll the region
/// `top..=bottom` by `lines`, upward when `up` is set. `vacated_top` is the
/// first of the `lines` rows the terminal blanks in the process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollPlan {
    pub top: u32,
    pub bottom: u32,
    pub lines: u32,
    pub up: bool,
    pub vacated_top: u32,
}

impl ScrollPlan {
    /// Build the region operation for a hunk. Rows outside the region are
    /// untouched by the terminal, so the region is exactly the span the hunk
    /// covers in both frames.
    pub fn for_hunk(hunk: Hunk) -> Self {
        let up = hunk.delta() < 0;
        let lines = hunk.delta().unsigned_abs() as u32;
        let top = hunk.src_top.min(hunk.dst_top);
        let bottom = hunk.src_top.max(hunk.dst_top) + hunk.height - 1;
        let vacated_top = if up { bottom + 1 - lines } else { top };
        Self {
            top,
            bottom,
            lines,
            up,
            vacated_top,
        }
    }

    /// Escape bytes for the operation: set the region, scroll it, reset the
    /// region. DECSTBM homes the cursor, which is why the renderer writes its
    /// own cursor home after this.
    pub fn write(self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        crate::ansi::write_set_scroll_region(out, self.top, self.bottom)?;
        if self.up {
            crate::ansi::write_scroll_up(out, self.lines)?;
        } else {
            crate::ansi::write_scroll_down(out, self.lines)?;
        }
        crate::ansi::write_reset_scroll_region(out)
    }
}

/// Bytes the scroll costs on the wire, in cells, so the estimate can charge
/// for it. DECSTBM plus SU/SD plus reset is about 16 bytes; a rewritten cell
/// costs at least a cursor move and a glyph, so call it three cells.
const SCROLL_COST_CELLS: usize = 3;

/// Hash one row's cells. The hash covers exactly what `Cell::bits_eq`
/// compares, so equal hashes on both sides mean the rows would diff clean.
fn row_hash(row: &[Cell]) -> u64 {
    // Hash the content, RGBA channels, both colour intents, attributes and
    // extended style. Each colour intent includes its enum variant and value.
    let pair = |a: f32, b: f32| (u64::from(a.to_bits()) << 32) | u64::from(b.to_bits());
    let mut hasher = RowHasher::default();
    for cell in row {
        let content = match cell.content {
            crate::cell::CellContent::Char(c) => u64::from(u32::from(c)),
            crate::cell::CellContent::Grapheme(id) => (1 << 32) | u64::from(id.raw()),
            crate::cell::CellContent::Empty => 2 << 32,
            crate::cell::CellContent::Continuation => 3 << 32,
        };
        hasher.add(content);
        hasher.add(pair(cell.fg.r, cell.fg.g));
        hasher.add(pair(cell.fg.b, cell.fg.a));
        hasher.add(pair(cell.bg.r, cell.bg.g));
        hasher.add(pair(cell.bg.b, cell.bg.a));
        cell.fg_intent.hash(&mut hasher);
        cell.bg_intent.hash(&mut hasher);
        hasher.add((u64::from(cell.attributes.bits()) << 32) | u64::from(cell.ext.bits()));
    }
    hasher.finish()
}

fn rows(buffer: &OptimizedBuffer) -> impl Iterator<Item = &[Cell]> {
    let width = buffer.width() as usize;
    buffer.cells().chunks_exact(width.max(1))
}

/// Reusable scratch buffers for [`detect_with_scratch`] so steady-state
/// scrolled frames allocate zero heap memory.
#[derive(Debug, Default)]
pub struct ScrollScratch {
    front_seen: RowMap<u64, Option<u32>>,
    back_seen: RowMap<u64, Option<u32>>,
    by_delta: RowMap<i64, Vec<(u32, u32)>>,
    delta_pool: Vec<Vec<(u32, u32)>>,
}

impl ScrollScratch {
    /// Release excess retained capacity after burst terminal sizes without
    /// discarding warm steady-state scratch allocations.
    pub(crate) fn trim(&mut self, max_rows: usize) {
        let cap_limit = max_rows.saturating_mul(4).max(128);
        if self.front_seen.capacity() > cap_limit {
            self.front_seen = RowMap::default();
        }
        if self.back_seen.capacity() > cap_limit {
            self.back_seen = RowMap::default();
        }
        if self.by_delta.capacity() > cap_limit {
            self.by_delta = RowMap::default();
        }
        if self.delta_pool.capacity() > 64 {
            self.delta_pool.truncate(16);
            self.delta_pool.shrink_to_fit();
        }
    }
}

fn fill_seen(buffer: &OptimizedBuffer, seen: &mut RowMap<u64, Option<u32>>) {
    seen.clear();
    let height = buffer.height() as usize;
    if seen.capacity() < height {
        seen.reserve(height - seen.len());
    }
    for (y, row) in rows(buffer).enumerate() {
        seen.entry(row_hash(row))
            .and_modify(|slot| *slot = None)
            .or_insert(Some(y as u32));
    }
}

/// Find the tallest block of rows that moved between `front` and `back`,
/// reusing `scratch` storage across frames.
pub fn detect_with_scratch(
    front: &OptimizedBuffer,
    back: &OptimizedBuffer,
    scratch: &mut ScrollScratch,
) -> Option<Hunk> {
    if front.size() != back.size() || front.height() < 2 {
        return None;
    }
    fill_seen(front, &mut scratch.front_seen);
    fill_seen(back, &mut scratch.back_seen);

    // Return previous delta buckets to the pool for capacity reuse without
    // allocating a new `Vec` per delta on every frame.
    for (_, mut pairs) in scratch.by_delta.drain() {
        pairs.clear();
        if scratch.delta_pool.len() < 64 {
            scratch.delta_pool.push(pairs);
        }
    }

    for (hash, src_opt) in &scratch.front_seen {
        let Some(src) = *src_opt else {
            continue;
        };
        if let Some(Some(dst)) = scratch.back_seen.get(hash).copied()
            && dst != src
        {
            let delta = i64::from(dst) - i64::from(src);
            scratch
                .by_delta
                .entry(delta)
                .or_insert_with(|| scratch.delta_pool.pop().unwrap_or_default())
                .push((src, dst));
        }
    }

    let mut best: Option<Hunk> = None;
    for pairs in scratch.by_delta.values_mut() {
        pairs.sort_unstable();
        let mut run_start = 0;
        for i in 1..=pairs.len() {
            let contiguous = i < pairs.len() && pairs[i].0 == pairs[i - 1].0 + 1;
            if contiguous {
                continue;
            }
            let height = (i - run_start) as u32;
            let (src_top, dst_top) = pairs[run_start];
            if height >= 2 && best.is_none_or(|b| height > b.height) {
                best = Some(Hunk {
                    src_top,
                    dst_top,
                    height,
                });
            }
            run_start = i;
        }
    }
    best
}

/// Find the tallest block of rows that moved between `front` and `back`.
///
/// Only rows whose content is unique within each frame can match, so blank
/// rows and repeated separators never produce a hunk. Returns `None` when no
/// block of at least two rows moved.
pub fn detect(front: &OptimizedBuffer, back: &OptimizedBuffer) -> Option<Hunk> {
    let mut scratch = ScrollScratch::default();
    detect_with_scratch(front, back, &mut scratch)
}

fn changed_cells(a: &[Cell], b: &[Cell]) -> usize {
    a.iter().zip(b).filter(|(x, y)| !x.bits_eq(y)).count()
}

/// Cells the diff would rewrite in the plan's region without the scroll, and
/// with it (the vacated rows count in full, since the terminal blanks them
/// and they are repainted regardless).
pub fn estimate(
    front: &OptimizedBuffer,
    back: &OptimizedBuffer,
    plan: ScrollPlan,
) -> (usize, usize) {
    fn row_slice(cells: &[Cell], width: usize, r: u32) -> &[Cell] {
        let start = r as usize * width;
        &cells[start..start + width]
    }
    let width = front.width() as usize;
    let front_cells = front.cells();
    let back_cells = back.cells();
    let mut before = 0;
    let mut after = SCROLL_COST_CELLS;
    for r in plan.top..=plan.bottom {
        let dst = row_slice(back_cells, width, r);
        before += changed_cells(row_slice(front_cells, width, r), dst);
        let source = if plan.up {
            (r + plan.lines <= plan.bottom).then(|| r + plan.lines)
        } else {
            (r >= plan.top + plan.lines).then(|| r - plan.lines)
        };
        after += source.map_or(width, |s| {
            changed_cells(row_slice(front_cells, width, s), dst)
        });
    }
    (before, after)
}

/// Whether the scroll saves work over a plain repaint of its region.
pub fn worth_it(front: &OptimizedBuffer, back: &OptimizedBuffer, plan: ScrollPlan) -> bool {
    let (before, after) = estimate(front, back, plan);
    after < before
}

/// Whether any scroll can be worth it for a frame whose plain diff, taken
/// before any shift, changes `changed` cells of a buffer `width` cells wide.
///
/// When this is false, [`worth_it`] rejects every plan, so a caller may skip
/// [`detect`], which hashes every row of both frames. [`estimate`] charges a
/// scroll `SCROLL_COST_CELLS` plus every cell of the rows it vacates, which
/// is at least one full row, and the cells a plan can save are among the
/// cells the plain diff changes.
pub fn could_pay(changed: usize, width: u32) -> bool {
    changed > (width as usize).saturating_add(SCROLL_COST_CELLS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grapheme_pool::GraphemePool;
    use crate::style::Style;

    fn frame(lines: &[&str]) -> OptimizedBuffer {
        let mut buffer = OptimizedBuffer::new(12, lines.len() as u32);
        for (y, line) in lines.iter().enumerate() {
            buffer.draw_text(0, y as u32, line, Style::NONE);
        }
        buffer
    }

    #[test]
    fn colour_intent_rows_do_not_match_rgba_lookalikes() {
        use crate::cell::{Ansi16Color, CellColorIntent};
        let front = frame(&["alpha", "bravo", "charlie", "delta"]);
        let mut back = frame(&["bravo", "charlie", "delta", "echo"]);
        assert!(detect(&front, &back).is_some());
        let width = back.width() as usize;
        for (offset, cell) in back.cells_mut().iter_mut().enumerate() {
            if (offset / width).is_multiple_of(2) {
                cell.fg_intent = CellColorIntent::Named(Ansi16Color::White);
            } else {
                cell.bg_intent = CellColorIntent::Default;
            }
        }
        assert_eq!(detect(&front, &back), None);
    }

    #[test]
    fn colour_intent_hash_distinguishes_palette_names_indices_and_planes() {
        use crate::cell::{Ansi16Color, CellColorIntent};
        let original = Cell::new('X', Style::NONE);
        let intents = [
            CellColorIntent::Rgba,
            CellColorIntent::Named(Ansi16Color::Red),
            CellColorIntent::Named(Ansi16Color::Blue),
            CellColorIntent::Indexed(1),
            CellColorIntent::Indexed(255),
            CellColorIntent::Default,
        ];
        let mut hashes = std::collections::HashSet::new();
        hashes.insert(row_hash(&[original]));
        for intent in intents.into_iter().skip(1) {
            let fg = Cell {
                fg_intent: intent,
                ..original
            };
            let bg = Cell {
                bg_intent: intent,
                ..original
            };
            assert!(!fg.bits_eq(&original));
            assert!(hashes.insert(row_hash(&[fg])));
            assert!(hashes.insert(row_hash(&[bg])));
        }
        assert_eq!(hashes.len(), 11);
    }

    #[test]
    fn append_at_the_bottom_is_one_upward_hunk() -> Result<(), &'static str> {
        let front = frame(&[
            "alpha 0",
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
        ]);
        let back = frame(&[
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
            "golf 6",
        ]);
        let hunk = detect(&front, &back).ok_or("expected a scroll hunk")?;
        assert_eq!(
            hunk,
            Hunk {
                src_top: 1,
                dst_top: 0,
                height: 5
            }
        );
        let plan = ScrollPlan::for_hunk(hunk);
        assert_eq!(
            plan,
            ScrollPlan {
                top: 0,
                bottom: 5,
                lines: 1,
                up: true,
                vacated_top: 5
            }
        );
        // Without the scroll every row is rewritten; with it only the row the
        // terminal blanked (charged in full) plus the scroll bytes.
        let (before, after) = estimate(&front, &back, plan);
        assert_eq!(after, SCROLL_COST_CELLS + 12);
        assert!(before > after, "before {before}, after {after}");
        assert!(worth_it(&front, &back, plan));
        Ok(())
    }

    #[test]
    fn insert_in_the_middle_is_a_downward_hunk_below_the_insert() -> Result<(), &'static str> {
        let front = frame(&[
            "alpha 0",
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
        ]);
        let back = frame(&[
            "alpha 0",
            "bravo 1",
            "NEW ROW",
            "charlie 2",
            "delta 3",
            "echo 4",
        ]);
        let hunk = detect(&front, &back).ok_or("expected a scroll hunk")?;
        assert_eq!(
            hunk,
            Hunk {
                src_top: 2,
                dst_top: 3,
                height: 3
            }
        );
        let plan = ScrollPlan::for_hunk(hunk);
        assert!(!plan.up);
        assert_eq!(
            (plan.top, plan.bottom, plan.lines, plan.vacated_top),
            (2, 5, 1, 2)
        );
        assert!(worth_it(&front, &back, plan));
        Ok(())
    }

    #[test]
    fn unchanged_or_unrelated_frames_have_no_hunk() {
        let same = frame(&["a 0", "a 1", "a 2", "a 3"]);
        assert_eq!(detect(&same, &same), None);
        let other = frame(&["b 0", "b 1", "b 2", "b 3"]);
        assert_eq!(detect(&same, &other), None);
    }

    #[test]
    fn repeated_rows_never_match() {
        // Every row identical: nothing is unique, so nothing can "move".
        let front = frame(&["----", "----", "----", "----"]);
        let back = frame(&["----", "----", "----", "new!"]);
        assert_eq!(detect(&front, &back), None);
    }

    #[test]
    fn a_single_moved_row_is_not_worth_a_scroll() {
        let front = frame(&["a", "b", "c", "d"]);
        let back = frame(&["x", "y", "a", "z"]);
        assert_eq!(detect(&front, &back), None);
    }

    #[test]
    fn shifting_the_front_makes_moved_rows_diff_clean() -> Result<(), &'static str> {
        let mut pool = GraphemePool::new();
        let mut front = frame(&[
            "alpha 0",
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
        ]);
        let back = frame(&[
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
            "golf 6",
        ]);
        let hunk = detect(&front, &back).ok_or("expected a scroll hunk")?;
        let plan = ScrollPlan::for_hunk(hunk);
        assert_eq!(
            plan,
            ScrollPlan {
                top: 0,
                bottom: 5,
                lines: 1,
                up: true,
                vacated_top: 5
            }
        );
        front.scroll_region_with_pool(
            &mut pool,
            plan.top,
            plan.bottom,
            plan.lines,
            plan.up,
            crate::color::Rgba::BLACK,
        );
        let width = front.width() as usize;
        for y in 0..5 {
            let f = &front.cells()[y * width..(y + 1) * width];
            let b = &back.cells()[y * width..(y + 1) * width];
            assert_eq!(
                changed_cells(f, b),
                0,
                "row {y} should match after the shift"
            );
        }
        // The vacated row is blank in the front buffer; the diff repaints it.
        let last = &front.cells()[5 * width..6 * width];
        let last_back = &back.cells()[5 * width..6 * width];
        assert!(
            last.iter()
                .all(|c| c.content == crate::cell::CellContent::Empty)
        );
        assert_ne!(changed_cells(last, last_back), 0);
        Ok(())
    }
}
