use super::super::{
    Cell, CellContent, GraphemePool, OptimizedBuffer, Rgba, blend_cell_over, bound_allocation,
    content_columns, is_fully_transparent, opacity_is_transparent,
};
use crate::grapheme_pool;

/// Locate the head cell of a continuation cell at `(sx, src_row)` in `src` so a
/// left-clipped wide glyph turns into a styled blank carrying its head's
/// `fg`, `bg`, `fg_intent`, `bg_intent`, and `attributes` (upstream PR #1838).
fn continuation_head_cell(src: &OptimizedBuffer, src_row: usize, sx: u32) -> Option<Cell> {
    let mut cx = sx as usize;
    while cx > 0 {
        cx -= 1;
        let cell = src.cells.get(src_row.checked_add(cx)?)?;
        if !cell.content.is_continuation() {
            return Some(*cell);
        }
    }
    None
}

impl OptimizedBuffer {
    /// Draw a region of another buffer onto this one.
    #[allow(clippy::similar_names)] // dest_x_start/dest_y_start are standard coordinate names
    pub fn draw_buffer_region(
        &mut self,
        x: i32,
        y: i32,
        src: &OptimizedBuffer,
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
        respect_alpha: bool,
    ) {
        // Upstream parity: commit 0336f49e — skip composite when our stack opacity is zero.
        if opacity_is_transparent(self.opacity_stack.current()) {
            return;
        }

        // Clamp source region to source buffer dimensions
        let copy_w = src_w.min(src.width.saturating_sub(src_x));
        let copy_h = src_h.min(src.height.saturating_sub(src_y));

        if copy_w == 0 || copy_h == 0 {
            return;
        }

        // Calculate destination intersection with this buffer
        let dest_x_start = x.max(0) as u32;
        let dest_y_start = y.max(0) as u32;
        let dest_x_end = (x.saturating_add(copy_w as i32))
            .max(0)
            .min(self.width as i32) as u32;
        let dest_y_end = (y.saturating_add(copy_h as i32))
            .max(0)
            .min(self.height as i32) as u32;

        if dest_x_start >= dest_x_end || dest_y_start >= dest_y_end {
            return;
        }

        let scissor = self.scissor_stack.current();
        if scissor.is_empty() {
            return;
        }
        let max_w = i32::try_from(self.width).unwrap_or(i32::MAX);
        let max_h = i32::try_from(self.height).unwrap_or(i32::MAX);
        let vis_x0 = scissor.x.max(0).min(max_w) as u32;
        let vis_y0 = scissor.y.max(0).min(max_h) as u32;
        let vis_x1 = scissor
            .x
            .saturating_add_unsigned(scissor.width)
            .max(0)
            .min(max_w) as u32;
        let vis_y1 = scissor
            .y
            .saturating_add_unsigned(scissor.height)
            .max(0)
            .min(max_h) as u32;
        let dest_x_start = dest_x_start.max(vis_x0);
        let dest_y_start = dest_y_start.max(vis_y0);
        let dest_x_end = dest_x_end.min(vis_x1);
        let dest_y_end = dest_y_end.min(vis_y1);
        if dest_x_start >= dest_x_end || dest_y_start >= dest_y_end {
            return;
        }

        let opacity = self.opacity_stack.current();
        let use_blend = respect_alpha && self.respect_alpha;
        let fast_width = !crate::unicode::has_active_char_overrides();
        let copy_cols = (dest_x_end - dest_x_start) as usize;
        let src_x_base = src_x + (dest_x_start as i32 - x) as u32;

        if opacity >= 1.0 && fast_width && !src.has_graphemes && !self.has_graphemes {
            if !use_blend {
                self.copy_opaque_rows_fast(
                    src,
                    src_x,
                    src_x_base,
                    src_y,
                    x,
                    y,
                    dest_x_start,
                    dest_x_end,
                    dest_y_start,
                    dest_y_end,
                    copy_cols,
                );
                return;
            }
            self.copy_blended_rows_fast(
                src,
                src_x_base,
                src_y,
                y,
                dest_x_start,
                dest_x_end,
                dest_y_start,
                dest_y_end,
                copy_cols,
            );
            return;
        }

        for dest_y in dest_y_start..dest_y_end {
            let sy = src_y + (dest_y as i32 - y) as u32;
            self.copy_row_fallback(
                src,
                src_x,
                x,
                sy,
                dest_y,
                dest_x_start,
                dest_x_end,
                opacity,
                use_blend,
                fast_width,
            );
        }
    }

