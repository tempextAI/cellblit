#![allow(clippy::uninlined_format_args)]
use super::*;

// ============================================
// Basic Operations Tests
// ============================================

#[test]
fn test_link_pool_alloc_get() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");
    assert_ne!(id, 0);
    assert_eq!(pool.get(id), Some("https://example.com"));
}

#[test]
fn test_link_pool_multiple_allocs_unique_ids() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://one.example");
    let id2 = pool.alloc("https://two.example");
    let id3 = pool.alloc("https://three.example");

    assert_ne!(id1, 0);
    assert_ne!(id2, 0);
    assert_ne!(id3, 0);
    assert_ne!(id1, id2);
    assert_ne!(id2, id3);
    assert_ne!(id1, id3);
}

#[test]
fn test_link_pool_get_all_urls() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://one.example");
    let id2 = pool.alloc("https://two.example");
    let id3 = pool.alloc("https://three.example");

    assert_eq!(pool.get(id1), Some("https://one.example"));
    assert_eq!(pool.get(id2), Some("https://two.example"));
    assert_eq!(pool.get(id3), Some("https://three.example"));
}

// ============================================
// Reference Counting Tests
// ============================================

#[test]
fn test_link_pool_incref() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");

    // Increment reference count
    pool.incref(id);
    pool.incref(id);

    // Should still be accessible
    assert_eq!(pool.get(id), Some("https://example.com"));

    // Decrement once - should still exist (count was 3)
    pool.decref(id);
    assert_eq!(pool.get(id), Some("https://example.com"));
}

#[test]
fn test_link_pool_decref_frees_slot() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");

    // Initial refcount is 1, decref should free it
    pool.decref(id);
    assert_eq!(pool.get(id), None);
}

#[test]
fn test_link_pool_reuse() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://one.example");
    pool.decref(id1);
    let id2 = pool.alloc("https://two.example");
    assert_eq!(id1, id2);
    assert_eq!(pool.get(id2), Some("https://two.example"));
}

#[test]
fn test_link_pool_double_decref_safe() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");
    assert_eq!(pool.get(id), Some("https://example.com"));

    // First decref frees the slot
    pool.decref(id);
    assert_eq!(pool.get(id), None);
    // Second decref should be safe (no panic, no underflow)
    pool.decref(id);
    assert_eq!(pool.get(id), None);

    // Slot remains cleanly reusable after the extra decref
    let reused = pool.alloc("https://reused.example");
    assert_eq!(reused, id);
    assert_eq!(pool.get(reused), Some("https://reused.example"));
}

#[test]
fn test_link_pool_refcount_saturating() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");

    // Increment many times
    for _ in 0..1000 {
        pool.incref(id);
    }

    // Should still be accessible
    assert_eq!(pool.get(id), Some("https://example.com"));
}

// ============================================
// ID Space Management Tests
// ============================================

#[test]
fn test_link_pool_free_list_lifo() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://one.example");
    let id2 = pool.alloc("https://two.example");
    let id3 = pool.alloc("https://three.example");

    // Free in order: 1, 2, 3
    pool.decref(id1);
    pool.decref(id2);
    pool.decref(id3);

    // LIFO: should get id3 first, then id2, then id1
    let new_id1 = pool.alloc("https://new1.example");
    let new_id2 = pool.alloc("https://new2.example");
    let new_id3 = pool.alloc("https://new3.example");

    assert_eq!(new_id1, id3); // LIFO: last freed is first reused
    assert_eq!(new_id2, id2);
    assert_eq!(new_id3, id1);
}

#[test]
fn test_link_pool_ids_are_1_indexed() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");
    // IDs should be 1-indexed (0 means no link)
    assert_eq!(id, 1);
}

#[test]
fn test_link_pool_sequential_ids() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://one.example");
    let id2 = pool.alloc("https://two.example");
    let id3 = pool.alloc("https://three.example");

    assert_eq!(id1, 1);
    assert_eq!(id2, 2);
    assert_eq!(id3, 3);
}

// ============================================
// Zero ID Handling Tests
// ============================================

#[test]
fn test_link_pool_get_zero_returns_none() {
    let pool = LinkPool::new();
    assert_eq!(pool.get(0), None);
}

#[test]
fn test_link_pool_incref_zero_safe() {
    let mut pool = LinkPool::new();
    // ID 0 means "no link": the call is ignored, nothing is created.
    pool.incref(0);
    assert!(pool.is_empty());
    assert_eq!(pool.len(), 0);
    assert_eq!(pool.get(0), None);

    let id = pool.alloc("https://example.com");
    assert_eq!(id, 1);
    assert_eq!(pool.get(id), Some("https://example.com"));
}

