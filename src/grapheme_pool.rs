//! Reference-counted grapheme pool for multi-codepoint character clusters.
//!
//! This module implements a pool for storing grapheme clusters (emoji, ZWJ sequences,
//! combining characters) that are too complex to represent as a single `char`. The pool
//! uses reference counting and a free-list for efficient memory reuse.
//!
//! # Design
//!
//! Per the Zig spec (EXISTING_OPENTUI_STRUCTURE.md section 3):
//! - Slots store UTF-8 bytes of grapheme clusters
//! - 24-bit ID allows ~16M unique graphemes
//! - Reference counting for memory reuse
//! - Free-list for O(1) slot reuse
//! - HashMap index for O(1) intern() lookup (avoiding O(n) linear scan)
//!
//! # Usage
//!
//! ```
//! use cellblit::grapheme_pool::GraphemePool;
//!
//! let mut pool = GraphemePool::new();
//!
//! // Allocate a grapheme
//! let id = pool.alloc("👨‍👩‍👧");
//!
//! // Retrieve it later
//! assert_eq!(pool.get(id), Some("👨‍👩‍👧"));
//!
//! // Reference counting
//! pool.incref(id);
//! assert!(pool.decref(id)); // Still has references
//! assert!(!pool.decref(id)); // Freed, returns false
//! ```
//!
//! # Invariants
//!
//! - Pool ID 0 is reserved/invalid (placeholder IDs use pool_id 0)
//! - Refcount starts at 1 on alloc
//! - decref returns `true` if references remain, `false` if freed
//! - get returns `None` for freed or invalid IDs

use crate::cell::GraphemeId;
use std::borrow::{Borrow, Cow};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq)]
struct GraphemeKey {
    text: String,
    width: u8,
}

trait GraphemeKeyRef {
    fn key_parts(&self) -> (&str, u8);
}

impl GraphemeKeyRef for GraphemeKey {
    fn key_parts(&self) -> (&str, u8) {
        (self.text.as_str(), self.width)
    }
}

impl GraphemeKeyRef for (&str, u8) {
    fn key_parts(&self) -> (&str, u8) {
        *self
    }
}

impl Hash for GraphemeKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

impl<'a> Borrow<dyn GraphemeKeyRef + 'a> for GraphemeKey {
    fn borrow(&self) -> &(dyn GraphemeKeyRef + 'a) {
        self
    }
}

impl PartialEq for dyn GraphemeKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.key_parts() == other.key_parts()
    }
}

impl Eq for dyn GraphemeKeyRef + '_ {}

impl Hash for dyn GraphemeKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key_parts().hash(state);
    }
}

/// Maximum pool ID (24-bit limit).
pub const MAX_POOL_ID: u32 = 0x00FF_FFFF;

/// Default soft limit for pool size (1 million entries).
pub const DEFAULT_SOFT_LIMIT: usize = 1_000_000;

/// Utilization threshold considered "high" (80%).
pub const HIGH_UTILIZATION_THRESHOLD: usize = 80;

/// Minimum fragmentation ratio to consider compaction (50%).
pub const COMPACTION_FRAGMENTATION_THRESHOLD: f32 = 0.5;

/// Minimum pool size to consider compaction worthwhile.
pub const COMPACTION_MIN_SLOTS: usize = 1000;

/// Result of a pool compaction operation.
///
/// Contains the remapping from old IDs to new IDs, which callers must use
/// to update their stored [`GraphemeId`] references. Any ID not present in
/// `old_to_new` was either invalid or freed before compaction.
#[derive(Clone, Debug, Default)]
pub struct CompactionResult {
    /// Mapping from old pool IDs to new pool IDs.
    ///
    /// Callers must iterate through their stored IDs and remap them:
    /// ```ignore
    /// for id in buffer.grapheme_ids_mut() {
    ///     if let Some(&new_id) = result.old_to_new.get(&id.pool_id()) {
    ///         *id = GraphemeId::new(new_id, id.width());
    ///     }
    /// }
    /// ```
    pub old_to_new: HashMap<u32, u32>,
    /// Number of free slots removed during compaction.
    pub slots_freed: usize,
    /// Estimated bytes saved by compaction.
    pub bytes_saved: usize,
}

impl CompactionResult {
    /// Check if any IDs were remapped.
    #[must_use]
    pub fn has_remappings(&self) -> bool {
        !self.old_to_new.is_empty()
    }

