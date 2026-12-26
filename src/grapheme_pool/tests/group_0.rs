use super::*;
#[test]
fn cached_width_interning_distinguishes_profiles_and_fails_at_capacity() {
    let mut pool = GraphemePool::with_soft_limit(2);
    let narrow = pool.try_intern_with_width("界", 1);
    let wide = pool.try_intern_with_width("界", 2);
    assert!(matches!(narrow, Some(id) if id.width() == 1));
    assert!(matches!(wide, Some(id) if id.width() == 2));
    assert_ne!(narrow, wide);
    assert_eq!(pool.active_count(), 2);
    assert_eq!(pool.try_intern_with_width("別", 2), None);
    assert_eq!(
        pool.try_intern_with_width("invalid", usize::from(GraphemeId::MAX_WIDTH) + 1),
        None
    );
}

/// The walk `active_count()` used to be, kept as the thing its O(1) form is
/// checked against.
pub(super) fn active_count_by_scan(pool: &GraphemePool) -> usize {
    pool.slots.iter().skip(1).filter(|s| !s.is_free()).count()
}

#[test]
fn test_pool_new() {
    let pool = GraphemePool::new();
    assert_eq!(pool.total_slots(), 0);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.free_count(), 0);
}

#[test]
fn test_alloc_and_get() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("👨‍👩‍👧");

    assert_eq!(pool.get(id), Some("👨‍👩‍👧"));
    assert_eq!(pool.refcount(id), 1);
    assert!(pool.is_valid(id));
}

#[test]
fn test_grapheme_id_width_encoding() {
    let mut pool = GraphemePool::new();

    // ZWJ family emoji has width 2
    let id = pool.alloc("👨‍👩‍👧");
    assert_eq!(id.width(), 2);

    // Simple emoji has width 2
    let id2 = pool.alloc("👍");
    assert_eq!(id2.width(), 2);
}

#[test]
fn test_incref_decref() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    assert_eq!(pool.refcount(id), 1);

    pool.incref(id);
    assert_eq!(pool.refcount(id), 2);

    pool.incref(id);
    assert_eq!(pool.refcount(id), 3);

    assert!(pool.decref(id)); // 3 -> 2
    assert_eq!(pool.refcount(id), 2);

    assert!(pool.decref(id)); // 2 -> 1
    assert_eq!(pool.refcount(id), 1);

    assert!(!pool.decref(id)); // 1 -> 0, freed
    assert_eq!(pool.refcount(id), 0);
    assert!(!pool.is_valid(id));
    assert_eq!(pool.get(id), None);
}

#[test]
fn test_slot_reuse() {
    let mut pool = GraphemePool::new();

    // Allocate and free
    let id1 = pool.alloc("first");
    let pool_id1 = id1.pool_id();
    pool.decref(id1);

    // Next alloc should reuse the freed slot
    let id2 = pool.alloc("second");
    assert_eq!(id2.pool_id(), pool_id1);
    assert_eq!(pool.get(id2), Some("second"));
}

#[test]
fn test_multiple_allocations() {
    let mut pool = GraphemePool::new();

    let ids: Vec<_> = (0..10).map(|i| pool.alloc(&format!("item{i}"))).collect();

    assert_eq!(pool.active_count(), 10);
    assert_eq!(pool.total_slots(), 10);

    for (i, id) in ids.iter().enumerate() {
        assert_eq!(pool.get(*id), Some(format!("item{i}").as_str()));
    }
}

#[test]
fn test_intern_deduplication() {
    let mut pool = GraphemePool::new();

    let id1 = pool.intern("duplicate");
    let id2 = pool.intern("duplicate");

    // Should return same ID
    assert_eq!(id1, id2);
    // Refcount should be 2
    assert_eq!(pool.refcount(id1), 2);
    // Only one slot used
    assert_eq!(pool.active_count(), 1);
}

#[test]
fn test_intern_different_graphemes() {
    let mut pool = GraphemePool::new();

    let id1 = pool.intern("first");
    let id2 = pool.intern("second");

    assert_ne!(id1, id2);
    assert_eq!(pool.active_count(), 2);
}

#[test]
fn test_invalid_id_handling() {
    let pool = GraphemePool::new();

    // ID 0 is reserved/invalid
    let invalid = GraphemeId::new(0, 1);
    assert_eq!(pool.get(invalid), None);
    assert!(!pool.is_valid(invalid));

    // ID beyond allocated range
    let beyond = GraphemeId::new(9999, 1);
    assert_eq!(pool.get(beyond), None);
    assert!(!pool.is_valid(beyond));
}

