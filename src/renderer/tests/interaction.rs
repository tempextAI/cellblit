use super::shared::{commit_hits_for_test, test_renderer};
use super::unicode::cell_text;
use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::terminal::CursorStyle;
use unicode_segmentation::UnicodeSegmentation;

mod late_close {
    use super::InteractionTestResult;
    use crate::renderer::{CloseOutputStatus, Renderer, RendererOptions, ScreenMode};
    use std::io::{self, Write};
    use std::sync::{Arc, Condvar, Mutex, PoisonError};
    use std::time::Duration;

    const FOCUS_ON: &[u8] = b"\x1b[?1004h";

    #[derive(Clone, Default)]
    struct Writer(Arc<(Mutex<Output>, Condvar)>);

    #[derive(Default)]
    struct Output {
        wire: Vec<u8>,
        stall_flush: bool,
        stalled: bool,
        short_write: bool,
        fail_next: bool,
    }

    impl Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let mut state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
            if std::mem::take(&mut state.fail_next) {
                return Err(io::Error::other("injected control write failure"));
            }
            let length = if state.short_write && bytes.starts_with(FOCUS_ON) {
                state.short_write = false;
                state.fail_next = true;
                FOCUS_ON.len()
            } else {
                bytes.len()
            };
            state.wire.extend_from_slice(&bytes[..length]);
            drop(state);
            Ok(length)
        }

        fn flush(&mut self) -> io::Result<()> {
            let mut state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
            if state.stall_flush {
                state.stalled = true;
                self.0.1.notify_all();
                let guard = self
                    .0
                    .1
                    .wait_timeout_while(state, Duration::from_secs(5), |state| state.stall_flush)
                    .unwrap_or_else(PoisonError::into_inner);
                drop(guard);
            } else {
                drop(state);
            }
            Ok(())
        }
    }

    impl Writer {
        fn wire(&self) -> String {
            let state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
            let wire = String::from_utf8_lossy(&state.wire).into_owned();
            drop(state);
            wire
        }
    }

    fn renderer(writer: &Writer) -> io::Result<Renderer> {
        let mut renderer = Renderer::new_with_writer(
            20,
            5,
            RendererOptions {
                use_alt_screen: false,
                hide_cursor: false,
                enable_mouse: false,
                query_capabilities: false,
            },
            Box::new(writer.clone()),
        )?;
        renderer.set_stdout_thread_enabled(true)?;
        renderer.set_stdout_close_timeouts(Duration::ZERO, Duration::ZERO);
        Ok(renderer)
    }

    fn close_with_discard(
        renderer: &mut Renderer,
        writer: &Writer,
        queue: impl FnOnce(&mut Renderer) -> io::Result<()>,
    ) -> InteractionTestResult {
        let discarded = renderer
            .stdout_thread
            .as_ref()
            .ok_or("missing writer thread")?
            .observe_queue_discard();
        renderer.flush_stdout_thread()?;
        writer
            .0
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .stall_flush = true;
        renderer.write_terminal_output(b"before the discarded output")?;
        {
            let (state, _) = writer
                .0
                .1
                .wait_timeout_while(
                    writer.0.0.lock().unwrap_or_else(PoisonError::into_inner),
                    Duration::from_secs(5),
                    |state| !state.stalled,
                )
                .unwrap_or_else(PoisonError::into_inner);
            let stalled = state.stalled;
            drop(state);
            assert!(stalled, "the stdout worker must enter the stalled flush");
        }
        queue(renderer)?;
        let writer = writer.clone();
        let release = std::thread::spawn(move || {
            let dropped = discarded();
            writer
                .0
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .stall_flush = false;
            writer.0.1.notify_all();
            dropped
        });
        let status = renderer.cleanup_with_close_status();
        assert!(
            release
                .join()
                .map_err(|_| "writer release thread panicked")?
        );
        assert_eq!(status?, CloseOutputStatus::DroppedQueuedAfterTimeout);
        Ok(())
    }

    #[test]
    fn late_close_restores_modes_when_their_queued_resets_are_dropped() -> InteractionTestResult {
        let writer = Writer::default();
        let mut renderer = renderer(&writer)?;
        renderer.set_screen_mode(ScreenMode::AlternateScreen)?;
        renderer.enable_kitty_keyboard(5)?;
        renderer.terminal.enable_mouse()?;
        renderer.terminal.enable_focus_reporting()?;
        renderer.terminal.enable_color_scheme_updates()?;
        renderer.terminal.enable_modify_other_keys()?;
        renderer.terminal.enable_unicode_grapheme_mode()?;
        renderer.write_terminal_output(b"\x1b[?2004h")?;
        close_with_discard(&mut renderer, &writer, |r| {
            r.set_screen_mode(ScreenMode::MainScreen)?;
            r.disable_kitty_keyboard()?;
            r.terminal.disable_mouse()?;
            r.terminal.disable_focus_reporting()?;
            r.terminal.disable_color_scheme_updates()?;
            r.terminal.disable_modify_other_keys()?;
            r.terminal.disable_unicode_grapheme_mode()?;
            r.write_terminal_output(b"\x1b[?2004l")
        })?;
        let wire = writer.wire();
        for reset in [
            "\x1b[?1049l",
            "\x1b[<u",
            "\x1b[?1003l",
            "\x1b[?1004l",
            "\x1b[?2031l",
            "\x1b[>4m",
            "\x1b[?2027l",
            "\x1b[?2004l",
        ] {
            assert_eq!(
                wire.matches(reset).count(),
                1,
                "missing or duplicate {reset:?}: {wire:?}"
            );
        }
        Ok(())
    }

    #[test]
    fn late_close_does_not_reset_modes_switched_on_only_by_discarded_output()
    -> InteractionTestResult {
        let writer = Writer::default();
        let mut renderer = renderer(&writer)?;
        close_with_discard(&mut renderer, &writer, |r| {
            r.set_screen_mode(ScreenMode::AlternateScreen)?;
            r.terminal.enable_mouse()?;
            r.terminal.enable_focus_reporting()
        })?;
        let wire = writer.wire();
        for switch in [
            "\x1b[?1049h",
            "\x1b[?1049l",
            "\x1b[?1003h",
            "\x1b[?1003l",
            "\x1b[?1004h",
            "\x1b[?1004l",
        ] {
            assert!(!wire.contains(switch), "unexpected {switch:?}: {wire:?}");
        }
        Ok(())
    }

    #[test]
    fn close_resets_a_mode_from_the_accepted_prefix_of_a_failed_write() -> InteractionTestResult {
        let writer = Writer::default();
        let mut renderer = renderer(&writer)?;
        renderer.set_stdout_close_timeouts(Duration::from_secs(5), Duration::from_secs(5));
        writer
            .0
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .short_write = true;
        renderer.write_terminal_output(b"\x1b[?1004hunsent suffix")?;
        let result = renderer.cleanup_with_close_status();
        assert!(
            result.is_err(),
            "the partial write error must reach the caller"
        );
        let wire = writer.wire();
        assert!(wire.contains("\x1b[?1004h"));
        assert!(!wire.contains("unsent suffix"));
        assert_eq!(
            wire.matches("\x1b[?1004l").count(),
            1,
            "focus reset missing: {wire:?}"
        );
        Ok(())
    }
}

