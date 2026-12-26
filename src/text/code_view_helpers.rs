use super::{Diagnostic, OptimizedBuffer, Rgba, TextAttributes};
pub(super) fn advance(col: u32, text: &str) -> u32 {
    let width = u32::try_from(crate::unicode::display_width(text)).unwrap_or(u32::MAX);
    col.saturating_add(width)
}

/// Underline the diagnostic's display-column range in the severity color by
/// editing the already-drawn cells, so the underline lands under whatever
/// glyphs and styles are there.
///
/// The underline shifts left with the text by the sideways offset
/// `scroll_x`; columns left of the code area are skipped.
pub(super) fn apply_underline(
    buffer: &mut OptimizedBuffer,
    (content_x, content_w): (u32, u32),
    y: u32,
    diagnostic: &Diagnostic,
    scroll_x: u32,
) {
    let color = diagnostic.severity.color();
    for col in diagnostic.cols.clone() {
        let Ok(col) = u32::try_from(col) else {
            break;
        };
        let Some(offset) = col.checked_sub(scroll_x) else {
            continue;
        };
        if offset >= content_w {
            break;
        }
        if let Some(cell) = buffer.get_mut(content_x + offset, y) {
            cell.attributes |= TextAttributes::UNDERLINE;
            cell.fg = color;
            cell.fg_intent = crate::cell::CellColorIntent::Rgba;
        }
    }
}

/// Darken a color by 20%, the upstream `darkenColor` rule for the content side
/// of a line tint.
pub(super) fn darken(color: Rgba) -> Rgba {
    Rgba::new(color.r * 0.8, color.g * 0.8, color.b * 0.8, color.a)
}

/// Number of decimal digits in `n` (at least 1).
pub(super) const fn digit_count(mut n: usize) -> u32 {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}
