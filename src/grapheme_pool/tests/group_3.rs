use super::*;

#[test]
fn test_active_count_matches_a_scan_through_every_transition() {
    // active_count() subtracts instead of walking, which is only right
    // while "refcount zero" and "on the free list" name the same slots.
    // Every method that can move a slot between those two sets is
    // exercised below, and the scan is the authority after each one.
    // Without this the O(1) form could drift and nothing would say so:
    // the count feeds peak_usage and the try_alloc soft limit, neither of
    // which fails loudly when it is wrong.
    fn check(pool: &GraphemePool, after: &str) {
        assert_eq!(
            pool.active_count(),
            active_count_by_scan(pool),
            "active_count() disagrees with a scan after {after}"
        );
    }

    let mut pool = GraphemePool::new();
    check(&pool, "new");

    let ids: Vec<GraphemeId> = (0..8).map(|i| pool.alloc(&format!("g{i}"))).collect();
    check(&pool, "eight allocations");

    // intern of a grapheme already present increfs rather than allocating
    let repeat = pool.intern("g3");
    assert_eq!(repeat.pool_id(), ids[3].pool_id());
    check(&pool, "intern of an existing grapheme");

    // one release leaves it alive, because intern took a second reference
    assert!(pool.decref(ids[3]), "references remain");
    check(&pool, "decref with references remaining");

    // the second release takes it to zero and onto the free list
    assert!(!pool.decref(repeat), "last release frees");
    check(&pool, "decref to zero");

    // increfing a freed slot must not resurrect it: it would then be
    // active and on the free list at once, and the subtraction would lie
    pool.incref(ids[3]);
    check(&pool, "incref of a freed slot");

    // alloc takes the slot back off the free list in the same step that it
    // raises the refcount
    let reused = pool.alloc("fresh");
    assert_eq!(
        reused.pool_id(),
        ids[3].pool_id(),
        "the freed slot is the one reused"
    );
    check(&pool, "alloc reusing a freed slot");

    let batch: Vec<u32> = ids[0..3].iter().copied().map(GraphemeId::pool_id).collect();
    assert_eq!(pool.free_batch(&batch), 3);
    check(&pool, "free_batch");

    // freeing the same ids twice must not push them onto the free list
    // twice, which would undercount the active slots
    assert_eq!(pool.free_batch(&batch), 0, "already freed");
    check(&pool, "free_batch over already-freed ids");

    let _ = pool.compact();
    check(&pool, "compact");

    pool.clear();
    check(&pool, "clear");
    assert_eq!(pool.active_count(), 0);
}