// --- Hit testing through Renderer ---

#[test]
fn test_renderer_register_and_hit_test() {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(10, 5, 20, 3, 42);
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(15, 6), Some(42));
    assert_eq!(r.hit_test(5, 3), None);
}

#[test]
fn test_renderer_hit_scissor_clips_registration() {
    let mut r = test_renderer(80, 24);
    // Push scissor that restricts to a sub-region
    r.push_hit_scissor(ClipRect::new(10, 10, 20, 20));
    // Register a full-screen hit area
    r.register_hit_area(0, 0, 80, 24, 1);
    commit_hits_for_test(&mut r);
    // Inside scissor should hit
    assert_eq!(r.hit_test(15, 15), Some(1));
    // Outside scissor should miss
    assert_eq!(r.hit_test(5, 5), None);
    r.pop_hit_scissor();
}

#[test]
fn test_renderer_clear_hit_scissors_restores_full_area() {
    let mut r = test_renderer(80, 24);
    r.push_hit_scissor(ClipRect::new(10, 10, 5, 5));
    r.clear_hit_scissors();
    r.register_hit_area(0, 0, 80, 24, 1);
    commit_hits_for_test(&mut r);
    // After clearing scissors, full area should be accessible
    assert_eq!(r.hit_test(5, 5), Some(1));
}

