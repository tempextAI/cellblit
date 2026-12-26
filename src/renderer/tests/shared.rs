use super::super::{
    BufferDiff, FrameSideband, HitGrid, Rect, RenderStats, Renderer, RendererOptions, diff,
    frame_emits_nothing, write_frame_output,
};
use crate::ansi::{AnsiWriter, sequences};
use crate::buffer::{ClipRect, OptimizedBuffer, ScissorStack};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::terminal::Terminal;
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;
use std::time::Duration;

#[derive(Clone)]
struct CapturingWriter(Rc<RefCell<Vec<u8>>>);

impl Write for CapturingWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailOnceWriter {
    output: Rc<RefCell<Vec<u8>>>,
    writes: usize,
    fail_at: usize,
}

impl Write for FailOnceWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let write_index = self.writes;
        self.writes = self.writes.saturating_add(1);
        if write_index == self.fail_at {
            return Err(io::Error::other("injected frame write failure"));
        }
        self.output.borrow_mut().extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn frame_output_emits_sideband_without_cell_ansi() -> io::Result<()> {
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(CapturingWriter(Rc::clone(&output)));
    let sideband = FrameSideband::new(b"before".to_vec(), b"after".to_vec());

    write_frame_output(&mut terminal, b"", Some(&sideband), false)?;

    assert_eq!(&*output.borrow(), b"beforeafter");
    Ok(())
}

/// A frame is one write: brackets, sideband, and cells in one buffer
///.

#[test]
fn frame_output_closes_sync_after_write_failure() {
    let output = Rc::new(RefCell::new(Vec::new()));
    let mut terminal = Terminal::new(FailOnceWriter {
        output: Rc::clone(&output),
        writes: 0,
        fail_at: 0,
    });
    let sideband = FrameSideband::new(b"before".to_vec(), b"after".to_vec());

    let result = write_frame_output(&mut terminal, b"cells", Some(&sideband), true);

    assert!(result.is_err());
    // Nothing of the frame reached the terminal, and the end bracket was
    // still sent so an opened update cannot stall.
    assert_eq!(&*output.borrow(), sequences::sync::END.as_bytes());
}

#[test]
fn synchronized_output_override_wins_over_the_capability() {
    let mut r = test_renderer(4, 1);
    // Isolate from ambient SSH/multiplexer env vars (e.g., SSH CI runners).
    r.set_remote(false);
    r.capabilities_mut().tmux = false;
    r.capabilities_mut().screen = false;
    r.capabilities_mut().zellij = false;
    r.capabilities_mut().sync_output = false;
    assert!(!r.synchronized_output());
    r.set_synchronized_output(Some(true));
    assert!(r.synchronized_output());
    r.set_synchronized_output(None);
    r.capabilities_mut().sync_output = true;
    assert!(r.synchronized_output());
    r.set_synchronized_output(Some(false));
    assert!(!r.synchronized_output());
}

// ============================================
// RendererOptions Tests
// ============================================

#[test]
fn test_renderer_options_default() {
    let opts = RendererOptions::default();
    assert!(opts.use_alt_screen);
    assert!(opts.hide_cursor);
    assert!(opts.enable_mouse);
    assert!(opts.query_capabilities);
}

#[test]
fn test_renderer_options_custom() {
    let opts = RendererOptions {
        use_alt_screen: false,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: false,
    };
    assert!(!opts.use_alt_screen);
    assert!(!opts.hide_cursor);
    assert!(!opts.enable_mouse);
    assert!(!opts.query_capabilities);
}

#[test]
fn test_renderer_options_copy() {
    let opts = RendererOptions::default();
    let copy = opts;
    assert_eq!(opts.use_alt_screen, copy.use_alt_screen);
}

// ============================================
// RenderStats Tests
// ============================================

