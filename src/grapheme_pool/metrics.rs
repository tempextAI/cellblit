use super::{
    COMPACTION_MIN_SLOTS, GraphemePool, HIGH_UTILIZATION_THRESHOLD, MAX_POOL_ID, PoolStats,
};

impl GraphemePool {
    /// Get the number of active (non-freed) graphemes in the pool.
    ///
    /// O(1). A slot has refcount zero exactly when it is on the free list:
    /// `decref_by_pool_id` is the only path to zero and it pushes the id,
    /// `incref_by_pool_id` refuses to resurrect a freed slot, and
    /// [`alloc()`](Self::alloc) pops the id in the same step that it raises the
    /// refcount. So subtracting answers this without walking the slots.
    ///
    /// This used to be that walk, which made [`alloc()`](Self::alloc) cost time
    /// proportional to the pool, because it calls this on every allocation to
    /// maintain `peak_usage`. Interning 8,000 distinct graphemes measured
    /// 37-43 ms before and 2-3 ms after, and the per-grapheme cost stopped
    /// rising with pool size: 875 ns at 1,000 graphemes against 3,852 ns at
    /// 8,000 became 225 ns against 214 ns.
    ///
    /// `test_active_count_matches_a_scan_through_every_transition` holds the
    /// two in step. It is a test rather than a debug assertion because the
    /// assertion would have to live here, and `alloc()` calls this on every
    /// allocation — which would put the quadratic cost straight back into
    /// every debug build.
    #[must_use]
    pub fn active_count(&self) -> usize {
        // Saturating so a broken invariant reports a wrong count rather than
        // wrapping to a huge one. The test above is what catches the break.
        self.total_slots().saturating_sub(self.free_count())
    }

    /// Get the total number of slots (including freed ones, excluding reserved slot 0).
    #[must_use]
    pub fn total_slots(&self) -> usize {
        self.slots.len().saturating_sub(1)
    }

    /// Get the number of free slots available for reuse.
    #[must_use]
    pub fn free_count(&self) -> usize {
        self.free_list.len()
    }

    /// Check if the pool is at capacity (16M entries).
    ///
    /// When full, new allocations will panic. Use `free_count()` to check
    /// if slots can be reused instead of allocating new ones.
    #[must_use]
    pub fn is_full(&self) -> bool {
        self.free_list.is_empty() && self.slots.len() > MAX_POOL_ID as usize
    }

    /// Get the remaining capacity for new slot allocations.
    ///
    /// This counts both reusable free slots and slots that can still be allocated.
    #[must_use]
    pub fn capacity_remaining(&self) -> usize {
        let free_slots = self.free_list.len();
        let allocatable = (MAX_POOL_ID as usize + 1).saturating_sub(self.slots.len());
        free_slots + allocatable
    }

    /// Clear all graphemes from the pool.
    ///
    /// This resets the pool to its initial state with only slot 0 reserved.
    /// Lifetime statistics (peak_usage, total_allocations, total_frees) are preserved.
    pub fn clear(&mut self) {
        self.slots.truncate(1);
        self.slots.shrink_to_fit();
        self.free_list.clear();
        self.free_list.shrink_to_fit();
        self.index.clear();
        self.index.shrink_to_fit();
        // Note: We preserve lifetime statistics (peak_usage, total_allocations, total_frees)
        // as they track the pool's entire lifetime, not just current state.
    }

    /// Trim trailing freed slots and shrink backing allocations without
    /// invalidating any active [`GraphemeId`](crate::cell::GraphemeId).
    /// Returns the number of trailing slots reclaimed.
    pub fn shrink_to_fit(&mut self) -> usize {
        let before = self.slots.len();
        while self.slots.len() > 1 && self.slots.last().is_some_and(super::Slot::is_free) {
            self.slots.pop();
        }
        let new_len = self.slots.len();
        let reclaimed = before.saturating_sub(new_len);
        if reclaimed > 0 {
            self.free_list.retain(|&id| (id as usize) < new_len);
        }
        self.slots.shrink_to_fit();
        self.free_list.shrink_to_fit();
        self.index.shrink_to_fit();
        reclaimed
    }