// --- Present integration ---

#[test]
fn test_present_increments_frame_count() {
    let mut r = test_renderer(10, 10);
    r.present().unwrap();
    assert_eq!(r.stats().frames, 1);
    r.present().unwrap();
    assert_eq!(r.stats().frames, 2);
    r.present().unwrap();
    assert_eq!(r.stats().frames, 3);
}

type InteractionTestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_present_updates_stats() -> InteractionTestResult {
    let mut r = test_renderer(10, 10);
    r.buffer()
        .set(0, 0, Cell::new('X', crate::style::Style::NONE));
    r.present()?;
    assert!(r.stats().frames > 0);
    assert!(r.stats().buffer_bytes > 0);
    assert!(r.stats().total_bytes > 0);
    Ok(())
}

#[test]
fn test_present_swaps_buffers() -> InteractionTestResult {
    let mut r = test_renderer(10, 10);
    // Draw to back buffer
    r.buffer()
        .set(5, 5, Cell::new('A', crate::style::Style::NONE));

    // Before present, front should not have 'A'
    let front_cell = r.front_buffer().get(5, 5).ok_or("missing front (5, 5)")?;
    assert!(!matches!(
        front_cell.content,
        crate::cell::CellContent::Char('A')
    ));

    // Present swaps buffers
    r.present()?;

    // After present, front should have 'A' (what was back)
    let front_cell = r.front_buffer().get(5, 5).ok_or("missing front (5, 5)")?;
    assert!(matches!(
        front_cell.content,
        crate::cell::CellContent::Char('A')
    ));
    Ok(())
}

#[test]
fn test_present_clears_back_buffer_after_swap() -> InteractionTestResult {
    let mut r = test_renderer(10, 10);
    r.buffer()
        .set(5, 5, Cell::new('Z', crate::style::Style::NONE));
    r.present()?;

    // After present, front has 'Z' and back buffer is cleared
    assert_eq!(
        r.front_buffer()
            .get(5, 5)
            .ok_or("missing front")?
            .content
            .as_char(),
        Some('Z')
    );
    let back_cell = r.buffer().get(5, 5).ok_or("missing back")?;
    assert!(
        !matches!(back_cell.content, crate::cell::CellContent::Char('Z')),
        "Back buffer should be cleared after present"
    );
    Ok(())
}

// --- Clear through Renderer ---

#[test]
fn test_renderer_clear_resets_buffer() -> InteractionTestResult {
    let mut r = test_renderer(10, 10);
    r.buffer()
        .set(0, 0, Cell::new('X', crate::style::Style::NONE));
    r.clear();
    let cell = r.buffer().get(0, 0).ok_or("missing (0, 0)")?;
    assert_eq!(cell.bg, Rgba::BLACK);
    assert!(cell.content.is_empty());
    Ok(())
}

#[test]
fn test_renderer_clear_resets_hit_grid() {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(0, 0, 80, 24, 1);
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(5, 5), Some(1));

    r.clear();
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(5, 5), None);
}

// ============================================
// Renderer Hit Testing & Scissor Tests
// ============================================

#[test]
fn test_renderer_multiple_non_overlapping_hit_areas() {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(0, 0, 10, 5, 1);
    r.register_hit_area(20, 0, 10, 5, 2);
    r.register_hit_area(40, 0, 10, 5, 3);
    commit_hits_for_test(&mut r);

    assert_eq!(r.hit_test(5, 2), Some(1));
    assert_eq!(r.hit_test(25, 2), Some(2));
    assert_eq!(r.hit_test(45, 2), Some(3));
    assert_eq!(r.hit_test(15, 2), None); // gap
}

