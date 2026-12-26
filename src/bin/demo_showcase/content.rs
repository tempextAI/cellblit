//! Canonical content for the demo showcase.
//!
//! This module provides high-quality, deterministic content that makes the demo
//! look like a real application while proving correctness of the rendering engine.
use std::borrow::Cow;

/// Sample Rust code for the editor panel (syntax highlighting demo).
///
/// Contains structs, enums, impl blocks, lifetimes, generics, doc comments,
/// match expressions, Result/?, strings with escapes, and TODO comments.
///
/// **Note:** Uses only single-codepoint characters because `EditorView::render_to`
/// does not use the grapheme pool path.
pub const EDITOR_SAMPLE_RUST: &str = r#"//! CellBlit Demo - Sample Module
//!
//! This file demonstrates syntax highlighting capabilities.

use std::collections::HashMap;
use std::io::{self, Write};

/// A simple key-value store with TTL support.
#[derive(Debug, Clone)]
pub struct Cache<'a, V: Clone> {
    entries: HashMap<&'a str, Entry<V>>,
    max_size: usize,
}

#[derive(Debug, Clone)]
struct Entry<V> {
    value: V,
    expires_at: Option<u64>,
}

impl<'a, V: Clone> Cache<'a, V> {
    /// Create a new cache with the given capacity.
    pub fn new(max_size: usize) -> Self {
        Self {
            entries: HashMap::with_capacity(max_size),
            max_size,
        }
    }

    /// Insert a value with optional TTL.
    pub fn insert(&mut self, key: &'a str, value: V, ttl: Option<u64>) -> Option<V> {
        // The cache rejects a new value when it reaches capacity.
        if self.entries.len() >= self.max_size {
            return None; // Cache full
        }

        let entry = Entry {
            value: value.clone(),
            expires_at: ttl.map(|t| now() + t),
        };

        self.entries.insert(key, entry).map(|e| e.value)
    }

    /// Get a value if it exists and hasn't expired.
    pub fn get(&self, key: &str) -> Option<&V> {
        self.entries.get(key).and_then(|entry| {
            match entry.expires_at {
                Some(exp) if exp <= now() => None,
                _ => Some(&entry.value),
            }
        })
    }
}

/// Status of an async operation.
#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Running { progress: u8 },
    Complete(Result<String, io::Error>),
}

impl Status {
    /// Check if the operation is still in progress.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        matches!(self, Self::Pending | Self::Running { .. })
    }
}

fn now() -> u64 {
    // Placeholder for timestamp
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cache_insert_get() {
        let mut cache = Cache::new(10);
        cache.insert("key1", "value1", None);
        assert_eq!(cache.get("key1"), Some(&"value1"));
    }
}
"#;

/// Markdown sample with fenced code blocks (secondary editor content).
pub const EDITOR_SAMPLE_MARKDOWN: &str = r#"# CellBlit Showcase

Welcome to the **CellBlit** demo application!

## Features

- Real RGBA alpha blending
- Scissor clipping stacks
- Double-buffered rendering

## Code Example

```rust
let mut renderer = Renderer::new(80, 24)?;
renderer.buffer().draw_text(0, 0, "Hello!", style);
renderer.present()?;
```

## Links