    /// Remap a pool ID to its new value, if it changed.
    ///
    /// Returns `Some(new_id)` if the ID was remapped, `None` if it wasn't
    /// (either because it didn't exist or because compaction didn't occur).
    #[must_use]
    pub fn remap(&self, old_id: u32) -> Option<u32> {
        self.old_to_new.get(&old_id).copied()
    }
}

/// Statistics about pool utilization.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolStats {
    /// Total number of allocated slots (including freed).
    pub total_slots: usize,
    /// Number of actively used slots.
    pub active_slots: usize,
    /// Number of free slots available for reuse.
    pub free_slots: usize,
    /// Configured soft limit for the pool.
    pub soft_limit: usize,
    /// Current utilization percentage (0-100).
    pub utilization_percent: usize,
    /// Peak number of active slots (lifetime high-water mark).
    pub peak_usage: usize,
    /// Total number of allocations over pool lifetime.
    pub total_allocations: u64,
    /// Total number of frees over pool lifetime.
    pub total_frees: u64,
}

impl PoolStats {
    /// Check if utilization is at or above a given threshold percentage.
    #[must_use]
    pub fn is_above_threshold(&self, threshold_percent: usize) -> bool {
        self.utilization_percent >= threshold_percent
    }
}

/// Internal slot in the grapheme pool.
#[derive(Clone, Debug)]
struct Slot {
    /// The grapheme cluster string.
    bytes: String,
    /// Reference count (0 = free).
    refcount: u32,
    /// Cached display width.
    width: u8,
    /// Neighboring live slots with identical text and width; 0 marks an end.
    duplicate_prev: u32,
    duplicate_next: u32,
}

impl Slot {
    /// Create a new slot with initial refcount of 1.
    fn new(bytes: String, width: u8) -> Self {
        Self {
            bytes,
            refcount: 1,
            width,
            duplicate_prev: 0,
            duplicate_next: 0,
        }
    }

    /// Check if this slot is free.
    fn is_free(&self) -> bool {
        self.refcount == 0
    }
}

/// Reference-counted pool for grapheme clusters.
///
/// Stores multi-codepoint graphemes (emoji, ZWJ sequences, combining characters)
/// and provides O(1) access via [`GraphemeId`].
///
/// # Thread Safety
///
/// `GraphemePool` is not thread-safe. For concurrent access, wrap in appropriate
/// synchronization primitives (e.g., `Mutex` or `RwLock`).
#[derive(Clone, Debug)]
pub struct GraphemePool {
    /// Storage for grapheme slots. Index 0 is reserved (invalid).
    slots: Vec<Slot>,
    /// Stack of free slot indices for reuse.
    free_list: Vec<u32>,
    /// O(1) lookup index: (grapheme string, cached width) → slot ID.
    /// Points to the head of each live duplicate list.
    index: HashMap<GraphemeKey, u32>,
    /// Configurable soft limit for pool size (advisory, not enforced by alloc).
    soft_limit: usize,
    /// Peak number of active slots (lifetime high-water mark).
    peak_usage: usize,
    /// Total number of allocations over pool lifetime.
    total_allocations: u64,
    /// Total number of frees over pool lifetime.
    total_frees: u64,
    /// Configurable fragmentation ratio threshold for should_compact().
    /// Default is COMPACTION_FRAGMENTATION_THRESHOLD (0.5).
    compact_threshold: f32,
}

impl Default for GraphemePool {
    fn default() -> Self {
        Self::new()
    }
}

static DEFAULT_GRAPHEME_POOL: OnceLock<Mutex<GraphemePool>> = OnceLock::new();

fn default_grapheme_pool() -> &'static Mutex<GraphemePool> {
    DEFAULT_GRAPHEME_POOL.get_or_init(|| Mutex::new(GraphemePool::new()))
}

/// Lock the process-wide pool, ignoring poisoning.
///
/// Do not turn this back into `expect`. The pool is a single process-global
/// mutex behind every grapheme write, so one panic anywhere while it is held
/// would poison it for the rest of the process and make every later
/// `intern_default`, `incref_managed`, `decref_managed` and `resolve_managed`
/// panic in turn. That is exactly the case the threaded renderer is built to
/// survive: its `catch_unwind` keeps the process alive after a render-thread
/// panic, and a poisoned pool would then kill the main thread on its next
/// frame.
///
/// Ignoring poisoning is sound here. The worst a half-finished mutation can
/// leave behind is a wrong refcount — a slot freed early or kept alive too
/// long. Neither is memory-unsafe: slot contents stay valid UTF-8 and every
/// lookup is bounds-checked, so the visible damage is at most one wrong
/// grapheme on screen. Losing every remaining frame is far worse.
fn lock_default_grapheme_pool() -> std::sync::MutexGuard<'static, GraphemePool> {
    default_grapheme_pool()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Inspect utilization statistics of the process-global grapheme pool.
