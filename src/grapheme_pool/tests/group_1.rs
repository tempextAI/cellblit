use super::*;

#[test]
fn test_iter_active_after_reuse() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("old");
    pool.decref(id1);

    // This should reuse slot 1
    let _ = pool.alloc("new");

    let active: Vec<_> = pool.iter_active().collect();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0], (1, "new"));
}

#[test]
fn test_should_compact_small_fragmented_pool() {
    let mut pool = GraphemePool::new();

    // Allocate 10 entries and free all of them - 100% fragmented but small
    for i in 0..10 {
        let id = pool.alloc(&format!("g{i}"));
        pool.decref(id);
    }

    // Should return false because pool is too small
    assert!(!pool.should_compact());
    assert!((pool.get_fragmentation_ratio() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_should_compact_large_unfragmented_pool() {
    let mut pool = GraphemePool::new();

    // Allocate 2000 entries but don't free any
    for i in 0..2000 {
        let _ = pool.alloc(&format!("g{i}"));
    }

    // Should return false because pool is not fragmented
    assert_eq!(pool.total_slots(), 2000);
    assert_eq!(pool.active_count(), 2000);
    assert_eq!(pool.free_count(), 0);
    assert_eq!(pool.total_allocations(), 2000);
    assert_eq!(pool.total_frees(), 0);
    assert!(!pool.should_compact());
    assert!(pool.get_fragmentation_ratio().abs() < f32::EPSILON);
}

#[test]
fn test_should_compact_large_fragmented_pool() {
    let mut pool = GraphemePool::new();

    // First allocate all 2000 entries
    let ids: Vec<_> = (0..2000).map(|i| pool.alloc(&format!("g{i}"))).collect();

    // Then free more than half (free every entry where index % 3 != 0)
    for (i, id) in ids.iter().enumerate() {
        if i % 3 != 0 {
            pool.decref(*id);
        }
    }

    // Should return true: large (2000 slots) and >50% fragmented (1333/2000 freed)
    assert_eq!(pool.total_slots(), 2000);
    assert_eq!(pool.active_count(), 667);
    assert_eq!(pool.free_count(), 1333);
    assert!(pool.should_compact());
    assert!((pool.get_fragmentation_ratio() - (1333.0 / 2000.0)).abs() < 1e-5);

    // Raising the compaction threshold above the ratio suppresses compaction
    pool.set_compact_threshold(0.8);
    assert!(!pool.should_compact());
}

#[test]
fn test_should_compact_threshold_boundary() {
    let mut pool = GraphemePool::new();

    // Allocate exactly 1001 entries and free exactly 501 (just over 50%)
    let mut ids = Vec::new();
    for i in 0..1001 {
        ids.push(pool.alloc(&format!("g{i}")));
    }

    // Free 501 entries (>50%)
    for id in ids.iter().take(501) {
        pool.decref(*id);
    }

    // Should return true: size > 1000 and fragmentation > 50%
    assert!(pool.should_compact());
    assert!(pool.total_slots() > 1000);
    assert!(pool.get_fragmentation_ratio() > 0.5);
}

#[test]
fn test_clone_batch_empty() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Clone empty batch - should be no-op
    pool.clone_batch(&[]);

    assert_eq!(pool.refcount(id), 1);
}

#[test]
fn test_clone_batch_valid_ids() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");
    let id3 = pool.alloc("gamma");

    // Clone all three
    pool.clone_batch(&[id1.pool_id(), id2.pool_id(), id3.pool_id()]);

    assert_eq!(pool.refcount(id1), 2);
    assert_eq!(pool.refcount(id2), 2);
    assert_eq!(pool.refcount(id3), 2);
}

#[test]
fn test_clone_batch_skips_id_zero() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Clone with ID 0 (invalid) - should skip it
    pool.clone_batch(&[0, id.pool_id()]);

    // Only the valid ID should be incremented
    assert_eq!(pool.refcount(id), 2);
}

#[test]
fn test_clone_batch_skips_invalid_ids() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Clone with out-of-range ID - should skip it
    pool.clone_batch(&[9999, id.pool_id(), 12345]);

    // Only the valid ID should be incremented
    assert_eq!(pool.refcount(id), 2);
}

#[test]
fn test_clone_batch_skips_freed_ids() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");

    // Free id1
    pool.decref(id1);

    // Clone both - id1 should be skipped
    pool.clone_batch(&[id1.pool_id(), id2.pool_id()]);

    // id1 is freed, should still be 0
    assert_eq!(pool.refcount(id1), 0);
    // id2 should be incremented
    assert_eq!(pool.refcount(id2), 2);
}