    #[allow(clippy::too_many_arguments, clippy::similar_names)]
    fn copy_opaque_rows_fast(
        &mut self,
        src: &OptimizedBuffer,
        src_x: u32,
        src_x_base: u32,
        src_y: u32,
        x: i32,
        y: i32,
        dest_x_start: u32,
        dest_x_end: u32,
        dest_y_start: u32,
        dest_y_end: u32,
        copy_cols: usize,
    ) {
        for dest_y in dest_y_start..dest_y_end {
            let sy = src_y + (dest_y as i32 - y) as u32;
            let Some(src_start) = (sy as usize)
                .checked_mul(src.width as usize)
                .and_then(|r| r.checked_add(src_x_base as usize))
            else {
                continue;
            };
            let Some(dest_row) = (dest_y as usize).checked_mul(self.width as usize) else {
                continue;
            };
            let Some(dest_start) = dest_row.checked_add(dest_x_start as usize) else {
                continue;
            };
            let src_end = src_start.saturating_add(copy_cols);
            let dest_end = dest_start.saturating_add(copy_cols);
            if src_end > src.cells.len() || dest_end > self.cells.len() {
                continue;
            }
            let src_slice = &src.cells[src_start..src_end];
            let last_src = src_slice[copy_cols - 1].content;
            let last_src_safe = matches!(last_src, CellContent::Empty | CellContent::Continuation)
                || matches!(last_src, CellContent::Char(c) if c.is_ascii())
                || content_columns(last_src) <= 1;
            let right_dest_safe = dest_x_end >= self.width
                || !self.cells[dest_row + dest_x_end as usize]
                    .content
                    .is_continuation();
            let dest_slice = &mut self.cells[dest_start..dest_end];
            if !src_slice[0].content.is_continuation()
                && last_src_safe
                && !dest_slice[0].content.is_continuation()
                && right_dest_safe
            {
                dest_slice.copy_from_slice(src_slice);
                continue;
            }
            self.copy_row_fallback(
                src,
                src_x,
                x,
                sy,
                dest_y,
                dest_x_start,
                dest_x_end,
                1.0,
                false,
                true,
            );
        }
    }

    #[allow(clippy::too_many_arguments, clippy::similar_names)]
    fn copy_blended_rows_fast(
        &mut self,
        src: &OptimizedBuffer,
        src_x_base: u32,
        src_y: u32,
        y: i32,
        dest_x_start: u32,
        dest_x_end: u32,
        dest_y_start: u32,
        dest_y_end: u32,
        copy_cols: usize,
    ) {
        for dest_y in dest_y_start..dest_y_end {
            let sy = src_y + (dest_y as i32 - y) as u32;
            let Some(src_row) = (sy as usize).checked_mul(src.width as usize) else {
                continue;
            };
            let Some(src_start) = src_row.checked_add(src_x_base as usize) else {
                continue;
            };
            let Some(dest_row) = (dest_y as usize).checked_mul(self.width as usize) else {
                continue;
            };
            let Some(dest_start) = dest_row.checked_add(dest_x_start as usize) else {
                continue;
            };
            let src_end = src_start.saturating_add(copy_cols);
            let dest_end = dest_start.saturating_add(copy_cols);
            if src_end > src.cells.len() || dest_end > self.cells.len() {
                continue;
            }
            let src_slice = &src.cells[src_start..src_end];
            let mut span_open: u32 = 0;
            for offset in 0..copy_cols {
                let src_cell = &src_slice[offset];
                let dest_idx = dest_start + offset;
                if Self::try_blend_ascii_cell(src_cell, &mut self.cells[dest_idx]) {
                    span_open = 0;
                    continue;
                }
                let dest_x = dest_x_start + offset as u32;
                let sx = src_x_base + offset as u32;
                self.blend_single_cell_no_graphemes(
                    src,
                    src_row,
                    src_cell,
                    sx,
                    dest_idx,
                    dest_x,
                    dest_y,
                    dest_x_end,
                    &mut span_open,
                );
            }
        }
    }

