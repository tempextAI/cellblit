//! E2E Unicode stress testing.
//!
//! This module provides comprehensive tests for Unicode handling edge cases,
//! including wide characters, emoji, combining characters, and stress tests.

#![allow(clippy::uninlined_format_args)] // Clarity over style in test code

mod common;

use common::harness::E2EHarness;
use cellblit as opentui;
use opentui::ansi::AnsiWriter;
use opentui::buffer::ClipRect;
use opentui::cell::CellContent;
use opentui::color::Rgba;
use opentui::grapheme_pool::GraphemePool;
use opentui::style::Style;
use opentui::unicode::{display_width, display_width_char, graphemes, reorder_for_display};
use opentui::{EditBuffer, EditorView, OptimizedBuffer};

// ============================================================================
// Test Helpers
// ============================================================================

/// Verify that rendered text matches expected cell layout.
fn verify_text_render(buffer: &OptimizedBuffer, x: u32, y: u32, text: &str, _style: Style) {
    let mut col = x;
    for grapheme in graphemes(text) {
        let width = u32::try_from(display_width(grapheme)).expect("width fits u32");
        if matches!(width, 0) {
            continue;
        }

        // Check the first cell of the grapheme
        let cell = buffer.get(col, y).expect("cell should exist");
        assert!(
            !cell.is_continuation(),
            "first cell of grapheme '{}' at ({},{}) should not be continuation",
            grapheme,
            col,
            y
        );

        // Check continuation cells for wide characters
        for i in 1..width {
            let cont_cell = buffer
                .get(col + i, y)
                .expect("continuation cell should exist");
            assert!(
                cont_cell.is_continuation(),
                "cell at ({},{}) should be continuation for wide grapheme '{}'",
                col + i,
                y,
                grapheme
            );
        }

        col += width;
    }
}

fn render_buffer_to_string(buffer: &OptimizedBuffer) -> String {
    let mut bytes = Vec::new();
    let mut writer = AnsiWriter::new(&mut bytes);
    let pool = GraphemePool::new();
    let (width, height) = buffer.size();

    for y in 0..height {
        writer.move_cursor(y, 0);
        for x in 0..width {
            if let Some(cell) = buffer.get(x, y)
                && !cell.is_continuation()
            {
                writer.write_cell_with_pool(cell, &pool);
            }
        }
    }

    writer.flush().expect("buffer render should succeed");
    String::from_utf8_lossy(&bytes).into_owned()
}

// ============================================================================
// Wide Characters (CJK)
// ============================================================================
#[path = "e2e_unicode/part1.rs"]
mod part1;
#[path = "e2e_unicode/part2.rs"]
mod part2;
