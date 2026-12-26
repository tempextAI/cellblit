//! Behavioral parity tests for Cycle 7:
//! - GH #47 (upstream PRs #1856, #1735, #1902): bounded captured stdout in split-footer mode,
//!   `write()` backpressure + drain callback, exact `[N lines dropped]` row, byte/split-UTF-8
//!   decoding, and SGR/OSC escape stripping.
//! - GH #51 (upstream PRs #1890, #1896): 8 MiB single-frame output limit, deferred Kitty image
//!   uploads across frames, placement-size retry + Blocks fallback, and deduplicated
//!   `frame:dropped` event for oversized cells and split-footer commits.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::cell::CellContent;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, ExternalOutputMode, ScrollbackCommit,
};

mod kitty_and_budget;
mod regressions;
mod stdout_capture;

pub(crate) type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
pub(crate) struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())))
    }

    pub(crate) fn take_bytes(&self) -> Vec<u8> {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *guard)
    }

    fn take_string(&self) -> String {
        String::from_utf8_lossy(&self.take_bytes()).into_owned()
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn split_footer_capturing(
    width: u32,
    height: u32,
    footer_height: u32,
) -> (CliRenderer, SharedWriter) {
    let sink = SharedWriter::new();
    let config = CliRendererConfig {
        width,
        height,
        external_output_mode: ExternalOutputMode::CaptureStdout,
        use_kitty_keyboard: None,
        use_mouse: false,
        ..CliRendererConfig::default()
    };
    let mut renderer = CliRenderer::with_terminal_split_footer_and_writer(
        config,
        footer_height,
        Box::new(sink.clone()),
    )
    .expect("split-footer renderer");
    // Seed startup cursor report so frame 1 presents without waiting 120ms.
    let _ = renderer.filter_input(b"\x1b[1;1R");
    (renderer, sink)
}

pub(crate) fn commit_text(commit: &ScrollbackCommit) -> String {
    let widths = commit.row_widths();
    let mut lines = Vec::with_capacity(widths.len());
    for (y, &w) in widths.iter().enumerate() {
        let mut line = String::new();
        for x in 0..w {
            if let Some(cell) = commit.snapshot.get(x, y as u32)
                && let CellContent::Char(ch) = cell.content
            {
                line.push(ch);
            }
        }
        lines.push(line);
    }
    lines.join("\n")
}

pub(crate) fn parse_dropped_marker(line: &str) -> Option<u64> {
    let inner = line.strip_prefix('[')?.strip_suffix(" lines dropped]")?;
    inner.parse::<u64>().ok()
}

// ---------------------------------------------------------------------------
// GH #47: Bounded captured stdout, backpressure, drain, byte/UTF-8, escapes
// ---------------------------------------------------------------------------
