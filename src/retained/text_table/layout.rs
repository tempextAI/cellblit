//! Table layout and grid drawing for [`TextTableRenderable`](super::TextTableRenderable).
//!
//! Ports `computeLayout`, `computeColumnWidths`, `computeRowHeights`,
//! `computeOffsets`, and the border layout of upstream
//! `renderables/TextTable.ts`, and the native `drawGrid` and
//! `tableBorderIntersectionByConnections` of upstream `zig/buffer.zig`
//! (anomalyco/opentui `da5507e1`).

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::Style;
use crate::text::WrapMode;
use crate::text::table_width::{
    TextTableColumnFitter, TextTableColumnWidthMode, resolve_column_widths,
};

use super::cell::TableCell;

/// The settings a layout depends on.
#[derive(Clone, Copy, Debug)]
pub(super) struct LayoutSettings {
    pub(super) wrap_mode: WrapMode,
    pub(super) width_mode: TextTableColumnWidthMode,
    pub(super) fitter: TextTableColumnFitter,
    pub(super) padding_x: u32,
    pub(super) padding_y: u32,
    pub(super) column_gap: u32,
    pub(super) border: bool,
    pub(super) outer_border: bool,
}

impl LayoutSettings {
    /// Upstream `getHorizontalCellPadding`.
    pub(super) fn horizontal_padding(self) -> u32 {
        self.padding_x.saturating_mul(2)
    }

    /// Upstream `getVerticalCellPadding`.
    pub(super) fn vertical_padding(self) -> u32 {
        self.padding_y.saturating_mul(2)
    }

    /// Upstream `resolveLayoutWidthConstraint`: the width the columns are
    /// fitted to, or `None` for natural widths. A table that neither wraps
    /// nor fills its width ignores the width it is given.
    pub(super) fn width_constraint(self, width: Option<u32>) -> Option<u32> {
        let width = width.filter(|&width| width > 0)?;
        if self.wrap_mode != WrapMode::None || self.width_mode == TextTableColumnWidthMode::Full {
            Some(width)
        } else {
            None
        }
    }
}

/// Upstream `ResolvedTableBorderLayout`: which border lines take cells.
#[derive(Clone, Copy, Debug)]
struct BorderLayout {
    outer: bool,
    inner_vertical: bool,
    inner_horizontal: bool,
}

impl BorderLayout {
    /// Upstream `resolveBorderLayout`.
    fn resolve(settings: LayoutSettings, rows: usize, columns: usize) -> Self {
        Self {
            outer: settings.outer_border,
            inner_vertical: settings.border && columns > 1,
            inner_horizontal: settings.border && rows > 1,
        }
    }

    /// Upstream `getVerticalBorderCount`.
    fn vertical_count(self, columns: usize) -> u64 {
        let outer = if self.outer { 2 } else { 0 };
        let inner = if self.inner_vertical {
            columns.saturating_sub(1) as u64
        } else {
            0
        };
        outer + inner
    }

    /// Upstream `getInterColumnGap`: the gap applies only without inner
    /// vertical borders.
    fn column_gap(self, settings: LayoutSettings) -> u32 {
        if self.inner_vertical {
            0
        } else {
            settings.column_gap
        }
    }
}

/// Upstream `TextTableLayout`.
///
/// Column `i` takes the cells `column_offsets[i] + 1` to
/// `column_offsets[i + 1] - 1`, and rows likewise. An offset is a border
/// line when that border is drawn; the first offset is -1 when there is no
/// outer border.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TableLayout {
    pub(super) column_widths: Vec<u32>,
    pub(super) row_heights: Vec<u32>,
    pub(super) column_offsets: Vec<i64>,
    pub(super) row_offsets: Vec<i64>,
    pub(super) table_width: u32,
    pub(super) table_height: u32,
}

impl Default for TableLayout {
    /// Upstream `createEmptyLayout`.
    fn default() -> Self {
        Self {
            column_widths: Vec::new(),
            row_heights: Vec::new(),
            column_offsets: vec![0],
            row_offsets: vec![0],
            table_width: 0,
            table_height: 0,
        }
    }
}

impl TableLayout {
    /// Upstream `computeLayout`: lay out `cells`, `columns` wide, fitted to
    /// `max_table_width` cells when given.
    pub(super) fn compute(
        cells: &[Vec<TableCell>],
        columns: usize,
        settings: LayoutSettings,
        max_table_width: Option<u32>,
    ) -> Self {
        let rows = cells.len();
        if rows == 0 || columns == 0 {
            return Self::default();
        }
        let border = BorderLayout::resolve(settings, rows, columns);
        let column_widths = column_widths(cells, columns, settings, border, max_table_width);
        let row_heights = row_heights(cells, &column_widths, settings);
        let column_offsets = offsets(
            &column_widths,
            border.outer,
            border.inner_vertical,
            border.column_gap(settings),
        );
        let row_offsets = offsets(&row_heights, border.outer, border.inner_horizontal, 0);
        let table_width = extent(&column_offsets);
        let table_height = extent(&row_offsets);
        Self {
            column_widths,
            row_heights,
            column_offsets,
            row_offsets,
            table_width,
            table_height,
        }
    }

