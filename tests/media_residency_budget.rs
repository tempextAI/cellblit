//! End-to-end behavioral verification for per-viewport decoded media
//! residency bounds (`<= 64 MiB` default across Kitty, Sixel, and audio),
//! pre-allocation accounting, LRU eviction, graceful fallback under pressure,
//! and release on detach.

use std::convert::Infallible;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cellblit::media_budget::{
    DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES, MediaAllocError, MediaAssetKey, MediaBudgetReject,
    MediaKind, MediaResidencyCache, ViewportMediaBudget,
};
use cellblit::{CliRenderer, CliRendererConfig};

const MIB: usize = 1024 * 1024;

#[test]
fn default_viewport_media_budget_is_64_mib() {
    assert_eq!(DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES, 64 * MIB);
    let budget = ViewportMediaBudget::new();
    assert_eq!(budget.budget_bytes(), 64 * MIB);
    assert_eq!(budget.resident_bytes(), 0);
    assert_eq!(budget.entry_count(), 0);
}

#[test]
fn accounting_runs_before_allocation_and_refuses_oversized_asset_without_evicting_live_entries()
-> Result<(), Box<dyn std::error::Error>> {
    let mut budget = ViewportMediaBudget::new();

    // Populate 40 MiB across Kitty, Sixel, and Audio inside the 64 MiB budget.
    budget.reserve(MediaAssetKey::new(MediaKind::Kitty, 1), 20 * MIB)?;
    budget.reserve(MediaAssetKey::new(MediaKind::Sixel, 2), 12 * MIB)?;
    budget.reserve(MediaAssetKey::new(MediaKind::Audio, 3), 8 * MIB)?;
    assert_eq!(budget.resident_bytes(), 40 * MIB);

    // Negative control: a single 100 MiB asset (for example a 5,000x5,000 RGBA
    // frame) exceeds the 64 MiB viewport ceiling. It MUST fail before calling
    // the allocator and MUST NOT evict existing resident assets.
    let alloc_called = Arc::new(AtomicBool::new(false));
    let alloc_called_flag = Arc::clone(&alloc_called);
    let result: Result<(Vec<u8>, _), MediaAllocError<&'static str>> = budget.reserve_and_allocate(
        MediaAssetKey::new(MediaKind::Kitty, 99),
        100_000_000,
        move || {
            alloc_called_flag.store(true, Ordering::SeqCst);
            Ok(Vec::new())
        },
    );

    assert!(
        !alloc_called.load(Ordering::SeqCst),
        "allocator must never run when pre-allocation accounting rejects an oversized asset"
    );
    assert!(matches!(
        result,
        Err(MediaAllocError::Budget(
            MediaBudgetReject::ExceedsViewportBudget {
                requested_bytes: 100_000_000,
                budget_bytes,
            }
        )) if budget_bytes == DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES
    ));
    assert_eq!(budget.resident_bytes(), 40 * MIB);
    assert_eq!(budget.entry_count(), 3);
    assert_eq!(budget.stats().fallbacks, 1);
    assert_eq!(budget.stats().evictions, 0);
    Ok(())
}

#[test]
fn failed_allocation_rolls_back_reservation_with_zero_leaked_bytes()
-> Result<(), Box<dyn std::error::Error>> {
    let mut budget = ViewportMediaBudget::new();
    budget.reserve(MediaAssetKey::new(MediaKind::Sixel, 1), 10 * MIB)?;
    assert_eq!(budget.resident_bytes(), 10 * MIB);

    // Negative control: decoder returns an error after budget reservation.
    let failed: Result<(Vec<u8>, _), MediaAllocError<&'static str>> =
        budget.reserve_and_allocate(MediaAssetKey::new(MediaKind::Kitty, 2), 16 * MIB, || {
            Err("corrupt png payload")
        });
    assert!(matches!(
        failed,
        Err(MediaAllocError::Allocate("corrupt png payload"))
    ));
    assert_eq!(budget.resident_bytes(), 10 * MIB);
    assert_eq!(budget.resident_bytes_for(MediaKind::Kitty), 0);
    assert!(!budget.contains(MediaAssetKey::new(MediaKind::Kitty, 2)));
    Ok(())
}

