//! Upstream `TextBuffer` methods of `src/text-buffer.ts` in
//! `anomalyco/opentui`: the default color and attribute setters,
//! `resetDefaults`, `getTextRange`, `getHighlightCount` and `loadFile`.
//!
//! They live here because `buffer.rs` is over its size limit.

use super::TextBuffer;
use crate::color::Rgba;
use crate::style::{Style, TextAttributes};
use std::path::Path;

impl TextBuffer {
    /// Set the default foreground color, as upstream's `setDefaultFg`.
    ///
    /// `None` clears it, as upstream's `null` does. The default background
    /// and attributes do not change.
    pub fn set_default_fg(&mut self, fg: Option<Rgba>) {
        let style = self.default_style();
        self.set_default_style(Style { fg, ..style });
    }

    /// Set the default background color, as upstream's `setDefaultBg`.
    ///
    /// `None` clears it, as upstream's `null` does. The default foreground
    /// and attributes do not change.
    pub fn set_default_bg(&mut self, bg: Option<Rgba>) {
        let style = self.default_style();
        self.set_default_style(Style { bg, ..style });
    }

    /// Set the default text attributes, as upstream's `setDefaultAttributes`.
    ///
    /// `None` clears them to no attributes, as upstream's `null` does. The
    /// default colors do not change.
    pub fn set_default_attributes(&mut self, attributes: Option<TextAttributes>) {
        let style = self.default_style();
        self.set_default_style(Style {
            attributes: attributes.unwrap_or_else(TextAttributes::empty),
            ..style
        });
    }

    /// Clear the default colors and attributes, as upstream's
    /// `resetDefaults`. The default style is then
    /// [`Style::NONE`](crate::Style::NONE).
    pub fn reset_defaults(&mut self) {
        self.set_default_style(Style::NONE);
    }

    /// The text between two character offsets, as upstream's `getTextRange`.
    ///
    /// It is empty when `start` is not before `end`. An `end` past the text
    /// stops at the end of the text.
    #[must_use]
    pub fn text_range(&self, start: usize, end: usize) -> String {
        let end = end.min(self.len_chars());
        if start >= end {
            return String::new();
        }
        self.rope.slice(start..end).to_string()
    }

    /// The number of highlights, as upstream's `getHighlightCount`.
    ///
    /// It counts the highlights that
    /// [`clear_highlights`](Self::clear_highlights) removes: those added by
    /// [`add_highlight_by_char_range`](Self::add_highlight_by_char_range),
    /// [`add_highlight_line`](Self::add_highlight_line), the style-id
    /// variants, and capture-named highlight layers. Styles from
    /// [`set_styled_text`](Self::set_styled_text) and
    /// [`add_highlight`](Self::add_highlight) are not counted, because
    /// `clear_highlights` keeps them. A line highlight that is empty after
    /// clipping to its line is not kept, so it is not counted.
    #[must_use]
    pub fn highlight_count(&self) -> usize {
        let segment_highlights = self
            .segments
            .iter()
            .filter(|segment| segment.ref_id.is_some() || segment.line.is_some())
            .count();
        let layer_highlights: usize = self
            .highlight_layers
            .values()
            .map(|layer| layer.runs.len())
            .sum();
        segment_highlights + layer_highlights
    }

    /// Replace the text with the contents of a UTF-8 file, as upstream's
    /// `loadFile`.
    ///
    /// The file is read first. On success the text is set as
    /// [`set_text`](Self::set_text) sets it, so highlights and extmarks are
    /// cleared. When the file cannot be read, or is not UTF-8, the error is
    /// returned and the buffer does not change. Upstream throws in the same
    /// case.
    ///
    /// # Errors
    ///
    /// Returns the error of [`std::fs::read_to_string`].
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> std::io::Result<()> {
        let text = std::fs::read_to_string(path)?;
        self.set_text(&text);
        Ok(())
    }

    /// Effective tab width in display columns, clamping `0` to `1` so tab-stop
    /// expansion never divides by zero.
    #[must_use]
    pub const fn effective_tab_width(&self) -> u8 {
        if self.tab_width == 0 {
            1
        } else {
            self.tab_width
        }
    }

