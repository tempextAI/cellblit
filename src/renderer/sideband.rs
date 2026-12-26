//! Protocol-neutral terminal output attached to one rendered frame.

use super::Rect;

/// Already-encoded terminal output consumed by one presentation call and
/// written to the terminal once.
///
/// The producer owns protocol selection, encoding, chunking, cursor restoration,
/// and payload limits. The renderer only preserves ordering around cell output.
/// Bytes are written without validation and must come from a trusted terminal
/// protocol encoder. Terminal writes are not atomic, so an I/O error can leave
/// a partial payload on screen; callers must not retry the same sideband.
///
/// A frame that a split footer holds for its cursor report writes no bytes.
/// Its sideband is kept and written once, before the sideband of the next
/// frame that is written. That is not a retry: none of it reached the
/// terminal.
///
/// Producers that draw inline graphics without cell placeholders (such as
/// iTerm2 or Sixel images) may attach cached restoration bytes with
/// [`FrameSideband::with_full_repaint`] or [`FrameSideband::push_full_repaint`]
/// and mark the screen rectangles they occupy with
/// [`FrameSideband::with_reserved_region`] or [`FrameSideband::reserve_region`].
/// Full repaints and incremental diffs whose changed cells overlap a reserved
/// region write those restoration bytes after cell output, while unrelated
/// incremental diffs leave the reserved region untouched and emit zero
/// restoration bytes.
#[must_use = "FrameSideband must be consumed by present_with_sideband"]
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FrameSideband {
    // Held as growable vectors, not boxed slices. A boxed slice carries no
    // spare capacity, so every `append` had to reallocate and copy the whole
    // payload accumulated so far: merging N frames of k bytes cost O(N^2 * k),
    // and `new` copied the producer's buffer once more just to shrink it. The
    // price is one extra word per phase, against payloads that are routinely
    // kilobytes of encoded image data.
    before_cells: Vec<u8>,
    after_cells: Vec<u8>,
    on_full_repaint: Vec<u8>,
    reserved_regions: Vec<Rect>,
}

impl FrameSideband {
    /// Create trusted output to emit before and after the frame's cell ANSI.
    pub const fn new(before_cells: Vec<u8>, after_cells: Vec<u8>) -> Self {
        Self {
            before_cells,
            after_cells,
            on_full_repaint: Vec::new(),
            reserved_regions: Vec::new(),
        }
    }

    /// Attach trusted output to emit after cell ANSI only when the renderer
    /// performs a full repaint or updates cells inside a reserved region.
    pub fn with_full_repaint(mut self, mut bytes: Vec<u8>) -> Self {
        if self.on_full_repaint.is_empty() {
            self.on_full_repaint = bytes;
        } else {
            self.on_full_repaint.append(&mut bytes);
        }
        self
    }

    /// Append trusted output to emit after cell ANSI on a full repaint or when
    /// an incremental diff touches a reserved region.
    pub fn push_full_repaint(&mut self, bytes: &[u8]) {
        self.on_full_repaint.extend_from_slice(bytes);
    }

    /// Return the output emitted after cell ANSI on a full repaint or an
    /// overlapping incremental diff.
    #[must_use]
    pub fn on_full_repaint(&self) -> &[u8] {
        &self.on_full_repaint
    }

    /// Mark a screen rectangle as reserved for an inline graphics placement.
    ///
    /// Empty rectangles are ignored.
    pub fn with_reserved_region(mut self, rect: Rect) -> Self {
        self.reserve_region(rect);
        self
    }

    /// Add a screen rectangle to the set of reserved inline graphics regions.
    ///
    /// Empty rectangles are ignored.
    pub fn reserve_region(&mut self, rect: Rect) {
        if !rect.is_empty() {
            self.reserved_regions.push(rect);
        }
    }

    /// Return the screen rectangles reserved by inline graphics placements in
    /// this frame.
    #[must_use]
    pub fn reserved_regions(&self) -> &[Rect] {
        &self.reserved_regions
    }

    /// Return the total encoded payload size across all byte phases.
    #[must_use]
    pub fn byte_len(&self) -> usize {
        self.before_cells
            .len()
            .saturating_add(self.after_cells.len())
            .saturating_add(self.on_full_repaint.len())
    }