    #[inline]
    fn try_blend_ascii_cell(src_cell: &Cell, dest_cell: &mut Cell) -> bool {
        if !matches!(src_cell.content, CellContent::Char(c) if c.is_ascii()) {
            return false;
        }
        if !(matches!(dest_cell.content, CellContent::Empty)
            || matches!(dest_cell.content, CellContent::Char(c) if c.is_ascii()))
        {
            return false;
        }
        if src_cell.fg.a <= 0.0 && src_cell.bg.a <= 0.0 {
            return true;
        }
        if src_cell.fg.a >= 1.0 {
            if src_cell.bg.a >= 1.0 {
                *dest_cell = *src_cell;
                return true;
            }
            if src_cell.bg.a <= 0.0 && src_cell.bg_intent == crate::cell::CellColorIntent::Rgba {
                dest_cell.content = src_cell.content;
                dest_cell.fg = src_cell.fg;
                dest_cell.fg_intent = src_cell.fg_intent;
                dest_cell.attributes = src_cell.attributes;
                dest_cell.ext = src_cell.ext;
                return true;
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments, clippy::similar_names)]
    fn blend_single_cell_no_graphemes(
        &mut self,
        src: &OptimizedBuffer,
        src_row: usize,
        src_cell: &Cell,
        sx: u32,
        dest_idx: usize,
        dest_x: u32,
        dest_y: u32,
        dest_x_end: u32,
        span_open: &mut u32,
    ) {
        let clipped_continuation = src_cell.content.is_continuation() && *span_open == 0;
        let effective_src = if clipped_continuation {
            let mut blank = continuation_head_cell(src, src_row, sx).unwrap_or(*src_cell);
            blank.content = CellContent::Continuation;
            blank
        } else {
            *src_cell
        };
        if is_fully_transparent(1.0, effective_src.fg, effective_src.bg) {
            *span_open = 0;
            return;
        }
        let old_content = self.cells[dest_idx].content;
        let mut new_cell = blend_cell_over(effective_src, &self.cells[dest_idx], None);
        let from_src = !effective_src.content.is_empty();
        let new_single_ascii = matches!(new_cell.content, CellContent::Empty)
            || matches!(new_cell.content, CellContent::Char(c) if c.is_ascii());
        if from_src {
            if clipped_continuation {
                new_cell.content = CellContent::Empty;
            } else if new_cell.content.is_continuation() {
                if *span_open == 0 {
                    new_cell.content = CellContent::Empty;
                } else {
                    *span_open -= 1;
                }
            } else if new_single_ascii {
                *span_open = 0;
            } else {
                self.clip_torn_head(&mut new_cell, dest_x, dest_y, dest_x_end);
                let w = content_columns(new_cell.content);
                *span_open = w.saturating_sub(1);
            }
        } else {
            *span_open = 0;
        }
        let old_single_ascii = matches!(old_content, CellContent::Empty)
            || matches!(old_content, CellContent::Char(c) if c.is_ascii());
        self.cells[dest_idx] = new_cell;
        if !(old_single_ascii && new_single_ascii) {
            self.repair_wide_span(dest_x, dest_y, old_content, new_cell.content);
        }
    }

    #[allow(clippy::too_many_arguments, clippy::similar_names)]
    fn copy_row_fallback(
        &mut self,
        src: &OptimizedBuffer,
        src_x: u32,
        x: i32,
        sy: u32,
        dest_y: u32,
        dest_x_start: u32,
        dest_x_end: u32,
        opacity: f32,
        use_blend: bool,
        fast_width: bool,
    ) {
        // Use checked arithmetic to prevent overflow on large dimensions
        let Some(src_row) = (sy as usize).checked_mul(src.width as usize) else {
            return;
        };
        let Some(dest_row) = (dest_y as usize).checked_mul(self.width as usize) else {
            return;
        };

        // Continuation cells still expected from the last written head;
        // a copied continuation without its head in this call is torn
        // (upstream PR #1006) and lands as a blank instead.
        let mut span_open: u32 = 0;
        for dest_x in dest_x_start..dest_x_end {
            let sx = src_x + (dest_x as i32 - x) as u32;
            let Some(src_idx) = src_row.checked_add(sx as usize) else {
                span_open = 0;
                continue;
            };
            let Some(dest_idx) = dest_row.checked_add(dest_x as usize) else {
                span_open = 0;
                continue;
            };
            // Bounds check for safety
            if src_idx >= src.cells.len() || dest_idx >= self.cells.len() {
                span_open = 0;
                continue;
            }
            let src_cell = &src.cells[src_idx];
            let clipped_continuation = src_cell.content.is_continuation() && span_open == 0;
            let effective_src = if clipped_continuation {
                let mut blank = continuation_head_cell(src, src_row, sx).unwrap_or(*src_cell);
                // Keep `Continuation` through `blend_over` so blending overwrites
                // any underlying glyph, then clear to `Empty` (styled blank).
                blank.content = CellContent::Continuation;
                blank
            } else {
                *src_cell
            };
            // Upstream PR #1810: when not blending (`!use_blend`), copy
            // transparent and translucent cells verbatim (creating
            // transparent holes instead of preserving the destination).
            if use_blend && is_fully_transparent(opacity, effective_src.fg, effective_src.bg) {
                span_open = 0;
                continue;
            }
            let old_content = self.cells[dest_idx].content;
            let mut new_cell = effective_src;
            if opacity < 1.0 {
                new_cell.blend_with_opacity(opacity);
            }
            if use_blend {
                new_cell = blend_cell_over(new_cell, &self.cells[dest_idx], None);
            }
            let from_src = !use_blend || !effective_src.content.is_empty();
            let new_single_ascii = fast_width
                && match new_cell.content {
                    CellContent::Empty => true,
                    CellContent::Char(c) => c.is_ascii(),
                    _ => false,
                };
            if from_src {
                if clipped_continuation {
                    new_cell.content = CellContent::Empty;
                } else if new_cell.content.is_continuation() {
                    if span_open == 0 {
                        new_cell.content = CellContent::Empty;
                    } else {
                        span_open -= 1;
                    }
                } else if new_single_ascii {
                    span_open = 0;
                } else {
                    self.clip_torn_head(&mut new_cell, dest_x, dest_y, dest_x_end);
                    let w = content_columns(new_cell.content);
                    span_open = w.saturating_sub(1);
                }
            } else {
                span_open = 0;
            }
            // The source keeps its own reference, so a copied global
            // grapheme takes one more for this buffer. A displaced global
            // grapheme is released by the next pool-aware call. Local IDs
            // need the caller's pool and are left as they were.
            if old_content != new_cell.content {
                if from_src {
                    if let CellContent::Grapheme(id) = new_cell.content {
                        grapheme_pool::incref_global(id);
                    }
                }
                if let CellContent::Grapheme(id) = old_content {
                    if id.is_global() && grapheme_pool::is_managed(id) {
                        self.orphaned_graphemes.push(id);
                    }
                }
            }
            if new_cell.content.is_grapheme() {
                self.has_graphemes = true;
            }
            let old_single_ascii = fast_width
                && match old_content {
                    CellContent::Empty => true,
                    CellContent::Char(c) => c.is_ascii(),
                    _ => false,
                };
            self.cells[dest_idx] = new_cell;
            if !(old_single_ascii && new_single_ascii) {
                self.repair_wide_span(dest_x, dest_y, old_content, new_cell.content);
            }
        }
    }

    /// Draw a region of another buffer onto this one, updating grapheme pool counts.
    #[allow(clippy::similar_names)] // dest_x_start/dest_y_start are standard coordinate names
    pub fn draw_buffer_region_with_pool(
        &mut self,
        pool: &mut GraphemePool,
        x: i32,
        y: i32,
        src: &OptimizedBuffer,
        src_x: u32,
        src_y: u32,
        src_w: u32,
        src_h: u32,
        respect_alpha: bool,
    ) {
        // Upstream parity: commit 0336f49e — skip composite when our stack opacity is zero.
        if opacity_is_transparent(self.opacity_stack.current()) {
            return;
        }

        // Clamp source region to source buffer dimensions
        let copy_w = src_w.min(src.width.saturating_sub(src_x));
        let copy_h = src_h.min(src.height.saturating_sub(src_y));

        if copy_w == 0 || copy_h == 0 {
            return;
        }

        // Calculate destination intersection with this buffer
        let dest_x_start = x.max(0) as u32;
        let dest_y_start = y.max(0) as u32;
        let dest_x_end = (x.saturating_add(copy_w as i32))
            .max(0)
            .min(self.width as i32) as u32;
        let dest_y_end = (y.saturating_add(copy_h as i32))
            .max(0)
            .min(self.height as i32) as u32;

        if dest_x_start >= dest_x_end || dest_y_start >= dest_y_end {
            return;
        }

        let scissor = self.scissor_stack.current();
        if scissor.is_empty() {
            return;
        }
        let max_w = i32::try_from(self.width).unwrap_or(i32::MAX);
        let max_h = i32::try_from(self.height).unwrap_or(i32::MAX);
        let vis_x0 = scissor.x.max(0).min(max_w) as u32;
        let vis_y0 = scissor.y.max(0).min(max_h) as u32;
        let vis_x1 = scissor
            .x
            .saturating_add_unsigned(scissor.width)
            .max(0)
            .min(max_w) as u32;
        let vis_y1 = scissor
            .y
            .saturating_add_unsigned(scissor.height)
            .max(0)
            .min(max_h) as u32;
        let dest_x_start = dest_x_start.max(vis_x0);
        let dest_y_start = dest_y_start.max(vis_y0);
        let dest_x_end = dest_x_end.min(vis_x1);
        let dest_y_end = dest_y_end.min(vis_y1);
        if dest_x_start >= dest_x_end || dest_y_start >= dest_y_end {
            return;
        }

        let opacity = self.opacity_stack.current();
        let use_blend = respect_alpha && self.respect_alpha;
        let fast_width = !crate::unicode::has_active_char_overrides();

        for dest_y in dest_y_start..dest_y_end {
            let sy = src_y + (dest_y as i32 - y) as u32;
            // Use checked arithmetic to prevent overflow on large dimensions
            let Some(src_row) = (sy as usize).checked_mul(src.width as usize) else {
                continue;
            };
            let Some(dest_row) = (dest_y as usize).checked_mul(self.width as usize) else {
                continue;
            };

            // Continuation cells still expected from the last written head;
            // a copied continuation without its head in this call is torn
            // (upstream PR #1006) and lands as a blank instead.
            let mut span_open: u32 = 0;
            for dest_x in dest_x_start..dest_x_end {
                let sx = src_x + (dest_x as i32 - x) as u32;
                let Some(src_idx) = src_row.checked_add(sx as usize) else {
                    span_open = 0;
                    continue;
                };
                let Some(dest_idx) = dest_row.checked_add(dest_x as usize) else {
                    span_open = 0;
                    continue;
                };
                // Bounds check for safety
                if src_idx >= src.cells.len() || dest_idx >= self.cells.len() {
                    span_open = 0;
                    continue;
                }
                let src_cell = &src.cells[src_idx];
                let clipped_continuation = src_cell.content.is_continuation() && span_open == 0;
                let effective_src = if clipped_continuation {
                    let mut blank = continuation_head_cell(src, src_row, sx).unwrap_or(*src_cell);
                    blank.content = CellContent::Continuation;
                    blank
                } else {
                    *src_cell
                };
                // Upstream PR #1810: when not blending (`!use_blend`), copy
                // transparent and translucent cells verbatim (creating
                // transparent holes instead of preserving the destination).
                if use_blend && is_fully_transparent(opacity, effective_src.fg, effective_src.bg) {
                    span_open = 0;
                    continue;
                }
                let old_content = self.cells[dest_idx].content;
                let mut new_cell = effective_src;
                if opacity < 1.0 {
                    new_cell.blend_with_opacity(opacity);
                }
                if use_blend {
                    new_cell = blend_cell_over(new_cell, &self.cells[dest_idx], Some(pool));
                }

                let new_from_src = !use_blend || !effective_src.content.is_empty();
                let new_single_ascii = fast_width
                    && match new_cell.content {
                        CellContent::Empty => true,
                        CellContent::Char(c) => c.is_ascii(),
                        _ => false,
                    };
                if new_from_src {
                    if clipped_continuation {
                        new_cell.content = CellContent::Empty;
                    } else if new_cell.content.is_continuation() {
                        if span_open == 0 {
                            new_cell.content = CellContent::Empty;
                        } else {
                            span_open -= 1;
                        }
                    } else if new_single_ascii {
                        span_open = 0;
                    } else {
                        // Applied before the incref below so a clipped-away
                        // grapheme head never acquires a reference (PR #1006).
                        self.clip_torn_head(&mut new_cell, dest_x, dest_y, dest_x_end);
                        let w = content_columns(new_cell.content);
                        span_open = w.saturating_sub(1);
                    }
                } else {
                    span_open = 0;
                }
                let new_content = new_cell.content;

                if new_from_src {
                    if let CellContent::Grapheme(id) = new_content {
                        grapheme_pool::incref_managed(pool, id);
                    }
                }

                if old_content != new_content {
                    if let CellContent::Grapheme(id) = old_content {
                        grapheme_pool::decref_managed(pool, id);
                    }
                } else if new_from_src {
                    if let CellContent::Grapheme(id) = new_content {
                        grapheme_pool::decref_managed(pool, id);
                    }
                }

                if new_content.is_grapheme() {
                    self.has_graphemes = true;
                }
                let old_single_ascii = fast_width
                    && match old_content {
                        CellContent::Empty => true,
                        CellContent::Char(c) => c.is_ascii(),
                        _ => false,
                    };
                self.cells[dest_idx] = new_cell;
                if !(old_single_ascii && new_single_ascii) {
                    self.repair_wide_span(dest_x, dest_y, old_content, new_content);
                }
            }
        }
        self.drain_orphaned_graphemes(pool);
    }

    /// Resize buffer, clearing contents.
    ///
    /// The clear happens at the current size too. Upstream's buffer contract
    /// makes a same-size resize do nothing; this crate keeps the clear, by
    /// operator decision of 2026-10-09, because
    /// [`Renderer`](crate::Renderer) relies on it when it reallocates.
    ///
    /// Dimensions are bounded via `bound_allocation` so pathological inputs
    /// cannot trigger a runaway allocation; `cells.len()` always equals
    /// `width * height`.
    ///
    /// The cell storage is reused, so a resize that fits the storage the
    /// buffer already holds does not allocate. Storage is kept after a
    /// shrink, and grows by the `Vec`'s own doubling.
    pub fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = bound_allocation(width, height, std::mem::size_of::<Cell>());
        self.release_global_graphemes();
        self.width = width;
        self.height = height;
        let size = (width as usize).saturating_mul(height as usize);
        self.cells.clear();
        self.cells.resize(size, Cell::clear(Rgba::TRANSPARENT));
        self.shrink_if_oversized();
        self.scissor_stack.clear();
        self.opacity_stack.clear();
        self.respect_alpha = true;
        self.has_graphemes = false;
    }

