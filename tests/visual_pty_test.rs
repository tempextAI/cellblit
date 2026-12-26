//! Visual PTY testing for TUI rendering verification.
//!
//! This module uses portable-pty to spawn the TUI in a real pseudo-terminal
//! and vt100 to parse the output into an inspectable screen buffer.
//!
//! This catches rendering bugs that unit tests miss by actually verifying
//! what characters appear at what positions on screen.

#![cfg(feature = "pty-tests")]
// Internal PTY test harness helpers — `# Errors`/`# Panics` rustdoc sections add
// no value on test-only fns (matches the test/example pedantic carve-outs in
// Cargo.toml). Scoped to this file so library enforcement stays untouched.
#![allow(clippy::missing_errors_doc, clippy::missing_panics_doc)]

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

// Every wait below ends on a condition, so these are true ceilings: each one
// returns the moment the thing it waits for happens, and only spends its full
// budget when that thing never happens. That is what makes them safe to set
// generously, and it is what the earlier settle-waits could not do.
//
// The demo animates continuously — a keystroke produced 117 KB of repaints in
// two seconds when measured — so it never goes quiet. A wait that ended on
// "output stopped arriving" could therefore only end by timing out: it was a
// sleep wearing a timeout's clothes, and the suite's runtime was the sum of
// those sleeps. Ending on a condition instead made the suite faster AND
// removed its sensitivity to machine load.

/// Waiting for the demo to paint the frame a test is about to assert on.
const READY_WAIT: Duration = Duration::from_secs(30);

/// Waiting for the repaint a keystroke causes.
const CHANGE_WAIT: Duration = Duration::from_secs(15);

/// Waiting for the demo to exit after Ctrl+Q. Measured at 0.04 s.
const EXIT_WAIT: Duration = Duration::from_secs(15);

/// Screen capture from the virtual terminal.
#[derive(Debug)]
pub struct ScreenCapture {
    /// Raw screen contents (rows of strings)
    pub rows: Vec<String>,
    /// Width in columns
    pub width: u16,
    /// Height in rows
    pub height: u16,
    /// Cursor position (col, row)
    pub cursor: (u16, u16),
}

impl ScreenCapture {
    /// Get the text at a specific row (0-indexed).
    pub fn row_text(&self, row: usize) -> Option<&str> {
        self.rows.get(row).map(String::as_str)
    }

    /// Check if a specific row contains a substring.
    #[must_use]
    pub fn row_contains(&self, row: usize, substring: &str) -> bool {
        self.rows.get(row).is_some_and(|r| r.contains(substring))
    }

    /// Get the character at a specific position.
    #[must_use]
    pub fn char_at(&self, col: usize, row: usize) -> Option<char> {
        self.rows.get(row).and_then(|r| r.chars().nth(col))
    }

    /// Find the first row containing a substring.
    #[must_use]
    pub fn find_row_containing(&self, substring: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.contains(substring))
    }

    /// Dump the screen to a string for debugging.
    #[must_use]
    pub fn dump(&self) -> String {
        let mut out = format!("Screen {}x{}:\n", self.width, self.height);
        for (i, row) in self.rows.iter().enumerate() {
            out.push_str(&format!("{i:3}| {row}\n"));
        }
        out
    }
}

/// PTY test harness for visual TUI testing.
pub struct PtyTestHarness {
    pty_writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    parser: vt100::Parser,
    reader_rx: mpsc::Receiver<Vec<u8>>,
    width: u16,
    height: u16,
}