    /// Return whether all output phases and reserved regions are empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.before_cells.is_empty()
            && self.after_cells.is_empty()
            && self.on_full_repaint.is_empty()
            && self.reserved_regions.is_empty()
    }

    /// Return the output emitted before ordinary cell ANSI.
    #[must_use]
    pub fn before_cells(&self) -> &[u8] {
        &self.before_cells
    }

    /// Return the output emitted after ordinary cell ANSI.
    #[must_use]
    pub fn after_cells(&self) -> &[u8] {
        &self.after_cells
    }

    /// Append another frame's output while preserving phase order.
    ///
    /// Each payload must satisfy the cursor-restoration contract independently.
    pub fn append(&mut self, mut other: Self) {
        self.before_cells.append(&mut other.before_cells);
        self.after_cells.append(&mut other.after_cells);
        self.on_full_repaint.append(&mut other.on_full_repaint);
        self.reserved_regions.append(&mut other.reserved_regions);
    }

    /// Fold `on_full_repaint` onto the end of `after_cells` and clear reserved
    /// region metadata for emission during a full repaint or overlapping diff.
    pub(super) fn into_with_full_repaint(mut self) -> Self {
        if self.after_cells.is_empty() {
            self.after_cells = std::mem::take(&mut self.on_full_repaint);
        } else {
            self.after_cells.append(&mut self.on_full_repaint);
        }
        self.reserved_regions.clear();
        self
    }

    /// Discard `on_full_repaint` and reserved region metadata for an
    /// incremental diff that did not touch any reserved region.
    pub(super) fn into_diff_only(mut self) -> Option<Self> {
        self.on_full_repaint.clear();
        self.reserved_regions.clear();
        if self.before_cells.is_empty() && self.after_cells.is_empty() {
            None
        } else {
            Some(self)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_preserves_before_and_after_phase_order() {
        let mut sideband = FrameSideband::new(vec![1], vec![3]);
        sideband.append(FrameSideband::new(vec![2], vec![4]));

        assert_eq!(sideband.before_cells(), [1, 2]);
        assert_eq!(sideband.after_cells(), [3, 4]);
    }

    #[test]
    fn full_repaint_part_is_kept_apart_and_merged_in_order() {
        let region_a = Rect::new(2, 3, 4, 2);
        let region_b = Rect::new(10, 1, 3, 2);
        let mut sideband = FrameSideband::new(vec![1], vec![3])
            .with_full_repaint(vec![5])
            .with_reserved_region(region_a);
        sideband.append(
            FrameSideband::default()
                .with_full_repaint(vec![6])
                .with_reserved_region(region_b),
        );
        sideband.push_full_repaint(&[7]);
        // Negative control: empty rectangles are ignored.
        sideband.reserve_region(Rect::new(0, 0, 0, 2));
        sideband.reserve_region(Rect::new(0, 0, 2, 0));

        assert_eq!(sideband.before_cells(), [1]);
        assert_eq!(sideband.after_cells(), [3]);
        assert_eq!(sideband.on_full_repaint(), [5, 6, 7]);
        assert_eq!(sideband.reserved_regions(), [region_a, region_b]);
        assert_eq!(sideband.byte_len(), 5);
        assert!(!sideband.is_empty());

        // Negative control: a reserved region alone makes the sideband non-empty,
        // while an empty rectangle keeps the default sideband empty.
        let region_only = FrameSideband::default().with_reserved_region(region_a);
        assert!(!region_only.is_empty());
        assert_eq!(region_only.byte_len(), 0);
        let empty_region = FrameSideband::default().with_reserved_region(Rect::new(1, 1, 0, 2));
        let empty_region_is_empty = empty_region.is_empty();
        assert!(empty_region_is_empty);
        assert_eq!(empty_region, FrameSideband::default());

        let promoted = sideband.clone().into_with_full_repaint();
        assert_eq!(promoted.before_cells(), [1]);
        assert_eq!(promoted.after_cells(), [3, 5, 6, 7]);
        assert_eq!(promoted.on_full_repaint(), b"");
        assert_eq!(promoted.reserved_regions(), [] as [Rect; 0]);

        let diff_only = sideband.into_diff_only();
        assert_eq!(diff_only, Some(FrameSideband::new(vec![1], vec![3])));
        let repaint_only = FrameSideband::default()
            .with_full_repaint(vec![9])
            .with_reserved_region(region_a);
        assert_eq!(repaint_only.into_diff_only(), None);
    }

    #[test]
    fn appending_copies_a_linear_number_of_bytes() {
        // A frame that shows several images merges one sideband per image, so
        // the cost of building the payload must follow its size and not the
        // number of merges. Boxed-slice storage reallocated on every append and
        // copied everything accumulated so far, which made this loop copy tens
        // of megabytes to assemble a 64 KB payload.
        //
        // Bytes copied are counted rather than timed: a capacity change is a
        // move of the whole payload, and counting it is stable on any machine.
        const APPENDS: usize = 1024;
        const CHUNK: usize = 64;

        let mut sideband = FrameSideband::default();
        let mut bytes_copied = 0;
        for _ in 0..APPENDS {
            let len_before = sideband.before_cells.len();
            let capacity_before = sideband.before_cells.capacity();
            sideband.append(FrameSideband::new(vec![7_u8; CHUNK], Vec::new()));
            if sideband.before_cells.capacity() != capacity_before {
                bytes_copied += len_before;
            }
        }

        let total = APPENDS * CHUNK;
        assert_eq!(sideband.before_cells().len(), total);
        assert!(
            bytes_copied <= 2 * total,
            "appending {APPENDS} times copied {bytes_copied} bytes to build {total}; \
             growth-aware storage copies less than twice the payload"
        );
    }
}