    /// The content box of cell `(row, column)` inside its padding: left,
    /// top, width, and height, as upstream's `applyLayoutToViews` gives each
    /// cell view.
    pub(super) fn content_box(
        &self,
        row: usize,
        column: usize,
        settings: LayoutSettings,
    ) -> (i64, i64, u32, u32) {
        let left = self.column_offsets.get(column).copied().unwrap_or(0)
            + 1
            + i64::from(settings.padding_x);
        let top =
            self.row_offsets.get(row).copied().unwrap_or(0) + 1 + i64::from(settings.padding_y);
        let width = self
            .column_widths
            .get(column)
            .copied()
            .unwrap_or(1)
            .saturating_sub(settings.horizontal_padding())
            .max(1);
        let height = self
            .row_heights
            .get(row)
            .copied()
            .unwrap_or(1)
            .saturating_sub(settings.vertical_padding())
            .max(1);
        (left, top, width, height)
    }
}

/// `(last offset) + 1`: upstream's `tableWidth` and `tableHeight`.
fn extent(offsets: &[i64]) -> u32 {
    let last = offsets.last().copied().unwrap_or(0);
    u32::try_from(last.saturating_add(1).max(0)).unwrap_or(u32::MAX)
}

/// Upstream `computeColumnWidths`.
fn column_widths(
    cells: &[Vec<TableCell>],
    columns: usize,
    settings: LayoutSettings,
    border: BorderLayout,
    max_table_width: Option<u32>,
) -> Vec<u32> {
    let padding = settings.horizontal_padding();
    let min_width = padding.saturating_add(1);
    let mut intrinsic = vec![min_width; columns];
    for row in cells {
        for (width, cell) in intrinsic.iter_mut().zip(row) {
            let measured = cell.natural_width().max(1).saturating_add(padding);
            *width = (*width).max(measured);
        }
    }
    let max_content_width = max_table_width.map(|width| {
        let gaps = (columns.saturating_sub(1) as u64)
            .saturating_mul(u64::from(border.column_gap(settings)));
        let taken = border.vertical_count(columns).saturating_add(gaps);
        let content = u64::from(width).saturating_sub(taken).max(1);
        u32::try_from(content).unwrap_or(u32::MAX)
    });
    resolve_column_widths(
        &intrinsic,
        max_content_width,
        settings.width_mode,
        settings.fitter,
        settings.wrap_mode,
        min_width,
    )
}

/// Upstream `computeRowHeights`: each row is as tall as its tallest
/// wrapped cell plus the vertical padding.
fn row_heights(
    cells: &[Vec<TableCell>],
    column_widths: &[u32],
    settings: LayoutSettings,
) -> Vec<u32> {
    let horizontal = settings.horizontal_padding();
    let vertical = settings.vertical_padding();
    cells
        .iter()
        .map(|row| {
            row.iter().zip(column_widths).fold(
                vertical.saturating_add(1),
                |height, (cell, &column)| {
                    let width = column.saturating_sub(horizontal).max(1);
                    let lines = cell.line_count(width, settings.wrap_mode).max(1);
                    height.max(lines.saturating_add(vertical))
                },
            )
        })
        .collect()
}

/// Upstream `computeOffsets`: the boundary before each part and after the
/// last one.
fn offsets(parts: &[u32], outer: bool, inner: bool, inner_gap: u32) -> Vec<i64> {
    let mut cursor: i64 = if outer { 0 } else { -1 };
    let mut offsets = Vec::with_capacity(parts.len() + 1);
    offsets.push(cursor);
    for (index, &size) in parts.iter().enumerate() {
        let separator = if index + 1 < parts.len() {
            if inner { 1 } else { i64::from(inner_gap) }
        } else {
            i64::from(outer)
        };
        cursor = cursor
            .saturating_add(i64::from(size))
            .saturating_add(separator);
        offsets.push(cursor);
    }
    offsets
}

/// Index of each glyph in a `BORDER_CHAR_ARRAYS` entry, upstream's
/// `BorderCharIndex`.
const TOP_LEFT: usize = 0;
const TOP_RIGHT: usize = 1;
const BOTTOM_LEFT: usize = 2;
const BOTTOM_RIGHT: usize = 3;
const HORIZONTAL: usize = 4;
const VERTICAL: usize = 5;
const TOP_T: usize = 6;
const BOTTOM_T: usize = 7;
const LEFT_T: usize = 8;
const RIGHT_T: usize = 9;
const CROSS: usize = 10;

