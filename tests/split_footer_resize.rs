//! End-to-end behavioral tests for split-footer narrowing resize
//! and short-terminal scrollback/regrow handling.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::renderer::{Renderer, RendererOptions};
use cellblit::style::Style;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
struct SharedWriter {
    bytes: Arc<Mutex<Vec<u8>>>,
    flushes: Arc<Mutex<usize>>,
}

impl SharedWriter {
    fn snapshot(&self) -> Vec<u8> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn take(&self) -> Vec<u8> {
        let mut guard = self
            .bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    }

    fn flush_count(&self) -> usize {
        *self
            .flushes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        *self
            .flushes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        Ok(())
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn append_line(renderer: &mut Renderer, width: u32, text: &str) -> io::Result<()> {
    let mut row = OptimizedBuffer::new(width, 1);
    row.draw_text(0, 0, text, Style::NONE);
    let cols = u32::try_from(text.chars().count())
        .unwrap_or(width)
        .min(width);
    renderer.append_above_footer(row, vec![cols], true, true)
}

fn draw_bordered_footer(renderer: &mut Renderer, label: &str) {
    let (w, h) = renderer.size();
    let border = "─".repeat(w as usize);
    renderer.buffer().draw_text(0, 0, &border, Style::NONE);
    if h > 1 {
        renderer.buffer().draw_text(1, 1, label, Style::NONE);
    }
}

fn split_options(query_capabilities: bool) -> RendererOptions {
    RendererOptions {
        use_alt_screen: false,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities,
    }
}

#[test]
fn split_footer_narrowing_shortening_erases_row_zero_safely_and_coalesces_drag_resizes()
-> TestResult {
    let writer = SharedWriter::default();
    let mut renderer = Renderer::new_split_footer_with_writer(
        80,
        24,
        10,
        split_options(true),
        Box::new(writer.clone()),
    )?;
    // Seed startup cursor at bottom row (1-based row 24) so footer pins at row 14.
    let _ = renderer.filter_input(b"\x1b[24;1R");
    draw_bordered_footer(&mut renderer, "FOOTER-80x24");
    renderer.present()?;
    assert_eq!(renderer.footer_top(), Some(14));
    let _ = writer.take();

    // Drag D1 (80x24 -> 60x20 -> 60x24 while tmux delays TIOCSWINSZ):
    // Step 1 narrows and shortens; renderer sends CSI 18 t and holds the row-0 erase.
    renderer.resize(60, 20)?;
    let query_bytes = writer.take();
    assert!(
        contains_bytes(&query_bytes, b"\x1b[18t"),
        "narrowing+shortening resize must query live grid size with CSI 18 t, got {:?}",
        String::from_utf8_lossy(&query_bytes)
    );
    draw_bordered_footer(&mut renderer, "FOOTER-60x20-TRANSIENT");
    renderer.present()?;
    assert_eq!(writer.take(), b"");

    // Terminal answers CSI 18 t with 60x24 (proving PTY 60x20 is stale!):
    // renderer must keep holding the stale 60x20 frame instead of erasing rows 0..3.
    let passthrough = renderer.filter_input(b"\x1b[8;24;60t");
    assert_eq!(
        passthrough, b"",
        "CSI 8;24;60t size reply must be consumed and never leak to app input"
    );
    draw_bordered_footer(&mut renderer, "FOOTER-60x20-STALE");
    renderer.present()?;
    assert_eq!(
        writer.take(),
        b"",
        "mismatched live size (60x24 vs PTY 60x20) must hold stale 60x20 frame"
    );

    // Delayed TIOCSWINSZ(60, 24) arrives: recalculates from last drawn 80x24 -> 60x24
    // (clear_from = 4, NOT 0, so history rows 0..3 pulled back by tmux stay intact).
    renderer.resize(60, 24)?;
    draw_bordered_footer(&mut renderer, "FOOTER-60x24-D1");
    renderer.present()?;
    let d1_bytes = writer.take();
    assert!(
        contains_bytes(&d1_bytes, b"\x1b[5;1H\x1b[J"),
        "D1 coalesced to 60x24 must erase from row 4 (1-based row 5), got {:?}",
        String::from_utf8_lossy(&d1_bytes)
    );
    assert!(
        !contains_bytes(&d1_bytes, b"\x1b[1;1H\x1b[2K")
            && !contains_bytes(&d1_bytes, b"\x1b[1;1H\x1b[J"),
        "D1 coalesced to 60x24 must not erase rows 0..3: {:?}",
        String::from_utf8_lossy(&d1_bytes)
    );

    // Return cleanly to 80x24 as the drawn baseline for D3.
    renderer.resize(80, 24)?;
    draw_bordered_footer(&mut renderer, "FOOTER-80x24-BASE2");
    renderer.present()?;
    let _ = writer.take();

    // Drag D3 (80x24 -> 60x20 -> 80x20 while tmux delays TIOCSWINSZ):
    // CSI 18 t answers 80x20 (mismatch -> hold); then TIOCSWINSZ(80, 20) arrives ->
    // width equals drawn width 80 so NO narrowing erase occurs (clear_from = 10).
    renderer.resize(60, 20)?;
    let _ = writer.take();
    let _ = renderer.filter_input(b"\x1b[8;20;80t");
    draw_bordered_footer(&mut renderer, "FOOTER-60x20-D3-HELD");
    renderer.present()?;
    assert_eq!(writer.take(), b"");

    renderer.resize(80, 20)?;
    draw_bordered_footer(&mut renderer, "FOOTER-80x20-D3");
    renderer.present()?;
    let d3_bytes = writer.take();
    assert!(
        contains_bytes(&d3_bytes, b"\x1b[11;1H\x1b[J"),
        "D3 returning to width 80 must erase only from footer top row 10 (1-based row 11), got {:?}",
        String::from_utf8_lossy(&d3_bytes)
    );
    assert!(
        !contains_bytes(&d3_bytes, b"\x1b[5;1H\x1b[J")
            && !contains_bytes(&d3_bytes, b"\x1b[1;1H\x1b[2K"),
        "D3 returning to drawn width 80 must not emit a narrowing erase: {:?}",
        String::from_utf8_lossy(&d3_bytes)
    );

    // Reset to 80x24 and test a confirmed single narrowing+shortening resize (80x24 -> 60x20).
    renderer.resize(80, 24)?;
    draw_bordered_footer(&mut renderer, "FOOTER-80x24-BASE3");
    renderer.present()?;
    let _ = writer.take();

    renderer.resize(60, 20)?;
    let _ = writer.take();
    // Terminal confirms live grid IS 60x20 -> next present immediately erases row 0 with EL 2 + row 1 ED.
    let _ = renderer.filter_input(b"\x1b[8;20;60t");
    draw_bordered_footer(&mut renderer, "FOOTER-60x20-SETTLED");
    renderer.present()?;
    let settled = writer.take();
    assert!(
        contains_bytes(&settled, b"\x1b[1;1H\x1b[2K\x1b[2;1H\x1b[J"),
        "confirmed 80x24->60x20 must erase row 0 with EL 2 and rows 1.. with ED, got {:?}",
        String::from_utf8_lossy(&settled)
    );
    assert!(
        !contains_bytes(&settled, b"\x1b[1;1H\x1b[J"),
        "confirmed 80x24->60x20 must never emit ED from row 0 (triggers tmux scroll-on-clear): {:?}",
        String::from_utf8_lossy(&settled)
    );
    assert!(
        contains_bytes(&settled, b"FOOTER-60x20-SETTLED"),
        "settled frame must paint the new 60x20 footer"
    );

    // Negative control: non-narrowing taller resize (60x20 -> 60x30) emits immediately without waiting.
    renderer.resize(60, 30)?;
    draw_bordered_footer(&mut renderer, "FOOTER-60x30-IMMEDIATE");
    renderer.present()?;
    let tall = writer.take();
    assert!(
        contains_bytes(&tall, b"\x1b[21;1H\x1b[J")
            && contains_bytes(&tall, b"FOOTER-60x30-IMMEDIATE"),
        "non-narrowing resize must emit immediately without settle hold: {:?}",
        String::from_utf8_lossy(&tall)
    );
    Ok(())
}

#[test]
fn split_footer_above_bottom_narrowing_relocation_uses_row_zero_el2() -> TestResult {
    let writer = SharedWriter::default();
    let mut renderer = Renderer::new_split_footer_with_writer(
        80,
        24,
        10,
        split_options(true),
        Box::new(writer.clone()),
    )?;
    // Place footer above the bottom: startup cursor at row 3 (1-based row 4) -> footer top = 4.
    let _ = renderer.filter_input(b"\x1b[4;1R");
    draw_bordered_footer(&mut renderer, "ABOVE-80x24");
    renderer.present()?;
    assert_eq!(renderer.footer_top(), Some(4));
    let _ = writer.take();

    // Narrow and shorten to 60x20: terminal asks for CPR, rewrapped footer fills rows 0..19
    // with cursor parked on row 18 (1-based row 19).
    renderer.resize(60, 20)?;
    let _ = renderer.filter_input(b"\x1b[19;1R");
    draw_bordered_footer(&mut renderer, "ABOVE-60x20");
    renderer.present()?;
    let relocated = writer.take();
    assert!(
        contains_bytes(&relocated, b"\x1b[1;1H\x1b[2K\x1b[2;1H\x1b[J"),
        "above-bottom narrowing relocation to row 0 must use EL 2 + row-1 ED, got {:?}",
        String::from_utf8_lossy(&relocated)
    );
    assert!(
        !contains_bytes(&relocated, b"\x1b[1;1H\x1b[J"),
        "above-bottom narrowing relocation must not emit ED from row 0: {:?}",
        String::from_utf8_lossy(&relocated)
    );

    // Negative control: non-narrowing resize above bottom (60x20 -> 60x24 with cursor at row 19)
    // does not erase row 0.
    renderer.resize(60, 24)?;
    let _ = renderer.filter_input(b"\x1b[20;1R");
    draw_bordered_footer(&mut renderer, "ABOVE-60x24");
    renderer.present()?;
    let non_narrow = writer.take();
    assert!(
        !contains_bytes(&non_narrow, b"\x1b[1;1H\x1b[2K")
            && !contains_bytes(&non_narrow, b"\x1b[1;1H\x1b[J"),
        "non-narrowing relocation must not erase row 0: {:?}",
        String::from_utf8_lossy(&non_narrow)
    );
    Ok(())
}

#[test]
fn split_footer_short_terminal_commits_rows_returns_to_bottom_and_flushes_set_cursor() -> TestResult
{
    let writer = SharedWriter::default();
    let mut renderer = Renderer::new_split_footer_with_writer(
        60,
        8,
        10,
        split_options(false),
        Box::new(writer.clone()),
    )?;
    draw_bordered_footer(&mut renderer, "SHORT-FOOTER-60x8");
    renderer.present()?;
    assert_eq!(renderer.footer_top(), Some(0));

    // Commit 5 rows while terminal (8 rows) is shorter than requested footer (10 rows).
    for i in 1..=5 {
        append_line(&mut renderer, 60, &format!("SHORT_COMMIT_{i:02}"))?;
    }
    draw_bordered_footer(&mut renderer, "SHORT-FOOTER-60x8");
    renderer.present()?;

    // Verify both the borrowed top-anchored scroll region on the wire (which pushes rows into
    // terminal scrollback on tmux/Ghostty/xterm) and that the footer stays intact in vt100.
    let short_bytes = writer.snapshot();
    assert!(
        contains_bytes(&short_bytes, b"\x1b[1;2r") && contains_bytes(&short_bytes, b"\x1bD\x1b[r"),
        "short-screen commits must borrow a top-anchored 2-row scroll region and scroll out with IND: {:?}",
        String::from_utf8_lossy(&short_bytes)
    );
    for i in 1..=5 {
        let token = format!("SHORT_COMMIT_{i:02}");
        assert!(
            contains_bytes(&short_bytes, token.as_bytes()),
            "wire output on 60x8 must emit committed row {token:?}"
        );
    }
    // Negative control: an uncommitted sentinel must NOT appear in wire output.
    assert!(
        !contains_bytes(&short_bytes, b"SHORT_COMMIT_99"),
        "negative control: uncommitted sentinel must not be present"
    );
    let mut parser = vt100::Parser::new(
        std::num::NonZeroU16::new(8).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(60).unwrap_or(std::num::NonZeroU16::MIN),
        200,
    );
    parser.process(&short_bytes);
    let visible = parser.screen().contents();
    assert!(
        visible.contains("SHORT-FOOTER-60x8"),
        "footer must remain visible on 60x8 screen, got:\n{visible}"
    );
    assert!(
        !visible.contains("SHORT_COMMIT_05"),
        "committed rows must not remain painted over the 60x8 footer, got:\n{visible}"
    );

    // Grow terminal to 60x24: clamped top==0 footer must return to bottom (top == 14).
    renderer.resize(60, 24)?;
    assert_eq!(
        renderer.footer_top(),
        Some(14),
        "footer clamped at row 0 on 60x8 must return to row 14 when grown to 60x24"
    );
    append_line(&mut renderer, 60, "AFTER_REGROW_ROW")?;
    draw_bordered_footer(&mut renderer, "GROWN-FOOTER-60x24");
    renderer.present()?;

    // Calling set_cursor in split-footer mode must flush immediately so a buffered CUP
    // can never wait in LineWriter and corrupt a subsequent resize's CSI 6 n report.
    let flushes_before = writer.flush_count();
    renderer.set_cursor(2, 1, true)?;
    let flushes_after = writer.flush_count();
    assert!(
        flushes_after > flushes_before,
        "Renderer::set_cursor in split-footer mode must flush stdout immediately (before={flushes_before}, after={flushes_after})"
    );

    // Cleanup on a short screen erases every row with EL 2 without ED from row 0.
    renderer.resize(60, 8)?;
    draw_bordered_footer(&mut renderer, "SHORT-EXIT-60x8");
    renderer.present()?;
    let _ = writer.take();
    renderer.cleanup()?;
    let exit_bytes = writer.take();
    assert!(
        !contains_bytes(&exit_bytes, b"\x1b[1;1H\x1b[J"),
        "short-screen exit must use per-row EL 2, not ED from row 0: {:?}",
        String::from_utf8_lossy(&exit_bytes)
    );
    assert!(
        contains_bytes(&exit_bytes, b"\x1b[1;1H\x1b[2K")
            && contains_bytes(&exit_bytes, b"\x1b[8;1H\x1b[2K"),
        "short-screen exit must erase every footer row 1..=8: {:?}",
        String::from_utf8_lossy(&exit_bytes)
    );
    Ok(())
}
