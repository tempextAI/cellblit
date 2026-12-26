//! Conversions between character offsets and line and column positions of an
//! [`EditBuffer`], as upstream's `edit-buffer.ts` has `offsetToPosition`,
//! `positionToOffset` and `getLineStartOffset`.
//!
//! Offsets and columns count characters. Upstream computes these in its
//! native library, whose rules are not in the TypeScript source, so each
//! method states the rule it follows past the ends of the text.

use super::EditBuffer;
use super::measure::effective_tab_width;
use crate::text::view::cluster_width;
use crate::unicode::WidthMethod;

impl EditBuffer {
    /// The line and column of a character offset, as upstream's
    /// `offsetToPosition`. The result is `(row, col)`; the column counts
    /// characters from the start of the line.
    ///
    /// The offset just past the last character is a valid position. An
    /// offset beyond it gives `None`.
    #[must_use]
    pub fn offset_to_position(&self, offset: usize) -> Option<(usize, usize)> {
        let rope = self.buffer.rope();
        if offset > rope.len_chars() {
            return None;
        }
        let row = rope.char_to_line(offset);
        Some((row, offset - rope.line_to_char(row)))
    }

    /// The character offset of a line and column position, as upstream's
    /// `positionToOffset`. Columns count characters.
    ///
    /// A line past the last one gives the last line, and a column past the
    /// line's end, before its line break, gives that end. This is the same
    /// rule as [`EditBuffer::text_range_by_coords`].
    #[must_use]
    pub fn position_to_offset(&self, row: usize, col: usize) -> usize {
        self.offset_at(row, col)
    }

    /// The character offset where a line starts, as upstream's
    /// `getLineStartOffset`.
    ///
    /// A line past the last one gives the start of the last line, so the
    /// result equals `position_to_offset(row, 0)`.
    #[must_use]
    pub fn line_start_offset(&self, row: usize) -> usize {
        self.offset_at(row, 0)
    }

    /// Convert a UTF-8 byte index in the buffer's text into a display cell
    /// offset using the buffer's live width settings (upstream
    /// `EditBuffer.stringIndexToCellOffset`, PR #2110).
    ///
    /// Does not move the cursor. Counts each LF, CR, or CRLF line break as one
    /// cell, counts each tab using the buffer's effective tab width, applies
    /// control notation when enabled, rounds any byte index inside a
    /// multi-byte scalar or multi-codepoint grapheme cluster down to the start
    /// of its grapheme, and clamps indices at or past the end to the total
    /// display cell length.
    #[must_use]
    pub fn string_index_to_cell_offset(&self, byte_index: usize) -> usize {
        let text = self.text();
        let method = self.buffer().width_method();
        let tab_width = effective_tab_width(Some(self.buffer().tab_width()));
        let notation = self.buffer().control_notation();
        byte_index_to_cell_offset(&text, byte_index, method, tab_width, notation)
    }

    /// Convert a display cell offset into a UTF-8 byte index in the buffer's
    /// text using the buffer's live width settings (upstream
    /// `EditBuffer.cellOffsetToStringIndex`, PR #2110).
    ///
    /// Does not move the cursor. Counts each LF, CR, or CRLF line break as one
    /// cell, counts each tab using the buffer's effective tab width, applies
    /// control notation when enabled, rounds any cell offset inside a
    /// multi-cell grapheme or tab down to the start byte of that grapheme, and
    /// clamps offsets at or past the end to the text's byte length.
    #[must_use]
    pub fn cell_offset_to_string_index(&self, cell_offset: usize) -> usize {
        let text = self.text();
        let method = self.buffer().width_method();
        let tab_width = effective_tab_width(Some(self.buffer().tab_width()));
        let notation = self.buffer().control_notation();
        cell_offset_to_byte_index(&text, cell_offset, method, tab_width, notation)
    }
}

fn grapheme_cell_width(
    grapheme: &str,
    method: WidthMethod,
    tab_width: usize,
    notation: bool,
) -> usize {
    if grapheme == "\t" {
        tab_width
    } else {
        cluster_width(grapheme, method, notation)
    }
}