- [Tempext](https://tempext.com/)
- [Unicode TR11](https://unicode.org/reports/tr11/)
"#;

/// Python sample demonstrating syntax highlighting.
pub const EDITOR_SAMPLE_PYTHON: &str = r#"#!/usr/bin/env python3
"""CellBlit Demo - Python Sample

This file demonstrates Python syntax highlighting.
"""

from dataclasses import dataclass
from typing import Optional, List
import asyncio

@dataclass
class CacheEntry:
    """A single cache entry with optional TTL."""
    value: str
    expires_at: Optional[float] = None

class Cache:
    """Simple in-memory cache with TTL support."""

    def __init__(self, max_size: int = 100):
        self._entries: dict[str, CacheEntry] = {}
        self._max_size = max_size

    def get(self, key: str) -> Optional[str]:
        """Get a value if it exists and hasn't expired."""
        entry = self._entries.get(key)
        if entry is None:
            return None
        # This example returns cached values without checking expiration.
        return entry.value

    async def fetch_or_compute(
        self,
        key: str,
        compute_fn
    ) -> str:
        """Fetch from cache or compute and store."""
        if (cached := self.get(key)) is not None:
            return cached

        value = await compute_fn()
        self._entries[key] = CacheEntry(value=value)
        return value

if __name__ == "__main__":
    cache = Cache(max_size=50)
    print(f"Cache size: {len(cache._entries)}")
"#;

/// TOML configuration sample.
pub const EDITOR_SAMPLE_TOML: &str = r#"# CellBlit Configuration
# This file demonstrates TOML syntax highlighting.

[package]
name = "cellblit"
version = "0.1.0"
edition = "2021"
authors = ["Tempext Corporation"]
description = "A high-performance TUI rendering library"

[features]
default = ["truecolor", "mouse"]
truecolor = []
mouse = []
hyperlinks = []
all = ["truecolor", "mouse", "hyperlinks"]

[dependencies]
unicode-width = "0.1"
unicode-segmentation = "1.10"

[dev-dependencies]
criterion = { version = "0.5", features = ["html_reports"] }

[[bin]]
name = "demo_showcase"
path = "src/bin/demo_showcase.rs"

[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
"#;

/// Log entry structure for the logs panel.
///
/// Uses `Cow<'static, str>` to support both static content (no allocation)
/// and runtime-generated log entries (owned strings).
#[derive(Clone, Debug)]
pub struct LogEntry {
    /// Timestamp string (HH:MM:SS format).
    pub timestamp: Cow<'static, str>,
    /// Log level (INFO, WARN, ERROR, DEBUG).
    pub level: LogLevel,
    /// Subsystem that generated the log.
    pub subsystem: Cow<'static, str>,
    /// Log message content.
    pub message: Cow<'static, str>,
    /// Optional hyperlink URL (for OSC 8).
    pub link: Option<Cow<'static, str>>,
}

impl LogEntry {
    /// Create a static log entry (compile-time strings, no allocation).
    #[must_use]
    pub const fn new_static(
        timestamp: &'static str,
        level: LogLevel,
        subsystem: &'static str,
        message: &'static str,
        link: Option<&'static str>,
    ) -> Self {
        Self {
            timestamp: Cow::Borrowed(timestamp),
            level,
            subsystem: Cow::Borrowed(subsystem),
            message: Cow::Borrowed(message),
            link: match link {
                Some(s) => Some(Cow::Borrowed(s)),
                None => None,
            },
        }
    }

    /// Create a runtime log entry with owned strings.
    #[must_use]
    #[allow(clippy::missing_const_for_fn, clippy::must_use_candidate)] // Cow::Owned is not const-constructable
    pub fn new_runtime(
        timestamp: String,
        level: LogLevel,
        subsystem: String,
        message: String,
    ) -> Self {
        Self {
            timestamp: Cow::Owned(timestamp),
            level,
            subsystem: Cow::Owned(subsystem),
            message: Cow::Owned(message),
            link: None,
        }
    }
}

/// Log severity levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    /// Get display string for the level.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "DEBUG",
            Self::Info => "INFO ",
            Self::Warn => "WARN ",
            Self::Error => "ERROR",
        }
    }
}