    /// Total display-cell length of the buffer text using the buffer's active
    /// width method, tab width, and control-notation setting.
    ///
    /// This mirrors upstream `TextBuffer.length` (display-cell width) alongside
    /// [`len_chars`](Self::len_chars). Tabs expand to the next tab stop as
    /// [`TextBufferView`](crate::text::TextBufferView) draws them, and each
    /// line break counts as one cell.
    #[must_use]
    pub fn display_len(&self) -> usize {
        let line_count = self.len_lines();
        let tab_width = usize::from(self.effective_tab_width());
        let method = self.width_method();
        let notation = self.control_notation();
        let mut total = line_count.saturating_sub(1);
        for line_idx in 0..line_count {
            if let Some(raw) = self.line(line_idx) {
                let line = raw.trim_end_matches('\n').trim_end_matches('\r');
                let line_width =
                    crate::text::view::unwrapped_line_width_for(line, method, tab_width, notation);
                total = total.saturating_add(line_width);
            }
        }
        total
    }

    /// Return logical line `line_idx` (without its trailing line break)
    /// truncated to at most `max_width` display cells.
    ///
    /// Returns `None` when `line_idx` is out of bounds. Lines whose display
    /// width already fits within `max_width` are returned unchanged. Longer
    /// lines are cut at a grapheme boundary and terminated with `'…'` (one
    /// display cell), or returned as `""` when `max_width == 0`.
    #[must_use]
    pub fn truncate_line(&self, line_idx: usize, max_width: usize) -> Option<String> {
        let raw = self.line(line_idx)?;
        let line = raw.trim_end_matches('\n').trim_end_matches('\r');
        let tab_width = usize::from(self.effective_tab_width());
        let method = self.width_method();
        let notation = self.control_notation();
        let full_width =
            crate::text::view::unwrapped_line_width_for(line, method, tab_width, notation);
        if full_width <= max_width {
            return Some(line.to_string());
        }
        if max_width == 0 {
            return Some(String::new());
        }
        let budget = max_width - 1;
        let mut out = String::with_capacity(
            line.len()
                .min(budget.saturating_mul(4))
                .saturating_add('…'.len_utf8()),
        );
        let mut col = 0usize;
        for grapheme in crate::unicode::graphemes_with_method(line, method) {
            let g_width = if grapheme == "\t" {
                tab_width - (col % tab_width)
            } else {
                crate::text::view::cluster_width(grapheme, method, notation)
            };
            if col.saturating_add(g_width) > budget {
                break;
            }
            out.push_str(grapheme);
            col = col.saturating_add(g_width);
        }
        out.push('…');
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::OptimizedBuffer;
    use crate::text::TextBufferView;
    use crate::text::segment::StyledChunk;
    use std::time::{SystemTime, UNIX_EPOCH};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn default_fg_bg_and_attributes_set_clear_and_reset() -> TestResult {
        let mut buffer = TextBuffer::with_text("ab");
        buffer.set_default_fg(Some(Rgba::RED));
        buffer.set_default_bg(Some(Rgba::BLUE));
        buffer.set_default_attributes(Some(TextAttributes::BOLD));
        assert_eq!(buffer.default_style().fg, Some(Rgba::RED));
        assert_eq!(buffer.default_style().bg, Some(Rgba::BLUE));
        assert_eq!(buffer.default_style().attributes, TextAttributes::BOLD);

        buffer.set_default_fg(None);
        assert_eq!(buffer.default_style().fg, None);
        assert_eq!(buffer.default_style().bg, Some(Rgba::BLUE));

        buffer.set_default_attributes(None);
        assert_eq!(buffer.default_style().attributes, TextAttributes::empty());

        buffer.set_default_fg(Some(Rgba::RED));
        buffer.reset_defaults();
        assert_eq!(buffer.default_style(), Style::NONE);
        Ok(())
    }

    #[test]
    fn default_fg_reaches_the_drawn_cells() -> TestResult {
        let mut buffer = TextBuffer::with_text("ab");
        buffer.set_default_fg(Some(Rgba::RED));
        let view = TextBufferView::new(&buffer).viewport(0, 0, 2, 1);
        let mut out = OptimizedBuffer::new(2, 1);
        view.render_to(&mut out, 0, 0);

        let first = out.get(0, 0).ok_or("no cell at (0, 0)")?;
        let second = out.get(1, 0).ok_or("no cell at (1, 0)")?;
        assert_eq!(first.content, crate::cell::CellContent::Char('a'));
        assert_eq!(first.fg, Rgba::RED);
        assert_eq!(second.fg, Rgba::RED);
        Ok(())
    }

    #[test]
    fn text_range_reads_chars_and_clamps() -> TestResult {
        let buffer = TextBuffer::with_text("hello");
        assert_eq!(buffer.text_range(1, 3), "el");
        assert_eq!(buffer.text_range(3, 1), "");
        assert_eq!(buffer.text_range(3, 99), "lo");
        assert_eq!(buffer.text_range(0, 5), "hello");
        Ok(())
    }

    #[test]
    fn highlight_count_counts_line_highlights_until_cleared() -> TestResult {
        let mut buffer = TextBuffer::new();
        buffer.set_styled_text(&[
            StyledChunk::new("ab\n", Style::fg(Rgba::GREEN)),
            StyledChunk::new("cd", Style::NONE),
        ]);
        assert_eq!(buffer.to_string(), "ab\ncd");
        assert_eq!(buffer.highlight_count(), 0);

        let style = Style::fg(Rgba::RED);
        buffer.add_highlight_line(0, 0, 1, style, 1, None);
        buffer.add_highlight_line(0, 1, 2, style, 1, None);
        buffer.add_highlight_line(1, 0, 2, style, 1, None);
        assert_eq!(buffer.highlight_count(), 3);

        buffer.clear_highlights();
        assert_eq!(buffer.highlight_count(), 0);
        Ok(())
    }

    #[test]
    fn load_file_sets_the_text_and_a_missing_path_keeps_it() -> TestResult {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir().join(format!(
            "cellblit-load-file-{}-{nanos}.txt",
            std::process::id()
        ));

        let mut buffer = TextBuffer::with_text("old");
        assert!(buffer.load_file(&path).is_err());
        assert_eq!(buffer.to_string(), "old");

        std::fs::write(&path, "ab\ncd")?;
        let loaded = buffer.load_file(&path);
        let removed = std::fs::remove_file(&path);
        loaded?;
        removed?;
        assert_eq!(buffer.to_string(), "ab\ncd");
        assert_eq!(buffer.len_lines(), 2);
        assert!(!path.exists());
        Ok(())
    }

    #[test]
    fn effective_tab_width_and_display_len_respect_wide_chars_and_tabs() {
        let mut buffer = TextBuffer::with_text("界\n\ta");
        assert_eq!(buffer.effective_tab_width(), 4);
        // Line 0 "界" (2 cells) + newline (1 cell) + Line 1 "\ta" (4 + 1 = 5 cells) = 8.
        assert_eq!(buffer.display_len(), 8);
        // Negative control: len_chars counts 4 scalar values, not display cells.
        assert_eq!(buffer.len_chars(), 4);

        buffer.set_tab_width(2);
        assert_eq!(buffer.effective_tab_width(), 2);
        assert_eq!(buffer.display_len(), 6);

        // Negative control: tab width 0 clamps to 1 in effective_tab_width.
        buffer.set_tab_width(0);
        assert_eq!(buffer.effective_tab_width(), 1);
        assert_eq!(buffer.display_len(), 5);

        assert_eq!(TextBuffer::new().display_len(), 0);
    }

    #[test]
    fn truncate_line_preserves_graphemes_and_rejects_out_of_bounds() -> TestResult {
        let mut buffer = TextBuffer::with_text("hello\n界界\nab\tcd");
        buffer.set_tab_width(4);

        assert_eq!(buffer.truncate_line(0, 10), Some("hello".to_string()));
        assert_eq!(buffer.truncate_line(0, 5), Some("hello".to_string()));
        assert_eq!(buffer.truncate_line(0, 4), Some("hel…".to_string()));
        assert_eq!(buffer.truncate_line(0, 1), Some("…".to_string()));
        assert_eq!(buffer.truncate_line(0, 0), Some(String::new()));

        // Wide glyphs are never split across the truncation budget.
        assert_eq!(buffer.truncate_line(1, 3), Some("界…".to_string()));
        assert_eq!(buffer.truncate_line(1, 2), Some("…".to_string()));

        // Tab expands from col 2 to col 4, leaving 1 cell for the ellipsis at max_width 5.
        assert_eq!(buffer.truncate_line(2, 5), Some("ab\t…".to_string()));

        // Negative control: out-of-bounds line index returns None.
        assert_eq!(buffer.truncate_line(3, 10), None);
        Ok(())
    }
}
