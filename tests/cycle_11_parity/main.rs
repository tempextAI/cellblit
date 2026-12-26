//! Cycle 11 behavioral parity tests (upstream PRs #1803, #1838, #1851, #2177, #2178, #2180, #2185, #2190; GH #29, #33).

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;

mod regressions;
mod sync_and_clock;
mod theme_scroll_markdown;

pub(crate) const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
pub(crate) const SYNC_END: &[u8] = b"\x1b[?2026l";

#[derive(Clone, Default)]
pub(crate) struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    pub(crate) fn take(&self) -> Vec<u8> {
        std::mem::take(&mut *self.0.lock().expect("writer mutex"))
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("writer mutex").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

pub(crate) fn cell_char(buf: &OptimizedBuffer, x: u32, y: u32) -> char {
    match buf.get(x, y).map(|c| c.content) {
        Some(CellContent::Char(ch)) => ch,
        Some(CellContent::Empty) => ' ',
        Some(CellContent::Continuation) => '\0',
        Some(CellContent::Grapheme(_)) => '?',
        None => '!',
    }
}

// ---------------------------------------------------------------------------
// 1. Upstream #2190: Shared Arc<Theme> + no-op MarkdownRenderable::set_style
// ---------------------------------------------------------------------------