#[test]
fn mix_of_one_large_asset_and_many_small_assets_evicts_lru_across_all_media_kinds()
-> Result<(), Box<dyn std::error::Error>> {
    let mut cache: MediaResidencyCache<Vec<u8>> = MediaResidencyCache::new();
    assert_eq!(cache.budget_bytes(), 64 * MIB);

    // Admit one large 36 MiB Kitty asset first.
    let large_kitty = MediaAssetKey::new(MediaKind::Kitty, 1);
    let insert = cache.insert_with_factory(large_kitty, 36 * MIB, || {
        Ok::<Vec<u8>, Infallible>(vec![0xAA; 36 * MIB])
    })?;
    assert_eq!(insert.evicted.len(), 0);
    assert_eq!(cache.resident_bytes(), 36 * MIB);

    // Admit 28 x 1 MiB Sixel and Audio assets -> exactly 64 MiB resident.
    for idx in 0_u64..28 {
        let kind = if idx % 2 == 0 {
            MediaKind::Sixel
        } else {
            MediaKind::Audio
        };
        let key = MediaAssetKey::new(kind, 100 + idx);
        let outcome =
            cache.insert_with_factory(key, MIB, || Ok::<Vec<u8>, Infallible>(vec![0x55; MIB]))?;
        assert_eq!(outcome.evicted.len(), 0);
        assert!(cache.resident_bytes() <= 64 * MIB);
    }
    assert_eq!(cache.resident_bytes(), 64 * MIB);
    assert_eq!(cache.stats().kitty_bytes, 36 * MIB);
    assert_eq!(cache.stats().sixel_bytes, 14 * MIB);
    assert_eq!(cache.stats().audio_bytes, 14 * MIB);

    // Touch the large Kitty asset so it becomes MRU, making asset 100 the LRU.
    assert!(cache.get(large_kitty).is_some());

    // Admit 12 more 1 MiB assets -> must evict the 12 oldest small assets
    // (100..112) while keeping the recently touched 36 MiB Kitty asset resident.
    for idx in 28_u64..40 {
        let kind = if idx % 3 == 0 {
            MediaKind::Kitty
        } else if idx % 3 == 1 {
            MediaKind::Sixel
        } else {
            MediaKind::Audio
        };
        let key = MediaAssetKey::new(kind, 100 + idx);
        let outcome =
            cache.insert_with_factory(key, MIB, || Ok::<Vec<u8>, Infallible>(vec![0x77; MIB]))?;
        assert_ne!(outcome.evicted.len(), 0);
        assert!(cache.resident_bytes() <= 64 * MIB);
    }

    assert!(
        cache.contains(large_kitty),
        "recently used large Kitty asset must survive LRU eviction"
    );
    for evicted_idx in 0_u64..12 {
        let kind = if evicted_idx % 2 == 0 {
            MediaKind::Sixel
        } else {
            MediaKind::Audio
        };
        assert!(
            !cache.contains(MediaAssetKey::new(kind, 100 + evicted_idx)),
            "oldest untouched asset {evicted_idx} must have been evicted"
        );
    }
    let stats = cache.stats();
    assert_eq!(stats.resident_bytes, 64 * MIB);
    assert_eq!(
        stats.kitty_bytes + stats.sixel_bytes + stats.audio_bytes,
        stats.resident_bytes
    );
    assert!(stats.peak_resident_bytes <= 64 * MIB);
    assert_eq!(stats.evictions, 12);
    assert_eq!(stats.evicted_bytes, 12 * MIB);
    Ok(())
}

#[test]
fn pinned_active_assets_trigger_graceful_fallback_without_overrunning_budget()
-> Result<(), Box<dyn std::error::Error>> {
    let mut cache: MediaResidencyCache<Vec<u8>> = MediaResidencyCache::with_budget_bytes(16 * MIB);

    let pinned_a = MediaAssetKey::new(MediaKind::Kitty, 1);
    let pinned_b = MediaAssetKey::new(MediaKind::Audio, 2);
    cache.insert_with_factory(pinned_a, 8 * MIB, || {
        Ok::<Vec<u8>, Infallible>(vec![1; 8 * MIB])
    })?;
    cache.insert_with_factory(pinned_b, 4 * MIB, || {
        Ok::<Vec<u8>, Infallible>(vec![2; 4 * MIB])
    })?;
    assert!(cache.set_pinned(pinned_a, true));
    assert!(cache.set_pinned(pinned_b, true));

    // Only 4 MiB remain unpinned; requesting 8 MiB must fail cleanly so the
    // caller degrades to cells/captions instead of exceeding the cap.
    let reject =
        cache.insert_with_factory(MediaAssetKey::new(MediaKind::Sixel, 3), 8 * MIB, || {
            Ok::<Vec<u8>, Infallible>(vec![3; 8 * MIB])
        });
    assert!(matches!(
        reject,
        Err(MediaAllocError::Budget(
            MediaBudgetReject::BudgetExhaustedByPinned {
                requested_bytes,
                available_bytes,
                pinned_bytes,
            }
        )) if requested_bytes == 8 * MIB
            && available_bytes == 4 * MIB
            && pinned_bytes == 12 * MIB
    ));
    assert_eq!(cache.resident_bytes(), 12 * MIB);
    assert!(cache.contains(pinned_a));
    assert!(cache.contains(pinned_b));
    assert_eq!(cache.stats().fallbacks, 1);
    Ok(())
}

