//! Hit testing grid for mouse events.

use super::Rect;

/// A retained registry of hit regions keyed by widget ID.
///
/// Unlike [`HitGrid`], which rasterizes every registered area into a per-cell
/// backing store, `HitRegion` keeps the original rectangles. Registration is
/// O(1) and [`HitRegion::hit_test`] walks the regions in reverse registration
/// order so the most recently registered region wins on overlap — matching
/// `HitGrid`'s "later registration wins" semantics.
///
/// This is the structure the retained API wants: widgets keep stable
/// rectangular bounds across frames, point-in-rect testing needs no backing
/// allocation proportional to screen area, and the original [`Rect`] of a hit
/// is recoverable (not just its ID). Callers that need per-cell click-through
/// compositing across layers should still use [`HitGrid`].
#[derive(Clone, Debug, Default)]
pub struct HitRegion {
    /// (id, rect) pairs in registration order; last match wins on overlap.
    regions: Vec<(u32, Rect)>,
}

impl HitRegion {
    /// Create an empty hit-region registry.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            regions: Vec::new(),
        }
    }

    /// Register a rectangular hit region for `id`.
    ///
    /// Empty rectangles (zero width or height) are ignored — they can never be
    /// hit, so storing them would only slow `hit_test` down. The same `id` may
    /// be registered multiple times (e.g. a widget spanning disjoint rects).
    pub fn register(&mut self, id: u32, rect: Rect) {
        if rect.is_empty() {
            return;
        }
        self.regions.push((id, rect));
    }

    /// Test which ID is at a position, preferring the most recently registered
    /// region on overlap.
    #[must_use]
    pub fn hit_test(&self, x: u32, y: u32) -> Option<u32> {
        self.regions
            .iter()
            .rev()
            .find(|(_, rect)| Self::contains(rect, x, y))
            .map(|(id, _)| *id)
    }

    /// Return the full [`Rect`] of the topmost region at a position.
    #[must_use]
    pub fn hit_rect(&self, x: u32, y: u32) -> Option<Rect> {
        self.regions
            .iter()
            .rev()
            .find(|(_, rect)| Self::contains(rect, x, y))
            .map(|(_, rect)| *rect)
    }

    /// Remove every region registered under `id`. Returns the number removed.
    pub fn remove(&mut self, id: u32) -> usize {
        let before = self.regions.len();
        self.regions.retain(|(rid, _)| *rid != id);
        before - self.regions.len()
    }

    /// Remove all registered regions.
    pub fn clear(&mut self) {
        self.regions.clear();
    }

    /// Number of registered regions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.regions.len()
    }

    /// Whether no regions are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty()
    }

    /// Point-in-rect test using half-open bounds `[x, x+width)` / `[y, y+height)`,
    /// matching [`HitGrid`] cell coverage. `max_x`/`max_y` saturate, so a region
    /// pinned to `u32::MAX` extent still tests correctly.
    #[inline]
    fn contains(rect: &Rect, x: u32, y: u32) -> bool {
        x >= rect.x
            && y >= rect.y
            && x < rect.x.saturating_add(rect.width)
            && y < rect.y.saturating_add(rect.height)
    }
}

/// A hit testing grid that maps screen positions to widget IDs.
#[derive(Clone, Debug)]
pub struct HitGrid {
    width: u32,
    height: u32,
    cells: Vec<Option<u32>>,
}

impl HitGrid {
    /// Maximum backing-store size. A real terminal is tiny (80x24 = 1,920 cells).
    /// Garbage from a bad size query or a sign-extended ioctl must never become a
    /// multi-GB Vec. We allow 16k x 16k (~256M cells, ~2 GiB worst case) as
    /// generous headroom; anything beyond that is pathological. Queries outside
    /// the backed region return `None` via the `cell_index` bounds check.
    const BACKING_LIMIT: usize = 16_384 * 16_384;

    /// Compute how many entries the backing Vec actually gets.
    ///
    /// Saturating mul prevents overflow; `.min(BACKING_LIMIT)` prevents OOM.
    #[inline]
    fn allocation_count(width: u32, height: u32) -> usize {
        (width as usize)
            .saturating_mul(height as usize)
            .min(Self::BACKING_LIMIT)
    }

    /// Create a new hit grid with the given dimensions.
    ///
    /// `width` and `height` are preserved as-is for reporting, but the backing
    /// buffer is capped to `Self::BACKING_LIMIT` entries so pathological
    /// dimensions cannot OOM the process. Out-of-backing queries return `None`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            cells: vec![None; Self::allocation_count(width, height)],
        }
    }

    /// Compute cell index with overflow protection.
    #[inline]
    fn cell_index(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let row_offset = (y as usize).checked_mul(self.width as usize)?;
        let idx = row_offset.checked_add(x as usize)?;
        if idx < self.cells.len() {
            Some(idx)
        } else {
            None
        }
    }

    /// Clear all hit areas.
    pub fn clear(&mut self) {
        self.cells.fill(None);
    }

    /// Register a hit area.
    pub fn register(&mut self, x: u32, y: u32, width: u32, height: u32, id: u32) {
        for row in y..y.saturating_add(height).min(self.height) {
            for col in x..x.saturating_add(width).min(self.width) {
                if let Some(idx) = self.cell_index(col, row) {
                    self.cells[idx] = Some(id);
                }
            }
        }
    }

    /// Overlay another hit grid onto this grid.
    ///
    /// For each cell, if `overlay` contains an ID, it overwrites this grid's cell.
    ///
    /// This is useful for layer compositing where higher layers should override hit
    /// IDs, but empty cells should allow "click-through" to lower layers.
    pub fn overlay(&mut self, overlay: &Self) {
        if self.width != overlay.width || self.height != overlay.height {
            return;
        }
        for (dst, src) in self.cells.iter_mut().zip(&overlay.cells) {
            if src.is_some() {
                *dst = *src;
            }
        }
    }

    /// Test which ID is at a position.
    #[must_use]
    pub fn test(&self, x: u32, y: u32) -> Option<u32> {
        self.cell_index(x, y).and_then(|idx| self.cells[idx])
    }

    /// Resize the grid, clearing all hit areas.
    ///
    /// Backing buffer is capped to `Self::BACKING_LIMIT` (see
    /// `Self::allocation_count`); reported dimensions are preserved.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.cells = vec![None; Self::allocation_count(width, height)];
    }

    /// Get dimensions.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Estimated byte size of the hit grid storage.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.cells.len() * std::mem::size_of::<Option<u32>>()
    }
}

impl Default for HitGrid {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

#[cfg(test)]
mod tests;
