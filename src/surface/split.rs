//! Split-pane geometry and resize state.

use crate::renderer::Rect;

/// Axis used by a [`SplitPane`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDirection {
    /// Lay panes out left-to-right, separated by vertical divider handles.
    Horizontal,
    /// Lay panes out top-to-bottom, separated by horizontal divider handles.
    Vertical,
}

/// Computed pane and divider rectangles for a split layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitLayout {
    panes: Vec<Rect>,
    dividers: Vec<Rect>,
}

impl SplitLayout {
    /// Rectangles occupied by child panes, in order.
    #[must_use]
    pub fn panes(&self) -> &[Rect] {
        &self.panes
    }

    /// Rectangles occupied by divider handles between adjacent panes.
    #[must_use]
    pub fn dividers(&self) -> &[Rect] {
        &self.dividers
    }
}

/// Ratio-based split-pane geometry with minimum-size-aware resizing.
///
/// `SplitPane` performs layout only: it computes pane rectangles and divider
/// handle rectangles inside a bounding [`Rect`]. Callers own drawing, input
/// routing, and hit-testing. Ratios are integer weights; when all weights are
/// zero the panes fall back to even weights.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitPane {
    bounds: Rect,
    direction: SplitDirection,
    ratios: Vec<u32>,
    min_size: u32,
    handle_size: u32,
}

impl SplitPane {
    /// Create a split over `bounds` with `ratios` as pane weights.
    #[must_use]
    pub fn new<R>(bounds: Rect, direction: SplitDirection, ratios: R) -> Self
    where
        R: Into<Vec<u32>>,
    {
        Self {
            bounds,
            direction,
            ratios: ratios.into(),
            min_size: 1,
            handle_size: 1,
        }
    }

    /// Set the minimum axis length each pane should receive when the bounds can
    /// satisfy all panes.
    #[must_use]
    pub const fn with_min_size(mut self, min_size: u32) -> Self {
        self.min_size = min_size;
        self
    }

    /// Set divider thickness in cells. A zero-size handle makes panes adjacent.
    #[must_use]
    pub const fn with_handle_size(mut self, handle_size: u32) -> Self {
        self.handle_size = handle_size;
        self
    }

    /// Bounding rectangle that contains all panes and dividers.
    #[must_use]
    pub const fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Layout direction.
    #[must_use]
    pub const fn direction(&self) -> SplitDirection {
        self.direction
    }

    /// Current ratio weights.
    #[must_use]
    pub fn ratios(&self) -> &[u32] {
        &self.ratios
    }

    /// Minimum pane size along the split axis.
    #[must_use]
    pub const fn min_size(&self) -> u32 {
        self.min_size
    }

    /// Divider handle thickness along the split axis.
    #[must_use]
    pub const fn handle_size(&self) -> u32 {
        self.handle_size
    }

