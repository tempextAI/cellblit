//! Behavioral regression tests for Memory Tightening Wave 1:
//! - `InputBuffer::feed` recovery after oversized bracketed paste (no wedge / unbounded growth)
//! - `RowPlan::apply` (`EraseChars` / `EraseToEnd`) grapheme refcount release
//! - `OptimizedBuffer` `Drop` + `Clone` global grapheme refcount balance
//! - `OptimizedBuffer::resize_with_pool` orphan draining and idempotent `release_graphemes`
//! - `LinkPool::incref` freed-slot guard
//! - `TextBuffer::unregister_text` / `clear_registered_text` slot reuse

use std::io::{self, Write};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::Cell;
use cellblit::grapheme_pool::{GraphemePool, default_pool_stats, shrink_default_pool};
use cellblit::input::{Event, InputBuffer, InputParser, KeyCode};
use cellblit::link::LinkPool;
use cellblit::renderer::Renderer;
use cellblit::style::Style;
use cellblit::text::TextBuffer;

struct SinkWriter;

impl Write for SinkWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `InputBuffer::feed` must recover cleanly from an oversized bracketed paste
/// (both single-chunk and streamed across reads) instead of wedging at
/// `offset == 0` and accumulating future bytes indefinitely.
#[test]
fn t1_input_buffer_recovers_from_oversized_paste_without_wedging() {
    // Case A: oversized paste + end marker + trailing keys in a single feed.
    let mut parser = InputParser::new();
    let mut buf = InputBuffer::new();
    let mut payload = Vec::with_capacity(11 * 1024 * 1024 + 32);
    payload.extend_from_slice(b"\x1b[200~");
    payload.resize(payload.len() + 10 * 1024 * 1024 + 64, b'a');
    payload.extend_from_slice(b"\x1b[201~xy");

    let events = buf.feed(&payload, &mut parser);
    let keys: Vec<KeyCode> = events
        .into_iter()
        .filter_map(|ev| match ev {
            Event::Key(k) => Some(k.code),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![KeyCode::Char('x'), KeyCode::Char('y')],
        "trailing keys after single-chunk oversized paste must still parse"
    );

    // Case B: oversized paste streamed across multiple chunks, then normal keys.
    let mut parser = InputParser::new();
    let mut buf = InputBuffer::new();
    let mut chunk1 = Vec::with_capacity(6 * 1024 * 1024 + 16);
    chunk1.extend_from_slice(b"\x1b[200~");
    chunk1.resize(chunk1.len() + 6 * 1024 * 1024, b'b');
    let chunk1_events = buf.feed(&chunk1, &mut parser);
    assert_eq!(chunk1_events.len(), 0);

    let chunk2 = vec![b'c'; 5 * 1024 * 1024];
    let chunk2_events = buf.feed(&chunk2, &mut parser);
    assert_eq!(chunk2_events.len(), 0);

    // End marker arrives followed by a normal key 'z'.
    let events = buf.feed(b"\x1b[201~z", &mut parser);
    let keys: Vec<KeyCode> = events
        .into_iter()
        .filter_map(|ev| match ev {
            Event::Key(k) => Some(k.code),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![KeyCode::Char('z')],
        "keys after multi-chunk oversized paste must parse once end marker arrives"
    );
}

/// `RowPlan::apply` (`EraseToEnd` / `EraseChars`) must release grapheme pool
/// references from cells overwritten on `front_buffer`.
#[test]
fn t2_renderer_row_erase_releases_grapheme_refcounts() -> io::Result<()> {
    let mut renderer = Renderer::new_unmanaged_with_writer(24, 4, Box::new(SinkWriter))?;
    renderer.set_scroll_optimization(true);

    // Frame 1: draw several multi-codepoint graphemes into row 0 using the
    // renderer's local grapheme pool.
    renderer.clear();
    let (buf, pool) = renderer.buffer_with_pool();
    buf.draw_text_with_pool(
        pool,
        0,
        0,
        "ab👩\u{200d}🚀👩\u{200d}🔬👩\u{200d}🎨👩\u{200d}🚒",
        Style::NONE,
    );
    assert!(pool.active_count() >= 4);
    renderer.present()?;

    // Frame 2: keep prefix "ab", erase the rest of row 0 (triggers EraseToEnd).
    renderer.clear();
    let (buf, pool) = renderer.buffer_with_pool();
    buf.draw_text_with_pool(pool, 0, 0, "ab", Style::NONE);
    renderer.present()?;

    // Frame 3: clear screen completely so neither front nor back holds any graphemes.
    renderer.clear();
    renderer.present()?;

    assert_eq!(
        renderer.grapheme_pool_ref().active_count(),
        0,
        "all local grapheme refs erased by RowPlan::EraseToEnd must be released"
    );
    Ok(())
}

/// Dropping or cloning an `OptimizedBuffer` that holds global `DEFAULT_GRAPHEME_POOL`
/// references must balance refcounts without leaking slots on drop.
#[test]
fn t3_optimized_buffer_drop_and_clone_balance_global_grapheme_refcounts() {
    // Use unique clusters so concurrent tests do not touch these slots.
    let cluster_a = "m\u{301}\u{302}\u{303}\u{304}\u{305}";
    let cluster_b = "n\u{301}\u{302}\u{303}\u{304}\u{305}";

    {
        let mut buf = OptimizedBuffer::new(16, 2);
        buf.draw_text(0, 0, cluster_a, Style::NONE);
        buf.draw_text(0, 1, cluster_b, Style::NONE);
        let cloned = buf.clone();
        // Dropping `buf` while `cloned` is still alive must keep `cloned`'s text valid.
        drop(buf);
        assert_eq!(cloned.cell_text(0, 0, None).as_deref(), Some(cluster_a));
        assert_eq!(cloned.cell_text(0, 1, None).as_deref(), Some(cluster_b));
    }

    // Re-interning after both buffers dropped must observe fresh allocation
    // (previous slots freed, not leaked).
    let stats_before = default_pool_stats();
    let mut check = OptimizedBuffer::new(8, 1);
    check.draw_text(0, 0, cluster_a, Style::NONE);
    let stats_during = default_pool_stats();
    assert!(
        stats_during.active_slots > stats_before.active_slots,
        "cluster_a must have been freed when prior buffers dropped"
    );
    drop(check);
    shrink_default_pool();
    let stats_after = default_pool_stats();
    assert!(
        stats_after.active_slots <= stats_before.active_slots,
        "dropping check buffer must release cluster_a back to baseline"
    );
}

/// `OptimizedBuffer::resize_with_pool` must drain queued `orphaned_graphemes`,
/// and `release_graphemes` must be idempotent so repeated calls or drop never
/// double-decref.
#[test]
fn t4_optimized_buffer_resize_with_pool_drains_orphans_and_release_is_idempotent() {
    let mut pool = GraphemePool::new();
    let mut buf = OptimizedBuffer::new(8, 2);
    buf.draw_text_with_pool(&mut pool, 0, 0, "👩\u{200d}🚀", Style::NONE);
    assert_eq!(pool.active_count(), 1);

    // Overwrite via pool-less `set`, pushing the displaced ID to `orphaned_graphemes`.
    buf.set(0, 0, Cell::new('X', Style::NONE));
    assert_eq!(pool.active_count(), 1);

    // `resize_with_pool` must release both live cells and queued orphans.
    buf.resize_with_pool(&mut pool, 4, 2);
    assert_eq!(
        pool.active_count(),
        0,
        "resize_with_pool must drain orphaned_graphemes"
    );

    // Put a fresh grapheme in, call `release_graphemes` twice, and ensure
    // refcount reaches 0 cleanly without double-freeing a reused slot.
    buf.draw_text_with_pool(&mut pool, 0, 0, "👩\u{200d}🔬", Style::NONE);
    assert_eq!(pool.active_count(), 1);
    buf.release_graphemes(&mut pool);
    assert_eq!(pool.active_count(), 0);
    // Re-allocating the slot into another owner and calling `release_graphemes`
    // again on `buf` must NOT decrement the new owner's refcount.
    let reused = pool.alloc("👩\u{200d}🎨");
    buf.release_graphemes(&mut pool);
    assert_eq!(pool.refcount(reused), 1);
    pool.decref(reused);
    assert_eq!(pool.active_count(), 0);
}

/// `LinkPool::incref` must ignore freed slots so a stale ID cannot corrupt
/// `ref_counts` or `free_list`.
#[test]
fn t5_link_pool_incref_ignores_freed_slots() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com/one");
    assert_eq!(pool.active_count(), 1);
    pool.decref(id);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.stored_url(id), None);

    // Calling `incref` on a freed slot must be a no-op.
    pool.incref(id);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.stored_url(id), None);

    // Reusing that freed slot starts cleanly at refcount 1, so one `decref` frees it.
    let reused = pool.alloc("https://example.com/two");
    assert_eq!(reused, id);
    pool.decref(reused);
    assert_eq!(pool.active_count(), 0);
    assert_eq!(pool.stored_url(reused), None);
}

