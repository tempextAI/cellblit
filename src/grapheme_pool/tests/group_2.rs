use super::*;

#[test]
fn test_compact_updates_index() {
    let mut pool = GraphemePool::new();

    let _id1 = pool.alloc("alpha");
    let id2 = pool.alloc("beta");
    let _id3 = pool.alloc("gamma");

    // Free middle one
    pool.decref(id2);

    let _ = pool.compact();

    // Index should be updated - intern should find existing entries
    let interned1 = pool.intern("alpha");
    let interned3 = pool.intern("gamma");

    // Should find existing entries (refcount increases)
    assert_eq!(pool.refcount(interned1), 2);
    assert_eq!(pool.refcount(interned3), 2);

    // And intern of "beta" should create new entry
    let interned2 = pool.intern("beta");
    assert_eq!(pool.refcount(interned2), 1);
}

#[test]
fn test_compact_result_remap_helper() {
    let mut pool = GraphemePool::new();

    let id1 = pool.alloc("a");
    let id2 = pool.alloc("b");
    pool.decref(id1);

    let result = pool.compact();

    // id2 was at slot 2, now at slot 1
    assert_eq!(result.remap(id2.pool_id()), Some(1));

    // id1 was freed - not in remapping
    assert_eq!(result.remap(id1.pool_id()), None);

    // Non-existent ID
    assert_eq!(result.remap(9999), None);
}

#[test]
fn test_compact_result_has_remappings() {
    let mut pool = GraphemePool::new();

    // No compaction needed
    let result1 = pool.compact();
    assert!(!result1.has_remappings());

    // Compaction with only freed slots
    let id = pool.alloc("test");
    pool.decref(id);
    let result2 = pool.compact();
    // Even though slot was freed, there's nothing to remap
    assert!(!result2.has_remappings());

    // Actual remapping needed
    let _ = pool.alloc("a");
    let id_to_free = pool.alloc("b");
    let _ = pool.alloc("c");
    pool.decref(id_to_free);
    let result3 = pool.compact();
    assert!(result3.has_remappings());
}

#[test]
fn test_compact_bytes_saved_estimate() {
    let mut pool = GraphemePool::new();

    // Allocate entries with some string content
    for i in 0..100 {
        let _ = pool.alloc(&format!("grapheme_string_{i}"));
    }

    // Free half
    // We need to collect IDs first since intern would affect the test
    let ids: Vec<_> = pool.iter_active().map(|(id, _)| id).collect();
    for (i, id) in ids.iter().enumerate() {
        if i % 2 == 0 {
            pool.decref_by_pool_id(*id);
        }
    }

    let result = pool.compact();

    // bytes_saved should be positive
    assert!(result.bytes_saved > 0);
    assert_eq!(result.slots_freed, 50);
}

#[test]
fn test_compact_large_pool() {
    let mut pool = GraphemePool::new();

    // Create a large fragmented pool
    let ids: Vec<_> = (0..2000).map(|i| pool.alloc(&format!("g{i}"))).collect();

    // Free ~66% of entries
    for (i, id) in ids.iter().enumerate() {
        if i % 3 != 0 {
            pool.decref(*id);
        }
    }

    assert!(pool.should_compact()); // Verify precondition

    let result = pool.compact();

    // Should have freed ~1333 slots
    assert!(result.slots_freed > 1300);
    assert!(result.slots_freed < 1400);

    // Pool should now be compact
    assert!(!pool.should_compact());
    assert_eq!(pool.free_count(), 0);
    // Against a scan, not against total_slots(): with free_count() zero
    // that comparison is what active_count() now computes, so it would
    // hold no matter what compaction did to the slots.
    assert_eq!(pool.active_count(), active_count_by_scan(&pool));

    // Verify surviving entries
    for (i, id) in ids.iter().enumerate() {
        if i % 3 == 0 {
            let new_pool_id = result.remap(id.pool_id()).unwrap_or_else(|| id.pool_id());
            let remapped = GraphemeId::new(new_pool_id, id.width() as u8);
            assert_eq!(pool.get(remapped), Some(format!("g{i}").as_str()));
        }
    }
}

#[test]
fn test_compact_then_alloc_reuses_correctly() {
    let mut pool = GraphemePool::new();

    let _ = pool.alloc("a");
    let id2 = pool.alloc("b");
    let _ = pool.alloc("c");

    pool.decref(id2);
    let _ = pool.compact();

    // After compaction, pool has 2 slots, no free list
    assert_eq!(pool.total_slots(), 2);
    assert_eq!(pool.free_count(), 0);

    // New alloc should extend the pool (no free slots to reuse)
    let id_new = pool.alloc("new");
    assert_eq!(id_new.pool_id(), 3);
    assert_eq!(pool.total_slots(), 3);
}