#[test]
fn test_link_pool_decref_zero_safe() {
    let mut pool = LinkPool::new();
    // ID 0 means "no link": the call is ignored and nothing underflows.
    pool.decref(0);
    assert!(pool.is_empty());
    assert_eq!(pool.len(), 0);
    assert_eq!(pool.get(0), None);

    let id = pool.alloc("https://example.com");
    pool.decref(0);
    assert_eq!(pool.get(id), Some("https://example.com"));
    assert_eq!(pool.len(), 1);
}

// ============================================
// Edge Cases Tests
// ============================================

#[test]
fn test_link_pool_empty_url() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("");
    assert_ne!(id, 0);
    // An empty URL has no scheme, so it is stored but never emitted.
    assert_eq!(pool.stored_url(id), Some(""));
    assert_eq!(pool.get(id), None);
}

#[test]
fn test_link_pool_long_url() {
    let mut pool = LinkPool::new();
    let long_url = "https://example.com/".to_string() + &"a".repeat(10000);
    let id = pool.alloc(&long_url);
    assert_ne!(id, 0);
    // Targets longer than MAX_LINK_URL_BYTES (512) are stored by alloc
    // for inspection, but refused by the default policy on emission.
    assert_eq!(pool.stored_url(id), Some(long_url.as_str()));
    assert_eq!(pool.get(id), None);
    assert!(!is_writable_link_url(&long_url));
    assert!(is_writable_link_url("https://example.com/€"));
}

#[test]
fn test_link_pool_unicode_url() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com/路径/文件");
    assert_ne!(id, 0);
    assert_eq!(pool.get(id), Some("https://example.com/路径/文件"));
}

#[test]
fn test_link_pool_special_chars_url() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com/path?query=value&other=<>\"'");
    assert_ne!(id, 0);
    assert_eq!(
        pool.get(id),
        Some("https://example.com/path?query=value&other=<>\"'")
    );
}

#[test]
fn test_link_pool_get_invalid_id() {
    let mut pool = LinkPool::new();
    pool.alloc("https://example.com");

    // ID 999 was never allocated
    assert_eq!(pool.get(999), None);
}

// ============================================
// Intern Index Consistency Tests
// ============================================

#[test]
fn link_pool_intern_reuses_lowest_live_slot_across_duplicates_and_frees() {
    let mut pool = LinkPool::new();
    let a1 = pool.alloc("https://dup.example");
    let b1 = pool.alloc("https://other.example");
    let a2 = pool.alloc("https://dup.example");
    assert_ne!(a1, a2);
    assert_eq!(pool.intern("https://dup.example"), a1);
    assert_eq!(pool.intern("https://other.example"), b1);

    // Freeing the first duplicate keeps the second slot indexed.
    pool.decref(a1);
    assert_eq!(pool.intern("https://dup.example"), a2);

    // Freeing the last duplicate clears the index; next intern reuses the freed slot.
    pool.decref(a2);
    let a3 = pool.intern("https://dup.example");
    assert_eq!(a3, a2);
    assert_eq!(pool.get(a3), Some("https://dup.example"));

    // Clear wipes the index so subsequent intern starts fresh at 1.
    pool.clear();
    assert_eq!(pool.intern("https://dup.example"), 1);
}

// ============================================
// Clear Tests
// ============================================

#[test]
fn test_link_pool_clear() {
    let mut pool = LinkPool::new();
    pool.alloc("https://one.example");
    pool.alloc("https://two.example");
    pool.alloc("https://three.example");

    assert_eq!(pool.len(), 3);
    assert!(!pool.is_empty());

    pool.clear();

    assert_eq!(pool.len(), 0);
    assert!(pool.is_empty());
}

#[test]
fn test_link_pool_alloc_after_clear() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://example.com");
    pool.clear();

    // After clear, IDs should start from 1 again
    let id2 = pool.alloc("https://new.example");
    assert_eq!(id2, 1);
    assert_eq!(pool.get(id2), Some("https://new.example"));

    // Old ID should be invalid (pool was cleared)
    // Note: id1 == 1, which is now reused, so get(id1) returns new URL
    assert_eq!(id1, 1);
}

// ============================================
// Len and is_empty Tests
// ============================================

#[test]
fn test_link_pool_len_increases() {
    let mut pool = LinkPool::new();
    assert_eq!(pool.len(), 0);

    pool.alloc("https://one.example");
    assert_eq!(pool.len(), 1);

    pool.alloc("https://two.example");
    assert_eq!(pool.len(), 2);
}

#[test]
fn test_link_pool_len_includes_freed_slots() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://one.example");
    pool.alloc("https://two.example");

    pool.decref(id1);

    // len() returns total slots, including freed ones
    // The slot is freed but still counted in the vector length
    assert_eq!(pool.len(), 2);
}

