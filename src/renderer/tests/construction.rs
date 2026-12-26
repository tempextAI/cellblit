use super::super::RESUME_PENDING;
use super::shared::{commit_hits_for_test, test_renderer};
use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::error::Result as OpenTuiResult;
use crate::terminal::{ColorScheme, ColorSupport, TerminalResponse};
use std::sync::atomic::Ordering;
use std::time::Duration;

type ConstructionTestResult = Result<(), Box<dyn std::error::Error>>;

// --- resume repaint ---

/// A resume that lands while a frame is being written must still force
/// the next frame to repaint everything. The old peek-then-clear pattern
/// erased it; the flag is now consumed exactly once per frame.
#[test]
fn resume_landing_mid_frame_still_forces_the_next_full_repaint() -> OpenTuiResult<()> {
    // Other renderer tests consume the process-wide resume flag. Keep this
    // scenario in its own process so only these frames can consume it.
    const CHILD: &str = "GENESIS_RESUME_REPAINT_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let test_name = format!(
            "{}::resume_landing_mid_frame_still_forces_the_next_full_repaint",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", test_name.as_str(), "--nocapture"])
            .env(CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .spawn()?;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while child.try_wait()?.is_none() {
            if std::time::Instant::now() >= deadline {
                let stopped = child.kill();
                let reaped = child.wait();
                stopped?;
                reaped?;
                return Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "isolated resume repaint test exceeded its deadline",
                )
                .into());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let output = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "isolated resume test failed: {stdout}"
        );
        assert!(stdout.contains("test result: ok. 1 passed;"), "{stdout}");
    } else {
        let mut r = test_renderer(4, 2);
        let total = 8;
        // Reach a steady state where an unchanged frame updates nothing.
        for _ in 0..3 {
            r.present()?;
        }
        r.present()?;
        assert!(
            r.stats().last_frame_cells < total,
            "expected an incremental frame"
        );

        // The resume lands after this frame consumed the flag.
        r.mid_frame_hook = Some(Box::new(|| {
            RESUME_PENDING.store(true, Ordering::Release);
        }));
        r.present()?;
        r.mid_frame_hook = None;
        assert!(
            RESUME_PENDING.load(Ordering::Acquire),
            "a resume that landed mid-frame was erased by the frame that missed it"
        );

        // The next frame sees it and repaints everything, consuming it.
        r.present()?;
        assert_eq!(r.stats().last_frame_cells, total);
        assert!(!RESUME_PENDING.load(Ordering::Acquire));
    }
    Ok(())
}

// --- new() / new_with_options() ---

#[test]
fn test_renderer_new_stores_dimensions() {
    let r = test_renderer(80, 24);
    assert_eq!(r.size(), (80, 24));
}

#[test]
fn test_renderer_new_creates_matching_back_buffer() {
    let mut r = test_renderer(80, 24);
    assert_eq!(r.buffer().size(), (80, 24));
}

#[test]
fn test_renderer_new_creates_matching_front_buffer() {
    let r = test_renderer(80, 24);
    assert_eq!(r.front_buffer().size(), (80, 24));
}

#[test]
fn test_renderer_new_various_dimensions() {
    for &(w, h) in &[(1, 1), (10, 10), (200, 50), (1, 100), (100, 1)] {
        let r = test_renderer(w, h);
        assert_eq!(r.size(), (w, h), "Failed for dimensions ({w}, {h})");
    }
}

#[test]
fn test_renderer_new_initializes_zero_stats() {
    let r = test_renderer(80, 24);
    let stats = r.stats();
    assert_eq!(stats.frames, 0);
    assert_eq!(stats.last_frame_cells, 0);
    assert_eq!(stats.fps, 0.0);
}

#[test]
fn test_renderer_new_default_background_black() -> ConstructionTestResult {
    let mut r = test_renderer(10, 10);
    // clear() uses the background color, which defaults to black
    r.clear();
    let origin = r.buffer().get(0, 0).ok_or("missing (0, 0)")?;
    assert_eq!(origin.bg, Rgba::BLACK);
    assert!(origin.content.is_empty());
    let corner = r.buffer().get(9, 9).ok_or("missing (9, 9)")?;
    assert_eq!(corner.bg, Rgba::BLACK);
    assert!(corner.content.is_empty());
    Ok(())
}

