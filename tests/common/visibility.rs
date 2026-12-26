//! Test-only visibility assertion.
//!
//! Checks that a rect of drawable cells in a rendered [`OptimizedBuffer`] is
//! actually visible: the foreground color must differ from the background
//! color a viewer would see after alpha compositing, not just from the raw
//! stored background.
//!
//! Instrument-gap note (see the `tui-render-fidelity-verification` skill):
//! this is a rung-3 check. It proves `fg != effective_bg` in the final
//! buffer state. It does not prove a real terminal renders visible contrast
//! for that color pair (palette approximation, color blindness) and it does
//! not catch a later write in the same frame that occludes the glyph after
//! this buffer snapshot was taken.

#![allow(dead_code)]

use cellblit::cell::CellContent;
use cellblit::{OptimizedBuffer, Rgba};

/// Assert every drawable cell in the rect `(x, y)..(x + w, y + h)` is
/// visible: its foreground color differs from its effective background.
///
/// "Effective background" composites `Cell::bg` over `default_bg` using the
/// same alpha-over math as `Cell::blend_over` (`Rgba::blend_over`), so a
/// partially or fully transparent cell background is judged against what a
/// viewer would actually see over the terminal's own background.
///
/// A cell counts as drawable when its content is a non-whitespace
/// `CellContent::Char` or a `CellContent::Grapheme`. Empty and continuation
/// cells, and whitespace characters, carry nothing to see and are skipped.
/// A cell outside the buffer's bounds is skipped rather than treated as a
/// failure — callers are expected to pass in-bounds rects.
pub fn assert_visible(buffer: &OptimizedBuffer, x: u32, y: u32, w: u32, h: u32, default_bg: Rgba) {
    for row in y..y.saturating_add(h) {
        for col in x..x.saturating_add(w) {
            let Some(cell) = buffer.get(col, row) else {
                continue;
            };
            let drawable = match &cell.content {
                CellContent::Char(c) => !c.is_whitespace(),
                CellContent::Grapheme(_) => true,
                CellContent::Empty | CellContent::Continuation => false,
            };
            if !drawable {
                continue;
            }
            let effective_bg = cell.bg.blend_over(default_bg);
            assert!(
                cell.fg != effective_bg,
                "cell at ({col}, {row}) is invisible: fg={:?} bg={:?} default_bg={default_bg:?} effective_bg={effective_bg:?}",
                cell.fg,
                cell.bg,
            );
        }
    }
}