#[test]
fn test_render_stats_default() {
    let stats = RenderStats::default();
    assert_eq!(stats.frames, 0);
    assert_eq!(stats.last_frame_cells, 0);
    assert_eq!(stats.fps, 0.0);
    assert_eq!(stats.buffer_bytes, 0);
    assert_eq!(stats.hitgrid_bytes, 0);
    assert_eq!(stats.total_bytes, 0);
}

#[test]
fn test_render_stats_clone() {
    let stats = RenderStats {
        frames: 100,
        last_frame_time: Duration::from_millis(16),
        last_frame_cells: 1920,
        fps: 60.0,
        buffer_bytes: 10000,
        hitgrid_bytes: 5000,
        total_bytes: 15000,
    };
    let cloned = stats.clone();
    assert_eq!(cloned.frames, 100);
    assert_eq!(cloned.fps, 60.0);
}

// ============================================
// Buffer Composition Tests (without terminal)
// ============================================

#[test]
fn test_buffer_access() {
    // Basic test that buffers can be created and compared
    let front = OptimizedBuffer::new(80, 24);
    let back = OptimizedBuffer::new(80, 24);
    assert_eq!(front.size(), back.size());
}

type SharedTestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_buffer_composition_double_buffer() -> SharedTestResult {
    // Test that two buffers can be used for double buffering
    let mut front = OptimizedBuffer::new(80, 24);
    let mut back = OptimizedBuffer::new(80, 24);

    // Draw to back buffer
    back.set(10, 5, Cell::new('X', crate::style::Style::NONE));

    // Swap (simulate present)
    std::mem::swap(&mut front, &mut back);

    // Now front has the cell and back is empty
    let cell = front.get(10, 5).ok_or("missing front (10, 5)")?;
    assert!(matches!(cell.content, crate::cell::CellContent::Char('X')));
    assert!(
        back.get(10, 5)
            .ok_or("missing back (10, 5)")?
            .content
            .is_empty()
    );
    Ok(())
}

#[test]
fn test_buffer_composition_resize() {
    let mut buf = OptimizedBuffer::new(80, 24);
    assert_eq!(buf.size(), (80, 24));

    let mut pool = crate::grapheme_pool::GraphemePool::new();
    buf.resize_with_pool(&mut pool, 100, 50);
    assert_eq!(buf.size(), (100, 50));
}

#[test]
fn test_buffer_composition_clear() -> SharedTestResult {
    let mut buf = OptimizedBuffer::new(80, 24);
    buf.set(0, 0, Cell::clear(Rgba::RED));

    let mut pool = crate::grapheme_pool::GraphemePool::new();
    buf.clear_with_pool(&mut pool, Rgba::BLACK);

    let cell = buf.get(0, 0).ok_or("missing (0, 0)")?;
    assert_eq!(cell.bg, Rgba::BLACK);
    assert_eq!(buf.get(79, 23).ok_or("missing (79, 23)")?.bg, Rgba::BLACK);
    Ok(())
}

// ============================================
// BufferDiff Integration Tests
// ============================================

#[test]
fn test_buffer_diff_integration() {
    let front = OptimizedBuffer::new(80, 24);
    let mut back = OptimizedBuffer::new(80, 24);

    back.set(40, 12, Cell::new('A', crate::style::Style::fg(Rgba::RED)));

    let diff = BufferDiff::compute(&front, &back).expect("buffers are the same size in this test");
    assert!(!diff.is_empty());
    assert!(diff.changed_cells.contains(&(40, 12)));
}

#[test]
fn test_buffer_diff_no_changes() -> SharedTestResult {
    let front = OptimizedBuffer::new(80, 24);
    let back = OptimizedBuffer::new(80, 24);

    let diff = BufferDiff::compute(&front, &back)?;
    assert!(diff.is_empty());
    assert_eq!(diff.changed_cells.len(), 0);
    Ok(())
}