#[test]
fn test_invalid_id_incref_decref() {
    let mut pool = GraphemePool::new();

    let invalid = GraphemeId::new(0, 1);

    // Should be no-ops / return false
    pool.incref(invalid);
    assert!(!pool.decref(invalid));
}

#[test]
fn test_clear() {
    let mut pool = GraphemePool::new();

    let _ = pool.alloc("a");
    let _ = pool.alloc("b");
    let _ = pool.alloc("c");

    assert_eq!(pool.active_count(), 3);

    pool.clear();

    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.total_slots(), 0);
    assert_eq!(pool.free_count(), 0);
}

#[test]
fn test_freed_slot_not_found_by_intern() {
    let mut pool = GraphemePool::new();

    let id = pool.alloc("ephemeral");
    pool.decref(id);

    // After freeing, intern should allocate new (not find freed)
    let id2 = pool.intern("ephemeral");

    // Should reuse the slot but as new allocation
    assert_eq!(id2.pool_id(), id.pool_id());
    assert_eq!(pool.refcount(id2), 1);
}

#[test]
fn test_refcount_saturation() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Incref many times shouldn't overflow
    for _ in 0..100 {
        pool.incref(id);
    }

    assert_eq!(pool.refcount(id), 101);
}

#[test]
fn test_with_capacity() {
    let pool = GraphemePool::with_capacity(100);
    assert_eq!(pool.total_slots(), 0);
    assert_eq!(pool.active_count(), 0);
}

#[test]
fn test_grapheme_id_roundtrip() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("🎉");

    // Can get the original string back
    assert_eq!(pool.get(id), Some("🎉"));

    // Width is correct
    assert_eq!(id.width(), 2);

    // Pool ID is 1 (first allocation after reserved 0)
    assert_eq!(id.pool_id(), 1);
}

#[test]
fn test_index_consistency_many_graphemes() {
    let mut pool = GraphemePool::new();

    // Allocate many unique graphemes
    let graphemes: Vec<String> = (0..1000).map(|i| format!("g{i}")).collect();
    let ids: Vec<_> = graphemes.iter().map(|g| pool.alloc(g)).collect();

    // All should be retrievable
    for (i, id) in ids.iter().enumerate() {
        assert_eq!(pool.get(*id), Some(graphemes[i].as_str()));
    }

    // Intern should return same IDs (via O(1) HashMap lookup)
    for (i, g) in graphemes.iter().enumerate() {
        let interned = pool.intern(g);
        assert_eq!(interned.pool_id(), ids[i].pool_id());
        assert_eq!(pool.refcount(interned), 2); // Original + interned
    }

    // Decref all twice to free
    for id in &ids {
        pool.decref(*id);
        pool.decref(*id);
    }

    // All should be freed
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.free_count(), 1000);

    // Interning after free should allocate fresh (reusing slots)
    for g in &graphemes {
        let fresh = pool.intern(g);
        assert_eq!(pool.refcount(fresh), 1);
    }

    // Should have reused slots, not grown
    assert_eq!(pool.active_count(), 1000);
    assert_eq!(pool.free_count(), 0);
    assert_eq!(pool.total_slots(), 1000);
}

#[test]
fn test_index_cleared_on_clear() {
    let mut pool = GraphemePool::new();

    let _ = pool.alloc("a");
    let _ = pool.alloc("b");
    let _ = pool.alloc("c");

    pool.clear();

    // After clear, intern should allocate fresh
    let id = pool.intern("a");
    assert_eq!(id.pool_id(), 1); // First slot after reserved 0
    assert_eq!(pool.refcount(id), 1);
}

#[test]
fn test_with_soft_limit() {
    let pool = GraphemePool::with_soft_limit(100);
    assert_eq!(pool.soft_limit(), 100);
    assert_eq!(pool.total_slots(), 0);
}

#[test]
fn test_set_soft_limit() {
    let mut pool = GraphemePool::new();
    assert_eq!(pool.soft_limit(), DEFAULT_SOFT_LIMIT);

    pool.set_soft_limit(500);
    assert_eq!(pool.soft_limit(), 500);
}

#[test]
fn test_pool_stats() {
    let mut pool = GraphemePool::with_soft_limit(100);

    // Empty pool
    let stats = pool.stats();
    assert_eq!(stats.total_slots, 0);
    assert_eq!(stats.active_slots, 0);
    assert_eq!(stats.free_slots, 0);
    assert_eq!(stats.soft_limit, 100);
    assert_eq!(stats.utilization_percent, 0);

    // Add some graphemes
    for i in 0..50 {
        let _ = pool.alloc(&format!("g{i}"));
    }

    let stats = pool.stats();
    assert_eq!(stats.total_slots, 50);
    assert_eq!(stats.active_slots, 50);
    assert_eq!(stats.free_slots, 0);
    assert_eq!(stats.utilization_percent, 50);
}

