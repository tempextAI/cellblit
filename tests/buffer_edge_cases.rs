//! Edge case tests for buffer operations.
//!
//! Tests boundary conditions, drawing edge cases, scissor edge cases,
//! and opacity edge cases that may not be covered by other tests.

use cellblit as opentui;
use opentui::TextAttributes;
use opentui::buffer::{ClipRect, OptimizedBuffer};
use opentui::cell::Cell;
use opentui::color::Rgba;
use opentui::style::Style;

// ============================================================================
// Boundary Conditions
// ============================================================================

mod boundary_conditions {
    use super::*;

    #[test]
    fn zero_size_buffer_no_panic() {
        // Zero dimensions are clamped to 1 to prevent division-by-zero in iter_cells()

        // Zero-width buffer -> clamped to 1
        let buf = OptimizedBuffer::new(0, 10);
        assert_eq!(buf.size(), (1, 10));
        assert!(buf.get(0, 0).is_some()); // Has a valid cell now

        // Zero-height buffer -> clamped to 1
        let buf = OptimizedBuffer::new(10, 0);
        assert_eq!(buf.size(), (10, 1));
        assert!(buf.get(0, 0).is_some());

        // Completely zero buffer -> clamped to 1x1
        let buf = OptimizedBuffer::new(0, 0);
        assert_eq!(buf.size(), (1, 1));
        assert!(buf.get(0, 0).is_some());
    }

    #[test]
    fn single_cell_buffer() {
        let mut buf = OptimizedBuffer::new(1, 1);
        assert_eq!(buf.size(), (1, 1));

        // Can get the single cell
        assert!(buf.get(0, 0).is_some());

        // Out of bounds returns None
        assert!(buf.get(1, 0).is_none());
        assert!(buf.get(0, 1).is_none());
        assert!(buf.get(1, 1).is_none());

        // Can set the single cell
        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(0, 0, cell);
        assert_eq!(buf.get(0, 0).unwrap().content.as_char(), Some('X'));
    }

    #[test]
    fn very_wide_buffer() {
        let width = 10000u32;
        let buf = OptimizedBuffer::new(width, 1);
        assert_eq!(buf.size(), (width, 1));

        // Can access first and last cells
        assert!(buf.get(0, 0).is_some());
        assert!(buf.get(width - 1, 0).is_some());
        assert!(buf.get(width, 0).is_none());
    }

    #[test]
    fn very_tall_buffer() {
        let height = 10000u32;
        let buf = OptimizedBuffer::new(1, height);
        assert_eq!(buf.size(), (1, height));

        // Can access first and last cells
        assert!(buf.get(0, 0).is_some());
        assert!(buf.get(0, height - 1).is_some());
        assert!(buf.get(0, height).is_none());
    }

    #[test]
    fn large_buffer_allocation() {
        // Test a moderately large buffer (1000x1000 = 1M cells)
        let buf = OptimizedBuffer::new(1000, 1000);
        assert_eq!(buf.size(), (1000, 1000));

        // Verify byte_size is reasonable
        let byte_size = buf.byte_size();
        assert!(byte_size > 0);
        // Each cell should be at least a few bytes
        assert!(byte_size >= 1_000_000);
    }
}

// ============================================================================
// Drawing Edge Cases
// ============================================================================

mod drawing_edge_cases {
    use super::*;

    #[test]
    fn draw_at_exact_boundary() {
        let mut buf = OptimizedBuffer::new(10, 10);
        let cell = Cell::new('X', Style::fg(Rgba::RED));

        // Drawing at last valid position should work
        buf.set(9, 9, cell);
        assert_eq!(buf.get(9, 9).unwrap().content.as_char(), Some('X'));
    }

    type EdgeResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn draw_past_boundary_no_panic() -> EdgeResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        let cell = Cell::new('X', Style::fg(Rgba::RED));

        // Drawing outside bounds should be silently ignored
        buf.set(10, 0, cell);
        buf.set(0, 10, cell);
        buf.set(100, 100, cell);
        buf.set(u32::MAX, u32::MAX, cell);