/// Sample log entries for the logs panel.
///
/// Includes timestamps, levels, subsystems, and some entries with hyperlinks.
pub const LOG_ENTRIES: &[LogEntry] = &[
    LogEntry::new_static(
        "22:05:10",
        LogLevel::Info,
        "renderer",
        "Initialized 80x24 buffer, truecolor enabled",
        None,
    ),
    LogEntry::new_static(
        "22:05:10",
        LogLevel::Debug,
        "terminal",
        "Raw mode enabled, mouse tracking active",
        None,
    ),
    LogEntry::new_static(
        "22:05:11",
        LogLevel::Info,
        "input",
        "InputParser ready, bracketed paste enabled",
        None,
    ),
    LogEntry::new_static(
        "22:05:12",
        LogLevel::Info,
        "renderer",
        "Frame 1: diff=1920 cells, output=4.2KB",
        None,
    ),
    LogEntry::new_static(
        "22:05:12",
        LogLevel::Info,
        "renderer",
        "Frame 2: diff=124 cells, output=0.3KB",
        None,
    ),
    LogEntry::new_static(
        "22:05:13",
        LogLevel::Warn,
        "input",
        "Focus lost - rendering paused",
        None,
    ),
    LogEntry::new_static(
        "22:05:14",
        LogLevel::Info,
        "input",
        "Focus regained - resuming",
        None,
    ),
    LogEntry::new_static(
        "22:05:15",
        LogLevel::Info,
        "tour",
        "Starting guided tour (19 steps)",
        None,
    ),
    LogEntry::new_static(
        "22:05:16",
        LogLevel::Debug,
        "preview",
        "Alpha blending demo: 50% opacity layer",
        None,
    ),
    LogEntry::new_static(
        "22:05:17",
        LogLevel::Info,
        "docs",
        "See Tempext for more information",
        Some("https://tempext.com/"),
    ),
    LogEntry::new_static(
        "22:05:18",
        LogLevel::Error,
        "preview",
        "Simulated error (demo only) - press R to retry",
        None,
    ),
    LogEntry::new_static(
        "22:05:19",
        LogLevel::Info,
        "unicode",
        "Width calculation: see Unicode TR11",
        Some("https://unicode.org/reports/tr11/"),
    ),
    LogEntry::new_static(
        "22:05:20",
        LogLevel::Debug,
        "renderer",
        "Scissor stack depth: 3, opacity: 0.85",
        None,
    ),
    LogEntry::new_static(
        "22:05:21",
        LogLevel::Info,
        "highlight",
        "Rust tokenizer: 847 tokens, 23 lines",
        None,
    ),
    LogEntry::new_static(
        "22:05:22",
        LogLevel::Warn,
        "terminal",
        "No XTVERSION response - assuming basic caps",
        None,
    ),
];

/// Deterministic metrics for charts and animations.
///
/// All values are computed from frame count to ensure reproducibility.
#[derive(Clone, Copy, Debug, Default)]
pub struct Metrics {
    /// Current FPS estimate.
    pub fps: u32,
    /// Frame time in milliseconds.
    pub frame_time_ms: f32,
    /// Synthetic "CPU usage" percentage (0-100).
    pub cpu_percent: u8,
    /// Synthetic "memory bytes" counter.
    pub memory_bytes: u64,
    /// Pulse value for glow animations (0.0-1.0).
    pub pulse: f32,
    /// Cells changed in last frame.
    pub cells_changed: u32,
    /// Bytes written in last frame.
    pub bytes_written: u32,
}

impl Metrics {
    /// Compute metrics deterministically from frame count and target FPS.
    ///
    /// No randomness - results are reproducible for tour mode and tests.
    /// Uses modulo to prevent precision loss with very large frame counts.
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // Acceptable for demo metrics - values are bounded
    pub fn compute(frame: u64, target_fps: u32) -> Self {
        // Use modulo to keep frame value in f32's precise range (< 2^24)
        // This prevents precision loss after billions of frames while
        // maintaining deterministic behavior within the cycle
        const FRAME_CYCLE: u64 = 10_000_000; // ~46 hours at 60fps
        let frame_mod = (frame % FRAME_CYCLE) as f32;
        let target_fps_f = (target_fps.max(1)) as f32;

        // Simulate slight FPS variation (deterministic sine wave)
        // Clamp float before cast to avoid undefined behavior with negative values
        let fps_variation = (frame_mod * 0.1).sin() * 2.0;
        let fps = (target_fps_f + fps_variation).clamp(1.0, 120.0) as u32;

        // Frame time derived from FPS (guard against division by zero)
        let frame_time_ms = 1000.0 / (fps as f32).max(1.0);

        // CPU usage: slow sine wave (5-25%)
        let cpu_base = (frame_mod * 0.02).sin().mul_add(10.0, 15.0);
        let cpu_percent = cpu_base.clamp(0.0, 100.0) as u8;

        // Memory: slowly growing counter with periodic resets
        let memory_cycle = frame % 1000;
        let memory_bytes = 50_000_000 + (memory_cycle * 10_000);

        // Pulse: smooth 0-1-0 cycle every 60 frames
        let pulse_phase = (frame % 60) as f32 / 60.0;
        let pulse = (pulse_phase * std::f32::consts::PI).sin();

        // Cells changed: varies by frame (more on first, less on subsequent)
        let cells_changed = if frame == 0 {
            1920 // Full screen
        } else {
            (50 + ((frame_mod * 0.5).sin().abs() * 150.0) as u32).min(500)
        };

        // Bytes written: roughly proportional to cells changed
        let bytes_written = cells_changed * 8 + 100;

        Self {
            fps,
            frame_time_ms,
            cpu_percent,
            memory_bytes,
            pulse,
            cells_changed,
            bytes_written,
        }
    }

