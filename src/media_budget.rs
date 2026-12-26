//! Bounded per-viewport decoded media residency accounting and LRU cache.
//!
//! Enforces a single aggregate byte cap across decoded Kitty, Sixel, and audio
//! buffers for one viewport (default [`DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES`],
//! 64 MiB). Accounting runs **before** allocation so an oversized asset or a
//! pinned-out viewport degrades cleanly without overrunning the cap or
//! evicting live assets unnecessarily.

#![forbid(unsafe_code)]

use std::collections::{BTreeMap, HashMap};
use std::fmt;

/// Default aggregate decoded media residency ceiling per viewport: 64 MiB.
pub const DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES: usize = 64 * 1024 * 1024;

/// Decoded media class accounted within a viewport's shared byte budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum MediaKind {
    /// Decoded image or uploaded raster backing Kitty graphics placements.
    Kitty,
    /// Decoded/quantized pixel raster backing Sixel graphics placements.
    Sixel,
    /// Decoded PCM audio buffer resident in the viewport's audio engine.
    Audio,
}

impl MediaKind {
    /// Stable lowercase identifier for diagnostics and telemetry.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Kitty => "kitty",
            Self::Sixel => "sixel",
            Self::Audio => "audio",
        }
    }
}

/// Stable viewport-scoped key identifying one resident media asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MediaAssetKey {
    /// Media class (Kitty, Sixel, or Audio).
    pub kind: MediaKind,
    /// Caller-assigned stable numeric asset identifier within `kind`.
    pub id: u64,
}

impl MediaAssetKey {
    /// Construct a viewport media asset key.
    #[must_use]
    pub const fn new(kind: MediaKind, id: u64) -> Self {
        Self { kind, id }
    }
}

/// One asset evicted from the viewport budget to free space or on detach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaEviction {
    /// Key of the evicted asset.
    pub key: MediaAssetKey,
    /// Decoded bytes released by evicting this asset.
    pub bytes: usize,
}

/// Cumulative and current accounting counters for one [`ViewportMediaBudget`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct MediaBudgetStats {
    /// Configured aggregate ceiling in bytes.
    pub budget_bytes: usize,
    /// Current aggregate resident bytes across all media classes.
    pub resident_bytes: usize,
    /// Current resident Kitty bytes.
    pub kitty_bytes: usize,
    /// Current resident Sixel bytes.
    pub sixel_bytes: usize,
    /// Current resident Audio bytes.
    pub audio_bytes: usize,
    /// Highest aggregate resident bytes ever observed.
    pub peak_resident_bytes: usize,
    /// Total successful admissions/reservations.
    pub admissions: u64,
    /// Total LRU evictions performed under pressure.
    pub evictions: u64,
    /// Cumulative bytes reclaimed by LRU evictions.
    pub evicted_bytes: usize,
    /// Total reservations rejected (triggering graceful degradation/fallback).
    pub fallbacks: u64,
    /// Total explicit single-asset releases.
    pub releases: u64,
    /// Total full viewport detach clears.
    pub detach_clears: u64,
}

/// Outcome of admitting or resizing an asset inside [`ViewportMediaBudget`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MediaReserveOutcome {
    /// Key that was reserved.
    pub key: MediaAssetKey,
    /// Byte count now accounted to `key`.
    pub bytes: usize,
    /// Older unpinned assets evicted in strict LRU order to fit `key`.
    pub evicted: Vec<MediaEviction>,
    /// True when eviction was required to fit the asset within the budget.
    pub degraded_from_pressure: bool,
}

/// Reason pre-allocation accounting rejected a media reservation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaBudgetReject {
    /// The single requested asset alone exceeds the viewport's total cap.
    ExceedsViewportBudget {
        /// Requested decoded size in bytes.
        requested_bytes: usize,
        /// Configured viewport cap in bytes.
        budget_bytes: usize,
    },
    /// Active pinned assets leave too little unpinned room for this request.
    BudgetExhaustedByPinned {
        /// Requested decoded size in bytes.
        requested_bytes: usize,
        /// Unpinned bytes remaining under the cap (excluding any previous
        /// allocation held by the same key).
        available_bytes: usize,
        /// Bytes currently locked by pinned assets.
        pinned_bytes: usize,
    },
}