#[test]
fn detach_releases_all_media_and_repeated_open_close_cycles_stay_bounded()
-> Result<(), Box<dyn std::error::Error>> {
    let mut cache: MediaResidencyCache<Vec<u8>> = MediaResidencyCache::with_budget_bytes(8 * MIB);
    for cycle in 0_u64..64 {
        for slot in 0_u64..8 {
            let kind = match slot % 3 {
                0 => MediaKind::Kitty,
                1 => MediaKind::Sixel,
                _ => MediaKind::Audio,
            };
            let key = MediaAssetKey::new(kind, cycle * 100 + slot);
            cache.insert_with_factory(key, MIB, || Ok::<Vec<u8>, Infallible>(vec![0x11; MIB]))?;
        }
        assert_eq!(cache.resident_bytes(), 8 * MIB);
        let cleared = cache.detach_viewport();
        assert_eq!(cleared.len(), 8);
        assert_eq!(cache.resident_bytes(), 0);
        assert_eq!(cache.entry_count(), 0);
    }
    let stats = cache.stats();
    assert_eq!(stats.detach_clears, 64);
    assert_eq!(stats.resident_bytes, 0);
    assert!(stats.peak_resident_bytes <= 8 * MIB);

    // CliRenderer owns a 64 MiB default ViewportMediaBudget and releases it on destroy().
    let mut renderer = CliRenderer::from_config_headless(CliRendererConfig {
        width: 160,
        height: 50,
        ..CliRendererConfig::default()
    });
    assert_eq!(
        renderer.media_budget().budget_bytes(),
        DEFAULT_VIEWPORT_MEDIA_BUDGET_BYTES
    );
    renderer
        .media_budget_mut()
        .reserve(MediaAssetKey::new(MediaKind::Kitty, 7), 4 * MIB)?;
    assert_eq!(renderer.media_budget().resident_bytes(), 4 * MIB);
    renderer.destroy();
    assert_eq!(renderer.media_budget().resident_bytes(), 0);
    assert_eq!(renderer.media_budget().entry_count(), 0);
    Ok(())
}

#[cfg(feature = "image")]
#[test]
fn native_image_decode_within_budget_enforces_viewport_cap_before_allocation()
-> Result<(), Box<dyn std::error::Error>> {
    use cellblit::NativeImage;

    let mut budget = ViewportMediaBudget::with_budget_bytes(4 * MIB);
    let small_rgba = vec![0xff_u8; 256 * 256 * 4]; // 256 KiB
    let (img, evicted) = NativeImage::from_rgba_within_budget(
        small_rgba,
        256,
        256,
        MediaAssetKey::new(MediaKind::Kitty, 1),
        &mut budget,
    )?;
    assert_eq!(evicted.len(), 0);
    assert_eq!(img.decoded_bytes(), 256 * 256 * 4);
    assert_eq!(budget.resident_bytes(), 256 * 256 * 4);

    // Negative control: a 2048x2048 RGBA image needs 16 MiB > 4 MiB viewport cap.
    let huge_rgba = vec![0x00_u8; 2048 * 2048 * 4];
    let rejected = NativeImage::from_rgba_within_budget(
        huge_rgba,
        2048,
        2048,
        MediaAssetKey::new(MediaKind::Kitty, 2),
        &mut budget,
    );
    assert!(matches!(
        rejected,
        Err(MediaAllocError::Budget(
            MediaBudgetReject::ExceedsViewportBudget { .. }
        ))
    ));
    assert_eq!(budget.resident_bytes(), 256 * 256 * 4);
    Ok(())
}

#[cfg(feature = "audio")]
#[test]
fn audio_engine_shares_viewport_budget_with_kitty_and_sixel()
-> Result<(), Box<dyn std::error::Error>> {
    use cellblit::audio::{AudioEngine, DecodedSound};

    let mut budget = ViewportMediaBudget::with_budget_bytes(4 * MIB);
    budget.reserve(MediaAssetKey::new(MediaKind::Kitty, 1), 2 * MIB)?;
    budget.reserve(MediaAssetKey::new(MediaKind::Sixel, 2), MIB)?;
    assert_eq!(budget.resident_bytes(), 3 * MIB);

    let mut engine = AudioEngine::new(48_000);
    // 524_288 f32 samples = 2 MiB -> forces LRU eviction of Kitty asset 1 (2 MiB).
    let sound = DecodedSound {
        samples: vec![0.25_f32; 524_288],
        channels: 2,
        sample_rate: 48_000,
    };
    assert_eq!(sound.byte_len(), 2 * MIB);
    let (sound_id, evicted) = engine.load_sound_within_budget(sound, &mut budget)?;
    assert_eq!(evicted.len(), 1);
    assert_eq!(evicted[0].key, MediaAssetKey::new(MediaKind::Kitty, 1));
    assert_eq!(budget.resident_bytes(), 3 * MIB);
    assert_eq!(budget.resident_bytes_for(MediaKind::Audio), 2 * MIB);
    assert_eq!(engine.decoded_bytes(), 2 * MIB);

    assert!(engine.unload_sound_with_budget(sound_id, &mut budget));
    assert_eq!(budget.resident_bytes_for(MediaKind::Audio), 0);
    assert_eq!(budget.resident_bytes(), MIB);
    Ok(())
}