#[test]
fn test_renderer_new_single_cell() {
    let r = test_renderer(1, 1);
    assert_eq!(r.size(), (1, 1));
    assert!(r.front_buffer().get(0, 0).is_some());
}

// --- resize() ---

#[test]
fn test_resize_changes_reported_dimensions() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    r.resize(100, 50)?;
    assert_eq!(r.size(), (100, 50));
    Ok(())
}

#[test]
fn test_resize_changes_back_buffer_size() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    r.resize(100, 50)?;
    assert_eq!(r.buffer().size(), (100, 50));
    Ok(())
}

#[test]
fn test_resize_changes_front_buffer_size() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    r.resize(100, 50)?;
    assert_eq!(r.front_buffer().size(), (100, 50));
    Ok(())
}

#[test]
fn test_resize_shrink() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    r.resize(40, 12)?;
    assert_eq!(r.size(), (40, 12));
    assert_eq!(r.buffer().size(), (40, 12));
    Ok(())
}

#[test]
fn test_resize_grow() -> ConstructionTestResult {
    let mut r = test_renderer(40, 12);
    r.resize(160, 48)?;
    assert_eq!(r.size(), (160, 48));
    assert_eq!(r.buffer().size(), (160, 48));
    Ok(())
}

/// The constructor bounds its dimensions; `resize` must bound them too.
///
/// The buffers clamp themselves, so an unbounded `resize` left
/// `self.width`/`self.height` describing cells that were never allocated:
/// `size()` then lied to consumers, and every loop of the shape
/// `for x in 0..size().0` spent its frame writing columns that the buffer
/// discarded. Bounding here keeps the reported size and the buffers equal.
#[test]
fn test_resize_pathological_dimensions_do_not_over_allocate() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    for (w, h) in [(u32::MAX / 2, 2), (2, u32::MAX / 2), (u32::MAX, 1), (0, 0)] {
        r.resize(w, h)?;
        let (cw, ch) = r.size();
        assert!(cw >= 1 && ch >= 1, "dims bounded to >= 1 for {w}x{h}");
        assert!(
            (cw as usize).saturating_mul(ch as usize) <= OptimizedBuffer::MAX_CELLS,
            "reported {cw}x{ch} exceeds MAX_CELLS for input {w}x{h}"
        );
        assert_eq!(
            r.buffer().size(),
            (cw, ch),
            "size() must describe the back buffer for input {w}x{h}"
        );
        assert_eq!(
            r.front_buffer().size(),
            (cw, ch),
            "size() must describe the front buffer for input {w}x{h}"
        );
    }

    r.resize(100, 50)?;
    assert_eq!(r.size(), (100, 50), "realistic sizes stay untouched");
    Ok(())
}

#[test]
fn test_resize_to_single_cell() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    r.resize(1, 1)?;
    assert_eq!(r.size(), (1, 1));
    Ok(())
}

#[test]
fn test_resize_sets_force_redraw() -> ConstructionTestResult {
    // After resize, the next present should be a full redraw.
    // We verify this indirectly: present after resize should report
    // total cells (full redraw), not a partial diff count.
    let mut r = test_renderer(10, 10);
    // First present clears the initial force_redraw flag
    r.present()?;

    // Resize
    r.resize(20, 20)?;

    // Present after resize should be a full redraw (400 cells)
    r.present()?;
    assert_eq!(r.stats().last_frame_cells, 400);
    assert_eq!(r.size(), (20, 20));
    Ok(())
}

/// Upstream #1110 (and the resize artifacts in #778): after a horizontal
/// shrink the rightmost column kept content from the previous layout,
/// because the alternate-screen resize path only resized the buffers and
/// asked for an incremental repaint. Cells that compare equal are skipped
/// by the diff, but the physical terminal cells were never overwritten.
///
/// `resize` here sets `force_redraw` and clears the terminal, so the frame
/// after any resize repaints every cell of the new size.
#[test]
fn resize_shrink_repaints_every_cell_of_the_new_size() -> ConstructionTestResult {
    let mut r = test_renderer(20, 6);
    // Draw into the column that a shrink is about to cut away.
    r.buffer()
        .set(19, 0, Cell::new('X', crate::style::Style::NONE));
    r.present()?;
    // The frame after the first settles the cleared background, so the
    // frame after that is the first true diff baseline.
    r.present()?;
    // A single changed cell must present as a diff, so the full-repaint
    // assertion below cannot pass by accident.
    r.buffer()
        .set(0, 0, Cell::new('Y', crate::style::Style::NONE));
    r.present()?;
    let diff_cells = r.stats().last_frame_cells;
    assert!(
        diff_cells < 20 * 6,
        "a one-cell change must present as a diff"
    );

    r.resize(12, 6)?;
    r.present()?;

    assert_eq!(r.size(), (12, 6));
    assert_eq!(r.front_buffer().size(), (12, 6));
    assert_eq!(r.stats().last_frame_cells, 12 * 6);
    assert_ne!(r.stats().last_frame_cells, diff_cells);
    Ok(())
}

