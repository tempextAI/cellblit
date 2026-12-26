//! Immediate-mode vertical scrollbar primitive for [`OptimizedBuffer`].

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::Style;

/// Glyph and color configuration for [`draw_vertical_scrollbar`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VerticalScrollbarStyle {
    /// Optional top arrow glyph (e.g., `Some('▴')`).
    pub begin_glyph: Option<char>,
    /// Optional bottom arrow glyph (e.g., `Some('▾')`).
    pub end_glyph: Option<char>,
    /// Track glyph drawn where the thumb is not present.
    pub track_glyph: char,
    /// Thumb glyph indicating the active viewport window.
    pub thumb_glyph: char,
    /// Style for track cells.
    pub track_style: Style,
    /// Style for thumb cells.
    pub thumb_style: Style,
    /// Style for begin/end arrow cells.
    pub arrow_style: Style,
}

impl Default for VerticalScrollbarStyle {
    fn default() -> Self {
        Self {
            begin_glyph: Some('▴'),
            end_glyph: Some('▾'),
            track_glyph: '┆',
            thumb_glyph: '▐',
            track_style: Style::fg(Rgba::from_rgb_hex(0x3B4261)),
            thumb_style: Style::fg(Rgba::from_rgb_hex(0x7AA2F7)),
            arrow_style: Style::fg(Rgba::from_rgb_hex(0x7F88AE)),
        }
    }
}

/// Scrollbar range and viewport offset for [`draw_vertical_scrollbar`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerticalScrollbarState {
    /// Total number of logical rows/items.
    pub total_items: usize,
    /// Number of visible rows/items in the viewport.
    pub viewport_items: usize,
    /// Zero-based index of the first visible item.
    pub offset: usize,
}

impl VerticalScrollbarState {
    /// Create scrollbar state.
    #[must_use]
    pub const fn new(total_items: usize, viewport_items: usize, offset: usize) -> Self {
        Self {
            total_items,
            viewport_items,
            offset,
        }
    }
}

/// Draw a 1-column vertical scrollbar at `(x, y)` spanning `height` rows.
///
/// Returns `false` if `height == 0` or `state.total_items <= state.viewport_items`.
pub fn draw_vertical_scrollbar(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    height: u32,
    state: VerticalScrollbarState,
    style: &VerticalScrollbarStyle,
) -> bool {
    if height == 0
        || x >= buffer.width()
        || y >= buffer.height()
        || state.total_items <= state.viewport_items
    {
        return false;
    }
    let visible_h = height.min(buffer.height().saturating_sub(y));
    if visible_h == 0 {
        return false;
    }

    let mut track_top = y;
    let mut track_bottom = y.saturating_add(visible_h);

    if let Some(begin) = style.begin_glyph
        && visible_h >= 2
    {
        buffer.set(x, track_top, Cell::new(begin, style.arrow_style));
        track_top = track_top.saturating_add(1);
    }
    if let Some(end) = style.end_glyph
        && track_bottom > track_top
    {
        track_bottom = track_bottom.saturating_sub(1);
        buffer.set(x, track_bottom, Cell::new(end, style.arrow_style));
    }

    let track_len = track_bottom.saturating_sub(track_top);
    if track_len == 0 {
        return true;
    }

    let total = state.total_items.max(1);
    let viewport = state.viewport_items.max(1).min(total);
    let max_offset = total.saturating_sub(viewport).max(1);
    let clamped_offset = state.offset.min(max_offset);

    let thumb_len = ((f64::from(track_len) * (viewport as f64 / total as f64)).round() as u32)
        .clamp(1, track_len);
    let max_thumb_start = track_len.saturating_sub(thumb_len);
    let thumb_start = ((f64::from(max_thumb_start) * (clamped_offset as f64 / max_offset as f64))
        .round() as u32)
        .min(max_thumb_start);
    let thumb_end = thumb_start.saturating_add(thumb_len);

    for i in 0..track_len {
        let cell = if i >= thumb_start && i < thumb_end {
            Cell::new(style.thumb_glyph, style.thumb_style)
        } else {
            Cell::new(style.track_glyph, style.track_style)
        };
        buffer.set(x, track_top.saturating_add(i), cell);
    }
    true
}