#[test]
fn test_buffer_diff_full_redraw_threshold() -> SharedTestResult {
    let front = OptimizedBuffer::new(10, 10);
    let mut back = OptimizedBuffer::new(10, 10);

    // Change more than 50% of cells
    for y in 0..10 {
        for x in 0..6 {
            back.set(x, y, Cell::clear(Rgba::RED));
        }
    }

    let diff = BufferDiff::compute(&front, &back)?;
    let total_cells = 100;
    assert_eq!(diff.changed_cells.len(), 60);
    assert!(diff.should_full_redraw(total_cells));
    Ok(())
}

// ============================================
// HitGrid Integration Tests
// ============================================

#[test]
fn test_hit_grid_integration() {
    let mut grid = HitGrid::new(80, 24);

    // Register a button region
    grid.register(10, 5, 20, 3, 1);

    // Test hit detection
    assert_eq!(grid.hit_test(15, 6), Some(1));
    assert_eq!(grid.hit_test(5, 6), None);
}

#[test]
fn test_hit_grid_clear_integration() {
    let mut grid = HitGrid::new(80, 24);
    grid.register(0, 0, 80, 24, 1);
    assert_eq!(grid.hit_test(40, 12), Some(1));

    grid.clear();
    assert_eq!(grid.hit_test(40, 12), None);
}

// ============================================
// ScissorStack Tests
// ============================================

#[test]
fn test_scissor_stack_hit_clipping() {
    let mut scissor = ScissorStack::new();

    // Initial scissor covers everything
    let full = scissor.current();
    assert!(full.contains(0, 0));

    // Push a restrictive scissor
    scissor.push(ClipRect::new(10, 10, 20, 20));
    let clipped = scissor.current();
    assert!(!clipped.contains(5, 5));
    assert!(clipped.contains(15, 15));

    // Pop returns to full
    scissor.pop();
    let restored = scissor.current();
    assert!(restored.contains(5, 5));
}

// ============================================
// LinkPool Integration Tests
// ============================================

#[test]
fn test_link_pool_allocation() {
    let mut pool = LinkPool::new();
    let id1 = pool.alloc("https://example.com");
    let id2 = pool.alloc("https://other.com");

    assert_ne!(id1, id2);
    assert_eq!(pool.get(id1), Some("https://example.com"));
    assert_eq!(pool.get(id2), Some("https://other.com"));
}

#[test]
fn test_link_pool_refcounting() {
    let mut pool = LinkPool::new();
    let id = pool.alloc("https://example.com");

    pool.incref(id);
    pool.decref(id);

    // Should still exist (one ref remaining)
    assert!(pool.get(id).is_some());

    pool.decref(id);
    // Now freed
    assert!(pool.get(id).is_none());
}

// ============================================
// Capability-driven emission tests
// ============================================

/// Emit one frame's worth of cells through the diff path and return bytes.
fn emit_diff_bytes_with_links(
    old: &OptimizedBuffer,
    new: &OptimizedBuffer,
    pool: &GraphemePool,
    links: &LinkPool,
) -> Vec<u8> {
    let diff = BufferDiff::compute(old, new).expect("buffers are the same size in this test");
    let mut out = Vec::new();
    let mut writer = AnsiWriter::new(&mut out);
    writer.set_link_policy(links.policy().clone());
    writer.write_str("\x1b[H");
    Renderer::emit_diff_cells(&mut writer, &diff.dirty_regions, new, pool, links);
    writer.reset();
    writer.flush().expect("flush to Vec cannot fail");
    out
}

/// A frame where cell (0, 0) carries `link_id`.
fn frame_with_link(link_id: u32) -> OptimizedBuffer {
    let mut buf = OptimizedBuffer::new(4, 1);
    buf.set(
        0,
        0,
        crate::cell::Cell::new('X', crate::style::Style::default().with_link(link_id)),
    );
    buf
}