#[test]
fn test_compact_idempotent() {
    let mut pool = GraphemePool::new();

    let _ = pool.alloc("a");
    let id2 = pool.alloc("b");
    let _ = pool.alloc("c");
    pool.decref(id2);

    // First compact
    let result1 = pool.compact();
    assert_eq!(result1.slots_freed, 1);

    // Second compact should be no-op
    let result2 = pool.compact();
    assert_eq!(result2.slots_freed, 0);
    assert!(!result2.has_remappings());
}

// ========== Lifetime statistics tests ==========

#[test]
fn test_peak_usage_tracking() {
    let mut pool = GraphemePool::new();

    // Initial state
    assert_eq!(pool.peak_usage(), 0);

    // Allocate 3 entries
    let id1 = pool.alloc("a");
    assert_eq!(pool.peak_usage(), 1);

    let id2 = pool.alloc("b");
    assert_eq!(pool.peak_usage(), 2);

    let id3 = pool.alloc("c");
    assert_eq!(pool.peak_usage(), 3);

    // Free one - peak should stay at 3
    pool.decref(id2);
    assert_eq!(pool.peak_usage(), 3);

    // Free another - peak should stay at 3
    pool.decref(id1);
    assert_eq!(pool.peak_usage(), 3);

    // Allocate again - peak stays at 3 since we only reach 2 active
    let _ = pool.alloc("d");
    assert_eq!(pool.peak_usage(), 3);

    // Free one more to get back to 1, then alloc 3 new
    pool.decref(id3);
    let _ = pool.alloc("e");
    let _ = pool.alloc("f");
    let _ = pool.alloc("g");

    // Now we have 4 active, peak should update
    assert_eq!(pool.peak_usage(), 4);
}

#[test]
fn test_total_allocations_tracking() {
    let mut pool = GraphemePool::new();

    assert_eq!(pool.total_allocations(), 0);

    // Each alloc increments counter
    let _ = pool.alloc("a");
    assert_eq!(pool.total_allocations(), 1);

    let _ = pool.alloc("b");
    assert_eq!(pool.total_allocations(), 2);

    // Even if we free and realloc same slot
    let id = pool.alloc("c");
    pool.decref(id);
    let _ = pool.alloc("d");
    assert_eq!(pool.total_allocations(), 4);

    // Batch alloc should increment for each
    let _ = pool.alloc_batch(&["e", "f", "g"]);
    assert_eq!(pool.total_allocations(), 7);
}

#[test]
fn test_total_frees_tracking() {
    let mut pool = GraphemePool::new();

    assert_eq!(pool.total_frees(), 0);

    let id1 = pool.alloc("a");
    let id2 = pool.alloc("b");
    let id3 = pool.alloc("c");

    // Free one
    pool.decref(id1);
    assert_eq!(pool.total_frees(), 1);

    // Free another
    pool.decref(id2);
    assert_eq!(pool.total_frees(), 2);

    // incref then decref doesn't free (refcount goes 1->2->1, not to 0)
    pool.incref(id3);
    pool.decref(id3);
    assert_eq!(pool.total_frees(), 2);

    // Now free id3 twice
    pool.decref(id3);
    assert_eq!(pool.total_frees(), 3);

    // Decrementing already-freed ID doesn't increment counter
    pool.decref(id1);
    assert_eq!(pool.total_frees(), 3);
}

#[test]
fn test_stats_includes_lifetime_fields() {
    let mut pool = GraphemePool::new();

    let id1 = pool.alloc("a");
    let id2 = pool.alloc("b");
    let _ = pool.alloc("c");

    pool.decref(id1);
    pool.decref(id2);

    let stats = pool.stats();

    // Verify lifetime fields are populated
    assert_eq!(stats.peak_usage, 3);
    assert_eq!(stats.total_allocations, 3);
    assert_eq!(stats.total_frees, 2);

    // Verify other fields still work
    assert_eq!(stats.active_slots, 1);
    assert_eq!(stats.free_slots, 2);
    assert_eq!(stats.total_slots, 3);
}

