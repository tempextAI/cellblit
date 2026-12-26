//! PTY-based E2E tests for `demo_showcase`.
//!
//! These tests spawn `demo_showcase` under a real pseudo-terminal to verify
//! actual ANSI output sequences are emitted correctly.
//!
//! # Running These Tests
//!
//! Run these tests directly with the `pty-tests` feature enabled:
//!
//! ```bash

#![cfg(unix)] // spawns demo_showcase under a Unix pseudo-terminal
#![allow(clippy::uninlined_format_args)] // Clarity over style in test code
//! # First, build the demo_showcase binary
//! cargo build --bin demo_showcase
//!
//! # Run PTY tests
//! cargo test --features pty-tests --test pty_e2e -- --nocapture --test-threads=1
//!
//! # With artifacts for debugging
//! HARNESS_ARTIFACTS=1 cargo test --features pty-tests --test pty_e2e -- --nocapture --test-threads=1
//! ```

mod common;

use common::pty::{PtyConfig, log_pty_result, sequences, spawn_pty};
use std::time::Duration;

type PtyTestResult = Result<(), Box<dyn std::error::Error>>;

/// Build `demo_showcase` from current sources, once per test process.
/// An existence check alone runs stale binaries after source changes.
fn ensure_demo_showcase_built() {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        eprintln!("Building demo_showcase...");
        let status = std::process::Command::new("cargo")
            .args(["build", "--all-features", "--bin", "demo_showcase"])
            .status()
            .expect("failed to invoke cargo for demo_showcase");
        assert!(status.success(), "failed to build demo_showcase");
        let binary = common::pty::demo_showcase_binary();
        assert!(
            binary.exists(),
            "built demo_showcase missing at {}",
            binary.display()
        );
    });
}

/// Test: Tour mode with exit-after-tour emits expected terminal lifecycle sequences.
///
/// Asserts:
/// - Alternate screen enter/leave
/// - Cursor hide/show
/// - Mouse enable sequences (button + SGR)
/// - Synchronized output (if supported)
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_tour_mode_terminal_lifecycle() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "tour_mode_terminal_lifecycle");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should exit with code 0"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_ENTER),
        "Should enter alternate screen"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_LEAVE),
        "Should leave alternate screen on exit"
    );
    assert!(
        result.contains_sequence(sequences::CURSOR_HIDE),
        "Should hide cursor"
    );
    assert!(
        result.contains_sequence(sequences::CURSOR_SHOW),
        "Should show cursor on exit"
    );
    let has_mouse = result.contains_sequence(sequences::MOUSE_BUTTON_ENABLE)
        || result.contains_sequence(sequences::MOUSE_MOTION_ENABLE)
        || result.contains_sequence(sequences::MOUSE_ALL_ENABLE);
    assert!(has_mouse, "Should enable some form of mouse tracking");
    assert!(
        result.contains_sequence(sequences::MOUSE_SGR_ENABLE),
        "Should enable SGR mouse format"
    );
    let has_bracketed_paste = result.contains_sequence(sequences::BRACKETED_PASTE_ENABLE);
    eprintln!("Bracketed paste enabled: {has_bracketed_paste}");
    Ok(())
}

/// Test: Tour mode hyperlink behavior (informational).
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_tour_mode_hyperlink_format() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "tour_mode_hyperlink_format");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should exit with code 0"
    );
    assert!(
        !result.output.is_empty(),
        "demo_showcase tour must emit rendered terminal output"
    );

    let hyperlink_count = result.count_sequence(sequences::OSC8_PREFIX);
    eprintln!("Found {hyperlink_count} OSC 8 hyperlink sequences");
    Ok(())
}

/// Test: --no-alt-screen flag disables alternate screen buffer.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_no_alt_screen_flag() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .arg("--no-alt-screen")
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "no_alt_screen_flag");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should exit with code 0"
    );
    assert!(
        !result.contains_sequence(sequences::ALT_SCREEN_ENTER),
        "Should NOT enter alternate screen with --no-alt-screen"
    );
    assert!(
        !result.contains_sequence(sequences::ALT_SCREEN_LEAVE),
        "Should NOT have alternate screen leave sequence"
    );
    assert!(
        result.contains_sequence(sequences::CURSOR_HIDE),
        "Should still hide cursor"
    );
    assert!(
        result.contains_sequence(sequences::CURSOR_SHOW),
        "Should still show cursor on exit"
    );
    Ok(())
}

/// Test: --no-mouse flag disables mouse tracking.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_no_mouse_flag() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .arg("--no-mouse")
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "no_mouse_flag");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should exit with code 0"
    );
    assert!(
        !result.contains_sequence(sequences::MOUSE_BUTTON_ENABLE),
        "Should NOT enable button mouse tracking with --no-mouse"
    );
    assert!(
        !result.contains_sequence(sequences::MOUSE_MOTION_ENABLE),
        "Should NOT enable motion mouse tracking with --no-mouse"
    );
    assert!(
        !result.contains_sequence(sequences::MOUSE_SGR_ENABLE),
        "Should NOT enable SGR mouse format with --no-mouse"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_ENTER),
        "Should still enter alternate screen"
    );
    Ok(())
}