#[test]
fn diff_emission_writes_no_osc8_when_hyperlinks_unsupported() {
    // : the diff path must consult the capability,
    // not just the presence of a link id on the cell.
    let pool = GraphemePool::new();
    let old = OptimizedBuffer::new(4, 1);
    let mut links = LinkPool::with_policy(crate::link::LinkPolicy::disabled());
    let id = links.alloc("https://example.com");
    let new = frame_with_link(id);

    let bytes = emit_diff_bytes_with_links(&old, &new, &pool, &links);

    assert!(
        !bytes.windows(4).any(|w| w.starts_with(b"\x1b]8;")),
        "no OSC 8 byte may be emitted: {:?}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(
        String::from_utf8_lossy(&bytes).contains('X'),
        "the cell still paints, only the link is dropped"
    );
}

#[test]
fn diff_emission_writes_osc8_when_hyperlinks_supported() {
    let pool = GraphemePool::new();
    let old = OptimizedBuffer::new(4, 1);
    let mut links = LinkPool::new();
    let id = links.alloc("https://example.com");
    let new = frame_with_link(id);

    let bytes = emit_diff_bytes_with_links(&old, &new, &pool, &links);
    let text = String::from_utf8_lossy(&bytes);

    assert!(text.contains(&format!("\x1b]8;id={id};https://example.com\x1b\\")));
    assert!(
        text.contains(crate::ansi::HYPERLINK_END),
        "the frame must not end with the link still open"
    );
}

#[test]
fn diff_emission_strips_a_disallowed_scheme() {
    let pool = GraphemePool::new();
    let old = OptimizedBuffer::new(4, 1);
    let mut links = LinkPool::new();
    let id = links.alloc("javascript:alert(1)");
    let new = frame_with_link(id);

    let bytes = emit_diff_bytes_with_links(&old, &new, &pool, &links);

    assert!(
        !String::from_utf8_lossy(&bytes).contains("javascript"),
        "a barred scheme must not reach the terminal"
    );
}

#[test]
fn sync_output_policy_follows_capabilities() {
    let mut r = test_renderer(4, 1);
    let id = r.link_pool().alloc("https://example.com");

    r.capabilities_mut().color = crate::terminal::ColorSupport::Extended;
    r.capabilities_mut().hyperlinks = false;
    assert_eq!(r.sync_output_policy(), crate::ansi::ColorMode::Color256);
    assert!(!r.link_pool().policy().is_enabled());
    assert_eq!(
        r.link_pool().get(id),
        None,
        "a terminal without OSC 8 resolves no link URLs"
    );

    r.capabilities_mut().color = crate::terminal::ColorSupport::TrueColor;
    r.capabilities_mut().hyperlinks = true;
    assert_eq!(r.sync_output_policy(), crate::ansi::ColorMode::TrueColor);
    assert_eq!(r.link_pool().get(id), Some("https://example.com"));

    r.capabilities_mut().color = crate::terminal::ColorSupport::Basic;
    assert_eq!(r.sync_output_policy(), crate::ansi::ColorMode::Color16);
    r.capabilities_mut().color = crate::terminal::ColorSupport::None;
    assert_eq!(r.sync_output_policy(), crate::ansi::ColorMode::NoColor);
}

// ============================================
// GraphemePool Integration Tests
// ============================================

#[test]
fn test_grapheme_pool_allocation() {
    let mut pool = crate::grapheme_pool::GraphemePool::new();
    let id = pool.alloc("👨‍👩‍👧");

    assert!(pool.get(id).is_some());
    assert_eq!(pool.get(id), Some("👨‍👩‍👧"));
}

// ============================================
// Edge Case Tests
// ============================================

#[test]
fn test_zero_size_buffer() {
    // Zero dimensions are clamped to 1 to prevent division by zero in iter_cells
    let buf = OptimizedBuffer::new(0, 0);
    assert_eq!(buf.size(), (1, 1));
}

#[test]
fn test_single_cell_buffer() {
    let mut buf = OptimizedBuffer::new(1, 1);
    buf.set(0, 0, Cell::new('X', crate::style::Style::NONE));
    assert!(buf.get(0, 0).is_some());
}

#[test]
fn test_large_buffer() {
    // Large buffer allocation should work
    let buf = OptimizedBuffer::new(500, 200);
    assert_eq!(buf.size(), (500, 200));
}

