use super::super::{
    Align, BoxOptions, BoxStyle, Cell, CellContent, ClipRect, GraphemePool, OptimizedBuffer, Rgba,
    blend_cell_over, content_columns, is_fully_transparent,
};
use crate::buffer::drawing as text_drawing;
use crate::grapheme_pool;
use crate::style::{ExtendedStyle, Style};
use crate::text::{EditorView, TextBufferView};

impl OptimizedBuffer {
    /// Reset a rectangular region to `Cell::clear(bg)` without queueing
    /// orphaned grapheme IDs, matching [`Self::clear`] for scratch buffers
    /// that do not own a [`GraphemePool`] (such as `ChildRenderBuffer`).
    pub(crate) fn clear_rect(&mut self, x: u32, y: u32, w: u32, h: u32, bg: Rgba) {
        if w == 0 || h == 0 {
            return;
        }
        let x0 = x.min(self.width);
        let y0 = y.min(self.height);
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let clear_cell = Cell::clear(bg);
        let row_width = self.width as usize;
        for row in y0..y1 {
            let row_start = row as usize * row_width;
            let start = row_start + x0 as usize;
            let end = row_start + x1 as usize;
            self.cells[start..end].fill(clear_cell);
        }
    }

    /// Reset a rectangular region to `Cell::clear(bg)`, orphaning any
    /// grapheme reference it displaces the way [`Self::store_visible_cell`]
    /// does — unlike [`Self::clear`], which drops displaced content with no
    /// bookkeeping at all.
    ///
    /// Ignores the scissor stack, matching `clear`'s unconditional reach:
    /// this exists for a caller like
    /// [`crate::surface::SurfaceStack::composite_to_buffer`] that needs to
    /// blank a strip of a target buffer outside content it is about to
    /// write through the normal draw path, not to draw through the clip and
    /// opacity pipeline `fill_rect` uses. Does not run wide-span repair at
    /// the region boundary, matching `clear`, which never has to (it always
    /// covers the whole buffer).
    pub(crate) fn clear_rect_orphaning(&mut self, x: u32, y: u32, w: u32, h: u32, bg: Rgba) {
        if w == 0 || h == 0 {
            return;
        }
        let x0 = x.min(self.width);
        let y0 = y.min(self.height);
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let clear_cell = Cell::clear(bg);
        let row_width = self.width as usize;
        if !self.has_graphemes {
            for row in y0..y1 {
                let row_start = row as usize * row_width;
                let start = row_start + x0 as usize;
                let end = row_start + x1 as usize;
                self.cells[start..end].fill(clear_cell);
            }
            return;
        }
        for row in y0..y1 {
            let row_start = row as usize * row_width;
            let start = row_start + x0 as usize;
            let end = row_start + x1 as usize;
            for idx in start..end {
                self.orphan_displaced_content(self.cells[idx].content);
                self.cells[idx] = clear_cell;
            }
        }
    }

    /// Clear entire buffer with background color, updating grapheme pool counts.
    ///
    /// Also releases any orphaned graphemes from prior non-pool operations.
    pub fn clear_with_pool(&mut self, pool: &mut GraphemePool, bg: Rgba) {
        // First, release any orphaned graphemes from non-pool operations
        self.drain_orphaned_graphemes(pool);

        let clear_cell = Cell::clear(bg);
        if !self.has_graphemes {
            self.cells.fill(clear_cell);
            return;
        }
        for cell in &mut self.cells {
            if let CellContent::Grapheme(id) = cell.content {
                grapheme_pool::decref_managed(pool, id);
            }
            *cell = clear_cell;
        }
        self.has_graphemes = false;
    }