#[must_use]
pub fn default_pool_stats() -> PoolStats {
    lock_default_grapheme_pool().stats()
}

/// Inspect estimated heap bytes held by the process-global grapheme pool.
#[must_use]
pub fn default_pool_memory_usage() -> usize {
    lock_default_grapheme_pool().get_memory_usage()
}

/// Adjust the advisory soft limit on the process-global grapheme pool.
pub fn set_default_pool_soft_limit(limit: usize) {
    lock_default_grapheme_pool().set_soft_limit(limit);
}

/// Safely trim trailing freed slots and shrink backing allocations of the
/// process-global grapheme pool without invalidating active `GraphemeId`s.
/// Returns the number of trailing slots reclaimed.
#[allow(clippy::must_use_candidate)]
pub fn shrink_default_pool() -> usize {
    lock_default_grapheme_pool().shrink_to_fit()
}

pub(crate) fn intern_default(grapheme: &str) -> GraphemeId {
    let id = lock_default_grapheme_pool().intern(grapheme);
    GraphemeId::global(id.pool_id(), id.width() as u8)
}

/// Try to intern a process-global grapheme with an already-computed width.
///
/// Returns `None` when the width cannot be represented or a new slot would
/// exceed the pool's configured capacity. Existing matching entries remain
/// reusable at capacity.
#[must_use]
pub(crate) fn try_intern_default_with_width(grapheme: &str, width: usize) -> Option<GraphemeId> {
    lock_default_grapheme_pool()
        .try_intern_with_width(grapheme, width)
        .map(|id| GraphemeId::global(id.pool_id(), id.width() as u8))
}

pub(crate) fn incref_managed(pool: &mut GraphemePool, id: GraphemeId) {
    if id.is_placeholder() {
        return;
    }

    if id.is_global() {
        let mut default_pool = lock_default_grapheme_pool();
        default_pool.incref(GraphemeId::new(id.pool_id(), id.width() as u8));
    } else {
        pool.incref(id);
    }
}

pub(crate) fn decref_managed(pool: &mut GraphemePool, id: GraphemeId) -> bool {
    if id.is_placeholder() {
        return false;
    }

    if id.is_global() {
        let mut default_pool = lock_default_grapheme_pool();
        default_pool.decref(GraphemeId::new(id.pool_id(), id.width() as u8))
    } else {
        pool.decref(id)
    }
}

/// Acquire one process-global reference without a caller-owned pool.
pub(crate) fn incref_global(id: GraphemeId) {
    if id.is_placeholder() || !id.is_global() {
        return;
    }
    let mut default_pool = lock_default_grapheme_pool();
    default_pool.incref(GraphemeId::new(id.pool_id(), id.width() as u8));
}

/// Acquire process-global references for all qualifying IDs under a single lock.
pub(crate) fn incref_global_iter(ids: impl IntoIterator<Item = GraphemeId>) {
    let mut iter = ids
        .into_iter()
        .filter(|id| !id.is_placeholder() && id.is_global());
    if let Some(first) = iter.next() {
        let mut pool = lock_default_grapheme_pool();
        pool.incref_by_pool_id(first.pool_id());
        for id in iter {
            pool.incref_by_pool_id(id.pool_id());
        }
    }
}

/// Release one acquired process-global reference without a caller-owned pool.
pub(crate) fn decref_global(id: GraphemeId) {
    if id.is_placeholder() || !id.is_global() {
        return;
    }
    let mut default_pool = lock_default_grapheme_pool();
    default_pool.decref(GraphemeId::new(id.pool_id(), id.width() as u8));
}

/// Release process-global references for all qualifying IDs under a single lock.
pub(crate) fn decref_global_iter(ids: impl IntoIterator<Item = GraphemeId>) {
    let mut iter = ids
        .into_iter()
        .filter(|id| !id.is_placeholder() && id.is_global());
    if let Some(first) = iter.next() {
        let mut pool = lock_default_grapheme_pool();
        pool.decref_by_pool_id(first.pool_id());
        for id in iter {
            pool.decref_by_pool_id(id.pool_id());
        }
    }
}