        // Buffer should be unchanged
        assert!(buf.get(9, 9).ok_or("missing (9, 9)")?.content.is_empty());
        assert!(buf.get(0, 0).ok_or("missing (0, 0)")?.content.is_empty());
        assert!(buf.get(10, 0).is_none());
        Ok(())
    }

    #[test]
    fn fill_rect_past_boundary() -> EdgeResult {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Fill starting inside but extending past boundary
        buf.fill_rect(5, 5, 100, 100, Rgba::RED);

        // Cells inside should be filled, cells outside stay transparent
        assert!(approx_eq_rgba(
            buf.get(9, 9).ok_or("missing (9, 9)")?.bg,
            Rgba::RED
        ));
        assert!(buf.get(0, 0).ok_or("missing (0, 0)")?.bg.is_transparent());

        // Original cells should still accept subsequent fills
        buf.fill_rect(0, 0, 5, 5, Rgba::BLUE);
        assert!(approx_eq_rgba(
            buf.get(0, 0).ok_or("missing (0, 0)")?.bg,
            Rgba::BLUE
        ));
        assert!(approx_eq_rgba(
            buf.get(9, 9).ok_or("missing (9, 9)")?.bg,
            Rgba::RED
        ));
        Ok(())
    }

    #[test]
    fn fill_rect_zero_dimensions() -> EdgeResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Zero width or height should do nothing
        buf.fill_rect(0, 0, 0, 10, Rgba::RED);
        buf.fill_rect(0, 0, 10, 0, Rgba::RED);
        buf.fill_rect(0, 0, 0, 0, Rgba::RED);

        // Buffer should remain white across interior and edge
        assert!(approx_eq_rgba(
            buf.get(0, 0).ok_or("missing (0, 0)")?.bg,
            Rgba::WHITE
        ));
        assert!(approx_eq_rgba(
            buf.get(9, 9).ok_or("missing (9, 9)")?.bg,
            Rgba::WHITE
        ));
        Ok(())
    }

    #[test]
    fn fill_rect_completely_outside() -> EdgeResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Fill completely outside buffer
        buf.fill_rect(100, 100, 10, 10, Rgba::RED);

        // Buffer should remain unchanged
        assert!(approx_eq_rgba(
            buf.get(0, 0).ok_or("missing (0, 0)")?.bg,
            Rgba::WHITE
        ));
        assert!(approx_eq_rgba(
            buf.get(9, 9).ok_or("missing (9, 9)")?.bg,
            Rgba::WHITE
        ));
        Ok(())
    }

    #[test]
    fn draw_text_at_boundary() -> EdgeResult {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Draw text at last row
        buf.draw_text(0, 9, "Hello", Style::fg(Rgba::RED));

        // Text should be visible up to buffer edge
        assert_eq!(
            buf.get(0, 9).ok_or("missing (0, 9)")?.content.as_char(),
            Some('H')
        );
        assert_eq!(
            buf.get(4, 9).ok_or("missing (4, 9)")?.content.as_char(),
            Some('o')
        );

        // Draw text at last column - should clip
        buf.draw_text(9, 0, "Hello", Style::fg(Rgba::RED));
        // Only first char should be visible
        assert_eq!(
            buf.get(9, 0).ok_or("missing (9, 0)")?.content.as_char(),
            Some('H')
        );
        Ok(())
    }

    #[test]
    fn draw_text_completely_outside() -> EdgeResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Draw text completely outside buffer
        buf.draw_text(100, 100, "Hello", Style::fg(Rgba::RED));

        // Buffer should remain unchanged
        assert!(buf.get(0, 0).ok_or("missing (0, 0)")?.content.is_empty());
        assert!(buf.get(9, 9).ok_or("missing (9, 9)")?.content.is_empty());
        Ok(())
    }

    #[test]
    fn clear_on_zero_buffer() {
        // Zero dimensions are clamped to 1, so this is actually a 1x1 buffer
        let mut buf = OptimizedBuffer::new(0, 0);
        assert_eq!(buf.size(), (1, 1));
        // Should not panic
        buf.clear(Rgba::RED);
        // Verify clear worked on the 1x1 buffer
        assert!(approx_eq_rgba(buf.get(0, 0).unwrap().bg, Rgba::RED));
    }
}

// ============================================================================
// Scissor Edge Cases
// ============================================================================

mod scissor_edge_cases {
    use super::*;

    #[test]
    fn scissor_larger_than_buffer() {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Scissor larger than buffer should work
        buf.push_scissor(ClipRect::new(0, 0, 100, 100));

        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(5, 5, cell);

        // Drawing should still work within buffer bounds
        assert_eq!(buf.get(5, 5).unwrap().content.as_char(), Some('X'));

        buf.pop_scissor();
    }

    #[test]
    fn scissor_with_negative_coords() {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Scissor starting at negative coords
        buf.push_scissor(ClipRect::new(-5, -5, 15, 15));

        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(0, 0, cell);

        // Drawing at (0,0) should work since it's within the scissor
        assert_eq!(buf.get(0, 0).unwrap().content.as_char(), Some('X'));

        buf.pop_scissor();
    }