/// Upstream #1231: a clipped box registered no hit zone for its last
/// content row, so the row rendered but never received a click.
///
/// `register_hit_area` intersects with the scissor before registering, and
/// both bounds are half-open, so the last row still inside the clip is
/// registered.
#[test]
fn hit_registration_keeps_the_last_row_inside_the_clip() {
    let mut r = test_renderer(30, 14);
    // A bordered box with a fixed height: content is clipped to rows 5..9.
    r.push_hit_scissor(ClipRect::new(1, 5, 28, 4));
    // Content taller than the clip, as an overflowing child would be.
    r.register_hit_area(1, 5, 28, 10, 7);
    commit_hits_for_test(&mut r);

    assert_eq!(r.hit_test(5, 5), Some(7), "first clipped row");
    assert_eq!(r.hit_test(5, 8), Some(7), "last row inside the clip");
    assert_eq!(r.hit_test(5, 9), None, "first row past the clip");
    r.pop_hit_scissor();
}

/// Upstream #1291 / #1292: wall-clock scheduling froze the render loop and
/// the leader-key timeout when the system clock moved backward.
///
/// Every renderer and retained-mode timing path uses `Instant`/`Duration`,
/// which are monotonic. The needles are split so this test does not match
/// its own source text.
#[test]
fn renderer_timing_sources_use_no_wall_clock() {
    let wall_clock = [
        concat!("System", "Time"),
        concat!("UNIX_", "EPOCH"),
        concat!("Local::", "now"),
        concat!("Utc::", "now"),
    ];
    let sources = [
        ("renderer/mod.rs", include_str!("../mod.rs")),
        ("renderer/threaded.rs", include_str!("../threaded.rs")),
        (
            "retained/renderer.rs",
            include_str!("../../retained/renderer.rs"),
        ),
    ];

    for (name, source) in sources {
        for needle in wall_clock {
            assert!(
                !source.contains(needle),
                "{name} must schedule and measure on a monotonic clock, found {needle}"
            );
        }
    }
}

#[test]
fn test_resize_clears_hit_grid() -> ConstructionTestResult {
    let mut r = test_renderer(80, 24);
    r.register_hit_area(10, 5, 20, 3, 42);
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(15, 6), Some(42));

    r.resize(80, 24)?;
    // Hit grid is rebuilt on resize
    assert_eq!(r.hit_test(15, 6), None);
    Ok(())
}

#[test]
fn test_resize_clears_hit_grid_same_cell_count() -> ConstructionTestResult {
    // Upstream parity (anomalyco/opentui e3fb1ceb "clear stale hit targets on
    // resize"): the original Zig bug only cleared the hit grid inside the
    // reallocation branch, so a resize that changed the terminal shape while
    // keeping the same total cell count (e.g. 80x24=1920 -> 48x40=1920) kept
    // stale hit targets and returned phantom IDs.
    //
    // The Rust port rebuilds BOTH hit grids unconditionally on resize, so the
    // class is prevented by construction. This test pins that invariant for
    // the exact edge case, guarding against a future "skip rebuild when the
    // cell count is unchanged" optimization that would reintroduce the bug.
    let mut r = test_renderer(80, 24);
    r.register_hit_area(10, 5, 20, 3, 42);
    commit_hits_for_test(&mut r);
    assert_eq!(r.hit_test(15, 6), Some(42));

    // Same cell count (1920), different shape.
    r.resize(48, 40)?;
    assert_eq!(r.hit_test(15, 6), None, "stale hit target survived resize");
    // The cell that previously held the target is now within bounds but empty.
    assert_eq!(r.hit_test(11, 6), None);
    Ok(())
}