fn byte_index_to_cell_offset(
    text: &str,
    byte_index: usize,
    method: WidthMethod,
    tab_width: usize,
    notation: bool,
) -> usize {
    if byte_index == 0 {
        return 0;
    }
    let mut cell = 0usize;
    let mut base_byte = 0usize;
    let mut remaining = text;

    loop {
        let break_start = remaining.find(['\r', '\n']).unwrap_or(remaining.len());
        let line = &remaining[..break_start];
        let mut line_byte = 0usize;
        for grapheme in crate::unicode::graphemes_with_method(line, method) {
            let next_byte = base_byte + line_byte + grapheme.len();
            if byte_index < next_byte {
                return cell;
            }
            cell = cell.saturating_add(grapheme_cell_width(grapheme, method, tab_width, notation));
            line_byte += grapheme.len();
        }
        base_byte += break_start;
        if break_start == remaining.len() {
            return cell;
        }
        let break_len = usize::from(remaining[break_start..].starts_with("\r\n")) + 1;
        if byte_index < base_byte + break_len {
            return cell;
        }
        cell = cell.saturating_add(1);
        base_byte += break_len;
        remaining = &remaining[break_start + break_len..];
    }
}

fn cell_offset_to_byte_index(
    text: &str,
    cell_offset: usize,
    method: WidthMethod,
    tab_width: usize,
    notation: bool,
) -> usize {
    let mut cell = 0usize;
    let mut base_byte = 0usize;
    let mut remaining = text;

    loop {
        let break_start = remaining.find(['\r', '\n']).unwrap_or(remaining.len());
        let line = &remaining[..break_start];
        let mut line_byte = 0usize;
        for grapheme in crate::unicode::graphemes_with_method(line, method) {
            let start_byte = base_byte + line_byte;
            let width = grapheme_cell_width(grapheme, method, tab_width, notation);
            let next_cell = cell.saturating_add(width);
            if cell_offset < next_cell {
                return start_byte;
            }
            cell = next_cell;
            line_byte += grapheme.len();
        }
        base_byte += break_start;
        if break_start == remaining.len() {
            return text.len();
        }
        let next_cell = cell.saturating_add(1);
        if cell_offset < next_cell {
            return base_byte;
        }
        cell = next_cell;
        let break_len = usize::from(remaining[break_start..].starts_with("\r\n")) + 1;
        base_byte += break_len;
        remaining = &remaining[break_start + break_len..];
    }
}

#[cfg(test)]
mod tests {
    use super::EditBuffer;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn offset_to_position_maps_offsets_to_rows_and_columns() -> TestResult {
        let eb = EditBuffer::with_text("ab\ncd");
        let start = eb.offset_to_position(0).ok_or("offset 0 has no position")?;
        assert_eq!(start, (0, 0));
        let second_line = eb.offset_to_position(3).ok_or("offset 3 has no position")?;
        assert_eq!(second_line, (1, 0));
        let end = eb.offset_to_position(5).ok_or("offset 5 has no position")?;
        assert_eq!(end, (1, 2));
        Ok(())
    }

    #[test]
    fn offset_to_position_is_none_past_the_end() -> TestResult {
        let eb = EditBuffer::with_text("ab\ncd");
        assert_eq!(eb.buffer().len_chars(), 5);
        let last = eb
            .offset_to_position(5)
            .ok_or("the end offset has no position")?;
        assert_eq!(last, (1, 2));
        assert_eq!(eb.offset_to_position(6), None);
        assert_eq!(eb.offset_to_position(usize::MAX), None);
        Ok(())
    }

    #[test]
    fn position_to_offset_maps_rows_and_columns_to_offsets() -> TestResult {
        let eb = EditBuffer::with_text("ab\ncd");
        assert_eq!(eb.position_to_offset(1, 1), 4);
        assert_eq!(eb.position_to_offset(0, 2), 2);
        let offset = eb.position_to_offset(1, 1);
        let back = eb
            .offset_to_position(offset)
            .ok_or("the offset of (1, 1) has no position")?;
        assert_eq!(back, (1, 1));
        Ok(())
    }