#[test]
fn test_buffer_out_of_bounds() {
    let buf = OptimizedBuffer::new(80, 24);
    assert!(buf.get(80, 24).is_none());
    assert!(buf.get(100, 100).is_none());
}

// ============================================
// DirtyRegion Tests
// ============================================

#[test]
fn test_dirty_region_creation() {
    let region = diff::DirtyRegion::new(10, 20, 30, 40);
    assert_eq!(region.x, 10);
    assert_eq!(region.y, 20);
    assert_eq!(region.width, 30);
    assert_eq!(region.height, 40);
}

#[test]
fn test_dirty_region_cell() {
    let region = diff::DirtyRegion::cell(5, 10);
    assert_eq!(region.x, 5);
    assert_eq!(region.y, 10);
    assert_eq!(region.width, 1);
    assert_eq!(region.height, 1);
}

// ============================================
// Manual Dirty Region Tracking Tests
// ============================================

#[test]
fn test_mark_region_dirty_clamps_and_stores() {
    let mut r = test_renderer(10, 10);
    r.mark_region_dirty(Rect::new(2, 3, 4, 5));

    let regions = r.get_dirty_regions();
    assert_eq!(regions.len(), 1);
    assert!(regions.contains(&Rect::new(2, 3, 4, 5)));

    // Clamp to buffer bounds
    r.mark_region_dirty(Rect::new(8, 8, 10, 10));
    let regions = r.get_dirty_regions();
    assert_eq!(regions.len(), 2);
    assert!(regions.contains(&Rect::new(8, 8, 2, 2)));
}

#[test]
fn test_mark_region_dirty_merges_overlaps() {
    let mut r = test_renderer(20, 20);
    r.mark_region_dirty(Rect::new(2, 2, 4, 4));
    r.mark_region_dirty(Rect::new(4, 4, 4, 4));

    let regions = r.get_dirty_regions();
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0], Rect::new(2, 2, 6, 6));
}

#[test]
fn test_dirty_regions_cleared_after_present() -> SharedTestResult {
    let mut r = test_renderer(5, 5);
    r.mark_region_dirty(Rect::new(1, 1, 2, 2));
    assert_eq!(r.get_dirty_regions().len(), 1);
    r.present()?;
    assert!(
        r.get_dirty_regions().is_empty(),
        "expected empty, got {:?}",
        r.get_dirty_regions()
    );
    assert_eq!(r.stats().frames, 1);
    Ok(())
}

#[test]
fn frame_emits_nothing_only_when_there_is_nothing_to_emit() {
    assert!(frame_emits_nothing(&[], None));
    // A producer may hand back an empty sideband rather than `None`.
    assert!(frame_emits_nothing(&[], Some(&FrameSideband::default())));
    assert!(!frame_emits_nothing(
        &[diff::DirtyRegion::new(0, 0, 1, 1)],
        None
    ));
    assert!(!frame_emits_nothing(
        &[],
        Some(&FrameSideband::new(vec![0x1b], Vec::new()))
    ));
}

/// A frame that changes nothing must leave the terminal alone.
///
/// `scratch_buffer` holds the exact bytes a present would write, so this
/// checks the real output rather than the condition that guards it: after
/// a frame that drew, a second present with nothing changed must not
/// disturb those bytes. Before this, the second present cleared them and
/// wrote a cursor home and a reset instead, so the drawn character would
/// be gone — which is what the final assertion catches.
#[test]
fn an_unchanged_frame_writes_nothing() -> SharedTestResult {
    let mut r = test_renderer(10, 3);
    let cell = Cell::new('Z', crate::style::Style::fg(Rgba::RED));

    for _ in 0..2 {
        r.back_buffer.set(0, 0, cell);
        r.present()?;
    }
    assert!(
        r.scratch_buffer.contains(&b'Z'),
        "the frame that drew should have emitted the character"
    );
    let drawn = r.scratch_buffer.clone();

    for _ in 0..10 {
        r.back_buffer.set(0, 0, cell);
        r.present()?;
        assert_eq!(
            r.scratch_buffer, drawn,
            "a frame with nothing to draw must not write anything"
        );
    }
    Ok(())
}