#[test]
fn test_utilization_percent() {
    let mut pool = GraphemePool::with_soft_limit(100);

    // 0% utilization
    assert_eq!(pool.utilization_percent(), 0);

    // 10% utilization
    for i in 0..10 {
        let _ = pool.alloc(&format!("g{i}"));
    }
    assert_eq!(pool.utilization_percent(), 10);

    // 80% utilization
    for i in 10..80 {
        let _ = pool.alloc(&format!("g{i}"));
    }
    assert_eq!(pool.utilization_percent(), 80);
}

#[test]
fn test_is_high_utilization() {
    let mut pool = GraphemePool::with_soft_limit(100);

    // Under 80% - not high
    for i in 0..79 {
        let _ = pool.alloc(&format!("g{i}"));
    }
    assert!(!pool.is_high_utilization());

    // At 80% - high
    let _ = pool.alloc("g79");
    assert!(pool.is_high_utilization());

    // Over 80% - still high
    let _ = pool.alloc("g80");
    assert!(pool.is_high_utilization());
}

#[test]
fn test_is_above_utilization() {
    let mut pool = GraphemePool::with_soft_limit(100);

    for i in 0..90 {
        let _ = pool.alloc(&format!("g{i}"));
    }

    assert!(pool.is_above_utilization(80));
    assert!(pool.is_above_utilization(90));
    assert!(!pool.is_above_utilization(91));
    assert!(!pool.is_above_utilization(95));
}

#[test]
fn test_try_alloc_respects_soft_limit() {
    let mut pool = GraphemePool::with_soft_limit(10);

    // Can allocate up to soft limit
    for i in 0..10 {
        let result = pool.try_alloc(&format!("g{i}"));
        assert!(result.is_some(), "should be able to allocate g{i}");
    }

    // At soft limit, try_alloc returns None
    let result = pool.try_alloc("overflow");
    assert!(result.is_none(), "should fail when at soft limit");

    // But if we free a slot, we can allocate again (reuses free slot)
    let id = pool.intern("g0");
    pool.decref(id); // refcount 2 -> 1
    pool.decref(id); // refcount 1 -> 0, freed

    let result = pool.try_alloc("reuse");
    assert!(result.is_some(), "should reuse freed slot");
}

#[test]
fn test_try_intern_existing_always_succeeds() -> Result<(), &'static str> {
    let mut pool = GraphemePool::with_soft_limit(5);

    // Fill to capacity
    let first_id = pool.alloc("g0");
    for i in 1..5 {
        let _ = pool.alloc(&format!("g{i}"));
    }

    // try_alloc would fail
    assert_eq!(pool.try_alloc("new"), None);

    // But try_intern of existing grapheme should succeed
    let existing = pool
        .try_intern("g0")
        .ok_or("existing grapheme should intern at soft limit")?;
    assert_eq!(existing, first_id);
    assert_eq!(pool.get(existing), Some("g0"));
    assert_eq!(pool.refcount(existing), 2);
    assert_eq!(pool.active_count(), 5);
    Ok(())
}

#[test]
fn test_try_intern_new_respects_limit() {
    let mut pool = GraphemePool::with_soft_limit(5);

    // Fill to capacity
    for i in 0..5 {
        let _ = pool.alloc(&format!("g{i}"));
    }

    // try_intern of new grapheme should fail
    let new = pool.try_intern("totally_new");
    assert!(new.is_none());
}

#[test]
fn test_pool_stats_is_above_threshold() {
    let stats = PoolStats {
        total_slots: 100,
        active_slots: 85,
        free_slots: 15,
        soft_limit: 100,
        utilization_percent: 85,
        peak_usage: 90,
        total_allocations: 100,
        total_frees: 15,
    };

    assert!(stats.is_above_threshold(80));
    assert!(stats.is_above_threshold(85));
    assert!(!stats.is_above_threshold(86));
    assert!(!stats.is_above_threshold(90));
}

#[test]
fn test_utilization_can_exceed_100_percent() {
    let mut pool = GraphemePool::with_soft_limit(10);

    // Allocate 15 entries (exceeds soft limit via regular alloc)
    for i in 0..15 {
        let _ = pool.alloc(&format!("g{i}"));
    }

    // Utilization should be 150%
    assert_eq!(pool.utilization_percent(), 150);
    assert!(pool.is_high_utilization());
}

