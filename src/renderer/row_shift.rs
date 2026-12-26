//! Per-line row transforms for the incremental diff.
//!
//! A row whose back-buffer content is the front row with one run of cells
//! inserted, deleted, or erased is cheaper to emit as a single ICH, DCH, ECH,
//! or EL sequence than as a cell rewrite of everything the change displaced.
//! Detection is a pure function over the two buffers: it returns at most one
//! plan per row, priced in emitted bytes against the cell rewrites it would
//! replace, and the renderer writes the winners, shifts the front row the same
//! way, and lets the ordinary cell diff patch what remains.
//!
//! Every plan carries the `supports_line_edit` capability it was detected
//! under. A terminal outside the detection table gets no plan accepted, which
//! leaves the unchanged, byte-identical cell rewrite. (Phase 21,
//! .)

use std::io::Write;

use crate::ansi::AnsiWriter;
use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellColorIntent, CellContent};
use crate::color::Rgba;
use crate::grapheme_pool::{self, GraphemePool};
use crate::renderer::DirtyRegion;

/// The terminal operation a row plan performs, with its operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowOp {
    /// ICH: insert `count` blank cells at the cursor, pushing the row right.
    Insert { count: u32 },
    /// DCH: delete `count` cells at the cursor, pulling the rest left.
    Delete { count: u32 },
    /// ECH: erase `count` cells at the cursor, leaving the row in place.
    EraseChars { count: u32 },
    /// EL: erase from the cursor to the end of the line.
    EraseToEnd,
}

/// One terminal operation that replaces part of a row's cell rewrites.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowPlan {
    pub row: u32,
    /// Display column the sequence runs at, always a character boundary.
    pub col: u32,
    pub op: RowOp,
    /// [`RowOp::EraseChars`] and [`RowOp::EraseToEnd`] only: the background
    /// the erase must set, so the blank cells it leaves are the ones the back
    /// buffer holds at those columns.
    pub background: Option<Rgba>,
    /// Terminal colour intent for the erase background, independent of RGB.
    pub background_intent: CellColorIntent,
    /// Sourced from `Capabilities`; `false` keeps the byte-identical rewrite.
    pub supports_line_edit: bool,
}

/// Bytes the writer spends on the SGR that carries one repainted run: a
/// true-colour foreground plus the default background, which is the shape the
/// first cell of an incremental frame emits.
const REPAINT_SGR_BYTES: usize = 23;

/// Bytes the SGR that sets an erase background costs: the default-colour
/// reset for a transparent background, otherwise the widest true-colour form
/// (`CSI 48;2;r;g;bm`).
fn erase_sgr_bytes(background: Rgba, intent: CellColorIntent) -> usize {
    match intent {
        CellColorIntent::Default => 4,
        CellColorIntent::Named(named) => {
            if named.index() < 8 {
                4
            } else {
                5
            }
        }
        CellColorIntent::Indexed(index) => 8 + digits(u32::from(index)),
        CellColorIntent::Rgba if background.is_transparent() => 4,
        CellColorIntent::Rgba => 19,
    }
}

/// Decimal digits in `n`, at least one.
const fn digits(n: u32) -> usize {
    let mut digits = 1;
    let mut rest = n;
    while rest >= 10 {
        rest /= 10;
        digits += 1;
    }
    digits
}

/// Bytes the cursor move to `col` costs, priced as the horizontal absolute
/// move (`CSI Ps G`) the writer can always fall back to.
const fn move_bytes(col: u32) -> usize {
    3 + digits(col + 1)
}

/// Floor bytes to repaint a run of `cells` starting at `col`: one cursor move
/// carries the run, because `emit_diff_cells` moves before every cell but the
/// writer skips a move to the column it already tracks, then one SGR set and
/// one glyph per cell. A run broken by gaps or colour changes costs more, so
/// a plan that wins here wins on the wire.
fn run_bytes(cells: usize, col: u32) -> usize {
    if cells == 0 {
        0
    } else {
        move_bytes(col) + REPAINT_SGR_BYTES + cells
    }
}