#[test]
fn test_renderer_overlapping_hit_areas_later_wins() {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(0, 0, 30, 10, 100);
    r.register_hit_area(20, 0, 30, 10, 200);
    commit_hits_for_test(&mut r);

    // Overlap region: later registration wins
    assert_eq!(r.hit_test(5, 5), Some(100)); // Only in first
    assert_eq!(r.hit_test(25, 5), Some(200)); // Overlap, second wins
    assert_eq!(r.hit_test(45, 5), Some(200)); // Only in second
}

#[test]
fn test_renderer_hit_test_boundary_conditions() {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(10, 5, 20, 10, 1);
    commit_hits_for_test(&mut r);

    // Exact boundaries
    assert_eq!(r.hit_test(10, 5), Some(1)); // Top-left
    assert_eq!(r.hit_test(29, 5), Some(1)); // Top-right
    assert_eq!(r.hit_test(10, 14), Some(1)); // Bottom-left
    assert_eq!(r.hit_test(29, 14), Some(1)); // Bottom-right

    // Just outside
    assert_eq!(r.hit_test(9, 5), None);
    assert_eq!(r.hit_test(30, 5), None);
    assert_eq!(r.hit_test(10, 4), None);
    assert_eq!(r.hit_test(10, 15), None);
}

#[test]
fn test_renderer_hit_area_outside_buffer_bounds() {
    let mut r = test_renderer(20, 20);
    // Register area that extends beyond buffer
    r.register_hit_area(15, 15, 20, 20, 1);
    commit_hits_for_test(&mut r);

    // Inside buffer + area
    assert_eq!(r.hit_test(18, 18), Some(1));
    // Outside buffer entirely
    assert_eq!(r.hit_test(25, 25), None);
}

#[test]
fn test_renderer_nested_hit_scissors() {
    let mut r = test_renderer(80, 24);

    // Outer scissor
    r.push_hit_scissor(ClipRect::new(5, 5, 40, 20));
    // Inner scissor (narrower)
    r.push_hit_scissor(ClipRect::new(10, 8, 20, 10));

    // Register hit area that spans beyond both scissors
    r.register_hit_area(0, 0, 80, 24, 1);
    commit_hits_for_test(&mut r);

    // Only the innermost scissor intersection should register
    assert_eq!(r.hit_test(15, 12), Some(1)); // Inside inner
    assert_eq!(r.hit_test(7, 7), None); // Inside outer but outside inner
    assert_eq!(r.hit_test(2, 2), None); // Outside both

    r.pop_hit_scissor(); // Pop inner
    r.pop_hit_scissor(); // Pop outer
}

#[test]
fn test_renderer_pop_hit_scissor_restores_previous() {
    let mut r = test_renderer(80, 24);

    // Push restrictive scissor
    r.push_hit_scissor(ClipRect::new(10, 10, 10, 10));
    r.register_hit_area(0, 0, 80, 24, 1);
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(15, 15), Some(1));
    assert_eq!(r.hit_test(5, 5), None); // Clipped

    // Pop scissor
    r.pop_hit_scissor();

    // After pop, full area should be available for new registrations
    r.register_hit_area(0, 0, 80, 24, 2);
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(5, 5), Some(2));
}

#[test]
fn test_renderer_hit_test_after_present() {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(10, 5, 20, 3, 42);
    r.buffer()
        .draw_text(0, 0, "Hello", crate::style::Style::NONE);
    r.present().unwrap();

    // Hit testing is based on the last presented frame.
    assert_eq!(r.hit_test(15, 6), Some(42));

    // Next present without re-registration should clear the hit grid for the new frame.
    r.present().unwrap();
    assert_eq!(r.hit_test(15, 6), None);
}

#[test]
fn test_renderer_hit_test_none_on_empty() {
    let r = test_renderer(80, 24);
    // No areas registered
    assert_eq!(r.hit_test(0, 0), None);
    assert_eq!(r.hit_test(40, 12), None);
    assert_eq!(r.hit_test(79, 23), None);
}

// ============================================
// Layered Rendering Tests
// ============================================