#[test]
fn test_clear_preserves_lifetime_stats() {
    let mut pool = GraphemePool::new();

    // Build up some history
    let ids: Vec<_> = (0..10).map(|i| pool.alloc(&format!("g{i}"))).collect();
    for id in &ids[0..5] {
        pool.decref(*id);
    }

    // Record stats before clear
    let peak_before = pool.peak_usage();
    let allocs_before = pool.total_allocations();
    let frees_before = pool.total_frees();

    assert_eq!(peak_before, 10);
    assert_eq!(allocs_before, 10);
    assert_eq!(frees_before, 5);

    // Clear the pool
    pool.clear();

    // Lifetime stats should be preserved
    assert_eq!(pool.peak_usage(), 10);
    assert_eq!(pool.total_allocations(), 10);
    assert_eq!(pool.total_frees(), 5);

    // But current state should be reset
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.total_slots(), 0);
}

#[test]
fn test_lifetime_stats_in_stats_struct() {
    let pool = GraphemePool::new();
    let stats = pool.stats();

    // Empty pool should have zero lifetime stats
    assert_eq!(stats.peak_usage, 0);
    assert_eq!(stats.total_allocations, 0);
    assert_eq!(stats.total_frees, 0);
}

#[test]
fn test_intern_counts_as_allocation() {
    let mut pool = GraphemePool::new();

    // intern() that allocates new should count
    let _ = pool.intern("new");
    assert_eq!(pool.total_allocations(), 1);

    // intern() that finds existing should NOT count (just increments refcount)
    let _ = pool.intern("new");
    assert_eq!(pool.total_allocations(), 1);

    // But alloc() always counts even for duplicates
    let _ = pool.alloc("new");
    assert_eq!(pool.total_allocations(), 2);
}

// ========== Compact threshold tests ==========

#[test]
fn test_compact_threshold_set_get() {
    let mut pool = GraphemePool::new();

    pool.set_compact_threshold(0.3);
    assert!((pool.compact_threshold() - 0.3).abs() < f32::EPSILON);

    pool.set_compact_threshold(0.7);
    assert!((pool.compact_threshold() - 0.7).abs() < f32::EPSILON);
}

#[test]
fn test_compact_threshold_clamped() {
    let mut pool = GraphemePool::new();

    // Values below 0 are clamped to 0
    pool.set_compact_threshold(-0.5);
    assert!((pool.compact_threshold() - 0.0).abs() < f32::EPSILON);

    // Values above 1 are clamped to 1
    pool.set_compact_threshold(1.5);
    assert!((pool.compact_threshold() - 1.0).abs() < f32::EPSILON);

    // Boundary values work
    pool.set_compact_threshold(0.0);
    assert!((pool.compact_threshold() - 0.0).abs() < f32::EPSILON);

    pool.set_compact_threshold(1.0);
    assert!((pool.compact_threshold() - 1.0).abs() < f32::EPSILON);
}

#[test]
fn test_compact_threshold_affects_should_compact() {
    let mut pool = GraphemePool::new();

    // Create a large pool with 40% fragmentation
    let ids: Vec<_> = (0..2000).map(|i| pool.alloc(&format!("g{i}"))).collect();
    for (i, id) in ids.iter().enumerate() {
        if i % 5 < 2 {
            // Free 40% of entries
            pool.decref(*id);
        }
    }

    // With default 50% threshold, should NOT compact (40% < 50%)
    pool.set_compact_threshold(0.5);
    assert!(!pool.should_compact());

    // With 30% threshold, SHOULD compact (40% > 30%)
    pool.set_compact_threshold(0.3);
    assert!(pool.should_compact());

    // With 60% threshold, should NOT compact (40% < 60%)
    pool.set_compact_threshold(0.6);
    assert!(!pool.should_compact());
}

#[test]
fn test_compact_threshold_builder_pattern() {
    let mut pool = GraphemePool::new();

    // set_compact_threshold returns &mut Self for chaining
    pool.set_compact_threshold(0.4).set_soft_limit(500);

    assert!((pool.compact_threshold() - 0.4).abs() < f32::EPSILON);
    assert_eq!(pool.soft_limit(), 500);
}

// =========================================================================
// Invalid and stale ID handling (upstream PR #1006)
// =========================================================================
//
// Upstream's tracker threw on WrongGeneration/InvalidId and crashed the
// renderer. The equivalent conditions here are out-of-range pool IDs and
// stale IDs whose slot was already freed; every pool operation must treat
// them as harmless no-ops, never panic.

