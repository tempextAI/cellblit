//! Selection across the cells of a [`TextTableRenderable`].
//!
//! Ports `applySelectionToCells`, `resolveSelectionResolution`,
//! `getCellAtLocalPosition`, `getColumnAtLocalX`, `findRowForLocalY`, and
//! `getFullCellSelectionCoords` of upstream `renderables/TextTable.ts`
//! (anomalyco/opentui `da5507e1`).

use crate::retained::selection::LocalSelectionBounds;
use crate::text::SelectionBehavior;

use super::TextTableRenderable;
use super::cell::CellView;
use super::layout::{LayoutSettings, TableLayout};

/// How a selection spreads over the table: upstream `TableSelectionMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SelectionMode {
    /// Both ends lie in one cell: only that cell is selected.
    SingleCell,
    /// Both ends lie in one column: only that column is selected.
    ColumnLocked,
    /// Every cell in the rows between the ends is selected.
    Grid,
}

/// Upstream `SelectionResolution`.
#[derive(Clone, Copy, Debug)]
struct Resolution {
    mode: SelectionMode,
    anchor_cell: Option<(usize, usize)>,
    focus_cell: Option<(usize, usize)>,
    anchor_column: Option<usize>,
}

impl Resolution {
    fn includes(self, row: usize, column: usize) -> bool {
        match self.mode {
            SelectionMode::SingleCell => self.anchor_cell == Some((row, column)),
            SelectionMode::ColumnLocked => self.anchor_column == Some(column),
            SelectionMode::Grid => true,
        }
    }

    fn whole_cell(self, row: usize, column: usize, behavior: SelectionBehavior) -> bool {
        if self.anchor_cell == Some((row, column)) {
            return self.mode != SelectionMode::SingleCell;
        }
        self.focus_cell != Some((row, column)) && behavior != SelectionBehavior::Cell
    }
}

impl TableLayout {
    /// Upstream `getCellAtLocalPosition`: the `(row, column)` whose cell box,
    /// padding included, holds the point.
    pub(super) fn cell_at(&self, x: i64, y: i64) -> Option<(usize, usize)> {
        if self.row_heights.is_empty() || self.column_widths.is_empty() {
            return None;
        }
        if x < 0 || y < 0 || x >= i64::from(self.table_width) || y >= i64::from(self.table_height) {
            return None;
        }
        let row = span_at(&self.row_offsets, &self.row_heights, y)?;
        let column = span_at(&self.column_offsets, &self.column_widths, x)?;
        Some((row, column))
    }

    /// Upstream `getColumnAtLocalX`.
    fn column_at(&self, x: i64) -> Option<usize> {
        if self.column_widths.is_empty() || x < 0 || x >= i64::from(self.table_width) {
            return None;
        }
        span_at(&self.column_offsets, &self.column_widths, x)
    }

    /// Restrict endpoint rows to the columns swept by the pointer. The
    /// selection covers all columns on rows strictly between the endpoints.
    fn selected_columns(
        &self,
        row: usize,
        rows: &std::ops::RangeInclusive<usize>,
        (start_y, start_x): (i64, i64),
        (end_y, end_x): (i64, i64),
    ) -> Option<(i64, i64)> {
        let top = self.row_offsets.get(row).copied()? + 1;
        let bottom = top + i64::from(*self.row_heights.get(row)?) - 1;
        if !rows.contains(&row) || end_y < top || start_y > bottom {
            return None;
        }
        let starts_here = row == *rows.start() && start_y >= top;
        let ends_here = row == *rows.end() && end_y <= bottom;
        Some(match (starts_here, ends_here) {
            (true, true) => (start_x.min(end_x), start_x.max(end_x)),
            (true, false) => (start_x, i64::MAX),
            (false, true) => (i64::MIN, end_x),
            (false, false) => (i64::MIN, i64::MAX),
        })
    }

    /// Upstream `findRowForLocalY`: the first row ending at or below `y`,
    /// clamped to the first and last rows.
    fn row_for(&self, y: i64) -> usize {
        if self.row_heights.is_empty() || y < 0 {
            return 0;
        }
        self.row_offsets
            .iter()
            .zip(&self.row_heights)
            .position(|(&offset, &height)| y <= offset + i64::from(height))
            .unwrap_or(self.row_heights.len() - 1)
    }
}

/// The part whose cells `offset + 1 ..= offset + size` hold `point`.
fn span_at(offsets: &[i64], sizes: &[u32], point: i64) -> Option<usize> {
    offsets.iter().zip(sizes).position(|(&offset, &size)| {
        let start = offset + 1;
        point >= start && point < start + i64::from(size)
    })
}