    #[test]
    fn line_start_offset_gives_the_first_offset_of_each_line() -> TestResult {
        let eb = EditBuffer::with_text("ab\ncd");
        assert_eq!(eb.line_start_offset(0), 0);
        assert_eq!(eb.line_start_offset(1), 3);
        let start = eb.line_start_offset(1);
        let end = eb.buffer().len_chars();
        let line = eb.text_range(start, end);
        assert_eq!(line, "cd");
        Ok(())
    }

    #[test]
    fn string_index_and_cell_offset_roundtrip_tabs_cjk_emoji_combining_and_newlines() {
        let mut eb = EditBuffer::with_text("ab\tcd");
        eb.buffer_mut().set_tab_width(2);
        eb.move_right();
        let before_cursor = eb.cursor();

        // Upstream #2110 example: in "ab\tcd" with tab width 2, 'd' is byte 4 / cell 5.
        assert_eq!(eb.string_index_to_cell_offset(4), 5);
        assert_eq!(eb.cell_offset_to_string_index(5), 4);
        // Interior cell of tab (cell 3) rounds down to start byte of tab (byte 2).
        assert_eq!(eb.cell_offset_to_string_index(3), 2);
        // Clamping past end matches measure_text / byte len.
        assert_eq!(
            eb.string_index_to_cell_offset(99),
            eb.measure_text("ab\tcd")
        );
        assert_eq!(eb.cell_offset_to_string_index(99), "ab\tcd".len());
        // Neither method moves the cursor.
        assert_eq!(eb.cursor(), before_cursor);

        // Negative control: changing live tab width changes the resulting cell offset.
        eb.buffer_mut().set_tab_width(4);
        assert_eq!(eb.string_index_to_cell_offset(4), 7);
        assert_eq!(eb.cell_offset_to_string_index(7), 4);

        // CJK, combining mark, ZWJ family emoji, LF, and CRLF.
        let sample = "a語e\u{0301}👨‍👩‍👧‍👦\nb\r\nc";
        let multi = EditBuffer::with_text(sample);
        // 'a'(0..1, cell 0), '語'(1..4, cells 1..3), 'é'(4..7, cell 3),
        // '👨‍👩‍👧‍👦'(7..32, cells 4..6), '\n'(32..33, cell 6),
        // 'b'(33..34, cell 7), '\r\n'(34..36, cell 8), 'c'(36..37, cell 9).
        assert_eq!(multi.string_index_to_cell_offset(1), 1);
        assert_eq!(multi.string_index_to_cell_offset(2), 1); // interior UTF-8 of 語
        assert_eq!(multi.string_index_to_cell_offset(3), 1); // interior UTF-8 of 語
        assert_eq!(multi.string_index_to_cell_offset(4), 3); // start of é
        assert_eq!(multi.string_index_to_cell_offset(5), 3); // combining mark interior
        assert_eq!(multi.string_index_to_cell_offset(7), 4); // start of ZWJ emoji
        assert_eq!(multi.string_index_to_cell_offset(12), 4); // interior of ZWJ emoji
        assert_eq!(multi.string_index_to_cell_offset(32), 6); // '\n'
        assert_eq!(multi.string_index_to_cell_offset(33), 7); // 'b'
        assert_eq!(multi.string_index_to_cell_offset(34), 8); // '\r' in CRLF
        assert_eq!(multi.string_index_to_cell_offset(35), 8); // '\n' inside CRLF rounds down
        assert_eq!(multi.string_index_to_cell_offset(36), 9); // 'c'
        assert_eq!(multi.string_index_to_cell_offset(sample.len()), 10);

        assert_eq!(multi.cell_offset_to_string_index(2), 1); // 2nd cell of 語 -> start of 語
        assert_eq!(multi.cell_offset_to_string_index(5), 7); // 2nd cell of ZWJ -> start of ZWJ
        assert_eq!(multi.cell_offset_to_string_index(6), 32); // '\n'
        assert_eq!(multi.cell_offset_to_string_index(8), 34); // CRLF start
        assert_eq!(multi.cell_offset_to_string_index(9), 36); // 'c'
        assert_eq!(multi.cell_offset_to_string_index(10), sample.len());
    }
}
