//! `TextTableRenderable`: a retained table of wrapped, styled text cells.
//!
//! Port of upstream `TextTableCellContent`, `TextTableContent`,
//! `TextTableColumnWidthMode`, `TextTableColumnFitter`, `TextTableOptions`,
//! and `TextTableRenderable` (`packages/core/src/renderables/TextTable.ts`,
//! anomalyco/opentui `da5507e1`). The width mode and fitter types live in
//! [`crate::text::table_width`], with the column-width allocator, so that
//! other table drawers can share them; this module re-exports them.
//!
//! # Layout
//!
//! Each column starts at its widest unwrapped cell plus the cell padding.
//! With [`TextTableColumnWidthMode::Full`] a narrower table grows to fill
//! its width. A wider table shrinks with the chosen
//! [`TextTableColumnFitter`], down to one cell plus the padding per column,
//! unless wrapping is off. Each row is as tall as its tallest wrapped cell
//! plus the padding. With `border` on, a border line separates the columns
//! and the rows, and `outer_border` draws the frame; with inner borders off,
//! `column_gap` blank cells separate the columns. `show_borders` off hides
//! the border glyphs but keeps their cells. The border glyphs come from
//! [`BORDER_CHAR_ARRAYS`], and each junction joins the lines that meet
//! there, as upstream's native `drawGrid` does.
//!
//! The width the columns are fitted to is the `width` option. Without one,
//! it is the space from `left` to the right edge of the buffer the table
//! draws into, as upstream gives a table stretched across its parent. A
//! table that neither wraps nor fills its width keeps its natural width. The
//! renderable is `height` cells tall, or as tall as the table. It draws
//! nothing outside that box.
//!
//! # Selection
//!
//! The retained renderer's selection reaches the table through
//! [`Renderable::on_selection_changed`]. A selection that starts and ends in
//! one cell selects text in that cell only. One that stays in one column
//! selects in that column only. Any other selection covers every cell in the
//! rows it spans. Outside the single-cell case, the cell where the
//! selection started is selected whole. The selected text joins the cells
//! of a row with tabs and the rows with newlines. A selection may start only
//! on a cell, padding included, not on a border or a gap. The cells select
//! from cell to cell even when the renderer's selection grows by words or
//! lines, because upstream's table passes no behavior to its cells and
//! `setLocalSelection` then defaults to `"cell"`.
//!
//! # Differences from upstream
//!
//! - Colors are [`Rgba`] values; upstream also takes color strings. Padding
//!   and gap are `u32` cell counts, so upstream's rules for fractions,
//!   negative numbers, and NaN do not arise. The wrap mode is [`WrapMode`].
//! - Content is owned and compared by value: a cell whose content is equal
//!   to the old one keeps its text buffer and selection, where upstream
//!   keeps a cell only when the chunk array is the same object.
//! - The retained tree has no layout engine, so the width comes from the
//!   `width` option or the buffer edge, as described above. Upstream's
//!   `flexShrink: 0` and its own frame buffer (`buffered: true`) have no
//!   counterpart. The table draws straight into the target buffer. The
//!   background fills the box first, and the borders and the text blend over
//!   it, so with an opaque `background_color` and a transparent
//!   `border_background_color` the border cells show the table background.
//!   Upstream writes the transparent border background into its frame
//!   buffer, so the parent's background shows in those cells.
//! - A selection is held as character ranges, resolved from cell positions
//!   as [`TextRenderable`](crate::retained::TextRenderable) resolves them. A
//!   setter that changes the layout applies the last selection again, as
//!   upstream does on its next layout. A change in the width of the target
//!   buffer does not: the cells keep their character ranges.
//! - With no `selection_bg`, selected text gets the inverse attribute, as
//!   [`TextRenderable`](crate::retained::TextRenderable) draws its selection.
//!   Upstream swaps the text's foreground and background colors instead, so
//!   over a transparent text background it draws black text.
//! - [`TextTableRenderable::fg`] and [`TextTableRenderable::set_fg`] port a
//!   getter and setter that exist only at the reviewed upstream head
//!   `32d67005`, not at the stable pin `da5507e1`.
//! - Upstream's `getSelection` returns `{ start, end }`;
//!   [`TextTableRenderable::selection`] returns the pair as a tuple.

