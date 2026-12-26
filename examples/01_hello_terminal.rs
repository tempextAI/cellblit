//! Example 01: Basic Terminal Rendering
//!
//! This example demonstrates the fundamental `OpenTUI` rendering flow:
//! 1. Create a Renderer (alternate screen, cursor hidden)
//! 2. Draw to the back buffer
//! 3. Present the frame (diff-based output)
//! 4. Wait for a key to exit
//! 5. Drop restores terminal state automatically

use cellblit as opentui;
use opentui::buffer::Align;
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Renderer, Rgba, Style};
use std::io::{self, Read};

fn main() -> io::Result<()> {
    // Use real terminal size when available, fall back to 80x24.
    let (width, height) = terminal_size().unwrap_or((80, 24));

    // Create renderer (enters alternate screen, hides cursor, enables mouse).
    let mut renderer = Renderer::new(u32::from(width), u32::from(height))?;

    // Enable raw mode so we can read a single keypress without Enter.
    let _raw_guard = enable_raw_mode()?;

    // Tell a scripted driver that raw mode is live. Until it is, ISIG is still
    // set and a Ctrl+C from the driver is delivered as SIGINT, killing this
    // example instead of arriving as the byte 0x03 (see tests/baseline_pty.rs).
    // Printed only when the driver asks for it, so an ordinary run is
    // unchanged, and written to stderr with a CR so it cannot disturb the
    // frame this example paints on the alternate screen.
    if std::env::var_os("OPENTUI_SCRIPT_MARKERS").is_some() {
        eprint!("SCRIPT_READY hello_terminal\r\n");
    }

    let (width, height) = renderer.size();
    let center_y = height / 2;
    let title_y = center_y.saturating_sub(1);
    let subtitle_y = center_y.saturating_add(1);

    {
        let buffer = renderer.buffer();
        buffer.clear(Rgba::from_rgb_hex(0x1A1A2E));

        let title = "Welcome to OpenTUI!";
        if title_y < height {
            buffer.draw_text_aligned(
                0,
                title_y,
                width,
                title,
                Align::Center,
                Style::fg(Rgba::from_rgb_hex(0x00FF88)).with_bold(),
            );
        }

        let subtitle = "Press any key to exit...";
        if subtitle_y < height {
            buffer.draw_text_aligned(
                0,
                subtitle_y,
                width,
                subtitle,
                Align::Center,
                Style::fg(Rgba::from_rgb_hex(0x888888)),
            );
        }
    }

    // Present the frame (writes diff to terminal).
    renderer.present()?;

    // Raw mode runs VMIN=0/VTIME=1 (see terminal::raw), so read() is non-blocking
    // and returns 0 bytes on its ~100ms timeout. A single read can't wait for a key —
    // the demo would paint once and exit instantly. Loop until a real byte arrives.
    // Take terminal probe replies out of the wait: unfiltered, a reply ends it
    // before any key is pressed and its trailing bytes are typed into the shell
    // after teardown (upstream anomalyco/opentui #1034).
    let mut key = [0u8; 1];
    loop {
        let n = io::stdin().read(&mut key)?;
        // A zero-length read is the raw-mode timeout, so release the bytes the
        // filter is holding mid-sequence, or a lone ESC never ends the wait.
        let pressed = if n > 0 {
            renderer.filter_input(&key[..n])
        } else {
            renderer.take_pending_input()
        };
        if !pressed.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(16));
    }

    Ok(())
}