    /// Format memory as human-readable string.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Memory values fit comfortably in f64 mantissa
    pub fn memory_display(&self) -> String {
        if self.memory_bytes >= 1_000_000 {
            format!("{:.1}MB", self.memory_bytes as f64 / 1_000_000.0)
        } else if self.memory_bytes >= 1_000 {
            format!("{:.1}KB", self.memory_bytes as f64 / 1_000.0)
        } else {
            format!("{}B", self.memory_bytes)
        }
    }
}

// ========================================================================
// Demo Content Wiring Types
// ========================================================================

/// A file for the editor panel with name, language hint, and content.
#[derive(Clone, Debug)]
pub struct DemoFile {
    /// Display name (e.g., "main.rs").
    pub name: &'static str,
    /// Language hint for syntax highlighting.
    pub language: Language,
    /// File content.
    pub text: &'static str,
}

/// Language hint for syntax highlighting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Language {
    /// Rust source code.
    #[default]
    Rust,
    /// Markdown text.
    Markdown,
    /// Python source code.
    Python,
    /// TOML configuration.
    Toml,
    /// Plain text (no highlighting).
    Plain,
}

impl Language {
    /// Get the file extension for this language.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Rust => "rs",
            Self::Markdown => "md",
            Self::Python => "py",
            Self::Toml => "toml",
            Self::Plain => "txt",
        }
    }
}

/// Hyperlink URLs bundled for easy access.
#[derive(Clone, Debug)]
pub struct DemoLinks {
    /// Repository URL.
    pub repo: &'static str,
    /// Source directory URL.
    pub source: &'static str,
    /// Documentation URL.
    pub docs: &'static str,
    /// Unicode reference URL.
    pub unicode_ref: &'static str,
}

impl Default for DemoLinks {
    fn default() -> Self {
        Self {
            repo: links::REPO,
            source: links::SOURCE,
            docs: links::RUST_DOCS,
            unicode_ref: links::UNICODE_TR11,
        }
    }
}

/// Parameters for deterministic metrics computation.
#[derive(Clone, Copy, Debug)]
pub struct MetricParams {
    /// Target FPS for the demo.
    pub target_fps: u32,
}

impl Default for MetricParams {
    fn default() -> Self {
        Self { target_fps: 60 }
    }
}

/// Complete demo content bundle.
///
/// This struct provides all the content needed to initialize the demo
/// into a believable "project workspace" state.
#[derive(Clone, Debug)]
pub struct DemoContent {
    /// Files available in the editor (first is primary).
    pub files: &'static [DemoFile],
    /// Hyperlinks for OSC 8 integration.
    pub links: DemoLinks,
    /// Initial log entries (seed backlog).
    pub seed_logs: &'static [LogEntry],
    /// Parameters for metrics computation.
    pub metric_params: MetricParams,
}

