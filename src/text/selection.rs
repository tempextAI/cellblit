//! Shared selection expansion rules for text views and editors.

use crate::text::{SelectionOccupancy, TextBuffer};

/// How a selection grows from its endpoints (upstream `SelectionBehavior`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SelectionBehavior {
    /// Select from cell to cell (a press and drag).
    #[default]
    Cell,
    /// Grow both ends to whole words (a double click).
    Word,
    /// Grow both ends to whole logical lines (a triple click).
    Line,
}

#[derive(Clone, Copy)]
struct SelectionGrapheme {
    start: usize,
    end: usize,
    first: char,
    is_break: bool,
}

/// The number of characters in the zero-width prefix of the logical line that
/// starts at character offset `line_start`.
///
/// The prefix is the run of non-control characters that take no cells
/// (U+200B, U+FEFF, U+2060, a lone U+200D, a combining mark with no base),
/// as upstream 64fd506e (#1681) skips it. It counts only when a character
/// that is not a line break follows it; otherwise the result is 0.
pub fn zero_width_prefix_len(buffer: &TextBuffer, line_start: usize) -> usize {
    let rope = buffer.rope();
    if line_start >= rope.len_chars() {
        return 0;
    }
    let Some(line) = rope.line(rope.char_to_line(line_start)) else {
        return 0;
    };
    let method = buffer.width_method();
    let mut chars = line.chars().peekable();
    let mut length = 0;
    while let Some(&ch) = chars.peek() {
        let mut utf8 = [0u8; 4];
        let width = crate::text::view::cluster_width(ch.encode_utf8(&mut utf8), method, false);
        if ch.is_control() || width != 0 {
            break;
        }
        length += 1;
        chars.next();
    }
    match chars.peek() {
        Some('\n' | '\r') | None => 0,
        Some(_) => length,
    }
}

/// The number of leading zero-width non-control characters at the start of the
/// logical line starting at `line_start`, including lines that hold only
/// zero-width characters (upstream PR #2193).
pub fn line_leading_zero_width_len(buffer: &TextBuffer, line_start: usize) -> usize {
    let rope = buffer.rope();
    if line_start >= rope.len_chars() {
        return 0;
    }
    let Some(line) = rope.line(rope.char_to_line(line_start)) else {
        return 0;
    };
    let method = buffer.width_method();
    let mut length = 0;
    for ch in line.chars() {
        let mut utf8 = [0u8; 4];
        let width = crate::text::view::cluster_width(ch.encode_utf8(&mut utf8), method, false);
        if ch.is_control() || width != 0 {
            break;
        }
        length += 1;
    }
    length
}

/// The graphemes of the logical line that holds `offset`, with character
/// offsets into the whole buffer.
///
/// Word and cell expansion never cross a line break, so one line is all a
/// lookup needs; reading the whole buffer on every step made a word drag
/// over a long document quadratic.
fn line_graphemes(buffer: &TextBuffer, offset: usize) -> Vec<SelectionGrapheme> {
    let rope = buffer.rope();
    let offset = offset.min(rope.len_chars());
    let line_index = rope.char_to_line(offset);
    let Some(line) = rope.line(line_index) else {
        return Vec::new();
    };
    let text = line.to_string();
    let mut char_start = rope.line_to_char(line_index);
    // A zero-width prefix is classified by the first character that takes
    // cells, as upstream does since 64fd506e.
    let prefix_end = char_start + zero_width_prefix_len(buffer, char_start);
    let prefix_class = text.chars().nth(prefix_end - char_start);
    crate::unicode::graphemes_with_method(&text, buffer.width_method())
        .filter_map(|grapheme| {
            let first = grapheme.chars().next()?;
            let end = char_start + grapheme.chars().count();
            let class = match prefix_class {
                Some(visible) if end <= prefix_end => visible,
                _ => first,
            };
            let item = SelectionGrapheme {
                start: char_start,
                end,
                first: class,
                is_break: matches!(first, '\n' | '\r'),
            };
            char_start = end;
            Some(item)
        })
        .collect()
}

/// The grapheme that contains `offset`, or `None` at or past the text end.
fn grapheme_at(buffer: &TextBuffer, offset: usize) -> Option<SelectionGrapheme> {
    if offset >= buffer.len_chars() {
        return None;
    }
    line_graphemes(buffer, offset)
        .into_iter()
        .find(|item| offset >= item.start && offset < item.end)
}

/// The grapheme that ends at or contains `offset - 1`.
fn grapheme_before(buffer: &TextBuffer, offset: usize) -> Option<SelectionGrapheme> {
    grapheme_at(buffer, offset.checked_sub(1)?)
}

fn is_word_boundary(ch: char) -> bool {
    matches!(
        ch,
        ' ' | '\t'
            | '\''
            | '"'
            | '│'
            | '`'
            | '|'
            | ':'
            | ';'
            | ','
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '<'
            | '>'
            | '$'
    )
}