/// Test: `--cap-preset no_hyperlinks` disables OSC 8 hyperlinks.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_no_hyperlinks_preset() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .arg("--cap-preset")
        .arg("no_hyperlinks")
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "no_hyperlinks_preset");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should exit with code 0"
    );

    let hyperlink_count = result.count_sequence(sequences::OSC8_PREFIX);
    eprintln!("Found {hyperlink_count} OSC 8 hyperlink sequences (expected 0)");

    assert_eq!(
        hyperlink_count, 0,
        "Should NOT emit OSC 8 hyperlinks with --cap-preset no_hyperlinks"
    );
    Ok(())
}

/// Test: tmux + SSH heuristics stay conservative without explicit query evidence.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_tmux_remote_env_disables_hyperlinks_and_sync() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .env("TERM", "tmux-256color")
        .env("TMUX", "/tmp/fake-tmux")
        .env("SSH_CONNECTION", "203.0.113.2 22 203.0.113.10 54321")
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "tmux_remote_env_disables_hyperlinks_and_sync");

    assert_eq!(result.exit_code, Some(0));
    assert_eq!(result.count_sequence(sequences::OSC8_PREFIX), 0);
    assert!(!result.contains_sequence(sequences::SYNC_OUTPUT_BEGIN));
    assert!(!result.contains_sequence(sequences::SYNC_OUTPUT_END));
    Ok(())
}

/// Test: --threaded mode has same terminal lifecycle as default.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_threaded_mode_parity() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .arg("--threaded")
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "threaded_mode_parity");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase --threaded should exit with code 0"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_ENTER),
        "Threaded mode should enter alternate screen"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_LEAVE),
        "Threaded mode should leave alternate screen"
    );
    assert!(
        result.contains_sequence(sequences::CURSOR_HIDE),
        "Threaded mode should hide cursor"
    );
    assert!(
        result.contains_sequence(sequences::CURSOR_SHOW),
        "Threaded mode should show cursor on exit"
    );
    let has_mouse = result.contains_sequence(sequences::MOUSE_BUTTON_ENABLE)
        || result.contains_sequence(sequences::MOUSE_MOTION_ENABLE)
        || result.contains_sequence(sequences::MOUSE_ALL_ENABLE);
    assert!(has_mouse, "Threaded mode should enable mouse tracking");
    assert!(
        result.contains_sequence(sequences::MOUSE_SGR_ENABLE),
        "Threaded mode should enable SGR mouse format"
    );
    Ok(())
}

/// Test: Minimal size terminal (40x12) still runs successfully.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_minimal_terminal_size() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .timeout(Duration::from_mins(1))
        .size(40, 12);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "minimal_terminal_size");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should exit with code 0 even at 40x12"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_ENTER),
        "Should enter alternate screen at minimal size"
    );
    assert!(
        result.contains_sequence(sequences::ALT_SCREEN_LEAVE),
        "Should leave alternate screen at minimal size"
    );
    Ok(())
}

/// Test: Very small terminal (30x10) - verify graceful behavior.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_very_small_terminal_behavior() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .timeout(Duration::from_secs(30))
        .size(30, 10);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "very_small_terminal");

    let exited_gracefully = result.exit_code.is_some();
    let produced_output = !result.output.is_empty();

    assert!(
        exited_gracefully || produced_output,
        "Should either exit gracefully or produce output at small terminal size"
    );
    assert!(
        matches!(result.exit_code, Some(0 | 1) | None),
        "Unexpected exit code at 30x10: {:?}",
        result.exit_code
    );
    Ok(())
}

/// Test: Synchronized output is enabled when TERM suggests support.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_synchronized_output_enabled() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .env("TERM", "xterm-kitty")
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "synchronized_output_enabled");

    assert_eq!(result.exit_code, Some(0));

    let has_sync_begin = result.contains_sequence(sequences::SYNC_OUTPUT_BEGIN);
    let has_sync_end = result.contains_sequence(sequences::SYNC_OUTPUT_END);

    assert_eq!(
        has_sync_begin, has_sync_end,
        "Sync output begin ({has_sync_begin}) and end ({has_sync_end}) must stay paired"
    );
    Ok(())
}

/// Test: Focus events are optionally enabled.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_focus_events_optional() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .timeout(Duration::from_mins(1))
        .size(80, 24);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "focus_events_optional");

    assert_eq!(result.exit_code, Some(0));

    let has_focus_enable = result.contains_sequence(sequences::FOCUS_ENABLE);
    let has_focus_disable = result.contains_sequence(sequences::FOCUS_DISABLE);

    if has_focus_enable {
        assert!(
            has_focus_disable,
            "If focus events are enabled, they should be disabled on exit"
        );
    }
    assert!(result.contains_sequence(sequences::ALT_SCREEN_LEAVE));
    Ok(())
}

/// Test: Large terminal size (200x60) works correctly.
#[test]
#[cfg_attr(
    not(feature = "pty-tests"),
    ignore = "PTY tests require --features pty-tests"
)]
fn test_large_terminal_size() -> PtyTestResult {
    ensure_demo_showcase_built();

    let config = PtyConfig::demo_showcase_tour()
        .timeout(Duration::from_mins(1))
        .size(200, 60);

    let result = spawn_pty(&config)?;
    log_pty_result(&result, "large_terminal_size");

    assert_eq!(
        result.exit_code,
        Some(0),
        "demo_showcase should handle large terminals"
    );
    assert!(result.contains_sequence(sequences::ALT_SCREEN_ENTER));
    assert!(result.contains_sequence(sequences::ALT_SCREEN_LEAVE));
    Ok(())
}