    /// Release excess heap capacity held by the cell buffer and orphan queue.
    pub fn shrink_to_fit(&mut self) {
        self.cells.shrink_to_fit();
        self.orphaned_graphemes.shrink_to_fit();
    }

    /// Shrink `cells` when peak capacity exceeds 4x the active cell count
    /// (and at least 4,096 cells), keeping up to 2x slack for growth.
    pub(crate) fn shrink_if_oversized(&mut self) {
        let target = self.cells.len().max(1024);
        if self.cells.capacity() > target.saturating_mul(4) {
            self.cells.shrink_to(target.saturating_mul(2));
        }
    }

    /// Add rows at the bottom until the buffer is `height` rows tall,
    /// keeping every existing row. Each new cell is `Cell::clear(bg)`.
    ///
    /// Unlike [`resize`](Self::resize), nothing is cleared and the scissor
    /// and opacity stacks are kept. The height is bounded as in
    /// [`new`](Self::new); a height not above the current one does nothing.
    /// Storage the buffer already holds is reused.
    pub(crate) fn grow_rows(&mut self, height: u32, bg: Rgba) {
        let (_, height) = bound_allocation(self.width, height, std::mem::size_of::<Cell>());
        if height <= self.height {
            return;
        }
        let size = (self.width as usize).saturating_mul(height as usize);
        self.cells.resize(size, Cell::clear(bg));
        self.height = height;
    }