impl fmt::Display for MediaBudgetReject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ExceedsViewportBudget {
                requested_bytes,
                budget_bytes,
            } => write!(
                f,
                "media asset requires {requested_bytes} bytes, exceeding viewport budget of {budget_bytes} bytes"
            ),
            Self::BudgetExhaustedByPinned {
                requested_bytes,
                available_bytes,
                pinned_bytes,
            } => write!(
                f,
                "media asset requires {requested_bytes} bytes, but only {available_bytes} unpinned bytes remain ({pinned_bytes} pinned)"
            ),
        }
    }
}

impl std::error::Error for MediaBudgetReject {}

/// Combined error returned by pre-accounted allocation helpers.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MediaAllocError<E> {
    /// Rejected by pre-allocation budget accounting before decoding/allocating.
    Budget(MediaBudgetReject),
    /// The caller's decode/allocation closure returned an error (reservation
    /// was rolled back automatically).
    Allocate(E),
}

impl<E> From<MediaBudgetReject> for MediaAllocError<E> {
    fn from(value: MediaBudgetReject) -> Self {
        Self::Budget(value)
    }
}

impl<E: fmt::Display> fmt::Display for MediaAllocError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Budget(err) => err.fmt(f),
            Self::Allocate(err) => write!(f, "media allocation failed: {err}"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for MediaAllocError<E> {}

#[derive(Clone, Copy, Debug)]
struct BudgetEntry {
    bytes: usize,
    last_used_seq: u64,
    pinned: bool,
}

/// Per-viewport decoded media residency ledger enforcing an aggregate byte cap
/// across Kitty, Sixel, and audio assets with strict LRU eviction.
#[derive(Debug)]
pub struct ViewportMediaBudget {
    budget_bytes: usize,
    entries: HashMap<MediaAssetKey, BudgetEntry>,
    lru_order: BTreeMap<u64, MediaAssetKey>,
    next_seq: u64,
    stats: MediaBudgetStats,
}

impl Default for ViewportMediaBudget {
    fn default() -> Self {
        Self::new()
    }
}

impl ViewportMediaBudget {
    /// Create a viewport media budget with the default 64 MiB ceiling.
    #[must_use]
    pub fn new() -> Self {
        Self::with_budget_bytes(DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES)
    }

    /// Create a viewport media budget with an explicit byte ceiling.
    #[must_use]
    pub fn with_budget_bytes(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            entries: HashMap::new(),
            lru_order: BTreeMap::new(),
            next_seq: 1,
            stats: MediaBudgetStats {
                budget_bytes,
                ..MediaBudgetStats::default()
            },
        }
    }

    /// Configured maximum aggregate decoded bytes for this viewport.
    #[must_use]
    pub const fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    /// Update the viewport byte cap, immediately evicting unpinned LRU entries
    /// if current residency exceeds the new cap.
    pub fn set_budget_bytes(&mut self, budget_bytes: usize) -> Vec<MediaEviction> {
        self.budget_bytes = budget_bytes;
        self.stats.budget_bytes = budget_bytes;
        let mut evicted = Vec::new();
        while self.stats.resident_bytes > self.budget_bytes {
            let Some(victim) = self.oldest_unpinned_key(None) else {
                break;
            };
            if let Some(bytes) = self.remove_entry_internal(victim) {
                self.stats.evictions = self.stats.evictions.saturating_add(1);
                self.stats.evicted_bytes = self.stats.evicted_bytes.saturating_add(bytes);
                evicted.push(MediaEviction { key: victim, bytes });
            } else {
                break;
            }
        }
        evicted
    }

    /// Current aggregate resident decoded bytes across Kitty, Sixel, and Audio.
    #[must_use]
    pub const fn resident_bytes(&self) -> usize {
        self.stats.resident_bytes
    }

    /// Current resident decoded bytes for one specific [`MediaKind`].
    #[must_use]
    pub const fn resident_bytes_for(&self, kind: MediaKind) -> usize {
        match kind {
            MediaKind::Kitty => self.stats.kitty_bytes,
            MediaKind::Sixel => self.stats.sixel_bytes,
            MediaKind::Audio => self.stats.audio_bytes,
        }
    }

    /// Number of resident entries currently tracked in this viewport.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Whether `key` is currently resident in this viewport.
    #[must_use]
    pub fn contains(&self, key: MediaAssetKey) -> bool {
        self.entries.contains_key(&key)
    }

    /// Snapshot of current and cumulative accounting counters.
    #[must_use]
    pub const fn stats(&self) -> MediaBudgetStats {
        self.stats
    }

    /// Account `bytes` for `key` **before** allocating the decoded buffer.
    ///
    /// Evicts oldest unpinned entries in LRU order if necessary. If the single
    /// asset exceeds `budget_bytes` or cannot fit behind pinned entries,
    /// returns `Err` without mutating or evicting any live entries.
    pub fn reserve(
        &mut self,
        key: MediaAssetKey,
        bytes: usize,
    ) -> Result<MediaReserveOutcome, MediaBudgetReject> {
        if bytes > self.budget_bytes {
            self.stats.fallbacks = self.stats.fallbacks.saturating_add(1);
            return Err(MediaBudgetReject::ExceedsViewportBudget {
                requested_bytes: bytes,
                budget_bytes: self.budget_bytes,
            });
        }

        let existing_bytes = self.entries.get(&key).map_or(0, |entry| entry.bytes);
        let existing_pinned = self.entries.get(&key).is_some_and(|entry| entry.pinned);

        // Compute pinned bytes held by *other* entries before evicting anything
        // so rejection never disturbs live assets.
        let other_pinned_bytes: usize = self
            .entries
            .iter()
            .filter(|&(entry_key, entry)| *entry_key != key && entry.pinned)
            .map(|(_, entry)| entry.bytes)
            .sum();
        let available_bytes = self.budget_bytes.saturating_sub(other_pinned_bytes);
        if bytes > available_bytes {
            self.stats.fallbacks = self.stats.fallbacks.saturating_add(1);
            return Err(MediaBudgetReject::BudgetExhaustedByPinned {
                requested_bytes: bytes,
                available_bytes,
                pinned_bytes: other_pinned_bytes,
            });
        }

        let mut evicted = Vec::new();
        while self
            .stats
            .resident_bytes
            .saturating_sub(existing_bytes)
            .saturating_add(bytes)
            > self.budget_bytes
        {
            let Some(victim) = self.oldest_unpinned_key(Some(key)) else {
                break;
            };
            if let Some(freed) = self.remove_entry_internal(victim) {
                self.stats.evictions = self.stats.evictions.saturating_add(1);
                self.stats.evicted_bytes = self.stats.evicted_bytes.saturating_add(freed);
                evicted.push(MediaEviction {
                    key: victim,
                    bytes: freed,
                });
            } else {
                break;
            }
        }

        if let Some(old) = self.entries.remove(&key) {
            self.lru_order.remove(&old.last_used_seq);
            self.sub_kind_bytes(key.kind, old.bytes);
        }

        let seq = self.allocate_seq();
        self.entries.insert(
            key,
            BudgetEntry {
                bytes,
                last_used_seq: seq,
                pinned: existing_pinned,
            },
        );
        self.lru_order.insert(seq, key);
        self.add_kind_bytes(key.kind, bytes);
        self.stats.admissions = self.stats.admissions.saturating_add(1);
        if self.stats.resident_bytes > self.stats.peak_resident_bytes {
            self.stats.peak_resident_bytes = self.stats.resident_bytes;
        }

        let degraded_from_pressure = !evicted.is_empty();
        Ok(MediaReserveOutcome {
            key,
            bytes,
            evicted,
            degraded_from_pressure,
        })
    }

    /// Account `planned_bytes` before executing `allocate`, automatically
    /// rolling back the reservation if `allocate` returns `Err`.
    pub fn reserve_and_allocate<T, E, F>(
        &mut self,
        key: MediaAssetKey,
        planned_bytes: usize,
        allocate: F,
    ) -> Result<(T, Vec<MediaEviction>), MediaAllocError<E>>
    where
        F: FnOnce() -> Result<T, E>,
    {
        let prior = self.entries.get(&key).copied();
        let outcome = self.reserve(key, planned_bytes)?;
        match allocate() {
            Ok(value) => Ok((value, outcome.evicted)),
            Err(error) => {
                self.rollback_reservation(key, prior);
                Err(MediaAllocError::Allocate(error))
            }
        }
    }

    fn rollback_reservation(&mut self, key: MediaAssetKey, prior: Option<BudgetEntry>) {
        self.remove_entry_internal(key);
        if let Some(old) = prior {
            let seq = self.allocate_seq();
            self.entries.insert(
                key,
                BudgetEntry {
                    bytes: old.bytes,
                    last_used_seq: seq,
                    pinned: old.pinned,
                },
            );
            self.lru_order.insert(seq, key);
            self.add_kind_bytes(key.kind, old.bytes);
        }
    }

    /// Mark an existing resident asset as most-recently-used.
    pub fn touch(&mut self, key: MediaAssetKey) -> bool {
        if !self.entries.contains_key(&key) {
            return false;
        }
        let new_seq = self.allocate_seq();
        let Some(entry) = self.entries.get_mut(&key) else {
            return false;
        };
        let old_seq = entry.last_used_seq;
        entry.last_used_seq = new_seq;
        self.lru_order.remove(&old_seq);
        self.lru_order.insert(new_seq, key);
        true
    }

    /// Pin or unpin an existing resident asset so active frame media cannot be
    /// evicted mid-pass.
    pub fn set_pinned(&mut self, key: MediaAssetKey, pinned: bool) -> bool {
        let Some(entry) = self.entries.get_mut(&key) else {
            return false;
        };
        entry.pinned = pinned;
        true
    }

    /// Release one resident asset and reclaim its accounted bytes immediately.
    pub fn release(&mut self, key: MediaAssetKey) -> Option<usize> {
        let bytes = self.remove_entry_internal(key)?;
        self.stats.releases = self.stats.releases.saturating_add(1);
        Some(bytes)
    }

    /// Release every resident media asset on viewport detach or teardown.
    pub fn detach_viewport(&mut self) -> Vec<MediaEviction> {
        let mut released = Vec::with_capacity(self.entries.len());
        let keys: Vec<MediaAssetKey> = self.lru_order.values().copied().collect();
        for key in keys {
            if let Some(bytes) = self.remove_entry_internal(key) {
                released.push(MediaEviction { key, bytes });
            }
        }
        self.entries.clear();
        self.lru_order.clear();
        self.stats.resident_bytes = 0;
        self.stats.kitty_bytes = 0;
        self.stats.sixel_bytes = 0;
        self.stats.audio_bytes = 0;
        self.stats.detach_clears = self.stats.detach_clears.saturating_add(1);
        self.shrink_to_fit();
        released
    }

    /// Shrink internal tracking tables after detach or heavy churn.
    pub fn shrink_to_fit(&mut self) {
        self.entries.shrink_to_fit();
    }

    fn allocate_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        seq
    }

    fn oldest_unpinned_key(&self, skip: Option<MediaAssetKey>) -> Option<MediaAssetKey> {
        for &candidate in self.lru_order.values() {
            if skip == Some(candidate) {
                continue;
            }
            if self.entries.get(&candidate).is_some_and(|e| !e.pinned) {
                return Some(candidate);
            }
        }
        None
    }

    fn remove_entry_internal(&mut self, key: MediaAssetKey) -> Option<usize> {
        let removed = self.entries.remove(&key)?;
        self.lru_order.remove(&removed.last_used_seq);
        self.sub_kind_bytes(key.kind, removed.bytes);
        Some(removed.bytes)
    }

    fn add_kind_bytes(&mut self, kind: MediaKind, bytes: usize) {
        self.stats.resident_bytes = self.stats.resident_bytes.saturating_add(bytes);
        match kind {
            MediaKind::Kitty => {
                self.stats.kitty_bytes = self.stats.kitty_bytes.saturating_add(bytes);
            }
            MediaKind::Sixel => {
                self.stats.sixel_bytes = self.stats.sixel_bytes.saturating_add(bytes);
            }
            MediaKind::Audio => {
                self.stats.audio_bytes = self.stats.audio_bytes.saturating_add(bytes);
            }
        }
    }

    fn sub_kind_bytes(&mut self, kind: MediaKind, bytes: usize) {
        self.stats.resident_bytes = self.stats.resident_bytes.saturating_sub(bytes);
        match kind {
            MediaKind::Kitty => {
                self.stats.kitty_bytes = self.stats.kitty_bytes.saturating_sub(bytes);
            }
            MediaKind::Sixel => {
                self.stats.sixel_bytes = self.stats.sixel_bytes.saturating_sub(bytes);
            }
            MediaKind::Audio => {
                self.stats.audio_bytes = self.stats.audio_bytes.saturating_sub(bytes);
            }
        }
    }
}