#[test]
fn test_get_layer_count_tracks_allocated_layers() {
    let mut r = test_renderer(10, 10);
    assert_eq!(r.get_layer_count(), 0);

    r.render_to_layer(1, |_| {});
    assert_eq!(r.get_layer_count(), 1);

    r.render_to_layer(5, |_| {});
    assert_eq!(r.get_layer_count(), 2);

    // Re-using an existing layer should not increase the count.
    r.render_to_layer(1, |_| {});
    assert_eq!(r.get_layer_count(), 2);
}

#[test]
fn test_merge_layers_composites_higher_layers_on_top() -> InteractionTestResult {
    let mut r = test_renderer(3, 1);

    r.buffer()
        .set(0, 0, Cell::new('A', crate::style::Style::NONE));
    r.buffer()
        .set(1, 0, Cell::new('X', crate::style::Style::NONE));

    r.render_to_layer(1, |buf| {
        buf.set(0, 0, Cell::new('B', crate::style::Style::NONE));
    });
    r.render_to_layer(2, |buf| {
        buf.set(0, 0, Cell::new('C', crate::style::Style::NONE));
    });

    r.merge_layers();

    let top = r.buffer().get(0, 0).ok_or("missing (0, 0)")?;
    assert!(matches!(top.content, crate::cell::CellContent::Char('C')));

    // Unaffected cells remain from the base layer.
    let base_only = r.buffer().get(1, 0).ok_or("missing (1, 0)")?;
    assert!(matches!(
        base_only.content,
        crate::cell::CellContent::Char('X')
    ));
    Ok(())
}

#[test]
fn test_merge_layers_does_not_tint_base_fg_when_layer_is_transparent() -> InteractionTestResult {
    let mut r = test_renderer(1, 1);
    r.buffer().set(
        0,
        0,
        Cell::new(
            'A',
            crate::style::Style::builder()
                .fg(Rgba::RED)
                .bg(Rgba::BLACK)
                .build(),
        ),
    );

    // Create an overlay layer but do not draw into it.
    r.render_to_layer(1, |_| {});
    r.merge_layers();

    let cell = r.buffer().get(0, 0).ok_or("missing (0, 0)")?;
    assert_eq!(cell.fg, Rgba::RED);
    assert_eq!(cell.bg, Rgba::BLACK);
    Ok(())
}

#[test]
fn test_merge_layers_composites_hit_grids_by_layer_id() {
    let mut r = test_renderer(10, 10);

    // Register a hit in an overlay layer first...
    r.render_to_layer(1, |_| {});
    r.register_hit_area(0, 0, 1, 1, 111);

    // ...then register a base hit after. Base registration order should not
    // override a higher layer when the grids are merged.
    r.render_to_layer(0, |_| {});
    r.register_hit_area(0, 0, 1, 1, 222);
    r.register_hit_area(1, 0, 1, 1, 333);

    r.merge_layers();
    commit_hits_for_test(&mut r);

    // Overlay wins where it has a hit id.
    assert_eq!(r.hit_test(0, 0), Some(111));
    // Click-through works where the overlay has no hit id.
    assert_eq!(r.hit_test(1, 0), Some(333));
}

#[test]
fn test_present_merges_layers_automatically() -> InteractionTestResult {
    let mut r = test_renderer(2, 1);
    r.buffer()
        .set(0, 0, Cell::new('A', crate::style::Style::NONE));
    r.buffer()
        .set(1, 0, Cell::new('K', crate::style::Style::NONE));

    r.render_to_layer(1, |buf| {
        buf.set(0, 0, Cell::new('B', crate::style::Style::NONE));
    });

    r.present()?;

    let cell = r.front_buffer().get(0, 0).ok_or("missing (0, 0)")?;
    assert!(matches!(cell.content, crate::cell::CellContent::Char('B')));
    let kept = r.front_buffer().get(1, 0).ok_or("missing (1, 0)")?;
    assert!(matches!(kept.content, crate::cell::CellContent::Char('K')));
    Ok(())
}

// ============================================
// Renderer Terminal Control Tests
// ============================================

#[test]
fn test_set_cursor_style_block() {
    let mut r = test_renderer(80, 24);
    assert!(r.set_cursor_style(CursorStyle::Block, false).is_ok());
    assert!(r.set_cursor_style(CursorStyle::Block, true).is_ok());
}