#[cfg(test)]
pub(crate) fn managed_refcount(pool: &GraphemePool, id: GraphemeId) -> u32 {
    if id.is_placeholder() {
        return 0;
    }
    if id.is_global() {
        let default_pool = lock_default_grapheme_pool();
        default_pool.refcount(GraphemeId::new(id.pool_id(), id.width() as u8))
    } else {
        pool.refcount(id)
    }
}

pub(crate) fn resolve_managed(pool: &GraphemePool, id: GraphemeId) -> Option<Cow<'_, str>> {
    if id.is_placeholder() {
        return None;
    }

    if id.is_global() {
        resolve_global(id).map(Cow::Owned)
    } else {
        pool.get(id).map(Cow::Borrowed)
    }
}

/// Borrow a managed grapheme string without allocating even when it resides in
/// the process-global pool.
pub(crate) fn with_resolved_managed<R>(
    pool: &GraphemePool,
    id: GraphemeId,
    f: impl FnOnce(&str) -> R,
) -> Option<R> {
    if id.is_placeholder() {
        return None;
    }

    if id.is_global() {
        let default_pool = lock_default_grapheme_pool();
        default_pool.get_by_pool_id(id.pool_id()).map(f)
    } else {
        pool.get(id).map(f)
    }
}

/// Borrow a grapheme string from the process-wide default pool without
/// allocating.
pub(crate) fn with_resolved_global<R>(id: GraphemeId, f: impl FnOnce(&str) -> R) -> Option<R> {
    if id.is_placeholder() || !id.is_global() {
        return None;
    }
    let default_pool = lock_default_grapheme_pool();
    default_pool.get_by_pool_id(id.pool_id()).map(f)
}

/// Resolve a grapheme that lives in the process-wide default pool.
///
/// Cells drawn without an explicit pool intern their graphemes globally, so a
/// reader holding only the buffer can still recover the text. Ids belonging to
/// a caller-owned pool return `None`; that text is only reachable through the
/// pool that owns it.
pub(crate) fn resolve_global(id: GraphemeId) -> Option<String> {
    if id.is_placeholder() || !id.is_global() {
        return None;
    }
    let default_pool = lock_default_grapheme_pool();
    default_pool
        .get_by_pool_id(id.pool_id())
        .map(std::string::ToString::to_string)
}

pub(crate) fn is_managed(id: GraphemeId) -> bool {
    !id.is_placeholder()
}

impl GraphemePool {
    /// Create a new empty grapheme pool with default soft limit.
    ///
    /// The pool starts with slot 0 reserved as invalid/placeholder.
    #[must_use]
    pub fn new() -> Self {
        Self {
            // Reserve slot 0 as invalid placeholder
            slots: vec![Slot {
                bytes: String::new(),
                refcount: 0,
                width: 0,
                duplicate_prev: 0,
                duplicate_next: 0,
            }],
            free_list: Vec::new(),
            index: HashMap::new(),
            soft_limit: DEFAULT_SOFT_LIMIT,
            peak_usage: 0,
            total_allocations: 0,
            total_frees: 0,
            compact_threshold: COMPACTION_FRAGMENTATION_THRESHOLD,
        }
    }

