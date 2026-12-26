//! Cycle 13 behavioral parity tests:
//! - GH #79 (upstream PRs #2025, #2026, #2030, #2036, #2091):
//!   capture-named highlight layers, lazy theme resolution without re-tokenization,
//!   priority-0 app highlights beneath syntax colors, grapheme-cluster integrity
//!   across split captures, and bounded/reclaimable capture-group slots.
//! - GH #74 (upstream PR #2017):
//!   MIT + clean-room conformance suite (theme-mode OSC 11, diff parser,
//!   input `max_length`, and `CommonMark` structural whitespace / HR / block rules;
//!   strictly excludes CC-BY-SA-4.0 `CommonMark` spec files).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cellblit::color::Rgba;
use cellblit::highlight::{LineState, Token, TokenKind, Tokenizer};
#[cfg(feature = "markdown")]
use cellblit::{buffer::OptimizedBuffer, cell::CellContent};

mod conformance_and_regressions;
mod highlight_layers;

pub(crate) const CYAN: Rgba = Rgba::from_rgb_u8(0, 255, 255);
pub(crate) const MAGENTA: Rgba = Rgba::from_rgb_u8(255, 0, 255);
pub(crate) const YELLOW: Rgba = Rgba::from_rgb_u8(255, 255, 0);

#[cfg(feature = "markdown")]
pub(crate) fn row_string(buf: &OptimizedBuffer, y: u32, width: u32) -> String {
    (0..width)
        .map(|x| match buf.get(x, y).map(|c| c.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect()
}

/// Tokenizer that counts every `tokenize_line` call so tests can prove
/// zero re-tokenization on theme swaps and positive re-tokenization on edits.
pub(crate) struct CountingTokenizer {
    calls: Arc<AtomicUsize>,
}

impl CountingTokenizer {
    pub(crate) fn new(calls: Arc<AtomicUsize>) -> Self {
        Self { calls }
    }
}

impl Tokenizer for CountingTokenizer {
    fn name(&self) -> &'static str {
        "counting-rust"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["rs"]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut tokens = Vec::new();
        if let Some(pos) = line.find("fn") {
            tokens.push(Token {
                kind: TokenKind::Keyword,
                start: pos,
                end: pos + 2,
            });
        }
        if let Some(pos) = line.find("main") {
            tokens.push(Token {
                kind: TokenKind::Function,
                start: pos,
                end: pos + 4,
            });
        }
        if let Some(start) = line.find('"')
            && let Some(rel_end) = line[start + 1..].find('"')
        {
            tokens.push(Token {
                kind: TokenKind::String,
                start,
                end: start + 1 + rel_end + 1,
            });
        }
        (tokens, state)
    }
}