// --- invalidate() ---

#[test]
fn test_invalidate_does_not_panic() {
    let mut r = test_renderer(80, 24);
    r.force_redraw = false;
    r.invalidate();
    // The next present repaints every cell.
    assert!(r.force_redraw);
}

#[test]
fn test_invalidate_forces_full_redraw() -> ConstructionTestResult {
    let mut r = test_renderer(10, 10);
    // First present: full redraw (force_redraw starts true)
    r.present()?;
    assert_eq!(r.stats().last_frame_cells, 100);

    // Invalidate and present again
    r.invalidate();
    r.present()?;
    // Should be a full redraw (100 cells for 10x10)
    assert_eq!(r.stats().last_frame_cells, 100);
    Ok(())
}

// --- cleanup() ---

// --- Buffer access through Renderer ---

#[test]
fn test_renderer_buffer_is_writable() -> ConstructionTestResult {
    let mut r = test_renderer(10, 10);
    r.buffer()
        .set(5, 5, Cell::new('X', crate::style::Style::NONE));
    let cell_content = r.buffer().get(5, 5).ok_or("missing (5, 5)")?.content;
    assert_eq!(cell_content.as_char(), Some('X'));
    let neighbor_content = r.buffer().get(4, 5).ok_or("missing (4, 5)")?.content;
    assert!(neighbor_content.is_empty());
    assert_ne!(cell_content, neighbor_content);
    Ok(())
}

#[test]
fn test_renderer_buffer_with_pool() {
    let mut r = test_renderer(10, 10);
    let (buf, pool) = r.buffer_with_pool();
    let id = pool.alloc("👨‍👩‍👧");
    assert!(pool.get(id).is_some());
    assert_eq!(buf.size(), (10, 10));
}

#[test]
fn test_renderer_front_buffer_readable() {
    let r = test_renderer(10, 10);
    let front = r.front_buffer();
    // Front buffer should exist and be accessible
    assert!(front.get(0, 0).is_some());
    assert_eq!(front.size(), (10, 10));
}

// --- set_background() ---

#[test]
fn test_set_background_affects_clear() -> ConstructionTestResult {
    let mut r = test_renderer(10, 10);
    r.clear();
    let before_bg = r.buffer().get(0, 0).ok_or("missing (0, 0) before")?.bg;
    assert_eq!(before_bg, Rgba::BLACK);

    r.set_background(Rgba::RED);
    r.clear();
    let origin_bg = r.buffer().get(0, 0).ok_or("missing (0, 0) after")?.bg;
    let corner_bg = r.buffer().get(9, 9).ok_or("missing (9, 9) after")?.bg;
    assert_eq!(origin_bg, Rgba::RED);
    assert_eq!(corner_bg, Rgba::RED);
    assert_ne!(before_bg, origin_bg);
    Ok(())
}

#[test]
fn test_set_background_multiple_colors() -> ConstructionTestResult {
    let mut r = test_renderer(10, 10);
    for color in [Rgba::RED, Rgba::GREEN, Rgba::BLUE, Rgba::WHITE] {
        r.set_background(color);
        r.clear();
        let cell = r.buffer().get(0, 0).ok_or("missing (0, 0)")?;
        assert_eq!(cell.bg, color);
    }
    Ok(())
}

// --- set_debug_overlay() ---

#[test]
fn test_set_debug_overlay_toggle() {
    let mut r = test_renderer(80, 24);
    assert!(!r.is_debug_overlay_enabled());
    r.set_debug_overlay(true);
    assert!(r.is_debug_overlay_enabled());
    r.set_debug_overlay(false);
    assert!(!r.is_debug_overlay_enabled());
    r.set_debug_overlay(true);
    assert!(r.is_debug_overlay_enabled());
    // Should not panic
}