impl TextTableRenderable {
    /// Upstream `resolveSelectionResolution`.
    fn resolve_selection(layout: &TableLayout, selection: &LocalSelectionBounds) -> Resolution {
        let anchor = (i64::from(selection.anchor_x), i64::from(selection.anchor_y));
        let focus = (i64::from(selection.focus_x), i64::from(selection.focus_y));
        let anchor_cell = layout.cell_at(anchor.0, anchor.1);
        let focus_cell = layout.cell_at(focus.0, focus.1);
        let anchor_column = anchor_cell
            .map(|(_, column)| column)
            .or_else(|| layout.column_at(anchor.0));
        let mode = if anchor_cell.is_some() && anchor_cell == focus_cell {
            SelectionMode::SingleCell
        } else if anchor_column.is_some() && layout.column_at(focus.0) == anchor_column {
            SelectionMode::ColumnLocked
        } else {
            SelectionMode::Grid
        };
        Resolution {
            mode,
            anchor_cell,
            focus_cell,
            anchor_column,
        }
    }

    /// Clear every cell's selection.
    pub(super) fn reset_cell_selections(&mut self) {
        for cell in self.cells.iter_mut().flatten() {
            cell.reset_selection();
        }
    }

    /// Upstream `applySelectionToCells`: spread `selection`, in the table's
    /// local cells, over the cells of `layout`.
    pub(super) fn apply_selection(
        &mut self,
        layout: &TableLayout,
        selection: &LocalSelectionBounds,
        is_start: bool,
    ) {
        if selection.behavior == SelectionBehavior::Cell
            && selection.anchor_x == selection.focus_x
            && selection.anchor_y == selection.focus_y
        {
            self.reset_cell_selections();
            self.last_selection_mode = None;
            return;
        }
        let settings = self.layout_settings();
        // Order endpoints by visual row, then column, for both drag directions.
        let anchor = (i64::from(selection.anchor_y), i64::from(selection.anchor_x));
        let focus = (i64::from(selection.focus_y), i64::from(selection.focus_x));
        let (start, end) = (anchor.min(focus), anchor.max(focus));
        let rows = layout.row_for(start.0)..=layout.row_for(end.0);
        let resolution = Self::resolve_selection(layout, selection);
        let mode_changed = self.last_selection_mode != Some(resolution.mode);
        self.last_selection_mode = Some(resolution.mode);
        let alignments = &self.column_alignments;
        for (row, cells) in self.cells.iter_mut().enumerate() {
            let Some((min_x, max_x)) = layout.selected_columns(row, &rows, start, end) else {
                for cell in cells.iter_mut() {
                    cell.reset_selection();
                }
                continue;
            };
            for (column, cell) in cells.iter_mut().enumerate() {
                let col_left = layout.column_offsets.get(column).copied().unwrap_or(0) + 1;
                let col_right = col_left
                    + i64::from(layout.column_widths.get(column).copied().unwrap_or(1))
                    - 1;

                if !resolution.includes(row, column) || min_x > col_right || max_x < col_left {
                    cell.reset_selection();
                    continue;
                }

                let (left, cell_top, width, height) = layout.content_box(row, column, settings);
                let geometry = CellView {
                    width,
                    height,
                    wrap_mode: settings.wrap_mode,
                    text_align: alignments
                        .get(column)
                        .copied()
                        .unwrap_or(crate::buffer::Align::Start),
                };
                let force_whole = resolution.whole_cell(row, column, selection.behavior);
                let (anchor, focus) = if force_whole {
                    // Upstream `getFullCellSelectionCoords`: the whole cell.
                    let width = i32::try_from(width).unwrap_or(i32::MAX);
                    let height = i32::try_from(height).unwrap_or(i32::MAX);
                    ((-1, 0), (width, height))
                } else {
                    (
                        local_point(selection.anchor_x, selection.anchor_y, left, cell_top),
                        local_point(selection.focus_x, selection.focus_y, left, cell_top),
                    )
                };
                // Forward word/line behavior on endpoint cells while keeping
                // fully-swept interior and anchor-whole cells in `Cell` mode so
                // leading/trailing spaces and blank lines stay intact (PR #2310).
                let cell_behavior = if force_whole {
                    SelectionBehavior::Cell
                } else {
                    selection.behavior
                };
                let should_use_set = is_start
                    || mode_changed
                    || force_whole
                    || selection.behavior != SelectionBehavior::Cell;
                if should_use_set {
                    cell.set_local_selection(anchor, focus, cell_behavior, geometry);
                } else {
                    cell.update_local_selection(anchor, focus, cell_behavior, geometry);
                }
            }
        }
    }

    /// The settings the current layout is built from.
    pub(super) fn layout_settings(&self) -> LayoutSettings {
        LayoutSettings {
            wrap_mode: self.wrap_mode,
            width_mode: self.column_width_mode,
            fitter: self.column_fitter,
            padding_x: self.cell_padding_x,
            padding_y: self.cell_padding_y,
            column_gap: self.column_gap,
            border: self.border,
            outer_border: self.outer_border,
        }
    }
}

/// A table-local point relative to a cell's content box, saturated to
/// `i32`.
fn local_point(x: i32, y: i32, left: i64, top: i64) -> (i32, i32) {
    let clamp = |value: i64| {
        i32::try_from(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or(0)
    };
    (clamp(i64::from(x) - left), clamp(i64::from(y) - top))
}