    /// Shift rows `top..=bottom` by `lines`, the way a terminal does for
    /// `SU`/`SD` inside a DECSTBM region: upward moves row `r + lines` into
    /// `r` and blanks the bottom `lines` rows; downward is the mirror. Rows
    /// outside the region are untouched. Graphemes in the moved rows keep
    /// their references; those in the rows scrolled off are released.
    ///
    /// The renderer applies this to its front buffer after emitting the same
    /// scroll to the terminal, so the two stay in step.
    pub(crate) fn scroll_region_with_pool(
        &mut self,
        pool: &mut GraphemePool,
        top: u32,
        bottom: u32,
        lines: u32,
        up: bool,
        bg: Rgba,
    ) {
        if lines == 0 || top > bottom || bottom >= self.height {
            return;
        }
        self.drain_orphaned_graphemes(pool);
        let width = self.width as usize;
        let region = &mut self.cells[top as usize * width..(bottom as usize + 1) * width];
        let rows = bottom - top + 1;
        let shift = (lines.min(rows) as usize) * width;
        let blank = Cell::clear(bg);
        let vacated = if up {
            region.rotate_left(shift);
            let start = region.len() - shift;
            &mut region[start..]
        } else {
            region.rotate_right(shift);
            &mut region[..shift]
        };
        for cell in vacated {
            if let CellContent::Grapheme(id) = cell.content {
                grapheme_pool::decref_managed(pool, id);
            }
            *cell = blank;
        }
    }

    /// Clear the buffer to a fully transparent state, updating grapheme pool counts.
    ///
    /// Unlike `clear_with_pool(..., Rgba::TRANSPARENT)`, this does not tint the
    /// underlying foreground when composited over another buffer.
    pub fn clear_transparent_with_pool(&mut self, pool: &mut GraphemePool) {
        self.drain_orphaned_graphemes(pool);

        let clear_cell = Cell::transparent();
        if !self.has_graphemes {
            self.cells.fill(clear_cell);
            return;
        }
        for cell in &mut self.cells {
            if let CellContent::Grapheme(id) = cell.content {
                grapheme_pool::decref_managed(pool, id);
            }
            *cell = clear_cell;
        }
        self.has_graphemes = false;
    }

    /// The part of the rectangle that lies on the buffer and inside the
    /// current scissor, as `(x0, y0, x1, y1)` with exclusive ends, or `None`
    /// when nothing is left.
    fn clipped_fill_bounds(&self, x: u32, y: u32, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        let scissor = self.scissor_stack.current();
        if scissor.is_empty() {
            return None;
        }
        let scissor_start_x = scissor.x.max(0) as u32;
        let scissor_start_y = scissor.y.max(0) as u32;
        let scissor_end_x = scissor.x.saturating_add_unsigned(scissor.width).max(0) as u32;
        let scissor_end_y = scissor.y.saturating_add_unsigned(scissor.height).max(0) as u32;

        let x0 = x.min(self.width).max(scissor_start_x);
        let y0 = y.min(self.height).max(scissor_start_y);
        let x1 = x.saturating_add(w).min(self.width).min(scissor_end_x);
        let y1 = y.saturating_add(h).min(self.height).min(scissor_end_y);
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    /// Fill a rectangular region with background color.
    pub fn fill_rect(&mut self, x: u32, y: u32, w: u32, h: u32, bg: Rgba) {
        if w == 0 || h == 0 || self.width == 0 || self.height == 0 {
            return;
        }

        // Upstream parity: commit 0336f49e — skip fill when fully transparent.
        if is_fully_transparent(
            self.opacity_stack.current(),
            Rgba::new(0.0, 0.0, 0.0, 0.0),
            bg,
        ) {
            return;
        }

        let Some((x0, y0, x1, y1)) = self.clipped_fill_bounds(x, y, w, h) else {
            return;
        };

        let opacity = self.opacity_stack.current();
        let needs_blend = opacity < 1.0 || !bg.is_opaque();
        let mut cell = Cell::fill(bg);
        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }

        // Optimized path for opaque fill (erasure) or when alpha is disabled
        if !needs_blend || !self.respect_alpha {
            let row_width = self.width as usize;
            for row in y0..y1 {
                let row_start = row as usize * row_width;
                let start = row_start + x0 as usize;
                let end = row_start + x1 as usize;
                // Span repair at the fill boundary (upstream #837 / PR #791):
                // an opaque fill that cuts a double-width glyph must blank the
                // surviving half outside the filled region.
                let left_old = self.cells[start].content;
                if left_old.is_continuation() {
                    self.repair_wide_span(x0, row, left_old, CellContent::Empty);
                }
                let right_old = self.cells[end - 1].content;
                if right_old.is_continuation() || right_old.display_width() > 1 {
                    self.repair_wide_span(x1 - 1, row, right_old, CellContent::Empty);
                }
                if self.has_graphemes {
                    for idx in start..end {
                        let old_content = self.cells[idx].content;
                        if old_content != cell.content {
                            self.orphan_displaced_content(old_content);
                        }
                        self.cells[idx] = cell;
                    }
                } else {
                    self.cells[start..end].fill(cell);
                }
            }
            return;
        }

        // Blending path for transparent fill (overlay/tint)
        let row_width = self.width as usize;
        for row in y0..y1 {
            let row_start = row as usize * row_width;
            for col in x0..x1 {
                let dest_idx = row_start + col as usize;
                let old_content = self.cells[dest_idx].content;
                let mut new_cell = blend_cell_over(cell, &self.cells[dest_idx], None);
                new_cell.contrast_blank_fg();
                if old_content != new_cell.content {
                    self.orphan_displaced_content(old_content);
                }
                self.cells[dest_idx] = new_cell;
            }
        }
    }