#[test]
fn test_debug_overlay_position_draws_box() -> ConstructionTestResult {
    let mut r = test_renderer(40, 20);
    r.set_debug_overlay(true);
    r.set_debug_overlay_position(2, 3);
    r.draw_debug_overlay();

    let corner = r.buffer().get(2, 3).ok_or("missing corner (2, 3)")?;
    assert_eq!(corner.content.as_char(), Some('╭'));
    let top_edge = r.buffer().get(3, 3).ok_or("missing top edge (3, 3)")?;
    assert_eq!(top_edge.content.as_char(), Some('─'));
    let left_edge = r.buffer().get(2, 4).ok_or("missing left edge (2, 4)")?;
    assert_eq!(left_edge.content.as_char(), Some('│'));
    let outside = r.buffer().get(1, 3).ok_or("missing outside (1, 3)")?;
    assert!(outside.content.is_empty());
    Ok(())
}

// --- Capabilities access ---

#[test]
fn test_renderer_capabilities_mut_writable() {
    let mut r = test_renderer(80, 24);
    r.capabilities_mut().hyperlinks = true;
    r.capabilities_mut().color = ColorSupport::TrueColor;
    assert!(r.capabilities().hyperlinks);
    assert_eq!(r.capabilities().color, ColorSupport::TrueColor);

    r.capabilities_mut().hyperlinks = false;
    r.capabilities_mut().color = ColorSupport::Basic;
    assert!(!r.capabilities().hyperlinks);
    assert_eq!(r.capabilities().color, ColorSupport::Basic);
}

#[test]
fn filter_input_with_responses_preserves_keys_and_reports_terminal_replies() {
    let mut renderer = test_renderer(80, 24);
    let mut responses = Vec::new();
    let passthrough = renderer
        .filter_input_with_responses(b"x\x1b]4;5;#123456\x1b\\\x1b]11;#ffffff\x07y", |response| {
            responses.push(response.clone())
        });

    assert_eq!(passthrough, b"xy");
    assert!(matches!(
        responses.as_slice(),
        [
            TerminalResponse::PaletteColor { index: 5, .. },
            TerminalResponse::Color { index: 11, .. }
        ]
    ));
    assert_eq!(renderer.color_scheme(), ColorScheme::Light);
}

// --- color scheme notices ---

#[test]
fn filter_input_with_responses_reports_dark_scheme_notice() {
    let mut renderer = test_renderer(80, 24);
    let mut responses = Vec::new();
    let passthrough = renderer.filter_input_with_responses(b"\x1b[?997;1n", |response| {
        responses.push(response.clone());
    });

    assert_eq!(
        passthrough, b"",
        "the notice must not reach the application"
    );
    assert!(matches!(
        responses.as_slice(),
        [TerminalResponse::ColorSchemeChange { dark: true }]
    ));
    assert_eq!(renderer.color_scheme(), ColorScheme::Dark);
    assert_eq!(
        renderer.capabilities().color_scheme,
        ColorScheme::Dark,
        "capabilities().color_scheme must agree with color_scheme()"
    );
}

#[test]
fn filter_input_with_responses_reports_light_scheme_notice() {
    let mut renderer = test_renderer(80, 24);
    let mut responses = Vec::new();
    let passthrough = renderer.filter_input_with_responses(b"\x1b[?997;2n", |response| {
        responses.push(response.clone());
    });

    assert_eq!(
        passthrough, b"",
        "the notice must not reach the application"
    );
    assert!(matches!(
        responses.as_slice(),
        [TerminalResponse::ColorSchemeChange { dark: false }]
    ));
    assert_eq!(renderer.color_scheme(), ColorScheme::Light);
    assert_eq!(
        renderer.capabilities().color_scheme,
        ColorScheme::Light,
        "capabilities().color_scheme must agree with color_scheme()"
    );
}

#[test]
fn filter_input_with_responses_honors_an_unsolicited_scheme_notice() {
    // The terminal may volunteer a `CSI ? 997` notice on its own schedule,
    // without the application ever calling `request_theme_mode`, once mode
    // 2031 is on (upstream PR #1213: replies are honored however late they
    // arrive; there is deliberately no gate that would drop one). The key
    // bytes surrounding it must still pass through untouched.
    let mut renderer = test_renderer(80, 24);
    assert!(
        renderer.terminal.enable_color_scheme_updates().is_ok(),
        "subscribing to mode 2031 must not fail against an in-memory writer"
    );

    let mut responses = Vec::new();
    let passthrough = renderer.filter_input_with_responses(b"a\x1b[?997;1nb", |response| {
        responses.push(response.clone())
    });

    assert_eq!(passthrough, b"ab", "surrounding keys must survive");
    assert!(matches!(
        responses.as_slice(),
        [TerminalResponse::ColorSchemeChange { dark: true }]
    ));
    assert_eq!(renderer.color_scheme(), ColorScheme::Dark);
}