    type ScissorResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn deeply_nested_scissors() -> ScissorResult {
        let mut buf = OptimizedBuffer::new(100, 100);

        // Push 50 nested scissors, each slightly smaller (avoiding overflow)
        for i in 0..50u32 {
            let offset = i32::try_from(i)?;
            let size = 100 - (i * 2);
            buf.push_scissor(ClipRect::new(offset, offset, size, size));
        }

        // Drawing inside innermost scissor (49..51) succeeds; outside (0,0) is clipped.
        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(50, 50, cell);
        buf.set(0, 0, cell);

        // Pop all scissors
        for _ in 0..50 {
            buf.pop_scissor();
        }

        assert_eq!(
            buf.get(50, 50).ok_or("missing (50, 50)")?.content.as_char(),
            Some('X')
        );
        assert!(buf.get(0, 0).ok_or("missing (0, 0)")?.content.is_empty());
        Ok(())
    }

    #[test]
    fn scissor_empty_area() -> ScissorResult {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Empty scissor (zero width/height)
        buf.push_scissor(ClipRect::new(5, 5, 0, 0));

        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(5, 5, cell);

        // Drawing should be clipped (not visible)
        assert!(buf.get(5, 5).ok_or("missing (5, 5)")?.content.is_empty());

        buf.pop_scissor();
        buf.set(5, 5, cell);
        assert_eq!(
            buf.get(5, 5).ok_or("missing (5, 5)")?.content.as_char(),
            Some('X')
        );
        Ok(())
    }

    #[test]
    fn scissor_outside_buffer() -> ScissorResult {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Scissor completely outside buffer
        buf.push_scissor(ClipRect::new(100, 100, 10, 10));

        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(5, 5, cell);

        // Drawing should be clipped (scissor doesn't overlap buffer)
        assert!(buf.get(5, 5).ok_or("missing (5, 5)")?.content.is_empty());

        buf.pop_scissor();
        buf.set(5, 5, cell);
        assert_eq!(
            buf.get(5, 5).ok_or("missing (5, 5)")?.content.as_char(),
            Some('X')
        );
        Ok(())
    }

    #[test]
    fn pop_more_scissors_than_pushed() {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Push/pop balanced: scissor restored correctly
        buf.push_scissor(ClipRect::new(0, 0, 10, 10));
        buf.pop_scissor();

        // H4: unbalanced pops now panic in debug mode.
        // In release mode, the fallback resets to default (full viewport).
        #[cfg(not(debug_assertions))]
        {
            buf.pop_scissor(); // extra pop, release-safe
            buf.pop_scissor();
        }

        // Buffer should still work
        let cell = Cell::new('X', Style::fg(Rgba::RED));
        buf.set(5, 5, cell);
        assert_eq!(buf.get(5, 5).unwrap().content.as_char(), Some('X'));
    }

    #[test]
    fn scissor_intersection() {
        let mut buf = OptimizedBuffer::new(20, 20);

        // Push overlapping scissors
        buf.push_scissor(ClipRect::new(0, 0, 15, 15));
        buf.push_scissor(ClipRect::new(5, 5, 15, 15));

        // Only cells in the intersection (5-14, 5-14) should be drawable
        let cell = Cell::new('X', Style::fg(Rgba::RED));

        // Inside intersection
        buf.set(10, 10, cell);
        assert_eq!(buf.get(10, 10).unwrap().content.as_char(), Some('X'));

        // Outside intersection (but inside first scissor)
        buf.set(2, 2, cell);
        assert!(buf.get(2, 2).unwrap().content.is_empty());

        buf.pop_scissor();
        buf.pop_scissor();
    }
}

// ============================================================================
// Opacity Edge Cases
// ============================================================================

mod opacity_edge_cases {
    use super::*;