/// Return the upstream word-selection range containing `offset`.
#[must_use]
pub fn word_range_at(buffer: &TextBuffer, offset: usize) -> Option<(usize, usize)> {
    if offset >= buffer.len_chars() {
        return None;
    }
    let graphemes = line_graphemes(buffer, offset);
    let index = graphemes
        .iter()
        .position(|item| offset >= item.start && offset < item.end)?;
    let current = graphemes[index];
    if current.is_break {
        return None;
    }

    let boundary = is_word_boundary(current.first);
    let mut start_index = index;
    while start_index > 0 {
        let previous = graphemes[start_index - 1];
        if previous.is_break || is_word_boundary(previous.first) != boundary {
            break;
        }
        start_index -= 1;
    }

    let mut end_index = index + 1;
    while let Some(next) = graphemes.get(end_index) {
        if next.is_break || is_word_boundary(next.first) != boundary {
            break;
        }
        end_index += 1;
    }

    Some((graphemes[start_index].start, graphemes[end_index - 1].end))
}

fn word_range_between(buffer: &TextBuffer, from: usize, toward: usize) -> Option<(usize, usize)> {
    let text_end = buffer.len_chars();
    let mut offset = from.min(text_end);
    let limit = toward.min(text_end);

    if offset <= limit {
        while offset <= limit {
            if let Some(range) = word_range_at(buffer, offset) {
                return Some(range);
            }
            let next = grapheme_at(buffer, offset)?;
            if next.end <= offset {
                return None;
            }
            offset = next.end;
        }
        return None;
    }

    loop {
        if let Some(range) = word_range_at(buffer, offset) {
            return Some(range);
        }
        if offset <= limit {
            return None;
        }
        let previous = grapheme_before(buffer, offset)?;
        if previous.start >= offset {
            return None;
        }
        offset = previous.start;
    }
}

/// Return the whitespace-trimmed logical line containing `offset`.
#[must_use]
pub fn line_range_at(buffer: &TextBuffer, offset: usize) -> Option<(usize, usize)> {
    let rope = buffer.rope();
    let text_end = rope.len_chars();
    if offset > text_end {
        return None;
    }
    let line_index = rope.char_to_line(offset);
    let line_start = rope.line_to_char(line_index);
    let line = rope.line(line_index)?;
    let mut line_len = line.len_chars();
    while line_len > 0 && matches!(line.char(line_len - 1), '\n' | '\r') {
        line_len -= 1;
    }
    let line_end = line_start + line_len;
    let prefix = zero_width_prefix_len(buffer, line_start);
    let mut first_content = None;
    let mut last_content_end = line_start;
    for (index, ch) in line.chars().take(line_len).enumerate() {
        if index >= prefix && !matches!(ch, ' ' | '\t') {
            // A prefix directly before content stays in the line.
            let start = if index == prefix {
                line_start
            } else {
                line_start + index
            };
            first_content.get_or_insert(start);
            last_content_end = line_start + index + 1;
        }
    }
    Some(first_content.map_or((line_start, line_end), |start| (start, last_content_end)))
}

fn union_ranges(
    left: Option<(usize, usize)>,
    right: Option<(usize, usize)>,
) -> Option<(usize, usize)> {
    match (left, right) {
        (Some(left), Some(right)) => Some((left.0.min(right.0), left.1.max(right.1))),
        (Some(range), None) | (None, Some(range)) => Some(range),
        (None, None) => None,
    }
}

fn cell_range(
    buffer: &TextBuffer,
    anchor: usize,
    focus: usize,
    occupancy: SelectionOccupancy,
) -> (usize, usize) {
    let text_end = buffer.len_chars();
    let anchor = anchor.min(text_end);
    let focus = focus.min(text_end);
    if anchor == focus {
        return (anchor, anchor);
    }
    let mut start = anchor.min(focus);
    let mut end = anchor.max(focus);
    if let Some(item) = grapheme_at(buffer, start) {
        start = item.start;
    }
    if let Some(item) = grapheme_at(buffer, end) {
        if !item.is_break && (occupancy == SelectionOccupancy::Cell || item.start < end) {
            end = item.end;
        }
    }
    (start.min(text_end), end.min(text_end))
}

/// Expand stored selection endpoints according to `behavior`.
#[must_use]
pub fn selection_range_for(
    buffer: &TextBuffer,
    anchor: usize,
    focus: usize,
    behavior: SelectionBehavior,
    occupancy: SelectionOccupancy,
) -> Option<(usize, usize)> {
    match behavior {
        SelectionBehavior::Cell => Some(cell_range(buffer, anchor, focus, occupancy)),
        SelectionBehavior::Word => union_ranges(
            word_range_between(buffer, anchor, focus),
            word_range_between(buffer, focus, anchor),
        )
        .or_else(|| Some(cell_range(buffer, anchor, focus, occupancy))),
        SelectionBehavior::Line => {
            union_ranges(line_range_at(buffer, anchor), line_range_at(buffer, focus))
        }
    }
}
