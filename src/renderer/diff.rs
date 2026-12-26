//! Buffer diffing for efficient rendering.

use crate::buffer::OptimizedBuffer;
use crate::error::Error;

/// A region that has changed between frames.
#[derive(Clone, Copy, Debug)]
pub struct DirtyRegion {
    /// Left column, in cells.
    pub x: u32,
    /// Top row, in cells.
    pub y: u32,
    /// Width in cells.
    pub width: u32,
    /// Height in rows.
    pub height: u32,
}

impl DirtyRegion {
    /// Create a new dirty region.
    #[must_use]
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Create a single-cell region.
    #[must_use]
    pub fn cell(x: u32, y: u32) -> Self {
        Self::new(x, y, 1, 1)
    }

    /// Merge with another region.
    #[must_use]
    pub fn merge(&self, other: &Self) -> Self {
        let x1 = self.x.min(other.x);
        let y1 = self.y.min(other.y);
        let x2 = (self.x + self.width).max(other.x + other.width);
        let y2 = (self.y + self.height).max(other.y + other.height);

        Self::new(x1, y1, x2 - x1, y2 - y1)
    }
}

/// Result of diffing two buffers.
pub struct BufferDiff {
    /// List of changed cells (x, y).
    pub changed_cells: Vec<(u32, u32)>,
    /// Merged dirty regions.
    pub dirty_regions: Vec<DirtyRegion>,
    /// Total number of changed cells.
    pub change_count: usize,
}

impl BufferDiff {
    /// Create a new empty diff with pre-allocated capacity.
    ///
    /// Use with [`compute_into`](Self::compute_into) to avoid allocations
    /// during the render loop.
    #[must_use]
    pub fn with_capacity(expected_changes: usize) -> Self {
        Self {
            changed_cells: Vec::with_capacity(expected_changes),
            dirty_regions: Vec::with_capacity(expected_changes / 4),
            change_count: 0,
        }
    }

    /// Clear the diff for reuse without deallocating.
    pub fn clear(&mut self) {
        self.changed_cells.clear();
        self.dirty_regions.clear();
        self.change_count = 0;
    }

    /// Release excess capacity above `max_capacity` in `changed_cells` and
    /// `dirty_regions` after burst frames or terminal shrinks.
    pub fn shrink_to(&mut self, max_capacity: usize) {
        if self.changed_cells.capacity() > max_capacity {
            self.changed_cells.shrink_to(max_capacity);
        }
        let region_cap = max_capacity.max(16);
        if self.dirty_regions.capacity() > region_cap {
            self.dirty_regions.shrink_to(region_cap);
        }
    }
}

impl BufferDiff {
    /// Compare two buffers and find differences.
    ///
    /// # Errors
    /// - [`Error::BufferSizeMismatch`] if buffers have different dimensions
    pub fn compute(old: &OptimizedBuffer, new: &OptimizedBuffer) -> Result<Self, Error> {
        let mut diff = Self {
            changed_cells: Vec::new(),
            dirty_regions: Vec::new(),
            change_count: 0,
        };
        diff.compute_into(old, new)?;
        Ok(diff)
    }

    /// Compute diff into an existing struct, reusing allocations.
    ///
    /// This is the preferred method for render loops where allocation
    /// overhead matters. Create one `BufferDiff` with [`with_capacity`](Self::with_capacity)
    /// and reuse it each frame.
    ///
    /// # Errors
    /// - [`Error::BufferSizeMismatch`] if buffers have different dimensions
    pub fn compute_into(
        &mut self,
        old: &OptimizedBuffer,
        new: &OptimizedBuffer,
    ) -> Result<(), Error> {
        if old.size() != new.size() {
            return Err(Error::BufferSizeMismatch {
                old_size: old.size(),
                new_size: new.size(),
            });
        }

        // Clear previous results without deallocating
        self.changed_cells.clear();
        self.dirty_regions.clear();

        let (width, height) = old.size();
        let width_usize = width as usize;
        if width_usize == 0 || height == 0 {
            self.change_count = 0;
            return Ok(());
        }

        let old_cells = old.cells();
        let new_cells = new.cells();

        // Direct row slicing avoids per-cell bounds checks and evaluates
        // `bits_eq` once per cell; identical buffers allocate nothing.
        for (y_usize, (old_row, new_row)) in old_cells
            .chunks_exact(width_usize)
            .zip(new_cells.chunks_exact(width_usize))
            .take(height as usize)
            .enumerate()
        {
            let y = y_usize as u32;
            for (x_usize, (oc, nc)) in old_row.iter().zip(new_row.iter()).enumerate() {
                if !oc.bits_eq(nc) {
                    if self.changed_cells.capacity() == 0 {
                        self.changed_cells.reserve(width_usize.max(32));
                    }
                    self.changed_cells.push((x_usize as u32, y));
                }
            }
        }

        self.change_count = self.changed_cells.len();
        Self::merge_into_regions_reuse(&self.changed_cells, &mut self.dirty_regions);
        Ok(())
    }

    /// Check if there are any changes.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed_cells.is_empty()
    }

    /// Merge changed cells into row-local dirty regions, reusing `regions`.
    fn merge_into_regions_reuse(cells: &[(u32, u32)], regions: &mut Vec<DirtyRegion>) {
        if cells.is_empty() {
            return;
        }
        let mut iter = cells.iter().copied();
        let Some((mut row_start, mut current_row)) = iter.next() else {
            return;
        };
        let mut row_end = row_start;

        for (x, y) in iter {
            if y == current_row && x <= row_end + 1 {
                row_end = x;
            } else {
                regions.push(DirtyRegion::new(
                    row_start,
                    current_row,
                    row_end - row_start + 1,
                    1,
                ));
                current_row = y;
                row_start = x;
                row_end = x;
            }
        }
        regions.push(DirtyRegion::new(
            row_start,
            current_row,
            row_end - row_start + 1,
            1,
        ));
    }

    /// Calculate if a full redraw is more efficient.
    #[must_use]
    pub fn should_full_redraw(&self, total_cells: usize) -> bool {
        // If more than 50% changed, full redraw is likely faster
        self.change_count > total_cells / 2
    }

    /// Coalesce this diff's row-local dirty regions into `out`, reusing its
    /// buffer capacity to avoid per-frame allocations.
    pub fn coalesce_damage_into(
        &self,
        viewport: (u32, u32),
        max_rects: usize,
        out: &mut Vec<super::DamageRect>,
    ) {
        super::coalesce_damage_rects_into(&self.dirty_regions, viewport, max_rects, out);
    }

    /// Coalesce this diff's row-local dirty regions into at most `max_rects`
    /// non-overlapping 2D [`DamageRect`](super::DamageRect) values clamped to
    /// `viewport`.
    #[must_use]
    pub fn coalesced_damage(
        &self,
        viewport: (u32, u32),
        max_rects: usize,
    ) -> Vec<super::DamageRect> {
        super::coalesce_damage_rects(&self.dirty_regions, viewport, max_rects)
    }
}

#[cfg(test)]
mod tests {
    mod efficiency;
    mod regions;
}