    /// Fill a rectangle as [`Self::fill_rect`] does, but a translucent fill
    /// replaces every covered glyph with a blank instead of keeping it. A
    /// wide glyph that the rectangle covers only in part loses its other
    /// half as well, so no glyph crosses the edge. As upstream
    /// `fillRectClipWideGraphemes` (PR #791).
    pub fn fill_rect_clip_wide_graphemes(&mut self, x: u32, y: u32, w: u32, h: u32, bg: Rgba) {
        let opacity = self.opacity_stack.current();
        if w == 0 || h == 0 || bg.a <= 0.0 || opacity <= 0.0 {
            return;
        }
        if (opacity >= 1.0 && bg.is_opaque()) || !self.respect_alpha {
            self.fill_rect(x, y, w, h, bg);
            return;
        }
        let Some((x0, y0, x1, y1)) = self.clipped_fill_bounds(x, y, w, h) else {
            return;
        };
        let mut cell = Cell::fill(bg);
        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }
        for row in y0..y1 {
            for col in x0..x1 {
                let Some(idx) = self.cell_index(col, row) else {
                    continue;
                };
                let old_content = self.cells[idx].content;
                let mut new_cell = cell.blend_over_replacing_glyph(&self.cells[idx]);
                new_cell.contrast_blank_fg();
                if old_content != new_cell.content {
                    self.orphan_displaced_content(old_content);
                }
                self.cells[idx] = new_cell;
                self.repair_wide_span(col, row, old_content, new_cell.content);
            }
        }
    }

    /// Fill a box's background so that its edge never cuts a wide glyph.
    ///
    /// An opaque fill, or a translucent one whose outer ring of cells holds
    /// no wide glyph, is a plain [`Self::fill_rect`]. Otherwise the ring is
    /// filled with [`Self::fill_rect_clip_wide_graphemes`] and the interior
    /// with [`Self::fill_rect`], so glyphs wholly inside the box stay and
    /// none is drawn across its edge. The ring is that of the visible part,
    /// after the buffer edge and the scissor. A visible part narrower or
    /// shorter than three cells has no interior and is a plain fill. As
    /// upstream `Box.renderFill` (PR #791).
    pub fn fill_box_rect(&mut self, x: u32, y: u32, w: u32, h: u32, bg: Rgba) {
        let opacity = self.opacity_stack.current();
        let translucent = self.respect_alpha && (opacity < 1.0 || !bg.is_opaque());
        let Some((x0, y0, x1, y1)) = self.clipped_fill_bounds(x, y, w, h) else {
            return;
        };
        let (cw, ch) = (x1 - x0, y1 - y0);
        if !translucent || cw <= 2 || ch <= 2 || !self.ring_holds_wide_glyph(x0, y0, x1, y1) {
            self.fill_rect(x, y, w, h, bg);
            return;
        }
        self.fill_rect_clip_wide_graphemes(x0, y0, cw, 1, bg);
        self.fill_rect_clip_wide_graphemes(x0, y1 - 1, cw, 1, bg);
        self.fill_rect_clip_wide_graphemes(x0, y0 + 1, 1, ch - 2, bg);
        self.fill_rect_clip_wide_graphemes(x1 - 1, y0 + 1, 1, ch - 2, bg);
        self.fill_rect(x0 + 1, y0 + 1, cw - 2, ch - 2, bg);
    }

    /// Whether any cell on the outer ring of `(x0, y0)..(x1, y1)` is part of
    /// a wide glyph.
    fn ring_holds_wide_glyph(&self, x0: u32, y0: u32, x1: u32, y1: u32) -> bool {
        let is_wide = |col: u32, row: u32| {
            self.cell_index(col, row).is_some_and(|idx| {
                let content = self.cells[idx].content;
                content.is_continuation() || content_columns(content) > 1
            })
        };
        (x0..x1).any(|col| is_wide(col, y0) || is_wide(col, y1 - 1))
            || (y0 + 1..y1.saturating_sub(1)).any(|row| is_wide(x0, row) || is_wide(x1 - 1, row))
    }

    /// Fill a rectangular region with background color, updating grapheme pool counts.
    pub fn fill_rect_with_pool(
        &mut self,
        pool: &mut GraphemePool,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        bg: Rgba,
    ) {
        if w == 0 || h == 0 || self.width == 0 || self.height == 0 {
            return;
        }

        // Upstream parity: commit 0336f49e — skip fill when fully transparent.
        if is_fully_transparent(
            self.opacity_stack.current(),
            Rgba::new(0.0, 0.0, 0.0, 0.0),
            bg,
        ) {
            return;
        }

        let Some((x0, y0, x1, y1)) = self.clipped_fill_bounds(x, y, w, h) else {
            return;
        };

        let opacity = self.opacity_stack.current();
        let needs_blend = opacity < 1.0 || !bg.is_opaque();
        let mut cell = Cell::fill(bg);
        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }

        let row_width = self.width as usize;

        // Optimized path for opaque fill (erasure) or when alpha is disabled
        if !needs_blend || !self.respect_alpha {
            for row in y0..y1 {
                let row_start = row as usize * row_width;
                // Span repair at the fill boundary (upstream #837 / PR #791):
                // an opaque fill that cuts a double-width glyph must blank the
                // surviving half outside the filled region.
                let left_old = self.cells[row_start + x0 as usize].content;
                if left_old.is_continuation() {
                    self.repair_wide_span(x0, row, left_old, CellContent::Empty);
                }
                let right_old = self.cells[row_start + (x1 - 1) as usize].content;
                if right_old.is_continuation() || right_old.display_width() > 1 {
                    self.repair_wide_span(x1 - 1, row, right_old, CellContent::Empty);
                }
                for col in x0..x1 {
                    let idx = row_start + col as usize;
                    if let CellContent::Grapheme(id) = self.cells[idx].content {
                        grapheme_pool::decref_managed(pool, id);
                    }
                    self.cells[idx] = cell;
                }
            }
            self.drain_orphaned_graphemes(pool);
            return;
        }

        // Blending path for transparent fill (overlay/tint)
        for row in y0..y1 {
            let row_start = row as usize * row_width;
            for col in x0..x1 {
                let dest_idx = row_start + col as usize;
                let dest_cell = &mut self.cells[dest_idx];
                let old_content = dest_cell.content;
                let mut new_cell = blend_cell_over(cell, dest_cell, Some(pool));
                new_cell.contrast_blank_fg();
                let new_content = new_cell.content;

                if old_content != new_content {
                    if let CellContent::Grapheme(id) = old_content {
                        grapheme_pool::decref_managed(pool, id);
                    }
                }

                *dest_cell = new_cell;
            }
        }
    }

    /// Set the extended style (underline shape and color, overline) of every
    /// cell in a rectangle, respecting the buffer bounds and scissor.
    ///
    /// Content, colors, and attributes are left unchanged, so this decorates
    /// text already drawn. Pass [`ExtendedStyle::NONE`] to remove the
    /// decoration.
    pub fn set_extended_style(&mut self, x: u32, y: u32, w: u32, h: u32, ext: ExtendedStyle) {
        let x1 = x.saturating_add(w).min(self.width);
        let y1 = y.saturating_add(h).min(self.height);
        let scissor = self.scissor_stack.current();
        if scissor.is_empty() {
            return;
        }
        let x0 = x.max(scissor.x.max(0) as u32);
        let y0 = y.max(scissor.y.max(0) as u32);
        let x1 = x1.min(scissor.x.saturating_add_unsigned(scissor.width).max(0) as u32);
        let y1 = y1.min(scissor.y.saturating_add_unsigned(scissor.height).max(0) as u32);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let row_width = self.width as usize;
        for row in y0..y1 {
            let row_start = row as usize * row_width;
            for cell in &mut self.cells[row_start + x0 as usize..row_start + x1 as usize] {
                cell.ext = ext;
            }
        }
    }

    /// Draw text at position with style.
    ///
    /// Multi-codepoint graphemes are safe by default and remain resolvable during
    /// presentation. Use [`Self::draw_text_with_pool`] when you need explicit pool
    /// ownership for advanced buffer-sharing workflows.
    pub fn draw_text(&mut self, x: u32, y: u32, text: &str, style: Style) {
        text_drawing::draw_text(self, x, y, text, style);
    }

    /// Draw text aligned within a field, using display width rather than
    /// byte length to compute the start column.
    ///
    /// `x` is the field's starting column and `width` is the field's width
    /// in terminal columns. See [`Align`] for the alignment options.
    pub fn draw_text_aligned(
        &mut self,
        x: u32,
        y: u32,
        width: u32,
        text: &str,
        align: Align,
        style: Style,
    ) {
        text_drawing::draw_text_aligned(self, x, y, width, text, align, style);
    }

    /// Draw text fitted to at most `max_width` display columns without cutting
    /// inside a grapheme cluster, optionally ending with `…` on truncation.
    ///
    /// Returns the drawn width in terminal columns. Callers passing untrusted
    /// terminal strings should sanitize first or use
    /// [`Self::draw_text_fitted_sanitized`].
    pub fn draw_text_fitted(
        &mut self,
        x: u32,
        y: u32,
        text: &str,
        max_width: u32,
        ellipsis: bool,
        style: Style,
    ) -> u32 {
        text_drawing::draw_text_fitted(self, x, y, text, max_width, ellipsis, style)
    }

    /// Sanitize raw terminal escape sequences from `text`, fit it to at most
    /// `max_width` display columns without cutting inside a grapheme cluster,
    /// draw it, and return the drawn width in terminal columns.
    pub fn draw_text_fitted_sanitized(
        &mut self,
        x: u32,
        y: u32,
        text: &str,
        max_width: u32,
        ellipsis: bool,
        style: Style,
    ) -> u32 {
        text_drawing::draw_text_fitted_sanitized(self, x, y, text, max_width, ellipsis, style)
    }

    /// Draw text at position, allocating grapheme IDs from the pool.
    ///
    /// This version properly allocates multi-codepoint graphemes (emoji, ZWJ sequences)
    /// in the pool, allowing them to be resolved during rendering.
    pub fn draw_text_with_pool(
        &mut self,
        pool: &mut crate::grapheme_pool::GraphemePool,
        x: u32,
        y: u32,
        text: &str,
        style: Style,
    ) {
        text_drawing::draw_text_with_pool(self, pool, x, y, text, style);
    }

    /// Draw a single grapheme at position, allocating from pool if needed.
    pub fn draw_char_with_pool(
        &mut self,
        pool: &mut crate::grapheme_pool::GraphemePool,
        x: u32,
        y: u32,
        grapheme: &str,
        style: Style,
    ) {
        text_drawing::draw_char_with_pool(self, pool, x, y, grapheme, style);
    }

    /// Draw a box border.
    pub fn draw_box(&mut self, x: u32, y: u32, w: u32, h: u32, style: BoxStyle) {
        text_drawing::draw_box(self, x, y, w, h, style);
    }

    /// Draw a box border with extended options.
    pub fn draw_box_with_options(&mut self, x: u32, y: u32, w: u32, h: u32, options: BoxOptions) {
        text_drawing::draw_box_with_options(self, x, y, w, h, options);
    }

    /// Draw a text buffer view to this buffer.
    ///
    /// This is a convenience method that calls [`TextBufferView::render_to`].
    /// For rendering with grapheme pool support, use [`Self::draw_text_buffer_view_with_pool`].
    ///
    /// # Arguments
    /// * `view` - The text buffer view to render
    /// * `x`, `y` - Destination position in the buffer
    pub fn draw_text_buffer_view(&mut self, view: &TextBufferView<'_>, x: i32, y: i32) {
        view.render_to(self, x, y);
    }

    /// Draw a text buffer view to this buffer with grapheme pool support.
    ///
    /// This is a convenience method that calls [`TextBufferView::render_to_with_pool`].
    pub fn draw_text_buffer_view_with_pool(
        &mut self,
        view: &TextBufferView<'_>,
        pool: &mut GraphemePool,
        x: i32,
        y: i32,
    ) {
        view.render_to_with_pool(self, pool, x, y);
    }

    /// Draw an editor view to this buffer.
    ///
    /// This is a convenience method that calls [`EditorView::render_to`].
    ///
    /// # Arguments
    /// * `view` - The editor view to render
    /// * `x`, `y` - Destination position in the buffer
    /// * `width`, `height` - Dimensions of the rendering area
    pub fn draw_editor_view(
        &mut self,
        view: &mut EditorView,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    ) {
        view.render_to(self, x, y, width, height);
    }

    // Scissor stack operations

    /// Push a scissor rectangle onto the stack.
    pub fn push_scissor(&mut self, rect: ClipRect) {
        self.scissor_stack.push(rect);
    }

    /// Pop the top scissor rectangle.
    pub fn pop_scissor(&mut self) {
        self.scissor_stack.pop();
    }

    /// Clear the scissor stack.
    pub fn clear_scissors(&mut self) {
        self.scissor_stack.clear();
    }

    /// Return the current effective scissor clip rectangle.
    #[must_use]
    pub fn current_scissor(&self) -> ClipRect {
        self.scissor_stack.current()
    }

    // Opacity stack operations

    /// Push an opacity value onto the stack.
    pub fn push_opacity(&mut self, opacity: f32) {
        self.opacity_stack.push(opacity);
    }

    /// Pop the top opacity value.
    pub fn pop_opacity(&mut self) {
        self.opacity_stack.pop();
    }

    /// Get the current combined opacity.
    #[must_use]
    pub fn current_opacity(&self) -> f32 {
        self.opacity_stack.current()
    }

    /// Run `draw` with its origin at a signed position in this buffer.
    ///
    /// `draw` receives a target buffer and the column and row to draw at.
    /// A non-negative origin passes this buffer and the origin straight
    /// through. A negative origin runs `draw` at `(0, 0)` in a scratch buffer
    /// laid over this one: the scratch starts as a copy of the cells beneath
    /// it, carries this buffer's scissor, opacity and alpha mode, and clips
    /// every draw to the cells that lie on this buffer. Its on-buffer cells
    /// then replace the originals. Each draw therefore blends, overwrites,
    /// clips torn wide characters and releases grapheme references exactly
    /// as it would here, and the cells left of column 0 or above row 0 are
    /// not drawn. `width` and `height` bound the scratch buffer; size the
    /// node from this buffer before calling, because `draw` may receive the
    /// scratch buffer.
    pub(crate) fn draw_at_signed_origin(
        &mut self,
        left: i32,
        top: i32,
        width: u32,
        height: u32,
        draw: impl FnOnce(&mut OptimizedBuffer, u32, u32),
    ) {
        if let (Ok(x), Ok(y)) = (u32::try_from(left), u32::try_from(top)) {
            draw(self, x, y);
            return;
        }
        // Only the part from the origin to this buffer's far edge can show.
        let reach = |origin: i32, size: u32, extent: u32| {
            let far = i64::from(extent) - i64::from(origin);
            u32::try_from(far.clamp(0, i64::from(size))).unwrap_or(0)
        };
        // The scratch columns and rows before these lie off this buffer.
        let skip = |origin: i32| u32::try_from(-i64::from(origin.min(0))).unwrap_or(u32::MAX);
        let (skip_x, skip_y) = (skip(left), skip(top));
        let scratch_width = reach(left, width, self.width);
        let scratch_height = reach(top, height, self.height);
        if scratch_width <= skip_x || scratch_height <= skip_y {
            return;
        }
        let mut scratch = OptimizedBuffer::new(scratch_width, scratch_height);
        scratch.respect_alpha = self.respect_alpha;
        scratch.has_graphemes = self.has_graphemes;
        let (scratch_width, scratch_height) = (scratch.width, scratch.height);
        let row_length = self.width as usize;
        let on_buffer = |sx: u32, sy: u32| {
            let x = usize::try_from(i64::from(sx) + i64::from(left)).ok()?;
            let y = usize::try_from(i64::from(sy) + i64::from(top)).ok()?;
            Some(y * row_length + x)
        };
        let scratch_index = |sx: u32, sy: u32| sy as usize * scratch_width as usize + sx as usize;
        for sy in skip_y..scratch_height {
            for sx in skip_x..scratch_width {
                if let Some(index) = on_buffer(sx, sy) {
                    scratch.cells[scratch_index(sx, sy)] = self.cells[index];
                }
            }
        }
        scratch.scissor_stack.push(ClipRect::new(
            i32::try_from(skip_x).unwrap_or(i32::MAX),
            i32::try_from(skip_y).unwrap_or(i32::MAX),
            scratch_width - skip_x,
            scratch_height - skip_y,
        ));
        let clip = self.scissor_stack.current();
        scratch.scissor_stack.push(ClipRect::new(
            clip.x.saturating_sub(left),
            clip.y.saturating_sub(top),
            clip.width,
            clip.height,
        ));
        scratch.opacity_stack.push(self.opacity_stack.current());

        draw(&mut scratch, 0, 0);

        for sy in skip_y..scratch_height {
            for sx in skip_x..scratch_width {
                if let Some(index) = on_buffer(sx, sy) {
                    self.cells[index] = std::mem::replace(
                        &mut scratch.cells[scratch_index(sx, sy)],
                        Cell::clear(Rgba::TRANSPARENT),
                    );
                }
            }
        }
        self.has_graphemes |= scratch.has_graphemes;
        self.orphaned_graphemes
            .append(&mut scratch.orphaned_graphemes);
    }

    /// Draw another buffer onto this one.
    pub fn draw_buffer(&mut self, x: i32, y: i32, src: &OptimizedBuffer) {
        self.draw_buffer_region(x, y, src, 0, 0, src.width, src.height, true);
    }

    /// Draw another buffer onto this one, updating grapheme pool counts.
    pub fn draw_buffer_with_pool(
        &mut self,
        pool: &mut GraphemePool,
        x: i32,
        y: i32,
        src: &OptimizedBuffer,
    ) {
        self.draw_buffer_region_with_pool(pool, x, y, src, 0, 0, src.width, src.height, true);
    }
}