#[test]
fn test_clone_batch_duplicate_ids() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Clone same ID multiple times
    pool.clone_batch(&[id.pool_id(), id.pool_id(), id.pool_id()]);

    // Should increment by 3
    assert_eq!(pool.refcount(id), 4);
}

#[test]
fn test_free_batch_empty() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Free empty batch - should be no-op
    let freed = pool.free_batch(&[]);

    assert_eq!(freed, 0);
    assert_eq!(pool.refcount(id), 1);
}

#[test]
fn test_free_batch_valid_ids() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");
    let id3 = pool.alloc("gamma");

    // Free all three
    let freed = pool.free_batch(&[id1.pool_id(), id2.pool_id(), id3.pool_id()]);

    assert_eq!(freed, 3);
    assert!(!pool.is_valid(id1));
    assert!(!pool.is_valid(id2));
    assert!(!pool.is_valid(id3));
}

#[test]
fn test_free_batch_skips_id_zero() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Free with ID 0 (invalid) - should skip it
    let freed = pool.free_batch(&[0, id.pool_id()]);

    assert_eq!(freed, 1);
    assert!(!pool.is_valid(id));
}

#[test]
fn test_free_batch_skips_invalid_ids() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");

    // Free with out-of-range IDs - should skip them
    let freed = pool.free_batch(&[9999, id.pool_id(), 12345]);

    assert_eq!(freed, 1);
    assert!(!pool.is_valid(id));
}

#[test]
fn test_free_batch_skips_freed_ids() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");

    // Free id1 first
    pool.decref(id1);

    // Free both - id1 should be skipped (already freed)
    let freed = pool.free_batch(&[id1.pool_id(), id2.pool_id()]);

    // Only id2 was actually freed
    assert_eq!(freed, 1);
}

#[test]
fn test_free_batch_with_multiple_refs() {
    let mut pool = GraphemePool::new();
    let id = pool.alloc("test");
    pool.incref(id);
    pool.incref(id);

    // Refcount is 3, free once should decrement but not free
    let freed = pool.free_batch(&[id.pool_id()]);

    assert_eq!(freed, 0); // Not freed yet
    assert_eq!(pool.refcount(id), 2);

    // Free twice more
    let freed = pool.free_batch(&[id.pool_id(), id.pool_id()]);

    assert_eq!(freed, 1); // Now freed
    assert!(!pool.is_valid(id));
}

#[test]
fn test_alloc_batch_empty() {
    let mut pool = GraphemePool::new();

    let ids = pool.alloc_batch(&[]);

    assert_eq!(ids, Vec::new());
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.total_slots(), 0);
    assert_eq!(pool.free_count(), 0);
    assert_eq!(pool.total_allocations(), 0);

    // Control: a non-empty batch allocates and populates the pool.
    let allocated = pool.alloc_batch(&["a"]);
    assert_ne!(allocated, ids);
    assert_eq!(allocated.len(), 1);
    assert_eq!(pool.active_count(), 1);
    assert_eq!(pool.get(allocated[0]), Some("a"));
}

#[test]
fn test_alloc_batch_single() {
    let mut pool = GraphemePool::new();

    let ids = pool.alloc_batch(&["single"]);

    assert_eq!(ids.len(), 1);
    assert_eq!(pool.get(ids[0]), Some("single"));
}

#[test]
fn test_alloc_batch_multiple() {
    let mut pool = GraphemePool::new();

    let ids = pool.alloc_batch(&["alpha", "beta", "gamma", "delta"]);

    assert_eq!(ids.len(), 4);
    assert_eq!(pool.active_count(), 4);

    // Order should be preserved
    assert_eq!(pool.get(ids[0]), Some("alpha"));
    assert_eq!(pool.get(ids[1]), Some("beta"));
    assert_eq!(pool.get(ids[2]), Some("gamma"));
    assert_eq!(pool.get(ids[3]), Some("delta"));
}

#[test]
fn test_alloc_batch_with_duplicates() {
    let mut pool = GraphemePool::new();

    // Unlike intern, alloc_batch should NOT deduplicate
    let ids = pool.alloc_batch(&["dup", "dup", "dup"]);

    assert_eq!(ids.len(), 3);
    assert_eq!(pool.active_count(), 3);

    // Each should be a different slot
    assert_ne!(ids[0].pool_id(), ids[1].pool_id());
    assert_ne!(ids[1].pool_id(), ids[2].pool_id());

    // But all should retrieve the same string
    assert_eq!(pool.get(ids[0]), Some("dup"));
    assert_eq!(pool.get(ids[1]), Some("dup"));
    assert_eq!(pool.get(ids[2]), Some("dup"));
}

