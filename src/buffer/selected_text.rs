//! Draw text with part of it shown as selected.
//!
//! Upstream `OptimizedBuffer.drawText` with its `selection` argument
//! (`packages/core/src/buffer.ts`).

use super::OptimizedBuffer;
use crate::color::Rgba;
use crate::style::Style;

/// The selected range and colors for [`OptimizedBuffer::draw_text_selected`].
///
/// `start` and `end` count `char`s from the start of the text. The upstream
/// selection object `{ start, end, bgColor?, fgColor? }` maps to
/// `DrawTextSelection::new(start, end).with_bg(..).with_fg(..)`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DrawTextSelection {
    /// First selected char.
    pub start: usize,
    /// One past the last selected char.
    pub end: usize,
    /// Background of the selected chars. `None` uses the default rule.
    pub bg: Option<Rgba>,
    /// Foreground of the selected chars. Used only when `bg` is set.
    pub fg: Option<Rgba>,
}

impl DrawTextSelection {
    /// A selection of the chars `start..end` with the default colors.
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self {
            start,
            end,
            bg: None,
            fg: None,
        }
    }

    /// Set the background of the selected chars.
    #[must_use]
    pub const fn with_bg(mut self, bg: Rgba) -> Self {
        self.bg = Some(bg);
        self
    }

    /// Set the foreground of the selected chars. Upstream ignores it unless
    /// a background is set too, and so does this crate.
    #[must_use]
    pub const fn with_fg(mut self, fg: Rgba) -> Self {
        self.fg = Some(fg);
        self
    }
}

impl OptimizedBuffer {
    /// Draw `text` at (`x`, `y`) with the chars `selection.start..selection.end`
    /// in the selection colors, as upstream `drawText` with a selection does.
    ///
    /// The text colors are the ones [`Self::draw_text`] uses: `style.fg`, or
    /// white when it is `None`, and `style.bg`, or transparent when it is
    /// `None`. Upstream requires a foreground; the white fallback is this
    /// crate's.
    ///
    /// Selection colors: with `selection.bg` set, the selected background is
    /// that color and the selected foreground is `selection.fg`, or the text
    /// foreground. Without it, the selected background is the text
    /// foreground, and the selected foreground is the text background when
    /// its alpha is above 0, else opaque black. `selection.fg` alone has no
    /// effect. The selected chars keep `style.attributes`.
    ///
    /// The text draws in up to three parts, each through
    /// [`Self::draw_text`], as upstream does: the chars before `start` in
    /// the text style when `start > 0`, the chars `start..end` in the
    /// selection colors when `end > start`, and the chars from `end` on in
    /// the text style when `end` is before the last char. With `end` before
    /// `start` the first and last parts overlap and the last one wins, as
    /// upstream. Offsets past the end of the text clamp to its length.
    ///
    /// Upstream places a part at `x` plus its UTF-16 offset. This method
    /// places it at `x` plus the display width of the text before it, so
    /// wide characters keep their columns; for ASCII the two agree. The
    /// text is meant to be one line: a line break or a tab inside it draws
    /// as [`Self::draw_text`] draws it, from the column of its own part.
    pub fn draw_text_selected(
        &mut self,
        x: u32,
        y: u32,
        text: &str,
        style: Style,
        selection: DrawTextSelection,
    ) {
        let DrawTextSelection { start, end, bg, fg } = selection;
        let text_fg = style.fg.unwrap_or(Rgba::WHITE);
        let text_bg = style.bg.unwrap_or(Rgba::TRANSPARENT);
        let (selected_fg, selected_bg) = match bg {
            Some(selected_bg) => (fg.unwrap_or(text_fg), selected_bg),
            None if text_bg.a > 0.0 => (text_bg, text_fg),
            None => (Rgba::new(0.0, 0.0, 0.0, 1.0), text_fg),
        };

        let char_count = text.chars().count();
        let start_byte = char_offset_to_byte(text, start);
        let end_byte = char_offset_to_byte(text, end);

        if start > 0 {
            self.draw_text(x, y, &text[..start_byte], style);
        }
        if end > start {
            let selected_style = Style {
                fg: Some(selected_fg),
                bg: Some(selected_bg),
                attributes: style.attributes,
            };
            let column = x.saturating_add(crate::unicode::text_width(&text[..start_byte]));
            self.draw_text(column, y, &text[start_byte..end_byte], selected_style);
        }
        if end < char_count {
            let column = x.saturating_add(crate::unicode::text_width(&text[..end_byte]));
            self.draw_text(column, y, &text[end_byte..], style);
        }
    }
}