    /// Create a pool with pre-allocated capacity.
    ///
    /// # Arguments
    ///
    /// * `capacity` - Number of slots to pre-allocate (excludes reserved slot 0)
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let mut slots = Vec::with_capacity(capacity + 1);
        // Reserve slot 0
        slots.push(Slot {
            bytes: String::new(),
            refcount: 0,
            width: 0,
            duplicate_prev: 0,
            duplicate_next: 0,
        });
        Self {
            slots,
            free_list: Vec::new(),
            index: HashMap::with_capacity(capacity),
            soft_limit: DEFAULT_SOFT_LIMIT,
            peak_usage: 0,
            total_allocations: 0,
            total_frees: 0,
            compact_threshold: COMPACTION_FRAGMENTATION_THRESHOLD,
        }
    }

    /// Create a pool with a custom soft limit.
    ///
    /// The soft limit is advisory and used for utilization metrics.
    /// It does not prevent allocations - use [`try_alloc()`](Self::try_alloc)
    /// if you want to check before allocating.
    ///
    /// # Arguments
    ///
    /// * `soft_limit` - Maximum number of active entries for "normal" operation
    #[must_use]
    pub fn with_soft_limit(soft_limit: usize) -> Self {
        Self {
            slots: vec![Slot {
                bytes: String::new(),
                refcount: 0,
                width: 0,
                duplicate_prev: 0,
                duplicate_next: 0,
            }],
            free_list: Vec::new(),
            index: HashMap::new(),
            soft_limit,
            peak_usage: 0,
            total_allocations: 0,
            total_frees: 0,
            compact_threshold: COMPACTION_FRAGMENTATION_THRESHOLD,
        }
    }

    /// Set the soft limit for this pool.
    ///
    /// Returns `&mut self` for builder-style chaining.
    pub fn set_soft_limit(&mut self, limit: usize) -> &mut Self {
        self.soft_limit = limit;
        self
    }

    /// Get the configured soft limit.
    #[must_use]
    pub fn soft_limit(&self) -> usize {
        self.soft_limit
    }

    /// Try to allocate a grapheme, returning `None` if the pool is at soft limit.
    ///
    /// Unlike [`alloc()`](Self::alloc), this respects the soft limit and returns
    /// `None` instead of allocating when the pool is full. It still allows
    /// reuse of freed slots.
    ///
    /// # Arguments
    ///
    /// * `grapheme` - The grapheme cluster string to store
    ///
    /// # Returns
    ///
    /// `Some(GraphemeId)` if allocation succeeded, `None` if at soft limit
    /// and no free slots are available for reuse.
    #[must_use]
    pub fn try_alloc(&mut self, grapheme: &str) -> Option<GraphemeId> {
        // Allow allocation if:
        // 1. There are free slots to reuse, OR
        // 2. We're below the soft limit
        let active = self.active_count();
        if self.free_list.is_empty() && active >= self.soft_limit {
            return None;
        }

        Some(self.alloc(grapheme))
    }

    /// Try to intern a grapheme, returning `None` if new allocation would exceed soft limit.
    ///
    /// If the grapheme already exists, always succeeds (just increments refcount).
    /// Only returns `None` when a new allocation would be needed and soft limit is reached.
    #[must_use]
    pub fn try_intern(&mut self, grapheme: &str) -> Option<GraphemeId> {
        let width = crate::unicode::display_width(grapheme);
        let width = width.min(u8::MAX as usize) as u8;
        self.try_intern_with_cached_width(grapheme, width)
    }

    /// Try to intern a grapheme using an already-computed cached width.
    ///
    /// This operation is non-panicking for invalid widths and capacity
    /// exhaustion. It respects both the hard ID limit and the configured soft
    /// limit when a new slot is required.
    #[must_use]
    pub fn try_intern_with_width(&mut self, grapheme: &str, width: usize) -> Option<GraphemeId> {
        let width = u8::try_from(width).ok()?;
        if width > GraphemeId::MAX_WIDTH {
            return None;
        }
        self.try_intern_with_cached_width(grapheme, width)
    }

    fn try_intern_with_cached_width(&mut self, grapheme: &str, width: u8) -> Option<GraphemeId> {
        // O(1) lookup via flat HashMap index without allocating a String key.
        let lookup = (grapheme, width);
        if let Some(&pool_id) = self.index.get(&lookup as &dyn GraphemeKeyRef) {
            // Verify slot is still active (not freed)
            if let Some(slot) = self.slots.get(pool_id as usize) {
                if !slot.is_free() {
                    self.incref_by_pool_id(pool_id);
                    return Some(GraphemeId::new(pool_id, width));
                }
            }
            // Index entry is stale - remove it
            self.remove_index_entry(grapheme, width, pool_id, 0);
        }

        if self.is_full() || (self.free_list.is_empty() && self.active_count() >= self.soft_limit) {
            return None;
        }
        Some(self.alloc_with_cached_width(grapheme, width))
    }

    /// Compact the pool by removing gaps from freed slots.
    ///
    /// This defragments the pool by creating new contiguous storage containing
    /// only active entries. All existing pool IDs become invalid and must be
    /// remapped using the returned [`CompactionResult::old_to_new`] mapping.
    ///
    /// # Important
    ///
    /// **All code holding [`GraphemeId`] references must update them after compaction!**
    /// Failure to do so will result in incorrect lookups or panics.
    ///
    /// # When to Compact
    ///
    /// Use [`should_compact()`](Self::should_compact) to check if compaction would be beneficial.
    /// Compaction is most useful when:
    /// - Fragmentation is high (>50% of slots are freed)
    /// - The pool is large (>1000 slots)
    /// - Memory pressure is a concern
    ///
    /// # Returns
    ///
    /// A [`CompactionResult`] containing:
    /// - `old_to_new`: Mapping from old pool IDs to new pool IDs
    /// - `slots_freed`: Number of free slots removed
    /// - `bytes_saved`: Estimated memory reclaimed
    ///
    /// # Example
    ///
    /// ```
    /// use cellblit::grapheme_pool::GraphemePool;
    ///
    /// let mut pool = GraphemePool::new();
    ///
    /// // Allocate some entries
    /// let id1 = pool.alloc("alpha");
    /// let id2 = pool.alloc("beta");
    /// let id3 = pool.alloc("gamma");
    ///
    /// // Free the middle one - creates a gap
    /// pool.decref(id2);
    ///
    /// // Now id1 is at slot 1, id3 is at slot 3 (gap at 2)
    /// assert_eq!(id1.pool_id(), 1);
    /// assert_eq!(id3.pool_id(), 3);
    ///
    /// // Compact to remove the gap
    /// let result = pool.compact();
    ///
    /// // Slots are now contiguous: 0 (reserved), 1 (alpha), 2 (gamma)
    /// assert_eq!(result.slots_freed, 1);
    ///
    /// // Remap the IDs
    /// let new_id1 = result.remap(id1.pool_id()).unwrap_or(id1.pool_id());
    /// let new_id3 = result.remap(id3.pool_id()).unwrap_or(id3.pool_id());
    ///
    /// // Verify the remapped IDs work
    /// use cellblit::cell::GraphemeId;
    /// let remapped1 = GraphemeId::new(new_id1, id1.width() as u8);
    /// let remapped3 = GraphemeId::new(new_id3, id3.width() as u8);
    ///
    /// assert_eq!(pool.get(remapped1), Some("alpha"));
    /// assert_eq!(pool.get(remapped3), Some("gamma"));
    /// ```
    #[must_use]
    pub fn compact(&mut self) -> CompactionResult {
        // Early exit if nothing to compact
        if self.free_list.is_empty() {
            return CompactionResult::default();
        }

        let slots_freed = self.free_list.len();

        // Estimate bytes saved: average slot size * freed count
        // This is approximate since we're clearing String heap allocations
        let avg_slot_heap: usize = self
            .slots
            .iter()
            .skip(1)
            .filter(|s| !s.is_free())
            .map(|s| s.bytes.capacity())
            .sum::<usize>()
            .checked_div(self.active_count())
            .unwrap_or(0);
        let bytes_saved = slots_freed * (std::mem::size_of::<Slot>() + avg_slot_heap);

        // Build new compact storage
        let active_count = self.active_count();
        let mut new_slots = Vec::with_capacity(active_count + 1);
        let mut old_to_new = HashMap::with_capacity(active_count);
        let mut new_index: HashMap<GraphemeKey, u32> = HashMap::with_capacity(active_count);

        // Keep reserved slot 0
        new_slots.push(Slot {
            bytes: String::new(),
            refcount: 0,
            width: 0,
            duplicate_prev: 0,
            duplicate_next: 0,
        });

        // Copy active slots to new contiguous positions
        for (old_id, slot) in self.slots.iter().enumerate().skip(1) {
            if slot.is_free() {
                continue;
            }

            let new_id = new_slots.len() as u32;
            old_to_new.insert(old_id as u32, new_id);
            let previous_head = new_index.insert(
                GraphemeKey {
                    text: slot.bytes.clone(),
                    width: slot.width,
                },
                new_id,
            );
            let mut new_slot = slot.clone();
            new_slot.duplicate_prev = 0;
            new_slot.duplicate_next = previous_head.unwrap_or(0);
            if let Some(previous_head) = previous_head {
                new_slots[previous_head as usize].duplicate_prev = new_id;
            }
            new_slots.push(new_slot);
        }

        // Swap in new data structures
        self.slots = new_slots;
        self.free_list.clear();
        self.index = new_index;

        CompactionResult {
            old_to_new,
            slots_freed,
            bytes_saved,
        }
    }
}

mod allocation;
mod batch;
mod metrics;

#[cfg(test)]
mod tests;