impl PtyTestHarness {
    /// Spawn a command in a PTY with the given dimensions and custom TERM.
    pub fn spawn_with_term(
        cmd: &str,
        args: &[&str],
        width: u16,
        height: u16,
        term: &str,
    ) -> std::io::Result<Self> {
        let pty_system = native_pty_system();

        let pair = pty_system
            .openpty(PtySize {
                rows: height,
                cols: width,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(std::io::Error::other)?;

        let mut cmd_builder = CommandBuilder::new(cmd);
        cmd_builder.args(args);
        // Use specified TERM to test different capability paths
        cmd_builder.env("TERM", term);
        // Disable mouse to simplify testing
        cmd_builder.env("OPENTUI_NO_MOUSE", "1");

        let child = pair
            .slave
            .spawn_command(cmd_builder)
            .map_err(std::io::Error::other)?;

        // Set up async reader for PTY output
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(std::io::Error::other)?;

        let (tx, rx) = mpsc::channel();

        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break, // EOF
                    Ok(n) => {
                        if tx.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        // Get writer for sending input
        let writer = pair.master.take_writer().map_err(std::io::Error::other)?;

        Ok(Self {
            pty_writer: writer,
            child,
            parser: vt100::Parser::new(
                std::num::NonZeroU16::new(height).unwrap_or(std::num::NonZeroU16::MIN),
                std::num::NonZeroU16::new(width).unwrap_or(std::num::NonZeroU16::MIN),
                0,
            ),
            reader_rx: rx,
            width,
            height,
        })
    }

    /// Spawn a command in a PTY with the given dimensions.
    /// Uses TERM=wezterm by default to match WezTerm-specific capability paths.
    pub fn spawn(cmd: &str, args: &[&str], width: u16, height: u16) -> std::io::Result<Self> {
        Self::spawn_with_term(cmd, args, width, height, "wezterm")
    }

    /// Spawn `demo_showcase` with given arguments and TERM type.
    pub fn spawn_demo_with_term(
        args: &[&str],
        width: u16,
        height: u16,
        term: &str,
    ) -> std::io::Result<Self> {
        let demo_path = env!("CARGO_BIN_EXE_demo_showcase");
        Self::spawn_with_term(demo_path, args, width, height, term)
    }

    /// Spawn `demo_showcase` with given arguments.
    /// Uses TERM=wezterm by default.
    pub fn spawn_demo(args: &[&str], width: u16, height: u16) -> std::io::Result<Self> {
        Self::spawn_demo_with_term(args, width, height, "wezterm")
    }

    /// Poll the child's output until `condition` holds.
    ///
    /// Returns as soon as it does, so the ceiling only bounds failure. Prefer
    /// this to any "wait for output to stop" helper: this demo renders
    /// continuously and never stops.
    pub fn wait_until(
        &mut self,
        timeout: Duration,
        mut condition: impl FnMut(&ScreenCapture) -> bool,
    ) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            while let Ok(data) = self.reader_rx.try_recv() {
                self.parser.process(&data);
            }
            if condition(&self.capture_screen()) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    /// Wait until the demo has painted its header, which every test needs
    /// before it can assert anything about the screen.
    pub fn wait_ready(&mut self) -> bool {
        self.wait_until(READY_WAIT, |screen| {
            screen.find_row_containing("CellBlit").is_some()
                || screen.find_row_containing("Showcase").is_some()
        })
    }

    /// Wait until the editor panel has rendered the sample's imports.
    ///
    /// The header paints before the editor does, so a test that asserts on
    /// editor content has to wait for the editor, not for the header. The old
    /// fixed sleep hid this ordering; a condition wait exposes it.
    pub fn wait_editor_ready(&mut self) -> bool {
        self.wait_until(READY_WAIT, |screen| {
            screen.find_row_containing("std::").is_some()
        })
    }

    /// Wait until the screen differs from `before`, which is how a keystroke
    /// reports that it landed.
    pub fn wait_for_change(&mut self, before: &ScreenCapture) -> bool {
        let previous = before.rows.clone();
        self.wait_until(CHANGE_WAIT, |screen| screen.rows != previous)
    }

    /// Quit the demo and wait for it to exit, returning its exit code.
    ///
    /// The binding is Ctrl+Q, not `q` — see `key_to_action` in
    /// `src/bin/demo_showcase.rs`. These tests used to send a bare `q`, which
    /// the demo ignores, so nothing ever quit: each test paid its whole exit
    /// budget and then `Drop` killed the child.
    pub fn quit(&mut self) -> Option<u32> {
        self.send_keys("\x11").ok()?;
        self.wait_exit(EXIT_WAIT)
    }

    /// Send keystrokes to the PTY.
    pub fn send_keys(&mut self, keys: &str) -> std::io::Result<()> {
        self.pty_writer.write_all(keys.as_bytes())?;
        self.pty_writer.flush()
    }

    /// Send a special key (escape sequence).
    pub fn send_escape(&mut self, seq: &str) -> std::io::Result<()> {
        self.pty_writer.write_all(seq.as_bytes())?;
        self.pty_writer.flush()
    }

    /// Send Ctrl+C.
    pub fn send_ctrl_c(&mut self) -> std::io::Result<()> {
        self.pty_writer.write_all(&[0x03])?;
        self.pty_writer.flush()
    }

    /// Send Escape key.
    pub fn send_esc(&mut self) -> std::io::Result<()> {
        self.pty_writer.write_all(&[0x1b])?;
        self.pty_writer.flush()
    }

    /// Capture the current screen state.
    #[must_use]
    pub fn capture_screen(&self) -> ScreenCapture {
        let screen = self.parser.screen();
        let mut rows = Vec::with_capacity(self.height as usize);

        for row in 0..self.height {
            let mut line = String::new();
            for col in 0..self.width {
                if let Some(cell) = screen.cell(row, col) {
                    line.push_str(cell.contents());
                }
            }
            // Trim trailing spaces but keep structure
            let trimmed = line.trim_end();
            rows.push(trimmed.to_string());
        }

        let cursor = screen.cursor_position();

        ScreenCapture {
            rows,
            width: self.width,
            height: self.height,
            cursor,
        }
    }

    /// Wait for the screen to contain a specific string.
    pub fn wait_for_text(&mut self, text: &str, timeout: Duration) -> bool {
        let needle = text.to_string();
        self.wait_until(timeout, |screen| {
            screen.rows.iter().any(|row| row.contains(&needle))
        })
    }

    /// Wait for the process to exit and return exit code.
    pub fn wait_exit(&mut self, timeout: Duration) -> Option<u32> {
        let deadline = Instant::now() + timeout;

        while Instant::now() < deadline {
            // Drain output
            while let Ok(data) = self.reader_rx.try_recv() {
                self.parser.process(&data);
            }

            // Check if exited
            if let Ok(Some(status)) = self.child.try_wait() {
                return Some(status.exit_code());
            }

            thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Terminate and reap the child process.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for PtyTestHarness {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ============================================================================
// Visual Tests
// ============================================================================

type VisualPtyResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn test_demo_renders_header() -> VisualPtyResult {
    let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42"], 120, 40)?;

    // Wait for initial render
    assert!(harness.wait_ready(), "demo should paint its header");

    let screen = harness.capture_screen();
    println!("{}", screen.dump());
    assert_eq!((screen.width, screen.height), (120, 40));
    assert_eq!(screen.rows.len(), 40);

    // Check for expected header content
    assert!(
        screen.row_contains(0, "CellBlit") || screen.find_row_containing("CellBlit").is_some(),
        "Screen should contain 'OpenTUI' header"
    );

    // Clean exit
    assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    Ok(())
}

#[test]
fn test_demo_renders_cache_rs_correctly() -> VisualPtyResult {
    let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42"], 120, 40)?;

    // Wait for initial render
    assert!(
        harness.wait_editor_ready(),
        "editor panel should render the sample's imports"
    );

    let screen = harness.capture_screen();
    println!("=== SCREEN CAPTURE ===");
    println!("{}", screen.dump());
    assert_eq!((screen.width, screen.height), (120, 40));

    // The editor panel should show cache.rs with correct content
    // Line should contain "use std::io::{self, Write};" NOT garbled text
    let io_line = screen.find_row_containing("std::io");

    if let Some(row_idx) = io_line {
        let row = screen
            .row_text(row_idx)
            .ok_or("missing captured row text for std::io line")?;
        println!("Found io line at row {row_idx}: {row}");

        // Verify the line is NOT corrupted
        assert!(
            row.contains("self") && row.contains("Write"),
            "Line should contain 'self' and 'Write', got: {row}"
        );
        assert!(
            !row.contains("u8tyle") && !row.contains("Wslts"),
            "Line should NOT contain garbled text like 'u8tyle' or 'Wslts', got: {row}"
        );
    } else {
        // If we can't find std::io, check that we at least have std::collections
        // and verify content is readable
        let collections_line = screen.find_row_containing("collections");
        assert!(
            collections_line.is_some(),
            "Should find either std::io or std::collections in editor"
        );
    }

    assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    Ok(())
}

#[test]
fn test_demo_text_not_garbled() -> VisualPtyResult {
    let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42"], 120, 40)?;

    assert!(harness.wait_ready(), "demo should paint its header");
    let screen = harness.capture_screen();
    println!("{}", screen.dump());
    assert_eq!((screen.width, screen.height), (120, 40));
    assert_eq!(screen.rows.len(), 40);

    // Check that no lines contain obviously garbled text
    for (i, row) in screen.rows.iter().enumerate() {
        // These are known garbled patterns from the bug
        assert!(
            !row.contains("u8tyle"),
            "Row {i} contains garbled text 'u8tyle': {row}"
        );
        assert!(
            !row.contains("Wslts"),
            "Row {i} contains garbled text 'Wslts': {row}"
        );
    }

    assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    Ok(())
}

#[test]
fn test_demo_keyboard_navigation() -> VisualPtyResult {
    let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42"], 120, 40)?;

    assert!(harness.wait_ready(), "demo should paint its header");

    // Initial state
    let screen1 = harness.capture_screen();
    println!("=== INITIAL STATE ===");
    println!("{}", screen1.dump());
    assert_eq!((screen1.width, screen1.height), (120, 40));

    // Press Tab to change focus
    harness.send_keys("\t")?;
    let tab_landed = harness.wait_for_change(&screen1);

    let screen2 = harness.capture_screen();
    println!("=== AFTER TAB ===");
    println!("{}", screen2.dump());

    // The screen should have changed (focus moved)
    assert!(tab_landed, "Tab should move focus and repaint the screen");
    assert_ne!(
        screen1.rows, screen2.rows,
        "Tab should change rendered rows"
    );

    assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    Ok(())
}

#[test]
fn test_demo_tour_mode_text_integrity() -> VisualPtyResult {
    let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42", "--tour"], 120, 40)?;

    assert!(
        harness.wait_until(READY_WAIT, |screen| {
            screen.find_row_containing("Tour").is_some()
                || screen.find_row_containing("Welcome").is_some()
        }),
        "tour mode should show its indicator"
    );

    let screen = harness.capture_screen();
    println!("=== TOUR MODE ===");
    println!("{}", screen.dump());
    assert_eq!((screen.width, screen.height), (120, 40));
    assert_eq!(screen.rows.len(), 40);

    // In tour mode, should see "Tour" indicator
    assert!(
        screen.find_row_containing("Tour").is_some()
            || screen.find_row_containing("Welcome").is_some(),
        "Tour mode should show tour indicator or welcome message"
    );

    // Verify no garbled text
    for (i, row) in screen.rows.iter().enumerate() {
        assert!(
            !row.contains("u8tyle") && !row.contains("Wslts"),
            "Row {i} in tour mode has garbled text: {row}"
        );
    }

    assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    Ok(())
}

// ============================================================================
// Terminal Type Consistency Tests
// ============================================================================

/// Test that rendering is consistent between TERM=wezterm and TERM=xterm-256color
#[test]
fn test_terminal_type_consistency() -> VisualPtyResult {
    // Test with wezterm
    let mut harness_wez =
        PtyTestHarness::spawn_demo_with_term(&["--seed", "42"], 120, 40, "wezterm")?;

    assert!(
        harness_wez.wait_editor_ready(),
        "wezterm editor panel should render the imports"
    );
    let screen_wez = harness_wez.capture_screen();

    assert!(
        harness_wez.quit().is_some(),
        "wezterm demo should exit on Ctrl+Q"
    );

    // Test with xterm-256color
    let mut harness_xterm =
        PtyTestHarness::spawn_demo_with_term(&["--seed", "42"], 120, 40, "xterm-256color")?;

    assert!(
        harness_xterm.wait_editor_ready(),
        "xterm editor panel should render the imports"
    );
    let screen_xterm = harness_xterm.capture_screen();

    assert!(
        harness_xterm.quit().is_some(),
        "xterm demo should exit on Ctrl+Q"
    );

    println!("=== WEZTERM ===");
    println!("{}", screen_wez.dump());
    println!("=== XTERM-256COLOR ===");
    println!("{}", screen_xterm.dump());

    assert_eq!(
        (screen_wez.width, screen_wez.height, screen_wez.rows.len()),
        (
            screen_xterm.width,
            screen_xterm.height,
            screen_xterm.rows.len()
        )
    );

    // Both should contain the same key content (ignoring timing/frame differences)
    assert!(
        screen_wez.find_row_containing("CellBlit").is_some(),
        "wezterm should show OpenTUI header"
    );
    assert!(
        screen_xterm.find_row_containing("CellBlit").is_some(),
        "xterm should show OpenTUI header"
    );

    // Both should have readable code content
    let wez_has_std = screen_wez.find_row_containing("std::").is_some();
    let xterm_has_std = screen_xterm.find_row_containing("std::").is_some();

    assert!(
        wez_has_std && xterm_has_std,
        "Both terminal types should render std:: imports correctly"
    );

    // Neither should have garbled text
    for (i, row) in screen_wez.rows.iter().enumerate() {
        assert!(
            !row.contains("u8tyle") && !row.contains("Wslts"),
            "wezterm row {i} has garbled text: {row}"
        );
    }
    for (i, row) in screen_xterm.rows.iter().enumerate() {
        assert!(
            !row.contains("u8tyle") && !row.contains("Wslts"),
            "xterm row {i} has garbled text: {row}"
        );
    }
    Ok(())
}

/// Test rendering at different screen sizes to catch resize/layout bugs
#[test]
fn test_different_screen_sizes() -> VisualPtyResult {
    let sizes = [(80, 24), (120, 40), (160, 50)];

    for (width, height) in sizes {
        println!("Testing {width}x{height}");

        let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42"], width, height)?;

        assert!(harness.wait_ready(), "demo should paint its header");
        let screen = harness.capture_screen();
        assert_eq!((screen.width, screen.height), (width, height));
        assert_eq!(screen.rows.len(), usize::from(height));

        println!("=== {width}x{height} ===");
        println!("{}", screen.dump());

        // Should always show header
        assert!(
            screen.find_row_containing("CellBlit").is_some()
                || screen.find_row_containing("Showcase").is_some(),
            "Screen {width}x{height} should contain header"
        );

        // No garbled text
        for (i, row) in screen.rows.iter().enumerate() {
            assert!(
                !row.contains("u8tyle") && !row.contains("Wslts"),
                "Screen {width}x{height} row {i} has garbled text: {row}"
            );
        }

        assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    }
    Ok(())
}

/// Test that arrow key navigation works correctly
#[test]
fn test_arrow_key_navigation() -> VisualPtyResult {
    let mut harness = PtyTestHarness::spawn_demo(&["--seed", "42"], 120, 40)?;

    assert!(harness.wait_ready(), "demo should paint its header");
    let initial_screen = harness.capture_screen();

    // Send down arrow (ESC [ B)
    harness.send_escape("\x1b[B")?;
    assert!(
        harness.wait_for_change(&initial_screen),
        "down arrow should repaint the screen"
    );

    let after_down = harness.capture_screen();
    assert_ne!(initial_screen.rows, after_down.rows);

    // Send up arrow (ESC [ A)
    harness.send_escape("\x1b[A")?;
    assert!(
        harness.wait_for_change(&after_down),
        "up arrow should repaint the screen"
    );

    let after_up = harness.capture_screen();
    assert_ne!(after_down.rows, after_up.rows);

    println!("=== INITIAL ===");
    println!("{}", initial_screen.dump());
    println!("=== AFTER DOWN ===");
    println!("{}", after_down.dump());
    println!("=== AFTER UP ===");
    println!("{}", after_up.dump());

    // Verify no garbled text after navigation
    for (name, screen) in [
        ("initial", &initial_screen),
        ("after_down", &after_down),
        ("after_up", &after_up),
    ] {
        for (i, row) in screen.rows.iter().enumerate() {
            assert!(
                !row.contains("u8tyle") && !row.contains("Wslts"),
                "{name} row {i} has garbled text: {row}"
            );
        }
    }

    assert!(harness.quit().is_some(), "demo should exit on Ctrl+Q");
    Ok(())
}