/// Byte offset of char `offset` in `text`, clamped to the text length.
fn char_offset_to_byte(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::DrawTextSelection;
    use crate::buffer::OptimizedBuffer;
    use crate::color::Rgba;
    use crate::style::Style;
    use std::error::Error;

    type TestResult = Result<(), Box<dyn Error>>;

    /// Text, foreground and background of the cell at (`x`, 0).
    fn cell_at(buffer: &OptimizedBuffer, x: u32) -> Result<(String, Rgba, Rgba), String> {
        let cell = buffer
            .get(x, 0)
            .ok_or_else(|| format!("no cell at ({x}, 0)"))?;
        let text = buffer
            .cell_text(x, 0, None)
            .map_or_default(std::borrow::Cow::into_owned);
        Ok((text, cell.fg, cell.bg))
    }

    #[test]
    fn default_selection_swaps_the_text_colors() -> TestResult {
        let mut buffer = OptimizedBuffer::new(5, 1);
        let style = Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK);
        buffer.draw_text_selected(0, 0, "hello", style, DrawTextSelection::new(1, 3));

        for x in [1, 2] {
            let (_, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(fg, Rgba::BLACK, "selected cell {x} fg");
            assert_eq!(bg, Rgba::WHITE, "selected cell {x} bg");
        }
        for x in [0, 3, 4] {
            let (_, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(fg, Rgba::WHITE, "plain cell {x} fg");
            assert_eq!(bg, Rgba::BLACK, "plain cell {x} bg");
        }
        let (text, _, _) = cell_at(&buffer, 1)?;
        assert_eq!(text, "e");
        Ok(())
    }

    #[test]
    fn default_selection_without_a_background_uses_opaque_black() -> TestResult {
        let mut buffer = OptimizedBuffer::new(5, 1);
        let style = Style::fg(Rgba::WHITE);
        buffer.draw_text_selected(0, 0, "hello", style, DrawTextSelection::new(1, 3));

        for x in [1, 2] {
            let (_, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(fg, Rgba::new(0.0, 0.0, 0.0, 1.0), "selected cell {x} fg");
            assert_eq!(bg, Rgba::WHITE, "selected cell {x} bg");
        }
        let (text, fg, _) = cell_at(&buffer, 0)?;
        assert_eq!(text, "h");
        assert_eq!(fg, Rgba::WHITE);
        Ok(())
    }

    #[test]
    fn selection_background_keeps_the_text_foreground() -> TestResult {
        let mut buffer = OptimizedBuffer::new(5, 1);
        let style = Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK);
        let selection = DrawTextSelection::new(1, 3).with_bg(Rgba::RED);
        buffer.draw_text_selected(0, 0, "hello", style, selection);

        for x in [1, 2] {
            let (_, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(bg, Rgba::RED, "selected cell {x} bg");
            assert_eq!(fg, Rgba::WHITE, "selected cell {x} fg");
        }
        let (_, _, bg) = cell_at(&buffer, 3)?;
        assert_eq!(bg, Rgba::BLACK);
        Ok(())
    }

    /// Upstream `drawText`: with `bgColor` set, the selected chars take
    /// `bgColor` as background and `fgColor` as foreground; the other chars
    /// keep the text colors.
    #[test]
    fn selection_foreground_applies_with_a_selection_background() -> TestResult {
        let mut buffer = OptimizedBuffer::new(5, 1);
        let style = Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK);
        let selection = DrawTextSelection::new(1, 3)
            .with_bg(Rgba::RED)
            .with_fg(Rgba::BLUE);
        buffer.draw_text_selected(0, 0, "hello", style, selection);

        for x in [1, 2] {
            let (_, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(fg, Rgba::BLUE, "selected cell {x} fg");
            assert_eq!(bg, Rgba::RED, "selected cell {x} bg");
        }
        for x in [0, 3] {
            let (_, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(fg, Rgba::WHITE, "plain cell {x} fg");
            assert_eq!(bg, Rgba::BLACK, "plain cell {x} bg");
        }
        let (text, _, _) = cell_at(&buffer, 2)?;
        assert_eq!(text, "l");
        Ok(())
    }

    #[test]
    fn end_before_start_draws_the_whole_text_plain() -> TestResult {
        let mut buffer = OptimizedBuffer::new(5, 1);
        let style = Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK);
        buffer.draw_text_selected(0, 0, "hello", style, DrawTextSelection::new(3, 1));

        let mut text = String::new();
        for x in 0..5 {
            let (cell_text, fg, bg) = cell_at(&buffer, x)?;
            assert_eq!(fg, Rgba::WHITE, "cell {x} fg");
            assert_eq!(bg, Rgba::BLACK, "cell {x} bg");
            text.push_str(&cell_text);
        }
        assert_eq!(text, "hello");
        Ok(())
    }
}