#[test]
fn test_set_cursor_style_underline() {
    let mut r = test_renderer(80, 24);
    assert!(r.set_cursor_style(CursorStyle::Underline, false).is_ok());
    assert!(r.set_cursor_style(CursorStyle::Underline, true).is_ok());
}

#[test]
fn test_set_cursor_style_bar() {
    let mut r = test_renderer(80, 24);
    assert!(r.set_cursor_style(CursorStyle::Bar, false).is_ok());
    assert!(r.set_cursor_style(CursorStyle::Bar, true).is_ok());
}

#[test]
fn test_capabilities_override_persists() {
    let mut r = test_renderer(80, 24);
    r.capabilities_mut().sync_output = true;
    assert!(r.capabilities().sync_output);
    r.capabilities_mut().sync_output = false;
    assert!(!r.capabilities().sync_output);
    r.capabilities_mut().sync_output = true;
    assert!(r.capabilities().sync_output);
}

#[test]
fn test_capabilities_hyperlinks_override() {
    let mut r = test_renderer(80, 24);
    let original = r.capabilities().hyperlinks;
    r.capabilities_mut().hyperlinks = !original;
    assert_eq!(r.capabilities().hyperlinks, !original);
}

#[test]
fn test_set_background_and_present() -> InteractionTestResult {
    let mut r = test_renderer(10, 10);
    r.set_background(Rgba::BLUE);
    r.clear();
    let cell = r.buffer().get(5, 5).ok_or("missing back (5, 5)")?;
    assert_eq!(cell.bg, Rgba::BLUE);
    r.present()?;
    let front = r.front_buffer().get(5, 5).ok_or("missing front (5, 5)")?;
    assert_eq!(front.bg, Rgba::BLUE);
    Ok(())
}

// ============================================
// Diff emission with wide characters
// (upstream #1296 and #479)
// ============================================
//
// Upstream #1296: the frame buffer was correct but the emitted bytes
// corrupted rows mixing CJK and ASCII. #479: Thai combining-mark clusters
// garbled during scroll. These tests run the real diff emission path into
// a capturing writer and replay the bytes through a width-aware terminal
// model, asserting the screen reproduces the new frame exactly.

/// Minimal width-aware terminal model for verifying emitted ANSI.
///
/// Implements exactly what the emission path produces: CUP/HVP, relative
/// cursor moves (CUU/CUD/CUF/CUB), SGR (ignored), OSC (skipped), and text
/// with xterm-style pending-wrap at the right margin. Text advances the
/// cursor by grapheme display width, which is what makes wide-character
/// positioning bugs observable.
pub(super) struct TermModel {
    width: u32,
    height: u32,
    cells: Vec<String>,
    row: u32,
    col: u32,
    pending_wrap: bool,
    /// DECSTBM scroll region, inclusive rows.
    top: u32,
    bottom: u32,
}