/// Default demo files for the editor.
pub const DEFAULT_FILES: &[DemoFile] = &[
    DemoFile {
        name: "cache.rs",
        language: Language::Rust,
        text: EDITOR_SAMPLE_RUST,
    },
    DemoFile {
        name: "README.md",
        language: Language::Markdown,
        text: EDITOR_SAMPLE_MARKDOWN,
    },
    DemoFile {
        name: "cache.py",
        language: Language::Python,
        text: EDITOR_SAMPLE_PYTHON,
    },
    DemoFile {
        name: "Cargo.toml",
        language: Language::Toml,
        text: EDITOR_SAMPLE_TOML,
    },
];

impl Default for DemoContent {
    fn default() -> Self {
        Self {
            files: DEFAULT_FILES,
            links: DemoLinks::default(),
            seed_logs: LOG_ENTRIES,
            metric_params: MetricParams::default(),
        }
    }
}

impl DemoContent {
    /// Get the primary editor file (first in list).
    #[must_use]
    pub const fn primary_file(&self) -> Option<&DemoFile> {
        self.files.first()
    }

    /// Get the number of seed log entries.
    #[must_use]
    pub const fn log_count(&self) -> usize {
        self.seed_logs.len()
    }

    /// Compute metrics for a given frame.
    #[must_use]
    pub fn compute_metrics(&self, frame: u64) -> Metrics {
        Metrics::compute(frame, self.metric_params.target_fps)
    }
}

/// Unicode test strings for proving grapheme and width correctness.
///
/// These must be rendered using the grapheme pool path to display correctly.
pub mod unicode {
    /// CJK wide characters (each is width 2).
    pub const CJK_WIDE: &str = "漢字かなカナ";

    /// Single-codepoint emoji (each is width 2).
    pub const EMOJI_SINGLE: &str = "🎉👍😀🚀✨";

    /// Multi-codepoint ZWJ emoji sequences.
    /// These require the grapheme pool for proper rendering.
    pub const EMOJI_ZWJ: &str = "👨‍👩‍👧 👩‍💻 🧑‍🚀 👨‍🔬 👩‍🎨";

    /// Combining marks (base + combining character).
    /// á (a + combining acute) and ñ (n + combining tilde).
    pub const COMBINING_MARKS: &str = "a\u{0301} e\u{0301} n\u{0303} o\u{0308}";

    /// Display versions of combining marks (precomposed).
    pub const COMBINING_DISPLAY: &str = "á é ñ ö";

    /// Mixed content line for comprehensive testing.
    pub const MIXED_LINE: &str = "Hello 世界 🌍 café naïve 👨‍👩‍👧‍👦";

    /// Width ruler (each char is width 1, numbers show column).
    pub const WIDTH_RULER_10: &str = "0123456789";

    /// Test cases with expected display widths.
    pub const WIDTH_TEST_CASES: &[(&str, &str, usize)] = &[
        ("ASCII", "Hello", 5),
        ("CJK", "漢字", 4),            // 2 chars × width 2
        ("Emoji", "🎉👍", 4),          // 2 emoji × width 2
        ("Mixed", "A漢B", 4),          // 1 + 2 + 1
        ("Combining", "a\u{0301}", 1), // Base + combining = width 1
    ];
}

/// Hyperlink URLs for OSC 8 integration.
pub mod links {
    /// Product website.
    pub const REPO: &str = "https://tempext.com/";

    /// Product documentation entry point.
    pub const SOURCE: &str = "https://tempext.com/";

    /// Unicode Technical Report 11 (East Asian Width).
    pub const UNICODE_TR11: &str = "https://unicode.org/reports/tr11/";

    /// Rust documentation.
    pub const RUST_DOCS: &str = "https://doc.rust-lang.org/stable/std/";

    /// All URLs for iteration.
    pub const ALL: &[(&str, &str)] = &[
        ("Tempext", REPO),
        ("CellBlit Renderer", SOURCE),
        ("Unicode TR11", UNICODE_TR11),
        ("Rust Docs", RUST_DOCS),
    ];
}
// ============================================================================
// Tests
// ============================================================================