    type OpacityResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn opacity_greater_than_one() -> OpacityResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::BLACK);

        // Push opacity > 1.0 (should be clamped or handled gracefully)
        buf.push_opacity(2.0);

        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set(5, 5, cell);

        // Drawing should still work, alpha should be clamped to [0, 1]
        let result = buf.get(5, 5).ok_or("missing (5, 5)")?;
        assert!(result.bg.a >= 0.0 && result.bg.a <= 1.0);
        assert_eq!(result.content.as_char(), Some('X'));

        buf.pop_opacity();
        Ok(())
    }

    #[test]
    fn opacity_less_than_zero() {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Push opacity < 0.0 (should be clamped or handled gracefully)
        buf.push_opacity(-0.5);

        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set(5, 5, cell);
        buf.pop_opacity();

        // A negative opacity is clamped to 0, never carried into a negative
        // alpha.
        let alphas = buf.get(5, 5).map(|stored| (stored.fg.a, stored.bg.a));
        assert_eq!(alphas, Some((0.0, 0.0)));
    }

    #[test]
    fn opacity_zero() -> OpacityResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Push zero opacity
        buf.push_opacity(0.0);

        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set(5, 5, cell);

        // With zero opacity, the cell should be fully transparent
        let result = buf.get(5, 5).ok_or("missing (5, 5)")?;
        assert!(result.bg.a <= 0.001 || approx_eq_rgba(result.bg, Rgba::WHITE));
        assert!(result.fg.a <= 0.001);

        buf.pop_opacity();
        Ok(())
    }

    #[test]
    fn very_small_opacity() {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Push very small opacity
        buf.push_opacity(1e-10);

        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set(5, 5, cell);
        buf.pop_opacity();

        // The alpha stays finite and tiny: no denormal blow-up or NaN.
        let alpha = buf.get(5, 5).map(|stored| stored.bg.a);
        assert!(
            alpha.is_some_and(|a| a.is_finite() && (0.0..=1e-9).contains(&a)),
            "alpha {alpha:?}"
        );
    }

    #[test]
    fn deeply_nested_opacity() {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::WHITE);

        // Push 100 nested opacities of 0.99
        for _ in 0..100 {
            buf.push_opacity(0.99);
        }

        // Combined opacity should be very small (~0.99^100 ~ 0.366)
        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set(5, 5, cell);

        // Pop all opacities
        for _ in 0..100 {
            buf.pop_opacity();
        }

        // Buffer should be stable
        assert!(buf.get(5, 5).is_some());
    }

    #[test]
    fn pop_more_opacities_than_pushed() -> OpacityResult {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Push/pop balanced: opacity restored correctly
        buf.push_opacity(0.5);
        buf.pop_opacity();

        // H3: unbalanced pops now panic in debug mode.
        // In release mode, the fallback resets to full opacity (1.0).
        #[cfg(not(debug_assertions))]
        {
            buf.pop_opacity(); // extra pop, release-safe
            buf.pop_opacity();
        }

        // Buffer should still work with default opacity
        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set(5, 5, cell);

        let result = buf.get(5, 5).ok_or("missing (5, 5)")?;
        // With default opacity (1.0), alpha should be preserved
        assert!(result.bg.a > 0.9);
        assert_eq!(result.content.as_char(), Some('X'));
        Ok(())
    }

    #[test]
    fn opacity_interaction_with_blending() -> OpacityResult {
        let mut buf = OptimizedBuffer::new(10, 10);
        buf.clear(Rgba::BLACK);

        // Set up a background cell
        buf.set_blended(5, 5, Cell::new(' ', Style::NONE.with_bg(Rgba::WHITE)));

        // Now draw with 50% opacity
        buf.push_opacity(0.5);
        let cell = Cell::new('X', Style::fg(Rgba::RED).with_bg(Rgba::RED));
        buf.set_blended(5, 5, cell);
        buf.pop_opacity();

        // Result should be a blend of red and white (pinkish: r=1.0, g~0.5, b~0.5)
        let result = buf.get(5, 5).ok_or("missing (5, 5)")?;
        assert!(result.bg.r > 0.9);
        assert!(result.bg.g > 0.3 && result.bg.g < 0.7);
        assert_eq!(result.content.as_char(), Some('X'));
        Ok(())
    }

    #[test]
    fn fully_transparent_set_blended_preserves_destination() -> OpacityResult {
        let mut buf = OptimizedBuffer::new(2, 1);
        let original = Cell::new('D', Style::fg(Rgba::GREEN).with_bg(Rgba::BLUE));
        buf.set(0, 0, original);

        let transparent = Cell::new('X', Style::fg(Rgba::TRANSPARENT).with_bg(Rgba::TRANSPARENT));
        buf.set_blended(0, 0, transparent);

        assert_eq!(*buf.get(0, 0).ok_or("missing (0, 0)")?, original);
        assert!(buf.get(1, 0).ok_or("missing (1, 0)")?.content.is_empty());
        Ok(())
    }

    #[test]
    fn fully_transparent_buffer_region_preserves_destination() -> OpacityResult {
        let mut dest = OptimizedBuffer::new(2, 1);
        let original = Cell::new('D', Style::fg(Rgba::GREEN).with_bg(Rgba::BLUE));
        dest.set(0, 0, original);

        let mut src = OptimizedBuffer::new(1, 1);
        src.set(
            0,
            0,
            Cell::new('X', Style::fg(Rgba::TRANSPARENT).with_bg(Rgba::TRANSPARENT)),
        );

        dest.draw_buffer_region(0, 0, &src, 0, 0, 1, 1, true);

        assert_eq!(*dest.get(0, 0).ok_or("missing (0, 0)")?, original);
        assert!(dest.get(1, 0).ok_or("missing (1, 0)")?.content.is_empty());
        Ok(())
    }
}