impl TermModel {
    pub(super) fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            cells: vec![" ".to_string(); (width * height) as usize],
            row: 0,
            col: 0,
            pending_wrap: false,
            top: 0,
            bottom: height - 1,
        }
    }

    /// Scroll the region `top..=bottom` by `n` rows, blanking the rows
    /// that open up, the way SU (`up`) and SD do.
    fn scroll_region(&mut self, n: u32, up: bool) {
        let w = self.width as usize;
        let (top, bottom) = (self.top as usize, self.bottom as usize);
        let n = (n as usize).min(bottom - top + 1);
        let region = &mut self.cells[top * w..(bottom + 1) * w];
        if up {
            region.rotate_left(n * w);
            let start = region.len() - n * w;
            region[start..]
                .iter_mut()
                .for_each(|c| *c = " ".to_string());
        } else {
            region.rotate_right(n * w);
            region[..n * w]
                .iter_mut()
                .for_each(|c| *c = " ".to_string());
        }
    }

    /// Preload the screen from a presented frame.
    pub(super) fn load_frame(&mut self, buf: &OptimizedBuffer, pool: &GraphemePool) {
        for y in 0..self.height {
            for x in 0..self.width {
                let idx = (y * self.width + x) as usize;
                self.cells[idx] = cell_text(buf, pool, x, y);
            }
        }
    }

    pub(super) fn row_text(&self, y: u32) -> String {
        let mut out = String::new();
        for x in 0..self.width {
            out.push_str(&self.cells[(y * self.width + x) as usize]);
        }
        out
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) {
        let s = std::str::from_utf8(bytes).expect("emitted ANSI must be UTF-8");
        let mut chars = s.chars();
        let mut run = String::new();
        while let Some(c) = chars.next() {
            // C0 cursor moves the writer's planner may emit.
            if c == '\r' || c == '\u{8}' {
                self.write_text(&run);
                run.clear();
                self.col = if c == '\r' {
                    0
                } else {
                    self.col.saturating_sub(1)
                };
                self.pending_wrap = false;
                continue;
            }
            if c != '\u{1b}' {
                run.push(c);
                continue;
            }
            self.write_text(&run);
            run.clear();
            match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    for c2 in chars.by_ref() {
                        if c2.is_ascii_alphabetic() {
                            self.apply_csi(&params, c2);
                            break;
                        }
                        params.push(c2);
                    }
                }
                Some(']') => {
                    // OSC: skip to BEL or ST
                    while let Some(c2) = chars.next() {
                        if c2 == '\u{7}' {
                            break;
                        }
                        if c2 == '\u{1b}' {
                            let _ = chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        self.write_text(&run);
    }

    fn apply_csi(&mut self, params: &str, fin: char) {
        let nums: Vec<u32> = params.split(';').filter_map(|p| p.parse().ok()).collect();
        let arg = nums.first().copied().unwrap_or(1).max(1);
        match fin {
            'H' | 'f' => {
                let r = nums.first().copied().unwrap_or(1).max(1);
                let c = nums.get(1).copied().unwrap_or(1).max(1);
                self.row = (r - 1).min(self.height - 1);
                self.col = (c - 1).min(self.width - 1);
                self.pending_wrap = false;
            }
            'A' => {
                self.row = self.row.saturating_sub(arg);
                self.pending_wrap = false;
            }
            'B' => {
                self.row = (self.row + arg).min(self.height - 1);
                self.pending_wrap = false;
            }
            'C' => {
                self.col = (self.col + arg).min(self.width - 1);
                self.pending_wrap = false;
            }
            'D' => {
                self.col = self.col.saturating_sub(arg);
                self.pending_wrap = false;
            }
            'G' => {
                self.col = (arg - 1).min(self.width - 1);
                self.pending_wrap = false;
            }
            'd' => {
                self.row = (arg - 1).min(self.height - 1);
                self.pending_wrap = false;
            }
            'r' => {
                // DECSTBM: set the region (defaults to the full screen)
                // and home the cursor.
                let t = nums.first().copied().unwrap_or(1).max(1) - 1;
                let b = nums.get(1).copied().unwrap_or(self.height).max(1) - 1;
                if t < b && b < self.height {
                    self.top = t;
                    self.bottom = b;
                }
                self.row = 0;
                self.col = 0;
                self.pending_wrap = false;
            }
            'S' => self.scroll_region(arg, true),
            'T' => self.scroll_region(arg, false),
            _ => {} // SGR and friends: no cursor effect
        }
    }

    fn write_text(&mut self, text: &str) {
        for g in text.graphemes(true) {
            let w = crate::unicode::display_width(g) as u32;
            if w == 0 {
                // Combining fragment: attach to the previously written cell.
                let prev = if self.pending_wrap {
                    self.col
                } else {
                    self.col.saturating_sub(1)
                };
                let idx = (self.row * self.width + prev) as usize;
                self.cells[idx].push_str(g);
                continue;
            }
            if self.pending_wrap {
                self.col = 0;
                self.row = (self.row + 1).min(self.height - 1);
                self.pending_wrap = false;
            }
            let idx = (self.row * self.width + self.col) as usize;
            self.cells[idx] = g.to_string();
            for i in 1..w {
                if self.col + i < self.width {
                    self.cells[idx + i as usize] = String::new();
                }
            }
            let end = self.col + w;
            if end >= self.width {
                self.col = self.width - 1;
                self.pending_wrap = true;
            } else {
                self.col = end;
            }
        }
    }
}