#[test]
fn test_link_pool_is_empty() {
    let mut pool = LinkPool::new();
    assert!(pool.is_empty());
    assert_eq!(pool.len(), 0);

    let id = pool.alloc("https://example.com");
    assert!(!pool.is_empty());
    assert_eq!(pool.len(), 1);
    assert_eq!(pool.get(id), Some("https://example.com"));

    pool.clear();
    assert!(pool.is_empty());
    assert_eq!(pool.len(), 0);
}

// ============================================
// Clone and Debug Tests
// ============================================

#[test]
fn test_link_pool_clone() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");

    let cloned = pool.clone();
    assert_eq!(cloned.get(id), Some("https://example.com"));
    assert_eq!(cloned.len(), pool.len());
}

// ============================================
// LinkPolicy Tests
// ============================================

#[test]
fn link_policy_default_allows_only_the_conservative_schemes() {
    let policy = LinkPolicy::new();
    assert!(policy.allows("https://example.com"));
    assert!(policy.allows("http://example.com"));
    assert!(policy.allows("file:///etc/hosts"));
    assert!(policy.allows("mailto:someone@example.com"));
}

#[test]
fn link_policy_rejects_executable_schemes() {
    let policy = LinkPolicy::new();
    // These are the reason the allowlist exists: a document-supplied URL
    // must not be able to run terminal-side or browser-side code.
    assert!(!policy.allows("javascript:alert(1)"));
    assert!(!policy.allows("data:text/html,<script>x</script>"));
    assert!(!policy.allows("vbscript:msgbox"));
}

#[test]
fn link_policy_scheme_match_is_case_insensitive() {
    let policy = LinkPolicy::new();
    assert!(policy.allows("HTTPS://example.com"));
    assert!(policy.allows("MailTo:someone@example.com"));
}

#[test]
fn link_policy_rejects_urls_without_a_scheme() {
    let policy = LinkPolicy::new();
    assert!(!policy.allows(""));
    assert!(!policy.allows("example.com/path"));
    assert!(!policy.allows("/local/path"));
    // A host:port prefix parses as a scheme name but is not on the list.
    assert!(!policy.allows("example.com:8080/x"));
    // A leading digit is not a legal scheme start.
    assert!(!policy.allows("1http://example.com"));
}

#[test]
fn link_policy_allowlist_is_configurable() {
    let mut policy = LinkPolicy::new();
    policy.set_allowed_schemes(["HTTPS", "ssh"]);
    assert_eq!(policy.allowed_schemes(), ["https".into(), "ssh".into()]);
    assert!(policy.allows("ssh://host"));
    assert!(policy.allows("https://example.com"));
    assert!(!policy.allows("http://example.com"));
}

#[test]
fn link_policy_disabled_rejects_every_url() {
    let policy = LinkPolicy::disabled();
    assert!(!policy.is_enabled());
    assert!(!policy.allows("https://example.com"));
    assert!(!policy.allows("file:///tmp/x"));
}

#[test]
fn link_pool_get_strips_disallowed_schemes() {
    let mut pool = LinkPool::new();
    let good = pool.alloc("https://example.com");
    let bad = pool.alloc("javascript:alert(1)");

    assert_eq!(pool.get(good), Some("https://example.com"));
    assert_eq!(pool.get(bad), None, "disallowed scheme must not be emitted");
    assert_eq!(
        pool.stored_url(bad),
        Some("javascript:alert(1)"),
        "stripping is an emission decision, not storage loss"
    );
}

#[test]
fn link_pool_get_returns_none_when_hyperlinks_are_unsupported() {
    let mut pool = LinkPool::with_policy(LinkPolicy::disabled());
    let id = pool.alloc("https://example.com");
    assert_eq!(pool.get(id), None);
    assert_eq!(pool.stored_url(id), Some("https://example.com"));

    // Re-enabling makes the same registration emittable again.
    pool.policy_mut().set_enabled(true);
    assert_eq!(pool.get(id), Some("https://example.com"));
}

#[test]
fn link_pool_clear_keeps_the_policy() {
    let mut pool = LinkPool::with_policy(LinkPolicy::disabled());
    pool.clear();
    assert!(!pool.policy().is_enabled());
}

/// F7 (cip64y): a file link base must be absolute; a relative one is stored as `None`.
#[test]
fn file_link_base_must_be_absolute() {
    #[cfg(windows)]
    const ABS_BASE: &str = "C:\\work";
    #[cfg(not(windows))]
    const ABS_BASE: &str = "/work";

    let mut policy = LinkPolicy::new();
    assert_eq!(policy.file_link_base(), None);
    policy.set_file_link_base(Some(std::path::Path::new(ABS_BASE)));
    assert_eq!(
        policy.file_link_base(),
        Some(std::path::Path::new(ABS_BASE))
    );
    policy.set_file_link_base(Some(std::path::Path::new("work")));
    assert_eq!(policy.file_link_base(), None);
}