#[test]
fn test_out_of_range_id_operations_never_panic() {
    let mut pool = GraphemePool::new();
    let bogus = GraphemeId::new(0x00FF_FFFF, 2);

    assert_eq!(pool.get(bogus), None);
    assert_eq!(pool.refcount(bogus), 0);
    assert!(!pool.is_valid(bogus));
    pool.incref(bogus); // no-op
    assert!(!pool.decref(bogus)); // no-op, reports "no references remain"
    assert_eq!(pool.active_count(), 0);
}

#[test]
fn test_stale_id_after_free_is_harmless() {
    let mut pool = GraphemePool::new();
    let id = pool.intern("👨‍👩‍👧");
    assert!(pool.is_valid(id));

    // Free the slot; the retained id is now stale ("wrong generation").
    assert!(!pool.decref(id));

    assert_eq!(pool.get(id), None);
    assert!(!pool.is_valid(id));
    assert!(!pool.decref(id), "double free must be a no-op");
    pool.incref(id); // must not revive the freed slot
    assert!(!pool.is_valid(id));
    assert_eq!(pool.refcount(id), 0);
}

#[test]
fn test_managed_helpers_tolerate_placeholder_and_stale_ids() {
    let mut pool = GraphemePool::new();

    // Placeholder IDs (pool_id 0) are never resolved or refcounted.
    let placeholder = GraphemeId::placeholder(2);
    incref_managed(&mut pool, placeholder);
    assert!(!decref_managed(&mut pool, placeholder));
    assert_eq!(resolve_managed(&pool, placeholder), None);

    // Stale local IDs resolve to None and release as no-ops.
    let id = pool.intern("👩‍👩‍👦");
    assert!(!pool.decref(id));
    assert_eq!(resolve_managed(&pool, id), None);
    assert!(!decref_managed(&mut pool, id));
    incref_managed(&mut pool, id);
    assert!(!pool.is_valid(id));
}

#[test]
fn test_slot_not_reused_while_references_remain() {
    // The renderer's diff correctness relies on this invariant: as long as
    // a buffer cell (e.g. the presented front buffer) holds a reference,
    // interning new content must never recycle that slot, so a stale-id
    // false match between frames cannot occur.
    let mut pool = GraphemePool::new();
    let held = pool.intern("👨‍👩‍👧");

    let other = pool.intern("👩‍👩‍👦");
    assert_ne!(held.pool_id(), other.pool_id());
    assert_eq!(pool.get(held), Some("👨‍👩‍👧"));

    // Once fully released, the slot may be recycled for new content and
    // the stale id must still never panic.
    assert!(!pool.decref(held));
    let recycled = pool.intern("🧑‍🤝‍🧑");
    assert_eq!(recycled.pool_id(), held.pool_id(), "freed slot is reused");
    // A stale lookup observes the new occupant (documented behavior; the
    // refcount discipline above is what prevents this across frames).
    assert_eq!(pool.get(held), Some("🧑‍🤝‍🧑"));
}

/// A panic while the process-global pool is held must not end the process.
///
/// The threaded renderer catches a render-thread panic and keeps drawing,
/// so every managed pool entry point has to keep working afterwards. If
/// these calls treated poisoning as fatal, the main thread would die on
/// its next frame instead — a panic in one frame would cost the whole
/// program.
///
/// This test deliberately poisons the shared pool for the rest of the test
/// binary; that is the state under test, and every later test proves the
/// recovery holds. The panic message it prints is expected.
#[test]
fn poisoned_default_pool_still_serves_later_work() {
    // A grapheme no other test uses, so the refcount checks below are not
    // disturbed by tests running in parallel.
    let grapheme = "🧟‍♀️";
    let first = intern_default(grapheme);

    let poisoner = std::thread::spawn(|| {
        let _held = default_grapheme_pool().lock().expect("lock before poison");
        panic!("expected: poisoning the grapheme pool on purpose");
    });
    assert!(poisoner.join().is_err(), "helper thread must panic");
    assert!(
        default_grapheme_pool().is_poisoned(),
        "the pool lock must be poisoned for this test to mean anything"
    );

    let mut local = GraphemePool::new();
    assert_eq!(
        resolve_managed(&local, first).as_deref(),
        Some(grapheme),
        "resolve must survive poisoning"
    );

    let second = intern_default(grapheme);
    assert_eq!(second.pool_id(), first.pool_id(), "intern must still dedup");

    incref_managed(&mut local, second);
    assert!(
        decref_managed(&mut local, second),
        "decref must still report the remaining references"
    );
    assert!(decref_managed(&mut local, second));
    assert!(!decref_managed(&mut local, first), "last release frees");
}