/// Floor bytes to repaint `cells` with the cursor already on them.
fn run_bytes_at_cursor(cells: usize) -> usize {
    if cells == 0 {
        0
    } else {
        REPAINT_SGR_BYTES + cells
    }
}

/// The escape bytes for an operation, with their length.
///
/// The parameter is written explicitly for ICH, DCH, and ECH, where the count
/// is the point, and omitted for EL, where the default 0 is erase-to-end.
fn sequence(op: RowOp) -> ([u8; 16], usize) {
    let mut buf = [0u8; 16];
    buf[0] = 0x1b;
    buf[1] = b'[';
    let mut len = 2;
    match op {
        RowOp::Insert { count } => {
            len += write_decimal(&mut buf[2..12], count);
            buf[len] = b'@';
        }
        RowOp::Delete { count } => {
            len += write_decimal(&mut buf[2..12], count);
            buf[len] = b'P';
        }
        RowOp::EraseChars { count } => {
            len += write_decimal(&mut buf[2..12], count);
            buf[len] = b'X';
        }
        RowOp::EraseToEnd => buf[len] = b'K',
    }
    (buf, len + 1)
}

/// Write `n` in decimal into the front of `out`, returning the bytes used.
/// `out` must hold at least ten bytes, the widest `u32`.
fn write_decimal(out: &mut [u8], mut n: u32) -> usize {
    let mut digits = [0u8; 10];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let len = digits.len() - start;
    out[..len].copy_from_slice(&digits[start..]);
    len
}

impl RowPlan {
    /// Predicted emitted-byte cost of the plan: the cursor move, the sequence,
    /// and the SGR that sets an erase background.
    #[must_use]
    pub fn cost(&self) -> usize {
        move_bytes(self.col)
            + sequence(self.op).1
            + self
                .background
                .map_or(0, |bg| erase_sgr_bytes(bg, self.background_intent))
    }

    /// The columns the terminal leaves holding cells the back buffer does not
    /// describe: the blanks an insert or a delete manufactures. They are the
    /// cells the plan still owes a rewrite to.
    #[must_use]
    pub fn manufactured(&self, width: u32) -> Option<(u32, u32)> {
        match self.op {
            RowOp::Insert { count } => Some((self.col, self.col.saturating_add(count).min(width))),
            RowOp::Delete { count } => Some((width.saturating_sub(count), width)),
            RowOp::EraseChars { .. } | RowOp::EraseToEnd => None,
        }
    }

    /// Write the plan's bytes.
    ///
    /// ICH, DCH, ECH, and EL all leave the cursor where they ran, so after
    /// this call the writer's tracked position is exactly `(row, col)` and the
    /// cell emission that follows stays in sync.
    pub fn write<W: Write>(&self, writer: &mut AnsiWriter<W>) {
        writer.move_cursor(self.row, self.col);
        if let Some(background) = self.background {
            writer.set_bg_with_intent(background, self.background_intent);
        }
        let (bytes, len) = sequence(self.op);
        writer.write_raw(&bytes[..len]);
    }

    /// Rewrite the front buffer's row into the state the terminal reaches
    /// after the plan, so the diff over it reports only what the terminal does
    /// not have yet.
    ///
    /// The cells an insert or a delete manufactures hold `blank`; the caller
    /// keeps them dirty, since the terminal's own blank cell need not be the
    /// one this buffer would hold.
    ///
    /// The cells an insert pushes past the margin and the cells a delete
    /// removes leave the row, so their grapheme references go back to `pool`,
    /// the pool that owns the front buffer's references.
    pub fn apply(
        &self,
        front_row: &mut [Cell],
        back_row: &[Cell],
        blank: Cell,
        pool: &mut GraphemePool,
    ) {
        let width = front_row.len();
        if back_row.len() != width {
            return;
        }
        let col = (self.col as usize).min(width);
        match self.op {
            RowOp::Insert { count } => {
                let count = (count as usize).min(width - col);
                release(&front_row[width - count..width], pool);
                front_row.copy_within(col..width - count, col + count);
                front_row[col..col + count].fill(blank);
            }
            RowOp::Delete { count } => {
                let count = (count as usize).min(width - col);
                release(&front_row[col..col + count], pool);
                front_row.copy_within(col + count..width, col);
                front_row[width - count..width].fill(blank);
            }
            RowOp::EraseChars { count } => {
                let end = (col + count as usize).min(width);
                release(&front_row[col..end], pool);
                front_row[col..end].copy_from_slice(&back_row[col..end]);
            }
            RowOp::EraseToEnd => {
                release(&front_row[col..], pool);
                front_row[col..].copy_from_slice(&back_row[col..]);
            }
        }
    }
}