    /// Clear all graphemes and release backing heap capacity.
    pub fn clear_and_shrink(&mut self) {
        self.clear();
        self.shrink_to_fit();
    }

    /// Get the peak number of active slots over the pool's lifetime.
    ///
    /// This is a high-water mark that tracks the maximum number of
    /// simultaneously active graphemes the pool has held.
    #[must_use]
    pub fn peak_usage(&self) -> usize {
        self.peak_usage
    }

    /// Get the total number of allocations over the pool's lifetime.
    ///
    /// This counts every call to [`alloc()`](Self::alloc) and
    /// [`alloc_batch()`](Self::alloc_batch), not unique graphemes.
    #[must_use]
    pub fn total_allocations(&self) -> u64 {
        self.total_allocations
    }

    /// Get the total number of frees over the pool's lifetime.
    ///
    /// This counts every time a grapheme's refcount reached zero
    /// (i.e., the slot was actually freed, not just decremented).
    #[must_use]
    pub fn total_frees(&self) -> u64 {
        self.total_frees
    }

    /// Get current pool utilization statistics.
    ///
    /// Returns a [`PoolStats`] struct with counts and utilization percentage.
    #[must_use]
    pub fn stats(&self) -> PoolStats {
        let total_slots = self.total_slots();
        let free_slots = self.free_count();
        let active_slots = total_slots.saturating_sub(free_slots);

        // Calculate utilization as percentage of soft_limit
        let utilization_percent = (active_slots * 100)
            .checked_div(self.soft_limit)
            .unwrap_or(0);

        PoolStats {
            total_slots,
            active_slots,
            free_slots,
            soft_limit: self.soft_limit,
            utilization_percent,
            peak_usage: self.peak_usage,
            total_allocations: self.total_allocations,
            total_frees: self.total_frees,
        }
    }

    /// Get current utilization as a percentage of the soft limit.
    ///
    /// Returns a value from 0 to 100+ (can exceed 100 if over soft limit).
    #[must_use]
    pub fn utilization_percent(&self) -> usize {
        self.stats().utilization_percent
    }

    /// Check if pool utilization is above the high threshold (80% by default).
    ///
    /// Use this to trigger warnings or preemptive cleanup.
    #[must_use]
    pub fn is_high_utilization(&self) -> bool {
        self.utilization_percent() >= HIGH_UTILIZATION_THRESHOLD
    }

    /// Check if pool is at or above a specific utilization threshold.
    ///
    /// # Arguments
    ///
    /// * `threshold_percent` - Threshold percentage (0-100)
    #[must_use]
    pub fn is_above_utilization(&self, threshold_percent: usize) -> bool {
        self.utilization_percent() >= threshold_percent
    }

    /// Get the fragmentation ratio of the pool.
    ///
    /// Returns the ratio of freed slots to total slots as a value in `[0.0, 1.0]`.
    /// A high ratio suggests that compaction may be beneficial.
    ///
    /// # Returns
    ///
    /// - `0.0` if the pool is empty or has no freed slots
    /// - Values approaching `1.0` indicate high fragmentation
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    /// assert_eq!(pool.get_fragmentation_ratio(), 0.0); // Empty pool
    ///
    /// let id1 = pool.alloc("a");
    /// let id2 = pool.alloc("b");
    /// pool.decref(id1); // Free one slot
    ///
    /// assert_eq!(pool.get_fragmentation_ratio(), 0.5); // 1 freed / 2 total
    /// ```
    #[must_use]
    pub fn get_fragmentation_ratio(&self) -> f32 {
        let total = self.total_slots();
        if total == 0 {
            return 0.0;
        }
        self.free_count() as f32 / total as f32
    }