#[test]
fn filter_input_with_responses_leaves_scheme_unknown_without_a_reply() {
    // Subscribing to mode 2031 does not, by itself, prove the terminal
    // implements it: `Capabilities::color_scheme_updates` is set only from
    // a reply, never from having sent the subscription (a terminal that
    // ignores the mode never answers). Ordinary key bytes must not be
    // mistaken for a reply either.
    let mut renderer = test_renderer(80, 24);
    assert!(
        renderer.terminal.enable_color_scheme_updates().is_ok(),
        "subscribing to mode 2031 must not fail against an in-memory writer"
    );
    assert!(renderer.terminal.color_scheme_updates_enabled());
    assert!(!renderer.capabilities().color_scheme_updates);

    let mut responses = Vec::new();
    let passthrough =
        renderer.filter_input_with_responses(b"hello", |response| responses.push(response.clone()));

    assert_eq!(
        passthrough, b"hello",
        "plain keys must not be invented into replies"
    );
    assert!(responses.is_empty(), "expected empty, got {responses:?}");
    assert_eq!(renderer.color_scheme(), ColorScheme::Unknown);
    assert_eq!(renderer.capabilities().color_scheme, ColorScheme::Unknown);
}

#[test]
fn filter_input_with_responses_infers_dark_scheme_from_osc_11() {
    // Terminals that do not implement mode 2031 still answer OSC 11, so
    // the inferred scheme takes the same mirrored path into
    // `Capabilities::color_scheme` as an explicit `CSI ? 997` notice.
    let mut renderer = test_renderer(80, 24);
    let mut responses = Vec::new();
    let passthrough = renderer.filter_input_with_responses(b"\x1b]11;#000000\x07", |response| {
        responses.push(response.clone());
    });

    assert_eq!(
        passthrough, b"",
        "the report must not reach the application"
    );
    assert!(matches!(
        responses.as_slice(),
        [TerminalResponse::Color { index: 11, .. }]
    ));
    assert_eq!(renderer.color_scheme(), ColorScheme::Dark);
    assert_eq!(
        renderer.capabilities().color_scheme,
        ColorScheme::Dark,
        "capabilities().color_scheme must agree with color_scheme() for the OSC 11 path too"
    );
}

// --- Pool access ---

#[test]
fn test_renderer_link_pool_usable() {
    let mut r = test_renderer(80, 24);
    let id = r.link_pool().alloc("https://example.com");
    assert_eq!(r.link_pool().get(id), Some("https://example.com"));
}

#[test]
fn test_renderer_grapheme_pool_usable() {
    let mut r = test_renderer(80, 24);
    let id = r.grapheme_pool().alloc("test_grapheme");
    assert_eq!(r.grapheme_pool().get(id), Some("test_grapheme"));
}

// --- unmanaged resize ---

#[test]
fn unmanaged_renderer_resize_writes_no_pixel_query_and_updates_profile() -> OpenTuiResult<()> {
    use crate::renderer::Renderer;

    const CHILD: &str = "GENESIS_UNMANAGED_RESIZE_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let test_name = format!(
            "{}::unmanaged_renderer_resize_writes_no_pixel_query_and_updates_profile",
            module_path!()
                .split_once("::")
                .map_or(module_path!(), |(_, path)| path)
        );
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", test_name.as_str(), "--nocapture"])
            .env(CHILD, "1")
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success(),
            "isolated unmanaged resize test failed: {stdout}"
        );
        assert!(
            !output.stdout.windows(5).any(|w| w == b"\x1b[14t"),
            "unmanaged Renderer::resize must not write CSI 14 t to stdout: {stdout:?}"
        );
        assert!(stdout.contains("test result: ok. 1 passed;"), "{stdout}");
    } else {
        let mut renderer = Renderer::new_unmanaged(80, 24)?;
        renderer.resize(100, 30)?;
        assert_eq!(renderer.size(), (100, 30));
        assert_eq!(
            renderer.terminal.profile().text_columns.as_value(),
            Some(&100)
        );
        assert_eq!(renderer.terminal.profile().text_rows.as_value(), Some(&30));
    }
    Ok(())
}