/// Give back to `pool` the reference held by every grapheme cell in a range
/// about to be overwritten.
fn release(cells: &[Cell], pool: &mut GraphemePool) {
    for cell in cells {
        if let CellContent::Grapheme(id) = cell.content {
            grapheme_pool::decref_managed(pool, id);
        }
    }
}

/// Reusable scratch vectors for row-shift planning so steady-state frames
/// allocate zero heap memory.
#[derive(Debug, Default)]
pub struct RowShiftScratch {
    pub(crate) rows: Vec<u32>,
    pub(crate) plans: Vec<RowPlan>,
    pub(crate) rebuilt: Vec<DirtyRegion>,
}

impl RowShiftScratch {
    /// Release excess retained capacity after burst frames.
    pub(crate) fn trim(&mut self, max_rows: usize) {
        let cap_limit = max_rows.saturating_mul(4).max(128);
        if self.rows.capacity() > cap_limit {
            self.rows = Vec::new();
        } else {
            self.rows.clear();
        }
        if self.plans.capacity() > cap_limit {
            self.plans = Vec::new();
        } else {
            self.plans.clear();
        }
        if self.rebuilt.capacity() > cap_limit {
            self.rebuilt = Vec::new();
        } else {
            self.rebuilt.clear();
        }
    }
}

/// Fill `out` with the distinct rows a diff found changed, reusing its buffer.
pub fn changed_rows_into(changed: &[(u32, u32)], out: &mut Vec<u32>) {
    out.clear();
    for &(_, y) in changed {
        if out.last() != Some(&y) {
            out.push(y);
        }
    }
}

/// The distinct rows a diff found changed, in the order it reports them.
pub fn changed_rows(changed: &[(u32, u32)]) -> Vec<u32> {
    let mut rows = Vec::new();
    changed_rows_into(changed, &mut rows);
    rows
}