#[test]
fn test_alloc_batch_preserves_width() {
    let mut pool = GraphemePool::new();

    let ids = pool.alloc_batch(&["A", "👍", "世"]);

    // ASCII has width 1
    assert_eq!(ids[0].width(), 1);
    // Emoji has width 2
    assert_eq!(ids[1].width(), 2);
    // CJK has width 2
    assert_eq!(ids[2].width(), 2);
}

#[test]
fn test_alloc_batch_reuses_freed_slots() {
    let mut pool = GraphemePool::new();

    // Allocate and free some slots
    let old_ids = pool.alloc_batch(&["old1", "old2", "old3"]);
    for id in &old_ids {
        pool.decref(*id);
    }

    // Now allocate new batch - should reuse freed slots
    let new_ids = pool.alloc_batch(&["new1", "new2"]);

    // Pool should not have grown beyond original size
    assert_eq!(pool.total_slots(), 3);
    assert_eq!(pool.active_count(), 2);
    assert_eq!(pool.free_count(), 1);

    // New graphemes should be retrievable
    assert_eq!(pool.get(new_ids[0]), Some("new1"));
    assert_eq!(pool.get(new_ids[1]), Some("new2"));
}

#[test]
fn test_get_memory_usage_empty_pool() {
    let pool = GraphemePool::new();
    let usage = pool.get_memory_usage();

    // Even empty pool has some baseline memory (struct, reserved slot 0, etc.)
    assert!(usage > 0);
}

#[test]
fn test_get_memory_usage_increases_with_data() {
    let mut pool = GraphemePool::new();
    let empty_usage = pool.get_memory_usage();

    // Add some graphemes
    let _ = pool.alloc("hello");
    let _ = pool.alloc("world");
    let _ = pool.alloc("this is a longer string");

    let usage_with_data = pool.get_memory_usage();

    // Memory should increase
    assert!(usage_with_data > empty_usage);
}

#[test]
fn test_get_memory_usage_accounts_for_string_length() {
    let mut pool1 = GraphemePool::new();
    let mut pool2 = GraphemePool::new();

    // Pool 1: short strings
    for i in 0..10 {
        let _ = pool1.alloc(&format!("{i}"));
    }

    // Pool 2: long strings
    for i in 0..10 {
        let _ = pool2.alloc(&format!("this_is_a_much_longer_string_{i}"));
    }

    // Pool 2 should use more memory due to longer strings
    assert!(pool2.get_memory_usage() > pool1.get_memory_usage());
}

#[test]
fn test_get_memory_usage_includes_free_list() {
    let mut pool = GraphemePool::new();

    // Allocate then free to populate free list
    let ids: Vec<_> = (0..100).map(|i| pool.alloc(&format!("g{i}"))).collect();
    let usage_before_free = pool.get_memory_usage();

    for id in ids {
        pool.decref(id);
    }

    let usage_after_free = pool.get_memory_usage();

    // Usage shouldn't drop dramatically since freed slots are kept
    // (free list grows, but strings are cleared)
    // The difference should be positive (strings were cleared)
    // but memory is still allocated for the slots
    assert!(usage_before_free > 0);
    assert!(usage_after_free > 0);
}

// ========== compact() tests ==========

#[test]
fn test_compact_empty_pool() {
    let mut pool = GraphemePool::new();
    let result = pool.compact();

    assert!(result.old_to_new.is_empty());
    assert_eq!(result.slots_freed, 0);
    assert_eq!(result.bytes_saved, 0);
    assert!(!result.has_remappings());
}

#[test]
fn test_compact_no_free_slots() {
    let mut pool = GraphemePool::new();
    let _ = pool.alloc("a");
    let _ = pool.alloc("b");
    let _ = pool.alloc("c");

    let result = pool.compact();

    // No free slots means nothing to compact
    assert!(result.old_to_new.is_empty());
    assert_eq!(result.slots_freed, 0);
    assert!(!result.has_remappings());

    // Pool should be unchanged
    assert_eq!(pool.total_slots(), 3);
    assert_eq!(pool.active_count(), 3);
}

#[test]
fn test_compact_single_gap() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");
    let id3 = pool.alloc("gamma");

    // Free the middle one to create a gap
    pool.decref(id2);

    // Before compact: slots at 1, 3 with gap at 2
    assert_eq!(pool.total_slots(), 3);
    assert_eq!(pool.active_count(), 2);
    assert_eq!(pool.free_count(), 1);

    let result = pool.compact();

    // After compact: slots at 1, 2 with no gaps
    assert_eq!(result.slots_freed, 1);
    assert!(result.has_remappings());
    assert_eq!(pool.total_slots(), 2);
    assert_eq!(pool.active_count(), 2);
    assert_eq!(pool.free_count(), 0);

    // Verify remapping
    let new_id1 = result.remap(id1.pool_id()).unwrap_or_else(|| id1.pool_id());
    let new_id3 = result.remap(id3.pool_id()).unwrap_or_else(|| id3.pool_id());

    // id1 was at slot 1, should stay at slot 1
    assert_eq!(new_id1, 1);
    // id3 was at slot 3, should now be at slot 2
    assert_eq!(new_id3, 2);

    // Verify data is accessible via remapped IDs
    let remapped1 = GraphemeId::new(new_id1, id1.width() as u8);
    let remapped3 = GraphemeId::new(new_id3, id3.width() as u8);

    assert_eq!(pool.get(remapped1), Some("alpha"));
    assert_eq!(pool.get(remapped3), Some("gamma"));
}