mod cell;
mod layout;
mod options;
mod selection;

use std::cell::{Cell, Ref, RefCell};

use crate::buffer::{Align, BORDER_CHAR_ARRAYS, BorderStyle, ClipRect, OptimizedBuffer};
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::retained::base::{
    Renderable, RenderableEvent, RenderableState, options_to_state_with_default_id, rect_from_box,
};
use crate::retained::renderer::links::{PaintLinkKey, paint_link_key};
use crate::retained::selection::LocalSelectionBounds;
use crate::style::{Style, TextAttributes};
use crate::text::{TextChunk, WrapMode};

pub use crate::text::table_width::{TextTableColumnFitter, TextTableColumnWidthMode};

use cell::{CellDefaults, CellView, TableCell};
use layout::{GridStyle, TableLayout, draw_grid};
use selection::SelectionMode;

pub use options::TextTableOptions;

/// One cell's content: upstream `TextTableCellContent`, `TextChunk[] | null |
/// undefined`.
///
/// `None` stands for upstream's `null` and `undefined`. `None` and an empty
/// list both give an empty cell.
pub type TextTableCellContent = Option<Vec<TextChunk>>;

/// A table's content, row by row: upstream `TextTableContent`.
///
/// Rows may differ in length. The table has as many columns as its longest
/// row, and a missing cell is empty.
pub type TextTableContent = Vec<Vec<TextTableCellContent>>;

/// Render cache hit/rebuild counts for [`TextTableRenderable`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextTableCacheStats {
    /// Draws served directly from the cached rendered cell buffer.
    pub hits: u64,
    /// Draws that repainted cells into the reusable cell buffer.
    pub rebuilds: u64,
}

/// Reusable offscreen text buffer and cache validity for `draw_cells`.
#[derive(Debug, Default)]
struct CellBufferCache {
    buffer: Option<OptimizedBuffer>,
    valid: bool,
    width: u32,
    height: u32,
    selection_style: Style,
    paint_links: Option<PaintLinkKey>,
    hits: u64,
    rebuilds: u64,
}

/// The layout last computed and the width constraint it was computed for.
#[derive(Debug, Default)]
struct LayoutCache {
    /// False once a change made the layout stale.
    valid: bool,
    constraint: Option<u32>,
    layout: TableLayout,
}

/// A retained table of wrapped, styled text: upstream `TextTableRenderable`.
///
/// See the [module documentation](crate::retained::text_table) for layout,
/// selection, and the differences from upstream.
#[derive(Debug)]
pub struct TextTableRenderable {
    /// Shared retained state: position, size, visibility, and the rest.
    pub state: RenderableState,
    content: TextTableContent,
    cells: Vec<Vec<TableCell>>,
    column_count: usize,
    wrap_mode: WrapMode,
    column_width_mode: TextTableColumnWidthMode,
    column_fitter: TextTableColumnFitter,
    column_alignments: Vec<Align>,
    cell_padding_x: u32,
    cell_padding_y: u32,
    column_gap: u32,
    show_borders: bool,
    border: bool,
    outer_border: bool,
    /// Upstream `_hasExplicitOuterBorder`: `outer_border` no longer follows
    /// `border`.
    explicit_outer_border: bool,
    selectable: bool,
    selection_bg: Option<Rgba>,
    selection_fg: Option<Rgba>,
    inherited_selection_bg: Option<Rgba>,
    inherited_selection_fg: Option<Rgba>,
    border_style: BorderStyle,
    border_color: Rgba,
    border_background_color: Rgba,
    background_color: Rgba,
    defaults: CellDefaults,
    last_local_selection: Option<LocalSelectionBounds>,
    last_selection_mode: Option<SelectionMode>,
    layout_cache: RefCell<LayoutCache>,
    cell_buffer_cache: RefCell<CellBufferCache>,
    /// The box width of the last draw or hit test, used when `width` is
    /// unset and no buffer is at hand.
    last_width: Cell<Option<u32>>,
    width_method: crate::unicode::WidthMethod,
}