/// Upstream `tableBorderIntersectionByConnections`: the glyph that joins
/// the border lines meeting at one point. `connections` says whether a line
/// leaves the point upward, downward, to the left, and to the right.
const fn intersection(connections: (bool, bool, bool, bool)) -> usize {
    match connections {
        (true, true, true, true) => CROSS,
        (false, true, false, true) => TOP_LEFT,
        (false, true, true, false) => TOP_RIGHT,
        (true, false, false, true) => BOTTOM_LEFT,
        (true, false, true, false) => BOTTOM_RIGHT,
        (true, true, false, true) => LEFT_T,
        (true, true, true, false) => RIGHT_T,
        (false, true, true, true) => TOP_T,
        (true, false, true, true) => BOTTOM_T,
        (false, false, true, _) | (false, false, _, true) => HORIZONTAL,
        (true, _, false, false) | (_, true, false, false) => VERTICAL,
        _ => CROSS,
    }
}

/// Where and how a grid is drawn.
pub(super) struct GridStyle<'a> {
    /// The table's top-left cell in the target buffer.
    pub(super) origin: (i64, i64),
    /// The renderable's width and height, which clip the grid as upstream's
    /// frame buffer does.
    pub(super) size: (u32, u32),
    /// An entry of `BORDER_CHAR_ARRAYS`.
    pub(super) chars: &'a [u32; 11],
    pub(super) fg: Rgba,
    pub(super) bg: Rgba,
    pub(super) draw_inner: bool,
    pub(super) draw_outer: bool,
}

impl GridStyle<'_> {
    /// Draw the glyph `index` at `(x, y)` relative to the origin, blended
    /// over what is there.
    fn put(&self, buffer: &mut OptimizedBuffer, x: i64, y: i64, index: usize) {
        let point = self.chars.get(index).copied().unwrap_or(0);
        let glyph = char::from_u32(point)
            .filter(|&glyph| glyph != '\0')
            .unwrap_or(' ');
        let (Ok(x), Ok(y)) = (
            u32::try_from(self.origin.0.saturating_add(x)),
            u32::try_from(self.origin.1.saturating_add(y)),
        ) else {
            return;
        };
        let style = Style::fg(self.fg).with_bg(self.bg);
        buffer.set_blended(x, y, Cell::new(glyph, style));
    }
}

/// Upstream `drawGrid`: draw each border line row by row, the horizontal
/// line with its junctions first, then the vertical lines beside the row's
/// content. Every loop is bounded by the offsets and by `style.size`.
pub(super) fn draw_grid(
    buffer: &mut OptimizedBuffer,
    style: &GridStyle<'_>,
    column_offsets: &[i64],
    row_offsets: &[i64],
) {
    let columns = column_offsets.len().saturating_sub(1);
    let rows = row_offsets.len().saturating_sub(1);
    if rows == 0 || columns == 0 || !(style.draw_inner || style.draw_outer) {
        return;
    }
    let width = i64::from(style.size.0);
    let height = i64::from(style.size.1);
    let vertical_drawn = |boundary: usize| {
        if boundary == 0 || boundary == columns {
            style.draw_outer
        } else {
            style.draw_inner
        }
    };

    for (row, &border_y) in row_offsets.iter().enumerate() {
        if border_y >= height {
            break;
        }
        let horizontal_drawn = if row == 0 || row == rows {
            style.draw_outer
        } else {
            style.draw_inner
        };
        if horizontal_drawn && border_y >= 0 {
            for (boundary, &x) in column_offsets.iter().enumerate() {
                if !vertical_drawn(boundary) {
                    continue;
                }
                if x >= width {
                    break;
                }
                if x < 0 {
                    continue;
                }
                let glyph = intersection((row > 0, row < rows, boundary > 0, boundary < columns));
                style.put(buffer, x, border_y, glyph);
            }
            for (column, pair) in column_offsets.windows(2).enumerate() {
                let closed = if column + 1 < columns {
                    style.draw_inner
                } else {
                    style.draw_outer
                };
                let start = pair[0] + 1;
                let end = pair[1] + i64::from(!closed);
                if start >= width {
                    break;
                }
                if end <= 0 {
                    continue;
                }
                for x in start.max(0)..end.min(width) {
                    style.put(buffer, x, border_y, HORIZONTAL);
                }
            }
        }

        let Some(&next_y) = row_offsets.get(row + 1) else {
            break;
        };
        let closed = if row + 1 < rows {
            style.draw_inner
        } else {
            style.draw_outer
        };
        let content_end = (next_y + i64::from(!closed)).min(height);
        for y in (border_y + 1).max(0)..content_end {
            for (boundary, &x) in column_offsets.iter().enumerate() {
                if !vertical_drawn(boundary) {
                    continue;
                }
                if x >= width {
                    break;
                }
                if x < 0 {
                    continue;
                }
                style.put(buffer, x, y, VERTICAL);
            }
        }
    }
}