/// Outcome of inserting a decoded value into [`MediaResidencyCache`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MediaCacheInsert {
    /// Key stored in the cache.
    pub key: MediaAssetKey,
    /// Decoded byte size accounted to `key`.
    pub bytes: usize,
    /// Older entries evicted and dropped before allocating the new value.
    pub evicted: Vec<MediaEviction>,
    /// True when eviction was required to fit within the viewport budget.
    pub degraded_from_pressure: bool,
}

/// Owning per-viewport LRU cache pairing [`ViewportMediaBudget`] with actual
/// decoded payloads so evicted or detached buffers are physically dropped
/// before new allocations occur.
#[derive(Debug)]
pub struct MediaResidencyCache<T> {
    budget: ViewportMediaBudget,
    values: HashMap<MediaAssetKey, T>,
}

impl<T> Default for MediaResidencyCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> MediaResidencyCache<T> {
    /// Create an owning media cache with the default 64 MiB viewport budget.
    #[must_use]
    pub fn new() -> Self {
        Self::with_budget_bytes(DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES)
    }

    /// Create an owning media cache with an explicit byte budget.
    #[must_use]
    pub fn with_budget_bytes(budget_bytes: usize) -> Self {
        Self {
            budget: ViewportMediaBudget::with_budget_bytes(budget_bytes),
            values: HashMap::new(),
        }
    }

