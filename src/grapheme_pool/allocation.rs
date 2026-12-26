use super::{GraphemeId, GraphemeKey, GraphemeKeyRef, GraphemePool, MAX_POOL_ID, Slot};

impl GraphemePool {
    /// Allocate a new grapheme in the pool.
    ///
    /// Returns a [`GraphemeId`] with the pool slot ID and cached display width.
    /// The initial reference count is 1.
    ///
    /// # Arguments
    ///
    /// * `grapheme` - The grapheme cluster string to store
    ///
    /// # Panics
    ///
    /// Panics if the pool exceeds 16M entries (24-bit ID limit).
    ///
    /// # Note
    ///
    /// This method does NOT deduplicate. If you want to reuse existing graphemes,
    /// use [`intern()`](Self::intern) instead.
    #[must_use]
    pub fn alloc(&mut self, grapheme: &str) -> GraphemeId {
        let width = crate::unicode::display_width(grapheme);
        // Saturate width to u8 range, then GraphemeId::new() will saturate to 127
        let width_u8 = width.min(u8::MAX as usize) as u8;
        self.alloc_with_cached_width(grapheme, width_u8)
    }

    pub(super) fn alloc_with_cached_width(&mut self, grapheme: &str, width: u8) -> GraphemeId {
        let slot = Slot::new(grapheme.to_owned(), width);

        let pool_id = if let Some(free_id) = self.free_list.pop() {
            // Reuse a freed slot
            self.slots[free_id as usize] = slot;
            free_id
        } else {
            // Allocate new slot
            let id = self.slots.len() as u32;
            // Exceeding 24-bit pool ID limit would cause ID collisions and use-after-free bugs.
            assert!(
                id <= MAX_POOL_ID,
                "GraphemePool exceeded 16M entry limit (id={id})"
            );
            self.slots.push(slot);
            id
        };

        // Add to index for O(1) intern() lookup.
        //
        // Only allocate an owned key when this exact (grapheme, width) pair is
        // not already indexed.
        let lookup = (grapheme, width);
        let previous_head = if let Some(head) = self.index.get_mut(&lookup as &dyn GraphemeKeyRef) {
            Some(std::mem::replace(head, pool_id))
        } else {
            self.index.insert(
                GraphemeKey {
                    text: grapheme.to_owned(),
                    width,
                },
                pool_id,
            );
            None
        };
        if let Some(previous_head) = previous_head {
            self.slots[pool_id as usize].duplicate_next = previous_head;
            self.slots[previous_head as usize].duplicate_prev = pool_id;
        }

        // Update lifetime statistics
        self.total_allocations = self.total_allocations.saturating_add(1);
        let active = self.active_count();
        if active > self.peak_usage {
            self.peak_usage = active;
        }

        GraphemeId::new(pool_id, width)
    }

    /// Intern a grapheme, returning an existing ID if already allocated.
    ///
    /// If the grapheme already exists in the pool (with refcount > 0), increments
    /// its refcount and returns the existing ID. Otherwise, allocates a new slot.
    ///
    /// This is useful for deduplicating repeated graphemes.
    ///
    /// # Performance
    ///
    /// Uses O(1) HashMap lookup instead of linear scan.
    #[must_use]
    pub fn intern(&mut self, grapheme: &str) -> GraphemeId {
        let width = crate::unicode::display_width(grapheme);
        let width = width.min(u8::MAX as usize) as u8;
        self.intern_with_cached_width(grapheme, width)
    }

    pub(super) fn intern_with_cached_width(&mut self, grapheme: &str, width: u8) -> GraphemeId {
        // O(1) lookup via flat HashMap index without allocating a String key.
        let lookup = (grapheme, width);
        if let Some(&pool_id) = self.index.get(&lookup as &dyn GraphemeKeyRef) {
            // Verify slot is still active (not freed)
            if let Some(slot) = self.slots.get(pool_id as usize) {
                if !slot.is_free() {
                    self.incref_by_pool_id(pool_id);
                    return GraphemeId::new(pool_id, width);
                }
            }
            // Index entry is stale (slot was freed) - remove it and allocate fresh
            self.remove_index_entry(grapheme, width, pool_id, 0);
        }

        // Not found in index - allocate new (which also adds to index)
        self.alloc_with_cached_width(grapheme, width)
    }