    /// Drop the rows below the first `height`, keeping at least one row.
    ///
    /// A pooled grapheme reference in a dropped cell is queued for the next
    /// pool-aware cleanup, as [`Self::clear_rect_orphaning`] queues one. The
    /// storage is kept, so growing again up to the old height does not
    /// allocate.
    pub(crate) fn truncate_rows(&mut self, height: u32) {
        let height = height.max(1);
        if height >= self.height {
            return;
        }
        let keep = (self.width as usize).saturating_mul(height as usize);
        for idx in keep..self.cells.len() {
            self.orphan_displaced_content(self.cells[idx].content);
        }
        self.cells.truncate(keep);
        self.height = height;
        self.shrink_if_oversized();
    }

    /// Release all grapheme references in this buffer and any queued orphans.
    ///
    /// Replaces released grapheme cells with [`CellContent::Empty`] so repeated
    /// calls or dropping the buffer never double-decrement refcounts.
    pub fn release_graphemes(&mut self, pool: &mut GraphemePool) {
        if self.has_graphemes {
            for cell in &mut self.cells {
                if let CellContent::Grapheme(id) = cell.content {
                    grapheme_pool::decref_managed(pool, id);
                    cell.content = CellContent::Empty;
                }
            }
            self.has_graphemes = false;
        }
        self.drain_orphaned_graphemes(pool);
    }