#[test]
fn test_try_present_reports_buffer_size_mismatch() {
    let mut r = test_renderer(5, 5);
    r.front_buffer.resize_with_pool(&mut r.grapheme_pool, 3, 3);

    let err = r
        .try_present()
        .expect_err("mismatched buffers should return an error");
    assert!(matches!(
        err,
        crate::error::Error::BufferSizeMismatch {
            old_size: (3, 3),
            new_size: (5, 5)
        }
    ));

    r.front_buffer.resize_with_pool(&mut r.grapheme_pool, 5, 5);
    r.present().unwrap();
}

// ============================================
// Buffer State Preservation Tests
// ============================================

#[test]
fn test_buffer_preserves_content_on_same_set() -> SharedTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);
    let cell = Cell::new('A', crate::style::Style::fg(Rgba::RED));
    buf.set(5, 5, cell);
    buf.set(5, 5, cell);

    let stored = buf.get(5, 5).ok_or("missing (5, 5)")?;
    assert!(matches!(
        stored.content,
        crate::cell::CellContent::Char('A')
    ));
    assert_eq!(stored.fg, Rgba::RED);
    Ok(())
}

#[test]
fn test_buffer_multiple_sets_same_cell() -> SharedTestResult {
    let mut buf = OptimizedBuffer::new(10, 10);
    buf.set(5, 5, Cell::new('A', crate::style::Style::NONE));
    buf.set(5, 5, Cell::new('B', crate::style::Style::NONE));
    buf.set(5, 5, Cell::new('C', crate::style::Style::NONE));

    let stored = buf.get(5, 5).ok_or("missing (5, 5)")?;
    assert!(matches!(
        stored.content,
        crate::cell::CellContent::Char('C')
    ));
    assert!(buf.get(4, 5).ok_or("missing (4, 5)")?.content.is_empty());
    Ok(())
}

// ============================================
// Stats Calculation Tests
// ============================================

#[test]
fn test_stats_byte_size_calculation() {
    let buf = OptimizedBuffer::new(80, 24);
    let byte_size = buf.byte_size();
    let expected = 80 * 24 * std::mem::size_of::<Cell>();
    assert_eq!(byte_size, expected);
    assert!(byte_size > 0);
}

#[test]
fn test_hit_grid_byte_size() {
    let grid = HitGrid::new(80, 24);
    let byte_size = grid.byte_size();
    // Should be width * height * size_of(Option<u32>)
    let expected = 80 * 24 * std::mem::size_of::<Option<u32>>();
    assert_eq!(byte_size, expected);
}

impl HitGrid {
    // Helper for testing
    fn hit_test(&self, x: u32, y: u32) -> Option<u32> {
        self.test(x, y)
    }
}

// ============================================
// Renderer Constructor & Lifecycle Tests
// ============================================
//
// These tests create actual Renderer instances with all terminal features
// disabled (no alt screen, cursor hiding, mouse, or capability queries).
// This allows testing Renderer logic without requiring a real terminal.

/// Create a test renderer with all terminal options disabled.
pub(super) fn test_renderer(width: u32, height: u32) -> Renderer {
    Renderer::new_with_options(
        width,
        height,
        RendererOptions {
            use_alt_screen: false,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
    )
    .expect("test renderer creation should succeed with disabled options")
}

/// Commit pending hit registrations so they are visible via `hit_test()`.
///
/// Renderer hit testing is based on the last *presented* frame. During a frame,
/// hit registrations are accumulated separately and promoted after present.
pub(super) fn commit_hits_for_test(r: &mut Renderer) {
    if r.layers_dirty {
        r.merge_layers();
    }
    std::mem::swap(&mut r.front_hit_grid, &mut r.back_hit_grid);
    r.back_hit_grid.clear();
}