/// `TextBuffer::unregister_text` reuses freed `MemRegistry` slots and
/// `clear_registered_text` clears all registered entries cleanly.
#[test]
fn t6_text_buffer_unregister_text_reuses_slots() {
    let mut buf = TextBuffer::new();
    let id1 = buf.register_text("first payload", true);
    let id2 = buf.register_text("second payload", true);
    assert_ne!(id1, id2);

    assert!(buf.unregister_text(id1));
    // Negative control: unregistering the same ID twice returns false.
    assert!(!buf.unregister_text(id1));

    // Next registration reuses the freed slot `id1` instead of appending forever.
    let id3 = buf.register_text("reused payload", true);
    assert_eq!(id3, id1);

    buf.set_text_from_mem_id(id3);
    assert_eq!(buf.to_string(), "reused payload");

    buf.clear_registered_text();
    assert!(!buf.unregister_text(id2));
    assert!(!buf.unregister_text(id3));
}

/// `FfmpegDecoder::open` must reject video dimensions exceeding the bounded
/// decoded-image budget (`16_384` side / `25_000_000` pixels / `100 MiB` RGBA)
/// before `decode_frame` can buffer multi-GiB stdout.
#[cfg(all(unix, feature = "video"))]
#[test]
fn t7_video_probe_rejects_oversized_dimensions() -> io::Result<()> {
    use cellblit::video::{FfmpegDecoder, VideoBackendConfig, VideoError};
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir()?;
    let media = dir.path().join("clip.mp4");
    std::fs::write(&media, b"stub")?;

    let ffprobe = dir.path().join("mock_ffprobe.sh");
    std::fs::write(
        &ffprobe,
        "#!/bin/sh\necho 'format_name=mov,mp4|duration=1.0'\necho 'codec_type=video|codec_name=h264|width=20000|height=20000|r_frame_rate=30/1'\n",
    )?;
    std::fs::set_permissions(&ffprobe, std::fs::Permissions::from_mode(0o755))?;

    let ffmpeg = dir.path().join("mock_ffmpeg.sh");
    std::fs::write(&ffmpeg, "#!/bin/sh\nexit 0\n")?;
    std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755))?;

    let err = FfmpegDecoder::open(VideoBackendConfig::new(&ffmpeg, &ffprobe), &media)
        .expect_err("oversized 20000x20000 video dimensions must be rejected during probe");
    assert!(
        matches!(err, VideoError::FrameData(_)),
        "expected VideoError::FrameData, got {err:?}"
    );
    Ok(())
}
