use super::super::{
    Cell, CellContent, GraphemeId, GraphemePool, OpacityStack, OptimizedBuffer, Rgba, ScissorStack,
    blend_incoming_cell, bound_allocation, content_columns, freeze_cell_width_for_active_profile,
    freeze_cell_width_for_active_profile_with_pool, is_fully_transparent,
    release_unstored_with_pool,
};
use crate::grapheme_pool;
use std::borrow::Cow;

impl OptimizedBuffer {
    /// Maximum cell count backing a single buffer, from the ~1 GiB budget.
    pub(crate) const MAX_CELLS: usize = (1usize << 30) / std::mem::size_of::<Cell>();

    /// Create a new buffer with the given dimensions.
    ///
    /// Dimensions are bounded via `bound_allocation` so pathological inputs
    /// cannot trigger a runaway allocation; `cells.len()` always equals
    /// `width * height`. Zero dimensions are clamped to 1.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = bound_allocation(width, height, std::mem::size_of::<Cell>());
        let size = (width as usize).saturating_mul(height as usize);
        Self {
            width,
            height,
            cells: vec![Cell::clear(Rgba::TRANSPARENT); size],
            scissor_stack: ScissorStack::new(),
            opacity_stack: OpacityStack::new(),
            id: String::new(),
            respect_alpha: true,
            orphaned_graphemes: Vec::new(),
            has_graphemes: false,
        }
    }

    /// Create a named buffer.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = id.into();
        self
    }

    /// Configure whether alpha blending is respected on this buffer.
    ///
    /// New buffers default to `true` to preserve existing blending behavior;
    /// pass `false` to match upstream `OptimizedBuffer`'s default of direct
    /// replacement without alpha blending.
    #[must_use]
    pub const fn with_respect_alpha(mut self, enabled: bool) -> Self {
        self.respect_alpha = enabled;
        self
    }

    /// Get buffer dimensions.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Get buffer width.
    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Get buffer height.
    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Get buffer ID.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Estimated byte size of the buffer cell storage.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.cells.len() * std::mem::size_of::<Cell>()
    }

    /// Compute cell index with overflow protection.
    ///
    /// Returns `None` if:
    /// - Coordinates are out of bounds
    /// - Index calculation would overflow
    #[inline]
    pub(super) fn cell_index(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.width || y >= self.height {
            return None;
        }
        // Use checked arithmetic to prevent overflow on large dimensions
        let row_offset = (y as usize).checked_mul(self.width as usize)?;
        let idx = row_offset.checked_add(x as usize)?;
        // Bounds check (should always pass given x/y bounds, but defense in depth)
        if idx < self.cells.len() {
            Some(idx)
        } else {
            None
        }
    }

    /// Get cell at position.
    #[must_use]
    pub fn get(&self, x: u32, y: u32) -> Option<&Cell> {
        self.cell_index(x, y).map(|idx| &self.cells[idx])
    }

    /// Get a cell's text without trimming, normalization, or escaping.
    ///
    /// Empty cells return `" "`; continuation cells return `""`. Use
    /// [`Self::get`] to inspect the original content and display width.
    /// Graphemes use the same pool resolution as the renderer. Local text is
    /// borrowed from `pool`; global text and single characters are owned.
    /// The global pool lock is released before this method returns.
    ///
    /// Returns `None` for out-of-bounds coordinates, placeholders, unknown or
    /// freed slots, and local graphemes when `pool` is `None`.
    ///
    /// # Pool provenance and lifetime
    ///
    /// Callers must keep the buffer's grapheme references live and supply the
    /// matching pool for local IDs, as required by the drawing and rendering
    /// APIs. IDs contain no local-pool identity or generation, so this method
    /// cannot detect a wrong pool or a stale ID whose slot has been reused.
    /// Such IDs can resolve to another allocation's text. Global IDs resolve
    /// through the process-wide pool regardless of the supplied `pool`.
    #[must_use]
    pub fn cell_text<'a>(
        &self,
        x: u32,
        y: u32,
        pool: Option<&'a GraphemePool>,
    ) -> Option<Cow<'a, str>> {
        match self.get(x, y)?.content {
            CellContent::Grapheme(id) => pool.map_or_else(
                || grapheme_pool::resolve_global(id).map(Cow::Owned),
                |pool| grapheme_pool::resolve_managed(pool, id),
            ),
            content => content.as_str_without_pool(),
        }
    }

    /// Get mutable cell at position.
    pub fn get_mut(&mut self, x: u32, y: u32) -> Option<&mut Cell> {
        let idx = self.cell_index(x, y)?;
        self.has_graphemes = true;
        Some(&mut self.cells[idx])
    }

    /// Blank one surviving cell of a torn wide-character span, keeping its paint.
    ///
    /// If the cell held a pooled grapheme, the ID is tracked as orphaned so a
    /// later pool-aware operation releases it.
    fn blank_torn_cell(&mut self, idx: usize) {
        if let CellContent::Grapheme(id) = self.cells[idx].content {
            if grapheme_pool::is_managed(id) {
                self.orphaned_graphemes.push(id);
            }
        }
        self.cells[idx].content = CellContent::Empty;
    }

    fn release_acquired_without_pool(&mut self, id: GraphemeId) {
        if !grapheme_pool::is_managed(id) {
            return;
        }
        if id.is_global() {
            grapheme_pool::decref_global(id);
        } else {
            self.orphaned_graphemes.push(id);
        }
    }

    /// Handle an incoming id that matches the id the target cell already holds.
    ///
    /// A global id is kept, not released: callers copy cells with `get` and
    /// write them back without acquiring a reference, and releasing one could
    /// free a grapheme the cell still shows. A fresh global intern of the same
    /// grapheme into the same cell leaks one reference instead. Caller-pool
    /// ids are released as before. This is the same rule
    /// [`Self::release_unstored_without_pool`] applies to every other write
    /// that does not store its incoming id.
    fn release_duplicate_without_pool(&mut self, id: GraphemeId) {
        if !id.is_global() {
            self.release_acquired_without_pool(id);
        }
    }

    /// Handle an incoming id that a pool-less write did not store.
    ///
    /// The buffer only owns the references it stores. A global id that is not
    /// stored stays with the caller and is not released, because a cell
    /// copied with `get` carries no reference of its own. A width-frozen id
    /// that the buffer interned itself (`frozen`) is released. A caller-pool
    /// id is queued for the next pool-aware cleanup.
    fn release_unstored_without_pool(&mut self, id: GraphemeId, frozen: bool) {
        if frozen || !id.is_global() {
            self.release_acquired_without_pool(id);
        }
    }

    pub(super) fn orphan_displaced_content(&mut self, content: CellContent) {
        if let CellContent::Grapheme(id) = content {
            if grapheme_pool::is_managed(id) {
                self.orphaned_graphemes.push(id);
            }
        }
    }

    /// Repair a wide-character span after the cell at (x, y) changed content.
    ///
    /// Upstream parity: #837 / PR #791 / PR #839 — overwriting one half of a
    /// double-width glyph must not leave the other half behind as a torn head
    /// (which would still render two columns wide) or an orphaned continuation
    /// (which the diff path never repaints). The surviving cells become plain
    /// blanks so the next present repaints them.
    ///
    /// This is model repair, not drawing: it intentionally ignores the scissor
    /// stack, because a torn span is invalid regardless of the current clip.
    pub(super) fn repair_wide_span(&mut self, x: u32, y: u32, old: CellContent, new: CellContent) {
        if old == new || matches!(old, CellContent::Empty) {
            return;
        }
        if let CellContent::Char(c) = old
            && c.is_ascii()
            && !crate::unicode::has_width_overrides()
            && !crate::unicode::has_active_width_profile()
        {
            return;
        }
        if old.is_continuation() {
            // The head to the left lost this continuation cell; blank the
            // whole remaining span.
            let mut hx = x;
            while hx > 0 {
                hx -= 1;
                let Some(idx) = self.cell_index(hx, y) else {
                    break;
                };
                let content = self.cells[idx].content;
                if content.is_continuation() {
                    continue;
                }
                let w = content_columns(content);
                if w > 1 && hx.saturating_add(w) > x {
                    for cx in hx..hx.saturating_add(w).min(self.width) {
                        if cx == x {
                            continue;
                        }
                        if let Some(ci) = self.cell_index(cx, y) {
                            if cx == hx || self.cells[ci].content.is_continuation() {
                                self.blank_torn_cell(ci);
                            }
                        }
                    }
                }
                break;
            }
        } else {
            let w = content_columns(old);
            if w > 1 {
                // The head was replaced; blank its orphaned continuations.
                for cx in (x + 1)..x.saturating_add(w).min(self.width) {
                    let Some(ci) = self.cell_index(cx, y) else {
                        break;
                    };
                    if self.cells[ci].content.is_continuation() {
                        self.blank_torn_cell(ci);
                    } else {
                        break;
                    }
                }
            }
        }
    }

    /// Blank a wide head that cannot render all of its cells in the
    /// destination range.
    ///
    /// Upstream parity: PR #1006 — a copy or scissor edge that cuts a
    /// double-width glyph writes a plain blank instead of a torn head, so the
    /// glyph never paints across the clip edge.
    pub(super) fn clip_torn_head(&self, cell: &mut Cell, x: u32, y: u32, x_end: u32) {
        let w = content_columns(cell.content);
        if w <= 1 {
            return;
        }
        let y_i = i32::try_from(y).unwrap_or(i32::MAX);
        let fits = x.saturating_add(w) <= x_end
            && (x + 1..x + w).all(|cx| {
                let cx_i = i32::try_from(cx).unwrap_or(i32::MAX);
                self.scissor_stack.contains(cx_i, y_i)
            });
        if !fits {
            cell.content = CellContent::Empty;
        }
    }

    /// Set cell at position, respecting scissor and opacity.
    ///
    /// A grapheme id that is stored becomes the buffer's reference. A global
    /// id that is not stored, because the position is clipped or out of
    /// bounds, stays with the caller and is not released. A caller-pool id
    /// that is not stored is queued for the next pool-aware cleanup, and so
    /// are displaced cells. A width-frozen id the buffer interned itself is
    /// released when it is not stored.
    pub fn set(&mut self, x: u32, y: u32, cell: Cell) {
        let acquired = cell.content.grapheme_id();
        if !self.is_visible(x, y) {
            if let Some(id) = acquired {
                self.release_unstored_without_pool(id, false);
            }
            return;
        }

        let Some(idx) = self.cell_index(x, y) else {
            if let Some(id) = acquired {
                self.release_unstored_without_pool(id, false);
            }
            return;
        };
        let profile_active = crate::unicode::has_active_width_profile();
        let opacity = self.opacity_stack.current();
        self.store_visible_cell(x, y, idx, cell, profile_active, opacity);
    }

    /// Store `cell` at `idx`, the already-computed index for `(x, y)`.
    ///
    /// Callers must have already confirmed `(x, y)` is visible (bounds and
    /// scissor) and that `idx == self.cell_index(x, y)`. This is the body of
    /// [`Self::set`] after its visibility check, factored out so a caller
    /// that has already established visibility for a whole row (see
    /// [`Self::composite_row`]) does not pay for it a second time per cell.
    /// The old content at `idx` — whatever it is, including a pooled
    /// grapheme left by a previous write — is orphaned exactly like `set`
    /// would orphan it: this makes no assumption about what was there
    /// before, unlike a shortcut that would only be safe against a cell
    /// already known to hold `CellContent::Empty`.
    ///
    /// `profile_active` and `opacity` are read once by the caller instead of
    /// once per cell: neither the active width profile nor
    /// `self.opacity_stack` changes over the course of one `set` call or one
    /// `composite_row` call, so passing them in avoids a repeated
    /// global-state check and a repeated `self.opacity_stack.current()` call
    /// for every cell `composite_row` writes in a row.
    fn store_visible_cell(
        &mut self,
        x: u32,
        y: u32,
        idx: usize,
        mut cell: Cell,
        profile_active: bool,
        opacity: f32,
    ) {
        let incoming = cell.content.grapheme_id();
        let frozen = if profile_active && incoming.is_none() {
            freeze_cell_width_for_active_profile(&mut cell)
        } else {
            None
        };

        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }

        let old_content = self.cells[idx].content;
        if old_content == cell.content {
            // A reference this call interned is surely fresh, so release it.
            if let Some(id) = frozen {
                self.release_acquired_without_pool(id);
            } else if let Some(id) = incoming {
                self.release_duplicate_without_pool(id);
            }
        } else {
            self.orphan_displaced_content(old_content);
        }
        if incoming.is_some() || frozen.is_some() {
            self.has_graphemes = true;
        }
        self.cells[idx] = cell;
        if old_content != cell.content && !old_content.is_empty() {
            self.repair_wide_span(x, y, old_content, cell.content);
        }
    }

    /// Write a run of cells into row `y` starting at column `x_start`,
    /// equivalent to calling [`Self::set`] once per cell in order but without
    /// the per-cell bounds/scissor recheck or the index division and modulo
    /// `set` needs to handle an arbitrary `(x, y)`.
    ///
    /// When the whole run lands inside the buffer and the current scissor
    /// rect, visibility and the row's starting index are computed once, and
    /// the rest of the row is written by plain increment through
    /// [`Self::store_visible_cell`], which is fully pool-aware: it orphans
    /// whatever content — plain or a pooled grapheme reference — already
    /// sits in each cell, exactly as `set` would. This method makes no
    /// assumption that the target was just cleared; a caller that reuses a
    /// target buffer frame over frame (see
    /// [`crate::surface::SurfaceStack::composite_to_buffer`], its only
    /// caller) still gets correct grapheme-pool bookkeeping for whatever the
    /// previous frame left behind. Any part of the run that falls outside
    /// the buffer or the scissor rect falls back to calling [`Self::set`]
    /// per cell, which stays exactly correct for that rare case.
    pub(crate) fn composite_row(&mut self, y: u32, x_start: u32, cells: &[Cell]) {
        let Ok(len) = u32::try_from(cells.len()) else {
            return;
        };
        if len == 0 {
            return;
        }
        let x_end = x_start.saturating_add(len);

        let fully_visible = y < self.height && {
            let clip = self.scissor_stack.current();
            let y_i = i32::try_from(y).unwrap_or(i32::MAX);
            let x_start_i = i32::try_from(x_start).unwrap_or(i32::MAX);
            let x_end_i = i32::try_from(x_end).unwrap_or(i32::MAX);
            x_end <= self.width
                && y_i >= clip.y
                && y_i < clip.y.saturating_add_unsigned(clip.height)
                && x_start_i >= clip.x
                && x_end_i <= clip.x.saturating_add_unsigned(clip.width)
        };

        if !fully_visible {
            for (i, &cell) in cells.iter().enumerate() {
                self.set(x_start.saturating_add(i as u32), y, cell);
            }
            return;
        }

        let Some(row_base) = self.cell_index(x_start, y) else {
            return;
        };
        let profile_active = crate::unicode::has_active_width_profile();
        let opacity = self.opacity_stack.current();
        if profile_active || opacity < 1.0 || self.row_run_touches_wide_span(row_base, cells) {
            // Width freezing, blending, and wide-span repair are all
            // per-cell and order-dependent, so take the exact `set` path.
            for (offset, &cell) in cells.iter().enumerate() {
                let x = x_start.saturating_add(offset as u32);
                self.store_visible_cell(x, y, row_base + offset, cell, profile_active, opacity);
            }
            return;
        }

        // Fast path: reconcile grapheme-pool references against what the row
        // holds now — release an incoming reference that would duplicate an
        // identical cell, orphan whatever a changed cell displaces — then
        // move the run in one copy. This is the same bookkeeping
        // `store_visible_cell` does per cell, minus the per-cell store.
        for (offset, &cell) in cells.iter().enumerate() {
            if cell.content.is_grapheme() {
                self.has_graphemes = true;
            }
            let old_content = self.cells[row_base + offset].content;
            if old_content == cell.content {
                if let Some(id) = cell.content.grapheme_id() {
                    self.release_duplicate_without_pool(id);
                }
            } else {
                self.orphan_displaced_content(old_content);
            }
        }
        self.cells[row_base..row_base + cells.len()].copy_from_slice(cells);
    }

    /// Whether writing `cells` over the row starting at `row_base` would
    /// change any cell where a wide glyph or its continuation is involved on
    /// either side. Those writes need [`Self::repair_wide_span`], whose
    /// result depends on the order the cells are stored in.
    fn row_run_touches_wide_span(&self, row_base: usize, cells: &[Cell]) -> bool {
        cells.iter().enumerate().any(|(offset, cell)| {
            let old = self.cells[row_base + offset].content;
            old != cell.content
                && (old.is_continuation()
                    || cell.content.is_continuation()
                    || old.display_width() > 1
                    || cell.content.display_width() > 1)
        })
    }

    /// Set cell at position, updating grapheme pool reference counts.
    ///
    /// A grapheme id that is stored becomes the buffer's reference. A global
    /// id that is not stored, because the position is clipped or out of
    /// bounds or the cell already shows the same content, stays with the
    /// caller and is not released. A caller-pool id that is not stored is
    /// released to `pool`. A width-frozen id the buffer interned itself is
    /// released when it is not stored. The displaced content and the
    /// references queued by earlier writes without a pool are released to
    /// `pool`.
    pub fn set_with_pool(&mut self, pool: &mut GraphemePool, x: u32, y: u32, mut cell: Cell) {
        // First, release any orphaned graphemes from non-pool operations
        self.drain_orphaned_graphemes(pool);

        let mut acquired = cell.content.grapheme_id();
        if !self.is_visible(x, y) {
            if let Some(id) = acquired {
                release_unstored_with_pool(pool, id, false);
            }
            return;
        }

        let frozen = acquired.is_none() && {
            acquired = freeze_cell_width_for_active_profile_with_pool(&mut cell, pool);
            acquired.is_some()
        };

        let opacity = self.opacity_stack.current();
        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }

        let Some(idx) = self.cell_index(x, y) else {
            if let Some(id) = acquired {
                release_unstored_with_pool(pool, id, frozen);
            }
            return;
        };
        let old_content = self.cells[idx].content;
        let new_content = cell.content;

        if old_content != new_content {
            if let CellContent::Grapheme(id) = old_content {
                grapheme_pool::decref_managed(pool, id);
            }
        } else if let Some(id) = acquired {
            release_unstored_with_pool(pool, id, frozen);
        }

        if new_content.is_grapheme() {
            self.has_graphemes = true;
        }
        self.cells[idx] = cell;
        self.repair_wide_span(x, y, old_content, new_content);
        self.drain_orphaned_graphemes(pool);
    }

    /// Set cell with alpha blending over existing content.
    ///
    /// A grapheme id that is stored becomes the buffer's reference. A global
    /// id that is not stored, because the position is clipped or out of
    /// bounds, the write is fully transparent, or the blend drops the glyph,
    /// stays with the caller and is not released. A caller-pool id that is
    /// not stored is queued for the next pool-aware cleanup, and so are
    /// displaced cells. A width-frozen id the buffer interned itself is
    /// released when it is not stored.
    pub fn set_blended(&mut self, x: u32, y: u32, mut cell: Cell) {
        let mut acquired = cell.content.grapheme_id();
        if !self.is_visible(x, y) {
            if let Some(id) = acquired {
                self.release_unstored_without_pool(id, false);
            }
            return;
        }

        let opacity = self.opacity_stack.current();
        // Upstream parity: commit 0336f49e - skip fully-transparent draws.
        if is_fully_transparent(opacity, cell.fg, cell.bg) {
            if let Some(id) = acquired {
                self.release_unstored_without_pool(id, false);
            }
            return;
        }
        let frozen = acquired.is_none() && {
            acquired = freeze_cell_width_for_active_profile(&mut cell);
            acquired.is_some()
        };
        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }

        let respect_alpha = self.respect_alpha;
        let Some(idx) = self.cell_index(x, y) else {
            if let Some(id) = acquired {
                self.release_unstored_without_pool(id, frozen);
            }
            return;
        };
        let old_content = self.cells[idx].content;
        let incoming_content = cell.content;
        let new_cell = blend_incoming_cell(cell, &self.cells[idx], respect_alpha, None);
        let new_content = new_cell.content;
        let incoming_stored = new_content == incoming_content && old_content != new_content;
        let duplicate = old_content == incoming_content && new_content == incoming_content;
        if old_content != new_content {
            self.orphan_displaced_content(old_content);
        }
        if !incoming_stored {
            if let Some(id) = acquired {
                if duplicate && !frozen {
                    self.release_duplicate_without_pool(id);
                } else {
                    self.release_unstored_without_pool(id, frozen);
                }
            }
        }
        if new_content.is_grapheme() {
            self.has_graphemes = true;
        }
        self.cells[idx] = new_cell;
        self.repair_wide_span(x, y, old_content, new_content);
    }

    /// Whether [`Self::set_blended`] would drop the glyph of a cell with
    /// these colors at a visible position.
    ///
    /// True when the write is fully transparent, or when the buffer respects
    /// alpha and the cell has a transparent foreground over a visible
    /// background. A caller that interns a grapheme for one write checks this
    /// first, so it does not take a reference the buffer will not store.
    pub(crate) fn set_blended_drops_glyph(&self, fg: Rgba, bg: Rgba) -> bool {
        is_fully_transparent(self.opacity_stack.current(), fg, bg)
            || (self.respect_alpha && fg.a <= 0.0 && bg.a > 0.0)
    }

    /// Set cell with alpha blending over existing content, updating grapheme pool counts.
    ///
    /// A grapheme id that is stored becomes the buffer's reference. A global
    /// id that is not stored, because the position is clipped or out of
    /// bounds, the write is fully transparent, or the blend drops the glyph
    /// or leaves the same content, stays with the caller and is not
    /// released. A caller-pool id that is not stored is released to `pool`.
    /// A width-frozen id the buffer interned itself is released when it is
    /// not stored. The displaced content and the references queued by
    /// earlier writes without a pool are released to `pool`.
    pub fn set_blended_with_pool(
        &mut self,
        pool: &mut GraphemePool,
        x: u32,
        y: u32,
        mut cell: Cell,
    ) {
        // First, release any orphaned graphemes from non-pool operations
        self.drain_orphaned_graphemes(pool);

        let mut acquired = cell.content.grapheme_id();
        if !self.is_visible(x, y) {
            if let Some(id) = acquired {
                release_unstored_with_pool(pool, id, false);
            }
            return;
        }

        let opacity = self.opacity_stack.current();
        // Upstream parity: commit 0336f49e — skip fully-transparent draws.
        if is_fully_transparent(opacity, cell.fg, cell.bg) {
            if let Some(id) = acquired {
                release_unstored_with_pool(pool, id, false);
            }
            return;
        }
        let frozen = acquired.is_none() && {
            acquired = freeze_cell_width_for_active_profile_with_pool(&mut cell, pool);
            acquired.is_some()
        };
        if opacity < 1.0 {
            cell.blend_with_opacity(opacity);
        }

        let respect_alpha = self.respect_alpha;
        let Some(idx) = self.cell_index(x, y) else {
            if let Some(id) = acquired {
                release_unstored_with_pool(pool, id, frozen);
            }
            return;
        };
        let old_content = self.cells[idx].content;
        let incoming_content = cell.content;
        let new_cell = blend_incoming_cell(cell, &self.cells[idx], respect_alpha, Some(pool));
        let new_content = new_cell.content;
        let incoming_stored = new_content == incoming_content && old_content != new_content;

        if old_content != new_content {
            if let CellContent::Grapheme(id) = old_content {
                grapheme_pool::decref_managed(pool, id);
            }
        }
        if !incoming_stored {
            if let Some(id) = acquired {
                release_unstored_with_pool(pool, id, frozen);
            }
        }

        if new_content.is_grapheme() {
            self.has_graphemes = true;
        }
        self.cells[idx] = new_cell;
        self.repair_wide_span(x, y, old_content, new_content);
        self.drain_orphaned_graphemes(pool);
    }

    /// Check if position is within current scissor rect.
    pub(crate) fn is_visible(&self, x: u32, y: u32) -> bool {
        if x >= self.width || y >= self.height {
            return false;
        }
        // M1: saturating conversion for dimensions > i32::MAX (only relevant
        // for buffers larger than any practical terminal).
        let sx = i32::try_from(x).unwrap_or(i32::MAX);
        let sy = i32::try_from(y).unwrap_or(i32::MAX);
        self.scissor_stack.contains(sx, sy)
    }

    /// Release any orphaned graphemes that were overwritten by non-pool operations.
    ///
    /// When `set()` or `set_blended()` overwrites a cell containing a pooled grapheme,
    /// the grapheme ID is tracked but not immediately released (since no pool is
    /// available). This method decrements the reference count for all such orphans.
    ///
    /// Called automatically by pool-aware methods like [`Self::clear_with_pool`] and
    /// [`Self::set_with_pool`].
    pub fn drain_orphaned_graphemes(&mut self, pool: &mut GraphemePool) {
        for id in self.orphaned_graphemes.drain(..) {
            grapheme_pool::decref_managed(pool, id);
        }
        if self.orphaned_graphemes.capacity() > 1024 {
            self.orphaned_graphemes = Vec::new();
        }
    }

    /// Release all global grapheme references currently held in `cells` and
    /// `orphaned_graphemes` without touching caller-owned local pool IDs.
    pub(super) fn release_global_graphemes(&mut self) {
        if self.has_graphemes {
            crate::grapheme_pool::decref_global_iter(self.cells.iter().filter_map(|cell| {
                match cell.content {
                    CellContent::Grapheme(id) if id.is_global() => Some(id),
                    _ => None,
                }
            }));
        }
        self.drain_global_orphaned_graphemes();
    }

    /// Clear entire buffer with background color.
    ///
    /// Global grapheme references owned by this buffer are released so
    /// process-global pool slots do not leak; local caller-pool IDs are not
    /// touched — use [`Self::clear_with_pool`] when the buffer holds
    /// caller-pool graphemes.
    pub fn clear(&mut self, bg: Rgba) {
        self.release_global_graphemes();
        // Create the clear cell once and fill the entire buffer
        // This is more efficient than creating Cell::clear(bg) per cell
        let clear_cell = Cell::clear(bg);
        self.cells.fill(clear_cell);
        self.has_graphemes = false;
    }

    /// Drain any orphaned global grapheme references accumulated by non-pool
    /// clears (such as headless damaged-row band repaints) so the vector stays
    /// bounded and global refcounts do not leak.
    pub(crate) fn drain_global_orphaned_graphemes(&mut self) {
        if self.orphaned_graphemes.is_empty() {
            return;
        }
        let mut remaining = Vec::new();
        let orphans = std::mem::take(&mut self.orphaned_graphemes);
        crate::grapheme_pool::decref_global_iter(orphans.into_iter().filter(|id| {
            if id.is_global() {
                true
            } else {
                remaining.push(*id);
                false
            }
        }));
        self.orphaned_graphemes = remaining;
    }

    /// Copy complete rows `[y0, y1)` from `src` into `self` (same dimensions),
    /// updating both local and global grapheme pool reference counts
    /// (GH #32 / upstream PR #1810).
    pub(crate) fn copy_rows_from_with_pool(
        &mut self,
        pool: &mut GraphemePool,
        src: &Self,
        y0: u32,
        y1: u32,
    ) {
        if self.width != src.width || self.height != src.height {
            return;
        }
        let start_row = y0.min(self.height);
        let end_row = y1.min(self.height);
        if start_row >= end_row {
            return;
        }
        let row_w = self.width as usize;
        let start = start_row as usize * row_w;
        let end = end_row as usize * row_w;
        if !self.has_graphemes && !src.has_graphemes {
            self.cells[start..end].copy_from_slice(&src.cells[start..end]);
            return;
        }
        for idx in start..end {
            let new_cell = src.cells[idx];
            let old_content = self.cells[idx].content;
            if old_content != new_cell.content {
                if let CellContent::Grapheme(id) = new_cell.content {
                    crate::grapheme_pool::incref_managed(pool, id);
                }
                if let CellContent::Grapheme(id) = old_content {
                    crate::grapheme_pool::decref_managed(pool, id);
                }
            }
            if new_cell.content.is_grapheme() {
                self.has_graphemes = true;
            }
            self.cells[idx] = new_cell;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn with_respect_alpha_false_replaces_while_default_blends() -> Result<(), &'static str> {
        let mut opaque_mode = OptimizedBuffer::new(2, 1).with_respect_alpha(false);
        assert!(!opaque_mode.respect_alpha());
        opaque_mode.set(0, 0, Cell::clear(Rgba::RED));
        opaque_mode.set_blended(0, 0, Cell::clear(Rgba::new(0.0, 1.0, 0.0, 0.5)));
        let replaced = opaque_mode.get(0, 0).ok_or("missing cell (0, 0)")?;
        assert!((replaced.bg.g - 1.0).abs() < 1e-6);
        assert!(replaced.bg.r.abs() < 1e-6);

        // Negative control: default OptimizedBuffer has respect_alpha = true and blends red+green.
        let mut blended_mode = OptimizedBuffer::new(2, 1);
        assert!(blended_mode.respect_alpha());
        blended_mode.set(0, 0, Cell::clear(Rgba::RED));
        blended_mode.set_blended(0, 0, Cell::clear(Rgba::new(0.0, 1.0, 0.0, 0.5)));
        let blended = blended_mode
            .get(0, 0)
            .ok_or("missing blended cell (0, 0)")?;
        assert!(blended.bg.r > 0.0);
        assert!(blended.bg.g > 0.0);
        Ok(())
    }
}