    /// Increment the reference count for a grapheme ID.
    ///
    /// # Safety
    ///
    /// If the ID is invalid or freed, this is a no-op.
    pub fn incref(&mut self, id: GraphemeId) {
        self.incref_by_pool_id(id.pool_id());
    }

    /// Increment refcount by pool ID directly.
    pub(super) fn incref_by_pool_id(&mut self, pool_id: u32) {
        if let Some(slot) = self.slots.get_mut(pool_id as usize) {
            if slot.refcount > 0 {
                slot.refcount = slot.refcount.saturating_add(1);
            }
        }
    }

    /// Decrement the reference count for a grapheme ID.
    ///
    /// Returns `true` if references remain, `false` if the slot was freed.
    ///
    /// # Safety
    ///
    /// If the ID is invalid or already freed, returns `false` without modification.
    pub fn decref(&mut self, id: GraphemeId) -> bool {
        self.decref_by_pool_id(id.pool_id())
    }

    /// Decrement refcount by pool ID directly.
    pub(super) fn decref_by_pool_id(&mut self, pool_id: u32) -> bool {
        let Some(slot) = self.slots.get_mut(pool_id as usize) else {
            return false;
        };
        if slot.refcount == 0 {
            return false;
        }
        slot.refcount -= 1;
        if slot.refcount > 0 {
            return true;
        }

        let bytes = std::mem::take(&mut slot.bytes);
        let width = slot.width;
        let previous = std::mem::take(&mut slot.duplicate_prev);
        let next = std::mem::take(&mut slot.duplicate_next);
        if previous != 0 {
            self.slots[previous as usize].duplicate_next = next;
        }
        if next != 0 {
            self.slots[next as usize].duplicate_prev = previous;
        }
        self.remove_index_entry(&bytes, width, pool_id, next);
        self.free_list.push(pool_id);
        self.total_frees = self.total_frees.saturating_add(1);
        false
    }

    pub(super) fn remove_index_entry(
        &mut self,
        grapheme: &str,
        width: u8,
        pool_id: u32,
        next: u32,
    ) {
        let lookup = (grapheme, width);
        let key: &dyn GraphemeKeyRef = &lookup;
        if let Some(head) = self.index.get_mut(key) {
            if *head == pool_id {
                if next == 0 {
                    self.index.remove(key);
                } else {
                    *head = next;
                }
            }
        }
    }

    /// Get the grapheme string for an ID.
    ///
    /// Returns `None` if the ID is invalid or the slot is freed.
    #[must_use]
    pub fn get(&self, id: GraphemeId) -> Option<&str> {
        self.get_by_pool_id(id.pool_id())
    }

    /// Get grapheme by pool ID directly.
    #[must_use]
    pub fn get_by_pool_id(&self, pool_id: u32) -> Option<&str> {
        self.slots.get(pool_id as usize).and_then(|slot| {
            if slot.is_free() {
                None
            } else {
                Some(slot.bytes.as_str())
            }
        })
    }

    /// Get the refcount for a grapheme ID.
    ///
    /// Returns 0 for invalid or freed IDs.
    #[must_use]
    pub fn refcount(&self, id: GraphemeId) -> u32 {
        self.slots
            .get(id.pool_id() as usize)
            .map_or(0, |slot| slot.refcount)
    }

    /// Check if an ID is valid (allocated and not freed).
    #[must_use]
    pub fn is_valid(&self, id: GraphemeId) -> bool {
        self.slots
            .get(id.pool_id() as usize)
            .is_some_and(|slot| !slot.is_free())
    }
}