impl TextTableRenderable {
    /// Create a table from its options.
    #[must_use]
    pub fn new(options: TextTableOptions) -> Self {
        let TextTableOptions {
            renderable,
            content,
            wrap_mode,
            column_width_mode,
            column_fitter,
            cell_padding,
            cell_padding_x,
            cell_padding_y,
            column_gap,
            show_borders,
            border,
            outer_border,
            selectable,
            selection_bg,
            selection_fg,
            border_style,
            border_color,
            border_background_color,
            background_color,
            fg,
            bg,
            attributes,
            column_alignments,
        } = options;
        let mut table = Self {
            state: options_to_state_with_default_id(renderable),
            content: Vec::new(),
            cells: Vec::new(),
            column_count: 0,
            wrap_mode,
            column_width_mode,
            column_fitter,
            column_alignments,
            cell_padding_x: cell_padding_x.unwrap_or(cell_padding),
            cell_padding_y: cell_padding_y.unwrap_or(cell_padding),
            column_gap,
            show_borders,
            border,
            outer_border: outer_border.unwrap_or(border),
            explicit_outer_border: outer_border.is_some(),
            selectable,
            selection_bg,
            selection_fg,
            inherited_selection_bg: None,
            inherited_selection_fg: None,
            border_style,
            border_color,
            border_background_color,
            background_color,
            defaults: CellDefaults { fg, bg, attributes },
            last_local_selection: None,
            last_selection_mode: None,
            layout_cache: RefCell::new(LayoutCache::default()),
            cell_buffer_cache: RefCell::new(CellBufferCache::default()),
            last_width: Cell::new(None),
            width_method: crate::unicode::WidthMethod::default(),
        };
        table.set_content(content);
        table
    }

    /// The content, row by row.
    #[must_use]
    pub fn content(&self) -> &TextTableContent {
        &self.content
    }

    /// Replace the content. A cell whose content is unchanged keeps its
    /// selection; the other cells are built anew.
    pub fn set_content(&mut self, content: TextTableContent) {
        let columns = content.iter().map(Vec::len).max().unwrap_or(0);
        let mut old: Vec<Vec<Option<TableCell>>> = std::mem::take(&mut self.cells)
            .into_iter()
            .map(|row| row.into_iter().map(Some).collect())
            .collect();
        let mut cells = Vec::with_capacity(content.len());
        for (row_index, row) in content.iter().enumerate() {
            let mut cells_row = Vec::with_capacity(columns);
            for column in 0..columns {
                let new_content = row.get(column).cloned().flatten();
                let unchanged = old_cell_content(&self.content, row_index, column) == new_content;
                let kept = old
                    .get_mut(row_index)
                    .and_then(|old_row| old_row.get_mut(column))
                    .and_then(Option::take)
                    .filter(|_| unchanged);
                cells_row.push(kept.unwrap_or_else(|| {
                    let mut c = TableCell::new(&new_content, self.defaults);
                    c.set_width_method(self.width_method);
                    c
                }));
            }
            cells.push(cells_row);
        }
        self.cells = cells;
        self.column_count = columns;
        self.content = content;
        self.relayout();
    }

