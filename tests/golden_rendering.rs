//! Golden file tests for rendering output.
//!
//! These tests verify that rendering produces expected ANSI output by comparing
//! against golden files. Run with `GOLDEN_UPDATE=1` or `BLESS=1` to update files.
//!
//! # Test Categories
//!
//! 1. **Basic Rendering** (5 cases): Empty buffers, single chars, boxes
//! 2. **Color Rendering** (5 cases): `TrueColor`, 256-color, 16-color, attributes
//! 3. **Complex Rendering** (5 cases): Alpha blending, scissor clipping
//! 4. **Unicode** (5 cases): Emoji, ZWJ, combining marks, mixed width
//! 5. **Demo Showcase** (5 cases): Tour screens, overlays, panels

mod common;

use common::golden::{GoldenMetadata, GoldenResult, compare_golden, current_date};
use cellblit as opentui;
use opentui::OptimizedBuffer;
use opentui::ansi::AnsiWriter;
use opentui::buffer::{BoxStyle, ClipRect};
use opentui::cell::Cell;
use opentui::color::Rgba;
use opentui::grapheme_pool::GraphemePool;
use opentui::link::LinkPool;
use opentui::style::Style;

// Color constants that aren't in the standard library
const CYAN: Rgba = Rgba::rgb(0.0, 1.0, 1.0);
const MAGENTA: Rgba = Rgba::rgb(1.0, 0.0, 1.0);
const YELLOW: Rgba = Rgba::rgb(1.0, 1.0, 0.0);

/// Render a buffer to ANSI bytes.
fn render_buffer_to_ansi(buffer: &OptimizedBuffer, pool: &GraphemePool) -> Vec<u8> {
    let link_pool = LinkPool::new();
    render_buffer_to_ansi_with_links(buffer, pool, &link_pool)
}

fn render_buffer_to_ansi_with_links(
    buffer: &OptimizedBuffer,
    pool: &GraphemePool,
    link_pool: &LinkPool,
) -> Vec<u8> {
    let mut output = Vec::with_capacity(8192);
    let mut writer = AnsiWriter::new(&mut output);

    let (width, height) = buffer.size();
    for y in 0..height {
        writer.move_cursor(y, 0);
        for x in 0..width {
            if let Some(cell) = buffer.get(x, y)
                && !cell.is_continuation()
            {
                let url = cell.attributes.link_id().and_then(|id| link_pool.get(id));
                writer.write_cell_with_pool_and_link(cell, pool, url);
            }
        }
    }

    writer.reset();
    let _ = writer.flush();

    output
}

/// Create metadata for a test.
fn test_metadata(name: &str, width: u32, height: u32) -> GoldenMetadata {
    GoldenMetadata {
        name: name.to_string(),
        generated: current_date(),
        terminal: "xterm-256color".to_string(),
        size: (width, height),
        extra: vec![],
    }
}

/// Assert a golden file match.
fn assert_golden(name: &str, output: &[u8], width: u32, height: u32) {
    let metadata = test_metadata(name, width, height);
    match compare_golden(name, output, &metadata) {
        GoldenResult::Match => {}
        GoldenResult::Updated { path } => {
            eprintln!("Updated golden file: {}", path.display());
        }
        GoldenResult::NotFound { path } => {
            eprintln!("Created new golden file: {}", path.display());
        }
        GoldenResult::Mismatch { diff_summary, .. } => {
            unreachable!("Golden file mismatch for '{name}':\n{diff_summary}");
        }
    }
}

// ============================================================================
// Basic Rendering (5 cases)
// ============================================================================

#[path = "golden_rendering/core.rs"]
mod core;
#[path = "golden_rendering/showcase.rs"]
mod showcase;