    /// Configured viewport budget in bytes.
    #[must_use]
    pub const fn budget_bytes(&self) -> usize {
        self.budget.budget_bytes()
    }

    /// Current resident decoded bytes across all cached values.
    #[must_use]
    pub const fn resident_bytes(&self) -> usize {
        self.budget.resident_bytes()
    }

    /// Number of resident entries in the cache.
    #[must_use]
    pub fn entry_count(&self) -> usize {
        self.budget.entry_count()
    }

    /// Whether `key` is resident in the cache.
    #[must_use]
    pub fn contains(&self, key: MediaAssetKey) -> bool {
        self.values.contains_key(&key)
    }

    /// Current accounting counters.
    #[must_use]
    pub const fn stats(&self) -> MediaBudgetStats {
        self.budget.stats()
    }

    /// Pin or unpin an existing cached asset.
    pub fn set_pinned(&mut self, key: MediaAssetKey, pinned: bool) -> bool {
        self.budget.set_pinned(key, pinned)
    }

    /// Borrow a cached asset and promote it to most-recently-used.
    pub fn get(&mut self, key: MediaAssetKey) -> Option<&T> {
        if !self.values.contains_key(&key) {
            return None;
        }
        self.budget.touch(key);
        self.values.get(&key)
    }

    /// Reserve `planned_bytes`, physically drop evicted payloads first so heap
    /// stays bounded, then execute `build` to materialize and store the asset.
    pub fn insert_with_factory<E, F>(
        &mut self,
        key: MediaAssetKey,
        planned_bytes: usize,
        build: F,
    ) -> Result<MediaCacheInsert, MediaAllocError<E>>
    where
        F: FnOnce() -> Result<T, E>,
    {
        let (prior_entry, outcome) = self.prepare_insert(key, planned_bytes)?;
        match build() {
            Ok(value) => Ok(self.finish_insert(key, value, outcome)),
            Err(error) => {
                self.budget.rollback_reservation(key, prior_entry);
                Err(MediaAllocError::Allocate(error))
            }
        }
    }