    /// How cell text wraps.
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }

    /// Set how cell text wraps.
    pub fn set_wrap_mode(&mut self, wrap_mode: WrapMode) {
        if self.wrap_mode != wrap_mode {
            self.wrap_mode = wrap_mode;
            self.relayout();
        }
    }

    /// How the columns are sized.
    #[must_use]
    pub const fn column_width_mode(&self) -> TextTableColumnWidthMode {
        self.column_width_mode
    }

    /// Set how the columns are sized.
    pub fn set_column_width_mode(&mut self, mode: TextTableColumnWidthMode) {
        if self.column_width_mode != mode {
            self.column_width_mode = mode;
            self.relayout();
        }
    }

    /// How a table wider than its space shrinks.
    #[must_use]
    pub const fn column_fitter(&self) -> TextTableColumnFitter {
        self.column_fitter
    }

    /// Set how a table wider than its space shrinks.
    pub fn set_column_fitter(&mut self, fitter: TextTableColumnFitter) {
        if self.column_fitter != fitter {
            self.column_fitter = fitter;
            self.relayout();
        }
    }

    /// Horizontal alignment configured for each column.
    #[must_use]
    pub fn column_alignments(&self) -> &[Align] {
        &self.column_alignments
    }

    /// Set the horizontal alignment for each column (GH #85).
    pub fn set_column_alignments(&mut self, alignments: Vec<Align>) {
        if self.column_alignments != alignments {
            self.column_alignments = alignments;
            self.relayout();
        }
    }

    pub(super) fn column_alignment(&self, column: usize) -> Align {
        self.column_alignments
            .get(column)
            .copied()
            .unwrap_or(Align::Start)
    }

    /// The cell padding when the horizontal and vertical paddings are equal,
    /// and 0 when they differ, as upstream's getter reports.
    #[must_use]
    pub const fn cell_padding(&self) -> u32 {
        if self.cell_padding_x == self.cell_padding_y {
            self.cell_padding_x
        } else {
            0
        }
    }

    /// Set the padding on all four sides of each cell.
    pub fn set_cell_padding(&mut self, padding: u32) {
        if self.cell_padding_x != padding || self.cell_padding_y != padding {
            self.cell_padding_x = padding;
            self.cell_padding_y = padding;
            self.relayout();
        }
    }

    /// Padding left and right of each cell's text.
    #[must_use]
    pub const fn cell_padding_x(&self) -> u32 {
        self.cell_padding_x
    }

    /// Set the padding left and right of each cell's text.
    pub fn set_cell_padding_x(&mut self, padding: u32) {
        if self.cell_padding_x != padding {
            self.cell_padding_x = padding;
            self.relayout();
        }
    }

    /// Padding above and below each cell's text.
    #[must_use]
    pub const fn cell_padding_y(&self) -> u32 {
        self.cell_padding_y
    }

    /// Set the padding above and below each cell's text.
    pub fn set_cell_padding_y(&mut self, padding: u32) {
        if self.cell_padding_y != padding {
            self.cell_padding_y = padding;
            self.relayout();
        }
    }

    /// Blank cells between columns when there are no inner borders.
    #[must_use]
    pub const fn column_gap(&self) -> u32 {
        self.column_gap
    }

    /// Set the blank cells between columns when there are no inner borders.
    pub fn set_column_gap(&mut self, gap: u32) {
        if self.column_gap != gap {
            self.column_gap = gap;
            self.relayout();
        }
    }

    /// Whether the border glyphs are drawn.
    #[must_use]
    pub const fn show_borders(&self) -> bool {
        self.show_borders
    }

    /// Set whether the border glyphs are drawn. Their cells stay reserved.
    pub fn set_show_borders(&mut self, show: bool) {
        if self.show_borders != show {
            self.show_borders = show;
            self.mark_dirty();
        }
    }

    /// Whether the frame around the table is drawn.
    #[must_use]
    pub const fn outer_border(&self) -> bool {
        self.outer_border
    }

    /// Set whether the frame is drawn. From then on the frame no longer
    /// follows [`set_border`](Self::set_border).
    pub fn set_outer_border(&mut self, outer_border: bool) {
        if self.outer_border != outer_border {
            self.explicit_outer_border = true;
            self.outer_border = outer_border;
            self.relayout();
        }
    }

    /// Whether border lines separate the rows and columns.
    #[must_use]
    pub const fn border(&self) -> bool {
        self.border
    }

    /// Set whether border lines separate the rows and columns. The frame
    /// follows unless it was set on its own.
    pub fn set_border(&mut self, border: bool) {
        if self.border != border {
            self.border = border;
            if !self.explicit_outer_border {
                self.outer_border = border;
            }
            self.relayout();
        }
    }

    /// The border glyph set.
    #[must_use]
    pub const fn border_style(&self) -> BorderStyle {
        self.border_style
    }

    /// Set the border glyph set.
    pub fn set_border_style(&mut self, style: BorderStyle) {
        if self.border_style != style {
            self.border_style = style;
            self.mark_dirty();
        }
    }

    /// The border glyph color.
    #[must_use]
    pub const fn border_color(&self) -> Rgba {
        self.border_color
    }

    /// Set the border glyph color.
    pub fn set_border_color(&mut self, color: Rgba) {
        if self.border_color != color {
            self.border_color = color;
            self.mark_dirty();
        }
    }

    /// The text color used where a chunk has none.
    ///
    /// Reviewed upstream head only: this getter exists at `32d67005`, not at
    /// the stable pin `da5507e1`.
    #[must_use]
    pub const fn fg(&self) -> Rgba {
        self.defaults.fg
    }

    /// Set the text color used where a chunk has none, in every cell.
    ///
    /// Reviewed upstream head only: this setter exists at `32d67005`, not at
    /// the stable pin `da5507e1`.
    pub fn set_fg(&mut self, fg: Rgba) {
        if self.defaults.fg == fg {
            return;
        }
        self.defaults.fg = fg;
        let defaults = self.defaults;
        for (row_index, row) in self.cells.iter_mut().enumerate() {
            for (column, cell) in row.iter_mut().enumerate() {
                cell.set_content(
                    &old_cell_content(&self.content, row_index, column),
                    defaults,
                );
            }
        }
        self.invalidate_cell_cache();
        self.mark_dirty();
    }

    /// Set whether the renderer's selection can select cell text.
    pub fn set_selectable(&mut self, selectable: bool) {
        if self.selectable != selectable {
            self.selectable = selectable;
            self.mark_dirty();
        }
    }

    /// The first selected range, in the first cell holding one, as character
    /// offsets into that cell's text: upstream `getSelection`.
    #[must_use]
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.cells.iter().flatten().find_map(TableCell::selection)
    }

    /// The selected text: the cells of a row joined with tabs, the rows with
    /// newlines. Empty when nothing is selected. Upstream `getSelectedText`.
    #[must_use]
    pub fn selected_text(&self) -> String {
        let rows: Vec<String> = self
            .cells
            .iter()
            .filter_map(|row| {
                let parts: Vec<String> = row.iter().filter_map(TableCell::selected_text).collect();
                (!parts.is_empty()).then(|| parts.join("\t"))
            })
            .collect();
        rows.join("\n")
    }

    /// The width the layout is fitted to when no buffer is at hand.
    fn layout_width(&self) -> Option<u32> {
        self.state.width.or_else(|| self.last_width.get())
    }

    /// The box width when drawing into a buffer `frame_width` cells wide.
    fn box_width(&self, frame_width: u32) -> u32 {
        let width = self.state.width.unwrap_or_else(|| {
            frame_width.saturating_sub(u32::try_from(self.state.left.max(0)).unwrap_or(0))
        });
        self.last_width.set(Some(width));
        width
    }

    /// The layout for a box `width` cells wide, computed once per change.
    fn layout(&self, width: Option<u32>) -> Ref<'_, TableLayout> {
        let settings = self.layout_settings();
        let constraint = settings.width_constraint(width);
        let stale = {
            let cache = self.layout_cache.borrow();
            !cache.valid || cache.constraint != constraint
        };
        if stale {
            let layout = TableLayout::compute(&self.cells, self.column_count, settings, constraint);
            *self.layout_cache.borrow_mut() = LayoutCache {
                valid: true,
                constraint,
                layout,
            };
        }
        Ref::map(self.layout_cache.borrow(), |cache| &cache.layout)
    }

    /// Cache hit and rebuild counts for the reusable rendered cell buffer.
    #[must_use]
    pub fn cell_cache_stats(&self) -> TextTableCacheStats {
        let cache = self.cell_buffer_cache.borrow();
        TextTableCacheStats {
            hits: cache.hits,
            rebuilds: cache.rebuilds,
        }
    }

    pub(super) fn invalidate_cell_cache(&mut self) {
        self.cell_buffer_cache.get_mut().valid = false;
    }

    /// Mark the layout stale and apply the last selection to the new
    /// layout, as upstream's `rebuildLayoutForCurrentWidth` does.
    fn relayout(&mut self) {
        self.layout_cache.get_mut().valid = false;
        self.invalidate_cell_cache();
        self.mark_dirty();
        if let Some(selection) = self.last_local_selection {
            let layout = self.layout(self.layout_width()).clone();
            self.apply_selection(&layout, &selection, true);
        }
    }

    /// How selected text is drawn.
    fn selection_style(&self) -> Style {
        let bg = self.selection_bg.or(self.inherited_selection_bg);
        let fg = self.selection_fg.or(self.inherited_selection_fg);
        bg.map_or(
            Style {
                fg: None,
                bg: None,
                attributes: TextAttributes::INVERSE,
            },
            |bg| Style {
                fg,
                bg: Some(bg),
                attributes: TextAttributes::empty(),
            },
        )
    }

    /// Upstream `drawCells`: draw every cell's text into a transparent
    /// buffer the size of the visible table, then blend that over `buffer`.
    fn draw_cells(&self, buffer: &mut OptimizedBuffer, layout: &TableLayout, size: (u32, u32)) {
        let width = layout.table_width.min(size.0);
        let height = layout.table_height.min(size.1);
        if width == 0 || height == 0 {
            return;
        }
        let style = self.selection_style();
        let paint_links = paint_link_key();
        let mut cache = self.cell_buffer_cache.borrow_mut();
        let hit = cache.valid
            && cache.width == width
            && cache.height == height
            && cache.selection_style == style
            && cache.paint_links == paint_links
            && cache.buffer.is_some();
        if hit {
            cache.hits = cache.hits.saturating_add(1);
            if let Some(text) = cache.buffer.as_ref() {
                buffer.draw_buffer_region(
                    self.state.left,
                    self.state.top,
                    text,
                    0,
                    0,
                    width,
                    height,
                    true,
                );
            }
            return;
        }

        let settings = self.layout_settings();
        let text = match cache.buffer.as_mut() {
            Some(existing) => {
                if existing.size() != (width, height) {
                    existing.resize(width, height);
                }
                existing
            }
            None => cache.buffer.insert(OptimizedBuffer::new(width, height)),
        };
        let mut clear = crate::cell::Cell::clear(Rgba::TRANSPARENT);
        clear.fg = Rgba::TRANSPARENT;
        text.cells_mut().fill(clear);
        for (row_index, row) in self.cells.iter().enumerate() {
            for (column, cell) in row.iter().enumerate() {
                let (left, top, cell_width, cell_height) =
                    layout.content_box(row_index, column, settings);
                let (Ok(x), Ok(y)) = (i32::try_from(left), i32::try_from(top)) else {
                    continue;
                };
                if x >= text.width() as i32 || y >= text.height() as i32 {
                    continue;
                }
                let geometry = CellView {
                    width: cell_width,
                    height: cell_height,
                    wrap_mode: self.wrap_mode,
                    text_align: self.column_alignment(column),
                };
                let chunks = self.content[row_index]
                    .get(column)
                    .and_then(Option::as_deref)
                    .unwrap_or_default();
                cell.draw(
                    text,
                    (x, y),
                    geometry,
                    style,
                    chunks,
                    self.defaults,
                    self.width_method,
                );
            }
        }
        cache.valid = true;
        cache.width = width;
        cache.height = height;
        cache.selection_style = style;
        cache.paint_links = paint_links;
        cache.rebuilds = cache.rebuilds.saturating_add(1);
        if let Some(text) = cache.buffer.as_ref() {
            buffer.draw_buffer_region(
                self.state.left,
                self.state.top,
                text,
                0,
                0,
                width,
                height,
                true,
            );
        }
    }
}

