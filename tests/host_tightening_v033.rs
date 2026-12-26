//! Behavioral tests (`LinkPool` and `GraphemePool`
//! memory tightening and cumulative `bytes_written`
//! and `cells_changed` counters on `RenderThroughputStats`).

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::grapheme_pool::{
    GraphemePool, default_pool_memory_usage, default_pool_stats, set_default_pool_soft_limit,
    shrink_default_pool,
};
use cellblit::link::LinkPool;
use cellblit::renderer::{RenderThroughputStats, Renderer};
use cellblit::retained::CliRenderer;
use cellblit::style::Style;

#[derive(Clone, Default)]
struct CountingWriter {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl CountingWriter {
    fn len(&self) -> usize {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

impl Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `LinkPool` optional cap, `try_alloc`/`try_intern`,
/// and `shrink_to_fit`/`clear_and_shrink` reclaim trailing slots and capacity
/// without invalidating remaining active link IDs.
#[test]
fn t1_link_pool_cap_and_shrink_reclaim_capacity() {
    let mut pool = LinkPool::new().with_max_links(Some(2));
    assert_eq!(pool.max_links(), Some(2));
    assert_eq!(pool.active_count(), 0);

    let id1 = pool.try_alloc("https://example.com/1");
    let id2 = pool.try_alloc("https://example.com/2");
    assert!(id1.is_some());
    assert!(id2.is_some());
    assert_eq!(pool.active_count(), 2);

    // Negative control: at cap, a new URL is refused while interning an
    // existing URL still succeeds and freeing a slot permits reuse.
    assert_eq!(pool.try_alloc("https://example.com/3"), None);
    assert_eq!(pool.try_intern("https://example.com/3"), None);
    assert_eq!(pool.try_intern("https://example.com/1"), id1);

    if let Some(id) = id2 {
        pool.decref(id);
    }
    assert_eq!(pool.active_count(), 1);
    let id3 = pool.try_alloc("https://example.com/3");
    assert_eq!(id3, id2, "freed slot must be reused under cap");

    // Grow well past peak, free all trailing entries while keeping slot 1 live,
    // then verify shrink_to_fit trims trailing slots and preserves slot 1.
    pool.set_max_links(None);
    let mut extras = Vec::new();
    for idx in 0..256 {
        extras.push(pool.alloc(&format!("https://example.com/extra/{idx}")));
    }
    if let Some(id) = id3 {
        pool.decref(id);
    }
    for id in extras {
        pool.decref(id);
    }
    assert_eq!(pool.active_count(), 1);
    assert!(pool.len() > 200);

    let reclaimed = pool.shrink_to_fit();
    assert!(
        reclaimed >= 250,
        "shrink_to_fit must trim trailing freed slots (reclaimed={reclaimed})"
    );
    assert_eq!(pool.len(), 1);
    assert_eq!(pool.active_count(), 1);
    if let Some(id) = id1 {
        assert_eq!(pool.get(id), Some("https://example.com/1"));
    }

    pool.clear_and_shrink();
    assert!(pool.is_empty());
    assert_eq!(pool.active_count(), 0);
}

/// `GraphemePool::shrink_to_fit` trims trailing freed
/// slots without moving active IDs, and global `DEFAULT_GRAPHEME_POOL` helpers
/// expose stats, memory usage, soft-limit tuning, and safe shrinking.
#[test]
fn t2_grapheme_pool_shrink_and_default_pool_controls() {
    let mut pool = GraphemePool::new();
    let keep = pool.alloc("🧪");
    let mut temp = Vec::new();
    for idx in 0..200 {
        temp.push(pool.alloc(&format!("g{idx}\u{0301}")));
    }
    for id in temp {
        pool.decref(id);
    }
    assert_eq!(pool.active_count(), 1);
    assert!(pool.total_slots() > 150);

    let reclaimed = pool.shrink_to_fit();
    assert!(
        reclaimed >= 190,
        "shrink_to_fit must reclaim trailing freed grapheme slots (reclaimed={reclaimed})"
    );
    assert_eq!(pool.total_slots(), 1);
    assert_eq!(pool.active_count(), 1);
    assert_eq!(pool.get(keep), Some("🧪"));

    pool.clear_and_shrink();
    assert_eq!(pool.total_slots(), 0);
    assert_eq!(pool.active_count(), 0);

    // Process-global DEFAULT_GRAPHEME_POOL controls (preserve original soft limit).
    let before = default_pool_stats();
    let original_limit = before.soft_limit;
    set_default_pool_soft_limit(original_limit.max(4096));
    let updated = default_pool_stats();
    assert_eq!(updated.soft_limit, original_limit.max(4096));
    set_default_pool_soft_limit(original_limit);
    let _mem = default_pool_memory_usage();
    let _reclaimed = shrink_default_pool();
}

/// `Renderer::throughput_stats` and
/// `CliRenderer::throughput_stats()` report exact per-frame and cumulative
/// `cells_changed` and `bytes_written`, matching actual bytes emitted to the
/// writer, and unchanged frames advance `frames` without inflating byte/cell totals.
#[test]
fn t3_renderer_and_cli_renderer_throughput_stats_track_exact_bytes_and_cells()
-> Result<(), io::Error> {
    let sink = CountingWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 4, Box::new(sink.clone()))?;

    let initial: RenderThroughputStats = renderer.throughput_stats();
    assert_eq!(initial.frames, 0);
    assert_eq!(initial.cells_changed, 0);
    assert_eq!(initial.bytes_written, 0);

    // Frame 1: full repaint of 20x4 = 80 cells.
    renderer.clear();
    renderer.buffer().draw_text(0, 0, "hello", Style::NONE);
    renderer.present()?;
    let bytes_after_f1 = sink.len();
    let s1 = renderer.throughput_stats();
    assert_eq!(s1.frames, 1);
    assert_eq!(s1.last_frame_cells, 80);
    assert_eq!(s1.cells_changed, 80);
    assert_eq!(s1.last_frame_bytes, bytes_after_f1);
    assert_eq!(s1.bytes_written, bytes_after_f1 as u64);
    assert!(bytes_after_f1 > 0);

    // Frame 2: small diff (2 cells changed).
    renderer.buffer().draw_text(0, 0, "hello", Style::NONE);
    renderer.buffer().draw_text(0, 1, "XY", Style::NONE);
    renderer.present()?;
    let bytes_after_f2 = sink.len();
    let f2_delta = bytes_after_f2 - bytes_after_f1;
    let s2 = renderer.throughput_stats();
    assert_eq!(s2.frames, 2);
    assert_eq!(s2.last_frame_cells, 2);
    assert_eq!(s2.cells_changed, 82);
    assert_eq!(s2.last_frame_bytes, f2_delta);
    assert_eq!(s2.bytes_written, bytes_after_f2 as u64);
    assert!(f2_delta > 0);

    // Negative control: Frame 3 changes nothing -> 0 cells, 0 bytes written,
    // cumulative counters stay unchanged while frame count increments.
    renderer.buffer().draw_text(0, 0, "hello", Style::NONE);
    renderer.buffer().draw_text(0, 1, "XY", Style::NONE);
    renderer.present()?;
    let s3 = renderer.throughput_stats();
    assert_eq!(s3.frames, 3);
    assert_eq!(s3.last_frame_cells, 0);
    assert_eq!(s3.cells_changed, 82);
    assert_eq!(s3.last_frame_bytes, 0);
    assert_eq!(s3.bytes_written, bytes_after_f2 as u64);

    // CliRenderer headless returns zeroed throughput stats cleanly.
    let cli = CliRenderer::new(20, 4);
    assert_eq!(cli.throughput_stats(), RenderThroughputStats::default());
    Ok(())
}