#[test]
fn test_get_fragmentation_ratio_no_freed_slots() {
    let mut pool = GraphemePool::new();
    let empty_ratio = pool.get_fragmentation_ratio();
    assert!(empty_ratio.abs() < f32::EPSILON);

    let id_a = pool.alloc("a");
    let id_b = pool.alloc("b");
    let id_c = pool.alloc("c");

    // No freed slots, ratio should be 0.0
    let populated_ratio = pool.get_fragmentation_ratio();
    assert_eq!(pool.total_slots(), 3);
    assert_eq!(pool.active_count(), 3);
    assert_eq!(pool.free_count(), 0);
    assert!(populated_ratio.abs() < f32::EPSILON);
    assert_eq!(pool.get(id_a), Some("a"));
    assert_eq!(pool.get(id_b), Some("b"));
    assert_eq!(pool.get(id_c), Some("c"));

    // Contrast: freeing one of three slots raises fragmentation to 1/3.
    assert!(!pool.decref(id_a));
    let after_free_ratio = pool.get_fragmentation_ratio();
    assert_eq!(pool.free_count(), 1);
    assert!((after_free_ratio - (1.0_f32 / 3.0_f32)).abs() < 1e-6);
    assert_ne!(after_free_ratio.to_bits(), populated_ratio.to_bits());
}

#[test]
fn test_get_fragmentation_ratio_half_freed() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("a");
    let _ = pool.alloc("b");

    // Free one of two slots
    pool.decref(id1);

    // 1 freed / 2 total = 0.5
    assert!((pool.get_fragmentation_ratio() - 0.5).abs() < f32::EPSILON);
}

#[test]
fn test_get_fragmentation_ratio_all_freed() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("a");
    let id2 = pool.alloc("b");
    let id3 = pool.alloc("c");

    // Free all slots
    pool.decref(id1);
    pool.decref(id2);
    pool.decref(id3);

    // 3 freed / 3 total = 1.0
    assert!((pool.get_fragmentation_ratio() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_get_fragmentation_ratio_after_reuse() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("a");
    let _ = pool.alloc("b");

    // Free one slot
    pool.decref(id1);
    assert!((pool.get_fragmentation_ratio() - 0.5).abs() < f32::EPSILON);

    // Allocate again - should reuse the freed slot
    let _ = pool.alloc("c");

    // Now no freed slots
    assert!(pool.get_fragmentation_ratio().abs() < f32::EPSILON);
}

#[test]
fn test_iter_active_empty_pool() {
    let pool = GraphemePool::new();
    let active: Vec<_> = pool.iter_active().collect();
    assert!(active.is_empty(), "expected empty, got {active:?}");
}

#[test]
fn test_iter_active_all_entries() {
    let mut pool = GraphemePool::new();
    let _ = pool.alloc("alpha");
    let _ = pool.alloc("beta");
    let _ = pool.alloc("gamma");

    let active: Vec<_> = pool.iter_active().collect();
    assert_eq!(active.len(), 3);

    // Verify IDs start at 1 (slot 0 reserved)
    let ids: Vec<_> = active.iter().map(|(id, _)| *id).collect();
    assert!(ids.contains(&1));
    assert!(ids.contains(&2));
    assert!(ids.contains(&3));

    // Verify graphemes
    let graphemes: Vec<_> = active.iter().map(|(_, s)| *s).collect();
    assert!(graphemes.contains(&"alpha"));
    assert!(graphemes.contains(&"beta"));
    assert!(graphemes.contains(&"gamma"));
}

#[test]
fn test_iter_active_skips_freed() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");
    let id3 = pool.alloc("gamma");

    // Free the middle one
    pool.decref(id2);

    let active: Vec<_> = pool.iter_active().collect();
    assert_eq!(active.len(), 2);

    // Should have alpha and gamma, not beta
    let graphemes: Vec<_> = active.iter().map(|(_, s)| *s).collect();
    assert!(graphemes.contains(&"alpha"));
    assert!(!graphemes.contains(&"beta"));
    assert!(graphemes.contains(&"gamma"));

    // IDs should match
    assert!(active.iter().any(|(id, _)| *id == id1.pool_id()));
    assert!(active.iter().any(|(id, _)| *id == id3.pool_id()));
}

#[test]
fn test_iter_active_ids_match_get() {
    let mut pool = GraphemePool::new();
    let _ = pool.alloc("one");
    let _ = pool.alloc("two");
    let id3 = pool.alloc("three");
    pool.decref(id3);

    // Verify that for each (id, grapheme) pair, pool.get_by_pool_id(id) == Some(grapheme)
    let mut active_count = 0usize;
    for (id, grapheme) in pool.iter_active() {
        assert_eq!(pool.get_by_pool_id(id), Some(grapheme));
        active_count += 1;
    }
    assert_eq!(active_count, 2);
}