#[test]
fn test_compact_multiple_gaps() {
    let mut pool = GraphemePool::new();
    let ids: Vec<_> = (0..10).map(|i| pool.alloc(&format!("g{i}"))).collect();

    // Free every other slot (creating 5 gaps)
    for (i, id) in ids.iter().enumerate() {
        if i % 2 == 1 {
            pool.decref(*id);
        }
    }

    // Before compact: 10 slots, 5 active, 5 free
    assert_eq!(pool.total_slots(), 10);
    assert_eq!(pool.active_count(), 5);
    assert_eq!(pool.free_count(), 5);

    let result = pool.compact();

    // After compact: 5 slots, 5 active, 0 free
    assert_eq!(result.slots_freed, 5);
    assert_eq!(pool.total_slots(), 5);
    assert_eq!(pool.active_count(), 5);
    assert_eq!(pool.free_count(), 0);

    // Verify all surviving entries are accessible
    for (i, id) in ids.iter().enumerate() {
        if i % 2 == 0 {
            let new_pool_id = result.remap(id.pool_id()).unwrap_or_else(|| id.pool_id());
            let remapped = GraphemeId::new(new_pool_id, id.width() as u8);
            assert_eq!(pool.get(remapped), Some(format!("g{i}").as_str()));
        }
    }
}

#[test]
fn test_compact_all_freed() {
    let mut pool = GraphemePool::new();
    let ids: Vec<_> = (0..5).map(|i| pool.alloc(&format!("g{i}"))).collect();

    // Free all slots
    for id in &ids {
        pool.decref(*id);
    }

    // Before compact: 5 slots, 0 active, 5 free
    assert_eq!(pool.total_slots(), 5);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.free_count(), 5);

    let result = pool.compact();

    // After compact: 0 slots (just reserved slot 0)
    assert_eq!(result.slots_freed, 5);
    assert_eq!(pool.total_slots(), 0);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.free_count(), 0);

    // old_to_new should be empty (nothing to remap)
    assert!(result.old_to_new.is_empty());
}

#[test]
fn test_compact_preserves_refcounts() {
    let mut pool = GraphemePool::new();
    let id1 = pool.alloc("alpha");
    pool.incref(id1);
    pool.incref(id1);

    let id2 = pool.alloc("beta");
    pool.decref(id2);

    let id3 = pool.alloc("gamma");

    // id1 has refcount 3, id2 freed (gap), id3 has refcount 1
    assert_eq!(pool.refcount(id1), 3);
    assert_eq!(pool.refcount(id3), 1);

    let result = pool.compact();

    // Remap and verify refcounts are preserved
    let new_id1 = result.remap(id1.pool_id()).unwrap_or_else(|| id1.pool_id());
    let new_id3 = result.remap(id3.pool_id()).unwrap_or_else(|| id3.pool_id());

    let remapped1 = GraphemeId::new(new_id1, id1.width() as u8);
    let remapped3 = GraphemeId::new(new_id3, id3.width() as u8);

    assert_eq!(pool.refcount(remapped1), 3);
    assert_eq!(pool.refcount(remapped3), 1);
}

#[test]
fn test_compact_preserves_widths() {
    let mut pool = GraphemePool::new();

    // Allocate entries with different widths
    let id1 = pool.alloc("A"); // width 1
    let id2 = pool.alloc("👍"); // width 2
    let id3 = pool.alloc("世"); // width 2

    // Free the middle one
    pool.decref(id2);

    let result = pool.compact();

    let new_id1 = result.remap(id1.pool_id()).unwrap_or_else(|| id1.pool_id());
    let new_id3 = result.remap(id3.pool_id()).unwrap_or_else(|| id3.pool_id());

    // Original IDs had correct widths - verify they're preserved in slots
    // The width is stored in the Slot, not just the GraphemeId
    assert_eq!(pool.get_by_pool_id(new_id1), Some("A"));
    assert_eq!(pool.get_by_pool_id(new_id3), Some("世"));
}
