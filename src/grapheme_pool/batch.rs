use super::{GraphemeId, GraphemePool, Slot};

impl GraphemePool {
    /// Increment reference counts for multiple pool IDs.
    ///
    /// This is more efficient than calling [`incref()`](Self::incref) individually
    /// when copying regions between buffers. Invalid IDs (including ID 0 and
    /// IDs for freed slots) are silently skipped.
    ///
    /// # Arguments
    ///
    /// * `ids` - Slice of pool IDs to increment references for
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    /// let id1 = pool.alloc("alpha");
    /// let id2 = pool.alloc("beta");
    ///
    /// // Clone both references at once
    /// pool.clone_batch(&[id1.pool_id(), id2.pool_id()]);
    ///
    /// assert_eq!(pool.refcount(id1), 2);
    /// assert_eq!(pool.refcount(id2), 2);
    pub fn clone_batch(&mut self, ids: &[u32]) {
        for &pool_id in ids {
            self.incref_by_pool_id(pool_id);
        }
    }

    /// Decrement reference counts for multiple pool IDs.
    ///
    /// This is more efficient than calling [`decref()`](Self::decref) individually
    /// when clearing regions or buffers. Invalid IDs (including ID 0 and
    /// IDs for already-freed slots) are silently skipped.
    ///
    /// # Arguments
    ///
    /// * `ids` - Slice of pool IDs to decrement references for
    ///
    /// # Returns
    ///
    /// The number of entries that were actually freed (refcount went to 0).
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    /// let id1 = pool.alloc("alpha");
    /// let id2 = pool.alloc("beta");
    ///
    /// // Free both at once
    /// let freed = pool.free_batch(&[id1.pool_id(), id2.pool_id()]);
    ///
    /// assert_eq!(freed, 2);
    /// assert!(!pool.is_valid(id1));
    /// assert!(!pool.is_valid(id2));
    /// ```
    pub fn free_batch(&mut self, ids: &[u32]) -> usize {
        let mut freed_count = 0;
        for &pool_id in ids {
            // Check if this ID was valid before decrementing
            let was_valid = self
                .slots
                .get(pool_id as usize)
                .is_some_and(|slot| slot.refcount > 0);

            if was_valid && !self.decref_by_pool_id(pool_id) {
                // Was valid and now freed (refcount went to 0)
                freed_count += 1;
            }
        }
        freed_count
    }

    /// Allocate multiple graphemes at once.
    ///
    /// This is more efficient than calling [`alloc()`](Self::alloc) individually
    /// as it can pre-size internal structures. Like `alloc()`, this does NOT
    /// deduplicate - each grapheme gets its own slot even if duplicates exist.
    /// Use [`intern()`](Self::intern) if you want deduplication.
    ///
    /// # Arguments
    ///
    /// * `graphemes` - Slice of grapheme strings to allocate
    ///
    /// # Returns
    ///
    /// A vector of [`GraphemeId`]s in the same order as the input.
    ///
    /// # Panics
    ///
    /// Panics if the pool would exceed 16M entries.
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    ///
    /// let ids = pool.alloc_batch(&["alpha", "beta", "gamma"]);
    ///
    /// assert_eq!(ids.len(), 3);
    /// assert_eq!(pool.get(ids[0]), Some("alpha"));
    /// assert_eq!(pool.get(ids[1]), Some("beta"));
    /// assert_eq!(pool.get(ids[2]), Some("gamma"));
    /// ```
    #[must_use]
    pub fn alloc_batch(&mut self, graphemes: &[&str]) -> Vec<GraphemeId> {
        // Pre-allocate result vector
        let mut result = Vec::with_capacity(graphemes.len());

        for &grapheme in graphemes {
            result.push(self.alloc(grapheme));
        }

        result
    }

    /// Get an estimate of total memory used by the pool in bytes.
    ///
    /// This includes:
    /// - The slots vector (stack + heap)
    /// - String heap allocations for each grapheme
    /// - The free list vector
    /// - The deduplication index HashMap (estimated)
    ///
    /// Note: This is an estimate. Actual memory usage may differ due to
    /// allocator overhead, alignment, and HashMap implementation details.
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    /// let empty_usage = pool.get_memory_usage();
    ///
    /// pool.alloc("hello");
    /// pool.alloc("world");
    ///
    /// let usage_with_data = pool.get_memory_usage();
    /// assert!(usage_with_data > empty_usage);
    /// ```
    #[must_use]
    pub fn get_memory_usage(&self) -> usize {
        // Size of Slot struct on the stack (String + u32 + u8 + padding)
        let slot_size = std::mem::size_of::<Slot>();

        // slots Vec: capacity * slot_size (heap portion)
        let slots_heap = self.slots.capacity() * slot_size;

        // Each Slot's String heap allocation (capacity bytes)
        let string_heap: usize = self.slots.iter().map(|slot| slot.bytes.capacity()).sum();

        // free_list Vec: capacity * sizeof(u32)
        let free_list_heap = self.free_list.capacity() * std::mem::size_of::<u32>();

        // Flat index HashMap: bucket capacity * (GraphemeKey + u32 + control) + key string heap.
        let index_overhead = self.index.capacity().saturating_mul(
            std::mem::size_of::<super::GraphemeKey>() + std::mem::size_of::<u32>() + 8,
        );
        let index_key_heap: usize = self.index.keys().map(|key| key.text.capacity()).sum();

        // Stack sizes of the struct fields themselves
        let stack_size = std::mem::size_of::<GraphemePool>();

        stack_size + slots_heap + string_heap + free_list_heap + index_overhead + index_key_heap
    }
}