// ============================================================================
// Wide Character Edge Cases
// ============================================================================

mod wide_char_edge_cases {
    use super::*;

    type WideResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn wide_char_at_right_edge() {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Drawing a wide char at the last column
        // The continuation cell would be out of bounds
        buf.draw_text(9, 0, "中", Style::fg(Rgba::RED));

        // A wide character with no room for its second column is not drawn
        // as half a glyph: the last column stays blank.
        assert_eq!(buf.cell_text(9, 0, None).as_deref(), Some(" "));
    }

    #[test]
    fn wide_char_at_second_to_last() -> WideResult {
        let mut buf = OptimizedBuffer::new(10, 10);

        // Drawing at second-to-last column should work
        buf.draw_text(8, 0, "中", Style::fg(Rgba::RED));

        // Wide char should be visible at (8,0), continuation at (9,0)
        assert_eq!(
            buf.get(8, 0).ok_or("missing (8, 0)")?.content.as_char(),
            Some('中')
        );
        assert!(!buf.get(8, 0).ok_or("missing (8, 0)")?.is_continuation());
        assert!(buf.get(9, 0).ok_or("missing (9, 0)")?.is_continuation());
        Ok(())
    }

    #[test]
    fn cjk_scissor_preserves_continuations() -> WideResult {
        let mut buf = OptimizedBuffer::new(10, 4);
        buf.push_scissor(ClipRect::new(6, 0, 4, 2));
        buf.draw_text(6, 0, "中文", Style::fg(Rgba::RED));
        buf.pop_scissor();

        assert_eq!(
            buf.get(6, 0).ok_or("missing (6, 0)")?.content.as_char(),
            Some('中')
        );
        assert!(buf.get(7, 0).ok_or("missing (7, 0)")?.is_continuation());
        assert_eq!(
            buf.get(8, 0).ok_or("missing (8, 0)")?.content.as_char(),
            Some('文')
        );
        assert!(buf.get(9, 0).ok_or("missing (9, 0)")?.is_continuation());
        Ok(())
    }

    #[test]
    fn translucent_overlay_clears_hyperlink_and_keeps_attributes() {
        // Upstream blendCells (buffer.zig:773-782 at da5507e1) keeps the
        // glyph and its style flags but takes the link from the overlay.
        let mut buf = OptimizedBuffer::new(4, 1);
        let linked = Style::fg(Rgba::BLUE).with_underline().with_link(42);
        buf.set(0, 0, Cell::new('L', linked));
        buf.set_blended(0, 0, Cell::clear(Rgba::new(0.0, 0.0, 0.0, 0.25)));

        let cell = buf.get(0, 0).unwrap();
        assert_eq!(cell.content.as_char(), Some('L'));
        assert_eq!(cell.attributes.link_id(), None);
        assert!(cell.attributes.contains(TextAttributes::UNDERLINE));
    }

    #[test]
    fn many_wide_chars() {
        let mut buf = OptimizedBuffer::new(100, 10);

        // Draw many wide chars
        buf.draw_text(0, 0, "中文日本語한국어", Style::fg(Rgba::RED));

        // Eight wide characters take sixteen columns: each glyph, then its
        // continuation cell, then nothing past the run.
        for (x, glyph) in (0u32..).step_by(2).zip("中文日本語한국어".chars()) {
            assert_eq!(
                buf.cell_text(x, 0, None).as_deref(),
                Some(glyph.to_string().as_str())
            );
            assert!(buf.get(x + 1, 0).is_some_and(Cell::is_continuation));
        }
        assert_eq!(buf.cell_text(16, 0, None).as_deref(), Some(" "));
    }
}

// ============================================================================
// Helper Functions
// ============================================================================

fn approx_eq_rgba(a: Rgba, b: Rgba) -> bool {
    (a.r - b.r).abs() < 0.01
        && (a.g - b.g).abs() < 0.01
        && (a.b - b.b).abs() < 0.01
        && (a.a - b.a).abs() < 0.01
}