    /// Iterate over all active (non-freed) entries in the pool.
    ///
    /// Yields `(pool_id, grapheme)` pairs for each allocated slot that has not been freed.
    /// Skips slot 0 (reserved/invalid) and any freed slots.
    ///
    /// This is useful for debugging, serialization, and pool inspection.
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    /// let _id1 = pool.alloc("alpha");
    /// let id2 = pool.alloc("beta");
    /// let _id3 = pool.alloc("gamma");
    /// pool.decref(id2); // Free "beta"
    ///
    /// let active: Vec<_> = pool.iter_active().collect();
    /// assert_eq!(active.len(), 2);
    /// assert!(active.iter().any(|(_, s)| *s == "alpha"));
    /// assert!(active.iter().any(|(_, s)| *s == "gamma"));
    /// ```
    pub fn iter_active(&self) -> impl Iterator<Item = (u32, &str)> {
        self.slots
            .iter()
            .enumerate()
            .skip(1) // Skip reserved slot 0
            .filter_map(|(idx, slot)| {
                if slot.is_free() {
                    None
                } else {
                    Some((idx as u32, slot.bytes.as_str()))
                }
            })
    }

    /// Check if the pool should be compacted based on fragmentation and size.
    ///
    /// Returns `true` if compaction would be beneficial. The heuristic considers:
    /// - Fragmentation ratio > configurable threshold (default 50%)
    /// - Pool size > 1000 slots (compaction overhead is worth it for larger pools)
    ///
    /// Small pools or lightly fragmented pools return `false` since the overhead
    /// of compaction would outweigh the benefits.
    ///
    /// Use [`set_compact_threshold()`](Self::set_compact_threshold) to customize
    /// the fragmentation threshold.
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    ///
    /// // Small pool - not worth compacting even if fragmented
    /// let small_ids: Vec<_> = (0..10).map(|i| pool.alloc(&format!("g{i}"))).collect();
    /// for id in &small_ids {
    ///     pool.decref(*id);
    /// }
    /// assert!(!pool.should_compact()); // Too small
    ///
    /// // Large fragmented pool - should compact
    /// // First allocate all entries, THEN free some (to avoid slot reuse)
    /// let mut pool = GraphemePool::new();
    /// let ids: Vec<_> = (0..2000).map(|i| pool.alloc(&format!("g{i}"))).collect();
    /// for (i, id) in ids.iter().enumerate() {
    ///     if i % 3 != 0 {
    ///         pool.decref(*id); // Free ~66%
    ///     }
    /// }
    /// assert!(pool.should_compact()); // Large and >50% fragmented
    /// ```
    #[must_use]
    pub fn should_compact(&self) -> bool {
        let ratio = self.get_fragmentation_ratio();
        let size = self.total_slots();
        ratio > self.compact_threshold && size > COMPACTION_MIN_SLOTS
    }

    /// Set the fragmentation ratio threshold for [`should_compact()`](Self::should_compact).
    ///
    /// The threshold is clamped to the range `[0.0, 1.0]`.
    /// - Lower values make compaction trigger more easily (e.g., 0.3 = 30% fragmentation)
    /// - Higher values make compaction trigger less often (e.g., 0.7 = 70% fragmentation)
    ///
    /// Default is 0.5 (50%).
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    ///
    /// // Default threshold is 0.5
    /// assert!((pool.compact_threshold() - 0.5).abs() < f32::EPSILON);
    ///
    /// // Make compaction more aggressive
    /// pool.set_compact_threshold(0.3);
    /// assert!((pool.compact_threshold() - 0.3).abs() < f32::EPSILON);
    ///
    /// // Values are clamped to [0.0, 1.0]
    /// pool.set_compact_threshold(-0.5);
    /// assert!((pool.compact_threshold() - 0.0).abs() < f32::EPSILON);
    ///
    /// pool.set_compact_threshold(1.5);
    /// assert!((pool.compact_threshold() - 1.0).abs() < f32::EPSILON);
    /// ```
    pub fn set_compact_threshold(&mut self, ratio: f32) -> &mut Self {
        self.compact_threshold = ratio.clamp(0.0, 1.0);
        self
    }

    /// Get the current fragmentation ratio threshold for compaction.
    ///
    /// See [`set_compact_threshold()`](Self::set_compact_threshold) for details.
    #[must_use]
    pub fn compact_threshold(&self) -> f32 {
        self.compact_threshold
    }
}