    fn prepare_insert(
        &mut self,
        key: MediaAssetKey,
        planned_bytes: usize,
    ) -> Result<(Option<BudgetEntry>, MediaReserveOutcome), MediaBudgetReject> {
        let prior_entry = self.budget.entries.get(&key).copied();
        let outcome = self.budget.reserve(key, planned_bytes)?;
        for evicted in &outcome.evicted {
            drop(self.values.remove(&evicted.key));
        }
        Ok((prior_entry, outcome))
    }

    fn finish_insert(
        &mut self,
        key: MediaAssetKey,
        value: T,
        outcome: MediaReserveOutcome,
    ) -> MediaCacheInsert {
        self.values.insert(key, value);
        MediaCacheInsert {
            key,
            bytes: outcome.bytes,
            evicted: outcome.evicted,
            degraded_from_pressure: outcome.degraded_from_pressure,
        }
    }

    /// Remove and return one cached asset, releasing its budget immediately.
    pub fn remove(&mut self, key: MediaAssetKey) -> Option<T> {
        self.budget.release(key);
        self.values.remove(&key)
    }

    /// Drop every cached payload on viewport detach and release spare capacity.
    pub fn detach_viewport(&mut self) -> Vec<MediaEviction> {
        self.values.clear();
        self.values.shrink_to_fit();
        self.budget.detach_viewport()
    }
}