/// The content of cell `(row, column)` in `content`; a missing cell is
/// `None`.
fn old_cell_content(content: &TextTableContent, row: usize, column: usize) -> TextTableCellContent {
    content
        .get(row)
        .and_then(|cells| cells.get(column))
        .cloned()
        .flatten()
}

impl Renderable for TextTableRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn selectable(&self) -> bool {
        self.selectable
    }

    /// Upstream `shouldStartSelection`: only a cell, padding included, can
    /// start a selection.
    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        self.selectable
            && self
                .layout(self.layout_width())
                .cell_at(i64::from(local_x), i64::from(local_y))
                .is_some()
    }

    /// Upstream `onSelectionChanged`.
    fn on_selection_changed(&mut self, selection: Option<&LocalSelectionBounds>) -> bool {
        let layout = self.layout(self.layout_width()).clone();
        match selection {
            None => {
                self.last_local_selection = None;
                self.last_selection_mode = None;
                self.reset_cell_selections();
            }
            Some(selection) => {
                self.last_local_selection = Some(*selection);
                self.apply_selection(&layout, selection, selection.is_start);
            }
        }
        self.invalidate_cell_cache();
        self.mark_dirty();
        self.has_selection()
    }

    fn selection_text(&self) -> Option<String> {
        let text = self.selected_text();
        (!text.is_empty()).then_some(text)
    }

    fn has_selection(&self) -> bool {
        self.selection().is_some()
    }

    fn clear_selection(&mut self) {
        let had_selection = self.has_selection();
        self.last_local_selection = None;
        self.last_selection_mode = None;
        self.reset_cell_selections();
        if had_selection {
            self.invalidate_cell_cache();
            self.mark_dirty();
        }
    }

    fn on_lifecycle_pass_with_context(
        &mut self,
        _pass: crate::retained::base::LifecyclePass,
        ctx: &mut crate::retained::context::RenderContext,
    ) {
        let bg = ctx.selection_bg();
        let fg = ctx.selection_fg();
        if self.inherited_selection_bg != bg || self.inherited_selection_fg != fg {
            self.inherited_selection_bg = bg;
            self.inherited_selection_fg = fg;
            if self.has_selection() {
                self.invalidate_cell_cache();
                self.mark_dirty();
            }
        }
    }

    /// The renderable's box: `width` or the space to the frame edge, and
    /// `height` or the table height.
    fn hit_rect(&self, frame_width: u32, _frame_height: u32) -> Option<Rect> {
        let width = self.box_width(frame_width);
        let height = self
            .state
            .height
            .unwrap_or_else(|| self.layout(Some(width)).table_height.max(1));
        rect_from_box(self.state.left, self.state.top, width, height)
    }

    /// Upstream `destroySelf`: release the cells, then destroy as any
    /// renderable does.
    fn destroy(&mut self) {
        let Some(mut listeners) = self.state.begin_destroy() else {
            return;
        };
        listeners.emit(RenderableEvent::Destroyed);
        for child in &mut self.state.children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state.children.clear();
        self.cells.clear();
        self.column_count = 0;
        self.last_local_selection = None;
        self.last_selection_mode = None;
        *self.layout_cache.get_mut() = LayoutCache::default();
        let cache = self.cell_buffer_cache.get_mut();
        cache.buffer = None;
        cache.valid = false;
    }

    /// Upstream `renderSelf`: fill the background, draw the grid, then the
    /// cells, all clipped to the renderable's box.
    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.state.destroyed {
            return;
        }
        let width = self.box_width(buffer.width());
        let layout = self.layout(Some(width));
        let height = self
            .state
            .height
            .unwrap_or_else(|| layout.table_height.max(1));
        if width == 0 || height == 0 {
            return;
        }
        let opacity = self.state.opacity;
        if opacity < 1.0 {
            buffer.push_opacity(opacity);
        }
        buffer.push_scissor(ClipRect::new(
            self.state.left,
            self.state.top,
            width,
            height,
        ));
        if let Some(rect) = rect_from_box(self.state.left, self.state.top, width, height) {
            buffer.fill_rect(
                rect.x,
                rect.y,
                rect.width,
                rect.height,
                self.background_color,
            );
        }
        if !layout.row_heights.is_empty() && !layout.column_widths.is_empty() {
            if self.show_borders {
                let grid = GridStyle {
                    origin: (i64::from(self.state.left), i64::from(self.state.top)),
                    size: (width, height),
                    chars: BORDER_CHAR_ARRAYS.for_style(self.border_style),
                    fg: self.border_color,
                    bg: self.border_background_color,
                    draw_inner: self.border,
                    draw_outer: self.outer_border,
                };
                draw_grid(buffer, &grid, &layout.column_offsets, &layout.row_offsets);
            }
            self.draw_cells(buffer, &layout, (width, height));
        }
        buffer.pop_scissor();
        if opacity < 1.0 {
            buffer.pop_opacity();
        }
    }

    /// `render` applies the opacity itself, so the render commands push none
    /// and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }

    fn on_width_method_changed(&mut self, method: crate::unicode::WidthMethod) {
        self.sync_width_method(method);
    }
}