    /// Resize buffer, clearing contents and releasing grapheme references.
    pub fn resize_with_pool(&mut self, pool: &mut GraphemePool, width: u32, height: u32) {
        self.release_graphemes(pool);
        self.resize(width, height);
    }

    /// Enable or disable alpha blending for blended operations.
    pub fn set_respect_alpha(&mut self, enabled: bool) {
        self.respect_alpha = enabled;
    }

    /// Check whether alpha blending is enabled.
    #[must_use]
    pub fn respect_alpha(&self) -> bool {
        self.respect_alpha
    }

    /// Get raw cell slice.
    #[must_use]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// Whether any cell in the buffer may hold a pooled grapheme.
    #[inline]
    pub(crate) const fn has_graphemes(&self) -> bool {
        self.has_graphemes
    }

    /// Get mutable raw cell slice.
    pub fn cells_mut(&mut self) -> &mut [Cell] {
        self.has_graphemes = true;
        &mut self.cells
    }

    /// Iterate over cells with positions.
    pub fn iter_cells(&self) -> impl Iterator<Item = (u32, u32, &Cell)> {
        self.cells.iter().enumerate().map(|(i, cell)| {
            let x = (i as u32) % self.width;
            let y = (i as u32) / self.width;
            (x, y, cell)
        })
    }
}