    /// Replace the bounding rectangle, preserving ratios and constraints.
    pub const fn set_bounds(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    /// Replace ratio weights.
    pub fn set_ratios<R>(&mut self, ratios: R)
    where
        R: Into<Vec<u32>>,
    {
        self.ratios = ratios.into();
    }

    /// Compute pane and divider rectangles for the current state.
    #[must_use]
    pub fn layout(&self) -> SplitLayout {
        let sizes = self.pane_lengths();
        let handle = self.effective_handle_size();
        let mut panes = Vec::with_capacity(sizes.len());
        let mut dividers = Vec::with_capacity(sizes.len().saturating_sub(1));
        let mut cursor = self.axis_origin();

        for (idx, size) in sizes.iter().copied().enumerate() {
            panes.push(self.pane_rect(cursor, size));
            cursor = cursor.saturating_add(size);

            if idx + 1 < sizes.len() && handle > 0 {
                dividers.push(self.divider_rect(cursor, handle));
                cursor = cursor.saturating_add(handle);
            }
        }

        SplitLayout { panes, dividers }
    }

    /// Resize the panes around `divider_index` by `delta` cells.
    ///
    /// Positive deltas move a horizontal divider rightward or a vertical divider
    /// downward, growing the pane before the divider and shrinking the pane
    /// after it. The applied resize is clamped so both panes keep `min_size`
    /// whenever the current bounds can satisfy all minimums.
    pub fn resize_adjacent(&mut self, divider_index: usize, delta: i32) -> bool {
        if divider_index + 1 >= self.ratios.len() {
            return false;
        }

        let mut sizes = self.pane_lengths();
        if divider_index + 1 >= sizes.len() {
            return false;
        }

        let floor = self.resize_floor();
        let before = sizes[divider_index];
        let after = sizes[divider_index + 1];
        let min_delta = -i64::from(before.saturating_sub(floor));
        let max_delta = i64::from(after.saturating_sub(floor));
        let applied = i64::from(delta).clamp(min_delta, max_delta);
        if applied == 0 {
            return false;
        }

        sizes[divider_index] = u32::try_from(i64::from(before) + applied).unwrap_or(before);
        sizes[divider_index + 1] = u32::try_from(i64::from(after) - applied).unwrap_or(after);
        self.ratios = sizes;
        true
    }

    fn axis_len(&self) -> u32 {
        match self.direction {
            SplitDirection::Horizontal => self.bounds.width,
            SplitDirection::Vertical => self.bounds.height,
        }
    }

    const fn axis_origin(&self) -> u32 {
        match self.direction {
            SplitDirection::Horizontal => self.bounds.x,
            SplitDirection::Vertical => self.bounds.y,
        }
    }

    fn effective_handle_size(&self) -> u32 {
        let dividers = self.ratios.len().saturating_sub(1);
        if dividers == 0 {
            return 0;
        }
        self.handle_size
            .min(self.axis_len() / u32::try_from(dividers).unwrap_or(u32::MAX))
    }

    fn content_len(&self) -> u32 {
        let dividers = self.ratios.len().saturating_sub(1);
        let handle_total = self
            .effective_handle_size()
            .saturating_mul(u32::try_from(dividers).unwrap_or(u32::MAX));
        self.axis_len().saturating_sub(handle_total)
    }

    fn resize_floor(&self) -> u32 {
        let pane_count = u32::try_from(self.ratios.len()).unwrap_or(u32::MAX);
        if pane_count == 0 || self.content_len() < self.min_size.saturating_mul(pane_count) {
            0
        } else {
            self.min_size
        }
    }

    fn pane_lengths(&self) -> Vec<u32> {
        let pane_count = self.ratios.len();
        if pane_count == 0 {
            return Vec::new();
        }

        let content_len = self.content_len();
        if content_len == 0 {
            return vec![0; pane_count];
        }

        let weights = self.normalized_weights();
        let total_weight = weights.iter().map(|weight| u64::from(*weight)).sum::<u64>();
        let mut sizes = Vec::with_capacity(pane_count);
        let mut remainders = Vec::with_capacity(pane_count);
        let mut allocated = 0u32;

        for (idx, weight) in weights.iter().copied().enumerate() {
            let scaled = u64::from(content_len) * u64::from(weight);
            let size = (scaled / total_weight) as u32;
            sizes.push(size);
            allocated = allocated.saturating_add(size);
            remainders.push((scaled % total_weight, idx));
        }

        remainders.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
        let mut remaining = content_len.saturating_sub(allocated);
        for (_, idx) in remainders {
            if remaining == 0 {
                break;
            }
            sizes[idx] = sizes[idx].saturating_add(1);
            remaining -= 1;
        }

        self.apply_minimums(&mut sizes, content_len);
        sizes
    }

    fn normalized_weights(&self) -> Vec<u32> {
        if self.ratios.iter().all(|ratio| *ratio == 0) {
            vec![1; self.ratios.len()]
        } else {
            self.ratios.clone()
        }
    }

    fn apply_minimums(&self, sizes: &mut [u32], content_len: u32) {
        let pane_count = u32::try_from(sizes.len()).unwrap_or(u32::MAX);
        if self.min_size == 0 || content_len < self.min_size.saturating_mul(pane_count) {
            return;
        }

        let mut deficit = 0u32;
        for size in sizes.iter_mut() {
            if *size < self.min_size {
                deficit = deficit.saturating_add(self.min_size - *size);
                *size = self.min_size;
            }
        }

        for size in sizes.iter_mut().rev() {
            if deficit == 0 {
                break;
            }
            let spare = size.saturating_sub(self.min_size);
            let take = spare.min(deficit);
            *size -= take;
            deficit -= take;
        }
    }

    const fn pane_rect(&self, axis_origin: u32, axis_len: u32) -> Rect {
        match self.direction {
            SplitDirection::Horizontal => {
                Rect::new(axis_origin, self.bounds.y, axis_len, self.bounds.height)
            }
            SplitDirection::Vertical => {
                Rect::new(self.bounds.x, axis_origin, self.bounds.width, axis_len)
            }
        }
    }

    const fn divider_rect(&self, axis_origin: u32, axis_len: u32) -> Rect {
        match self.direction {
            SplitDirection::Horizontal => {
                Rect::new(axis_origin, self.bounds.y, axis_len, self.bounds.height)
            }
            SplitDirection::Vertical => {
                Rect::new(self.bounds.x, axis_origin, self.bounds.width, axis_len)
            }
        }
    }
}