/// Fill `out` with the dirty regions a plan's row still owes after [`RowPlan::apply`].
pub fn regions_into(
    front_row: &[Cell],
    back_row: &[Cell],
    plan: &RowPlan,
    out: &mut Vec<DirtyRegion>,
) {
    out.clear();
    let width = front_row.len().min(back_row.len());
    let manufactured = plan.manufactured(width as u32);
    let mut start: Option<usize> = None;
    for x in 0..width {
        let forced = manufactured.is_some_and(|(from, to)| {
            let column = x as u32;
            column >= from && column < to
        });
        let dirty = forced || !front_row[x].bits_eq(&back_row[x]);
        match (dirty, start) {
            (true, None) => start = Some(x),
            (false, Some(from)) => {
                out.push(DirtyRegion::new(
                    from as u32,
                    plan.row,
                    (x - from) as u32,
                    1,
                ));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        out.push(DirtyRegion::new(
            from as u32,
            plan.row,
            (width - from) as u32,
            1,
        ));
    }
}

/// The dirty regions a plan's row still owes after [`RowPlan::apply`]: the
/// cells the shifted buffers disagree on, plus the cells the operation
/// manufactured, which the terminal holds as blanks of its own.
pub fn regions(front_row: &[Cell], back_row: &[Cell], plan: &RowPlan) -> Vec<DirtyRegion> {
    let mut out = Vec::new();
    regions_into(front_row, back_row, plan, &mut out);
    out
}

/// Fill `out` with row transforms for `rows`, reusing its allocation.
pub fn detect_into(
    front: &OptimizedBuffer,
    back: &OptimizedBuffer,
    rows: &[u32],
    supports_line_edit: bool,
    out: &mut Vec<RowPlan>,
) {
    out.clear();
    let width = front.width() as usize;
    if width == 0 || front.size() != back.size() {
        return;
    }
    let height = front.height();
    let (front_cells, back_cells) = (front.cells(), back.cells());
    for &row in rows {
        if row >= height {
            continue;
        }
        let base = row as usize * width;
        let (Some(front_row), Some(back_row)) = (
            front_cells.get(base..base + width),
            back_cells.get(base..base + width),
        ) else {
            continue;
        };
        if let Some(plan) = detect_row(front_row, back_row, row, supports_line_edit) {
            out.push(plan);
        }
    }
}

/// Find one transform per row for the rows given, priced against the cell
/// rewrite it would replace.
///
/// `supports_line_edit` is copied into every plan; a row with no single
/// insert, delete, or erase run that is strictly cheaper than the rewrite
/// yields no plan at all.
pub fn detect(
    front: &OptimizedBuffer,
    back: &OptimizedBuffer,
    rows: &[u32],
    supports_line_edit: bool,
) -> Vec<RowPlan> {
    let mut plans = Vec::new();
    detect_into(front, back, rows, supports_line_edit, &mut plans);
    plans
}

/// The one transform for a row, or none when no single run pays for itself.
fn detect_row(
    front: &[Cell],
    back: &[Cell],
    row: u32,
    supports_line_edit: bool,
) -> Option<RowPlan> {
    let width = front.len();
    let mut col = 0;
    while col < width && front[col].bits_eq(&back[col]) {
        col += 1;
    }
    if col == width {
        return None;
    }
    // The sequences run at a character boundary on screen; a column inside a
    // double-width cell is never a plan.
    if front[col].is_continuation() {
        return None;
    }
    insert_plan(front, back, row, col, supports_line_edit)
        .or_else(|| delete_plan(front, back, row, col, supports_line_edit))
        .or_else(|| erase_plan(front, back, row, col, supports_line_edit))
}

/// ICH: the back row is the front row with `count` cells inserted at `col`.
///
/// The cells pushed past the right margin are lost, so the insertion must
/// start on a character boundary and the first cell it discards must too. The
/// inserted cells themselves are whatever the back row holds; each one still
/// costs a cell rewrite, which is why the run only wins for a long tail.
fn insert_plan(
    front: &[Cell],
    back: &[Cell],
    row: u32,
    col: usize,
    supports_line_edit: bool,
) -> Option<RowPlan> {
    let width = front.len();
    for count in 1..=(width - col) as u32 {
        let pushed = count as usize;
        if front[width - pushed].is_continuation() {
            continue;
        }
        if !same_cells(&back[col + pushed..], &front[col..width - pushed]) {
            continue;
        }
        // A longer insertion covers fewer cells and costs at least as many
        // bytes, so the first structural match is the best one.
        let plan = RowPlan {
            row,
            col: col as u32,
            op: RowOp::Insert { count },
            background: None,
            background_intent: CellColorIntent::Rgba,
            supports_line_edit,
        };
        // The shifted tail leaves the diff; the inserted cells it still owes
        // sit at the cursor the sequence leaves behind.
        let replaced = changed_in(front, back, col + pushed, width);
        let rewrite = run_bytes(replaced, (col + pushed) as u32);
        return worth_it(&plan, rewrite, run_bytes_at_cursor(pushed)).then_some(plan);
    }
    None
}

/// DCH: the back row is the front row with `count` cells deleted at `col`.
///
/// The deleted run must be whole characters, and the cells the terminal
/// blanks at the end of the row still cost a cell rewrite each.
fn delete_plan(
    front: &[Cell],
    back: &[Cell],
    row: u32,
    col: usize,
    supports_line_edit: bool,
) -> Option<RowPlan> {
    let width = front.len();
    for count in 1..=(width - col) as u32 {
        let deleted = count as usize;
        if col + deleted < width && front[col + deleted].is_continuation() {
            continue;
        }
        // The cells the terminal blanks at the margin still need a rewrite
        // each, and the first of them must not be the continuation of a
        // character that survives the shift: a continuation is skipped by the
        // cell emission, so the base would be left dangling.
        if back[width - deleted].is_continuation() {
            continue;
        }
        if !same_cells(&back[col..width - deleted], &front[col + deleted..]) {
            continue;
        }
        let plan = RowPlan {
            row,
            col: col as u32,
            op: RowOp::Delete { count },
            background: None,
            background_intent: CellColorIntent::Rgba,
            supports_line_edit,
        };
        let replaced = changed_in(front, back, col, width - deleted);
        let rewrite = run_bytes(replaced, col as u32);
        let residual = run_bytes(deleted, (width - deleted) as u32);
        return worth_it(&plan, rewrite, residual).then_some(plan);
    }
    None
}

/// ECH and EL: the back row is blank from `col` for one run, where a blank is
/// a cell the erase can produce — no visible content, no attributes, and one
/// background across the run, which the plan sets before erasing.
fn erase_plan(
    front: &[Cell],
    back: &[Cell],
    row: u32,
    col: usize,
    supports_line_edit: bool,
) -> Option<RowPlan> {
    let width = front.len();
    let (background, background_intent) = erased_background(&back[col])?;
    let mut end = col + 1;
    while end < width
        && erased_background(&back[end])
            .is_some_and(|(bg, intent)| bg.bits_eq(background) && intent == background_intent)
    {
        end += 1;
    }
    if end < width && front[end].is_continuation() {
        return None;
    }
    let (op, covered_end) = if end == width {
        (RowOp::EraseToEnd, width)
    } else {
        (
            RowOp::EraseChars {
                count: (end - col) as u32,
            },
            end,
        )
    };
    let plan = RowPlan {
        row,
        col: col as u32,
        op,
        background: Some(background),
        background_intent,
        supports_line_edit,
    };
    // The erase leaves nothing for the diff to repaint.
    let replaced = changed_in(front, back, col, covered_end);
    worth_it(&plan, run_bytes(replaced, col as u32), 0).then_some(plan)
}

/// Whether the plan emits fewer bytes than the cell rewrites it replaces.
///
/// `rewrite` is the floor cost of the run the plan takes off the diff and
/// `residual` the floor cost of the run the plan leaves behind; the erase
/// background is the one SGR the comparison does not share.
fn worth_it(plan: &RowPlan, rewrite: usize, residual: usize) -> bool {
    plan.cost() + residual < rewrite
}

/// The background an erased cell shows, when nothing visible is drawn in it.
fn erased_background(cell: &Cell) -> Option<(Rgba, CellColorIntent)> {
    let blank = cell.content.is_empty() || cell.content == CellContent::Char(' ');
    // An underline or overline on a blank cell is still drawn, so an erase
    // cannot produce it.
    (blank && cell.attributes.is_empty() && cell.ext.is_empty())
        .then_some((cell.bg, cell.bg_intent))
}

/// Whether two cell runs hold the same cells, by the comparison the cell diff
/// uses.
fn same_cells(left: &[Cell], right: &[Cell]) -> bool {
    left.len() == right.len() && left.iter().zip(right).all(|(l, r)| l.bits_eq(r))
}

/// Changed cells between `front` and `back` in `start..end`.
fn changed_in(front: &[Cell], back: &[Cell], start: usize, end: usize) -> usize {
    front[start..end]
        .iter()
        .zip(&back[start..end])
        .filter(|(f, b)| !f.bits_eq(b))
        .count()
}
