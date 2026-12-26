//! SIMD-optimized text searching and analysis.
//!
//! This module provides high-performance functions for finding:
//! - Line breaks (LF, CR, CRLF)
//! - Tab stops
//! - Word/wrap break points
//!
//! These functions use SIMD-optimized algorithms where available.

use unicode_segmentation::UnicodeSegmentation;

/// Result of a line break search.
#[derive(Clone, Debug, Default)]
pub struct LineBreakResult {
    /// Byte offsets where line breaks start.
    pub positions: Vec<usize>,
    /// Length of each line break (1 for LF/CR, 2 for CRLF).
    pub lengths: Vec<u8>,
}

/// Result of a tab stop search.
#[derive(Clone, Debug, Default)]
pub struct TabStopResult {
    /// Byte offsets where tabs occur.
    pub positions: Vec<usize>,
}

/// Result of a wrap break search.
#[derive(Clone, Debug, Default)]
pub struct WrapBreakResult {
    /// Byte offsets where wrapping can occur.
    pub positions: Vec<usize>,
    /// Type of break point (whitespace, punctuation, etc.).
    pub break_types: Vec<BreakType>,
}

/// Type of wrap break point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BreakType {
    /// Whitespace (space, tab).
    Whitespace,
    /// Punctuation that allows breaking after.
    Punctuation,
    /// Opening bracket/paren.
    OpenBracket,
    /// Closing bracket/paren.
    CloseBracket,
    /// Hyphen or dash.
    Hyphen,
}

/// Check if a string contains only ASCII characters.
///
/// This uses a fast SIMD-optimized check when the string is long enough.
/// For short strings, it falls back to byte-by-byte checking.
#[must_use]
#[inline]
pub fn is_ascii_only_fast(s: &str) -> bool {
    // Rust's str::is_ascii() is already well-optimized
    // and uses SIMD on supported platforms
    s.is_ascii()
}

/// Check if a string contains only printable ASCII (32-126).
///
/// This is useful for detecting strings that need no special Unicode handling.
#[must_use]
pub fn is_printable_ascii_only(s: &str) -> bool {
    s.bytes().all(|b| (32..=126).contains(&b))
}

/// Find all line breaks in a string.
///
/// Detects LF (`\n`), CR (`\r`), and CRLF (`\r\n`) sequences.
/// Returns positions and lengths of each line break.
#[must_use]
pub fn find_line_breaks(text: &str) -> LineBreakResult {
    let mut result = LineBreakResult::default();
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        match bytes[i] {
            b'\n' => {
                result.positions.push(i);
                result.lengths.push(1);
                i += 1;
            }
            b'\r' => {
                // Check for CRLF
                if i + 1 < len && bytes[i + 1] == b'\n' {
                    result.positions.push(i);
                    result.lengths.push(2);
                    i += 2;
                } else {
                    result.positions.push(i);
                    result.lengths.push(1);
                    i += 1;
                }
            }
            _ => i += 1,
        }
    }

    result
}

/// Find all tab characters in a string.
///
/// Returns byte offsets of each tab character.
#[must_use]
pub fn find_tab_stops(text: &str) -> TabStopResult {
    let mut result = TabStopResult::default();

    for (i, b) in text.bytes().enumerate() {
        if b == b'\t' {
            result.positions.push(i);
        }
    }

    result
}

/// Find all potential wrap break points in a string.
///
/// Identifies positions where text can be wrapped:
/// - After whitespace
/// - After punctuation
/// - After hyphens
/// - Around brackets
#[must_use]
pub fn find_wrap_breaks(text: &str) -> WrapBreakResult {
    let mut result = WrapBreakResult::default();

    for (i, ch) in text.char_indices() {
        let break_type = match ch {
            ' ' | '\t' => Some(BreakType::Whitespace),
            // ASCII punctuation plus CJK/fullwidth punctuation that allows
            // breaking after it. Mirrors upstream `isUnicodeWrapBreak`
            // (anomalyco/opentui 9fe5ac6b, extended by PR #1226 with 27 more
            // codepoints: curly quotes, CJK brackets, and fullwidth marks).
            '.' | ',' | ';' | ':' | '!' | '?' | '\u{2018}' | '\u{2019}' | '\u{201C}'
            | '\u{201D}' | '\u{3001}' | '\u{3002}' | '\u{FF01}' | '\u{FF0C}' | '\u{FF0E}'
            | '\u{FF1A}' | '\u{FF1B}' | '\u{FF1F}' | '\u{FF5C}' => Some(BreakType::Punctuation),
            '(' | '[' | '{' | '<' | '\u{3008}' | '\u{300A}' | '\u{300C}' | '\u{300E}'
            | '\u{3010}' | '\u{3014}' | '\u{3016}' | '\u{FF08}' | '\u{FF3B}' | '\u{FF5B}' => {
                Some(BreakType::OpenBracket)
            }
            ')' | ']' | '}' | '>' | '\u{3009}' | '\u{300B}' | '\u{300D}' | '\u{300F}'
            | '\u{3011}' | '\u{3015}' | '\u{3017}' | '\u{FF09}' | '\u{FF3D}' | '\u{FF5D}' => {
                Some(BreakType::CloseBracket)
            }
            '-' | '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' => {
                Some(BreakType::Hyphen)
            }
            _ => None,
        };

        if let Some(bt) = break_type {
            result.positions.push(i + ch.len_utf8());
            result.break_types.push(bt);
        }
    }

    result
}

/// Find the byte position to wrap text at a given column width.
///
/// Returns the byte offset where wrapping should occur, preferring
/// word boundaries when possible.
#[must_use]
pub fn find_wrap_position(text: &str, max_columns: u32, tab_width: u8) -> Option<usize> {
    if text.is_empty() || max_columns == 0 {
        return None;
    }

    // Ensure tab_width is at least 1 to prevent division by zero.
    let tab_width = u32::from(tab_width).max(1);

    let mut col = 0u32;
    let mut last_break = None;
    let mut last_break_col = 0u32;

    let graphemes: Vec<(usize, &str)> = text.grapheme_indices(true).collect();
    for (idx, &(byte_idx, grapheme)) in graphemes.iter().enumerate() {
        let width = if grapheme == "\t" {
            tab_width - (col % tab_width)
        } else {
            crate::unicode::text_width(grapheme)
        };

        // Check if this is a potential break point. Non-whitespace punctuation
        // breaks must not separate closing punctuation from the preceding word
        // or punctuation (upstream PR #2109).
        if let Some(ch) = grapheme.chars().next() {
            let allow_break = if ch.is_whitespace() {
                true
            } else if is_break_char(ch) {
                !graphemes
                    .get(idx + 1)
                    .and_then(|&(_, next)| next.chars().next())
                    .is_some_and(is_line_closing_punctuation)
            } else {
                false
            };
            if allow_break {
                last_break = Some(byte_idx + grapheme.len());
                last_break_col = col.saturating_add(width);
            }
        }

        // A character-width override can make `width` as large as
        // `u32::MAX`, so the column saturates instead of overflowing.
        col = col.saturating_add(width);

        // If we've exceeded the width
        if col > max_columns {
            // Prefer breaking at last word boundary if we have one
            // and it's not too far back
            if let Some(break_pos) = last_break {
                if last_break_col >= max_columns / 2 {
                    return Some(break_pos);
                }
            }
            // Otherwise break at current position
            return Some(byte_idx);
        }
    }

    // Text fits within max_columns
    None
}

/// Check if a character is a potential break point.
fn is_break_char(ch: char) -> bool {
    matches!(
        ch,
        '.' | ',' | ';' | ':' | '!' | '?' | '-' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>'
    ) || is_cjk_wrap_break_punct(ch)
}

/// CJK and fullwidth punctuation that permits a soft wrap after it.
///
/// Ports upstream `isUnicodeWrapBreak` (anomalyco/opentui): the original six
/// codepoints (U+3001, U+3002, U+FF01, U+FF0C, U+FF1A, U+FF1F) plus the 27
/// added by PR #1226 across General Punctuation (curly quotes), CJK Symbols
/// and Punctuation (bracket pairs), and Halfwidth and Fullwidth Forms.
#[must_use]
pub const fn is_cjk_wrap_break_punct(ch: char) -> bool {
    matches!(
        ch,
        // General Punctuation: curly quotes.
        '\u{2018}' | '\u{2019}' | '\u{201C}' | '\u{201D}'
        // CJK Symbols and Punctuation: comma, full stop, bracket pairs.
        | '\u{3001}' | '\u{3002}'
        | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{3017}'
        // Halfwidth and Fullwidth Forms.
        | '\u{FF01}' | '\u{FF08}' | '\u{FF09}' | '\u{FF0C}' | '\u{FF0E}'
        | '\u{FF1A}' | '\u{FF1B}' | '\u{FF1F}' | '\u{FF3B}' | '\u{FF3D}'
        | '\u{FF5B}' | '\u{FF5C}' | '\u{FF5D}'
    )
}

/// Check if a codepoint belongs to a CJK word run (Han, kana, or Hangul).
///
/// Ports upstream `isCjkWordCodepoint` (anomalyco/opentui `utf8.zig`).
#[must_use]
pub const fn is_cjk_word_char(ch: char) -> bool {
    matches!(ch,
        // Han ideographs.
        '\u{3400}'..='\u{4DBF}'
        | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}'
        | '\u{20000}'..='\u{2A6DF}'
        | '\u{2A700}'..='\u{2EE5D}'
        | '\u{2F800}'..='\u{2FA1F}'
        // Hiragana and katakana.
        | '\u{3040}'..='\u{309F}'
        | '\u{30A0}'..='\u{30FF}'
        | '\u{31F0}'..='\u{31FF}'
        | '\u{FF66}'..='\u{FF9D}'
        // Hangul.
        | '\u{1100}'..='\u{11FF}'
        | '\u{3130}'..='\u{318F}'
        | '\u{A960}'..='\u{A97F}'
        | '\u{AC00}'..='\u{D7FF}'
    )
}

const fn is_ascii_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

/// True when `ch` is closing punctuation that must stay attached to the
/// preceding word or punctuation when wrapping lines (upstream PR #2109).
#[must_use]
pub const fn is_line_closing_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '.' | ','
            | ';'
            | ':'
            | '!'
            | '?'
            | ')'
            | ']'
            | '}'
            | '\u{00BB}'
            | '\u{2019}'
            | '\u{201D}'
            | '\u{203A}'
            | '\u{3001}'
            | '\u{3002}'
            | '\u{3009}'
            | '\u{300B}'
            | '\u{300D}'
            | '\u{300F}'
            | '\u{3011}'
            | '\u{3015}'
            | '\u{3017}'
            | '\u{FF01}'
            | '\u{FF09}'
            | '\u{FF0C}'
            | '\u{FF0E}'
            | '\u{FF1A}'
            | '\u{FF1B}'
            | '\u{FF1F}'
            | '\u{FF3D}'
            | '\u{FF5D}'
    )
}

/// True when a soft wrap may occur between two adjacent graphemes.
///
/// `current` ends the candidate line; `next` would start the following line.
/// Ports the upstream line-wrap break model (anomalyco/opentui PR #1143 with
/// the PR #1226 punctuation list, resolving issue #1183, and PR #2109 keeping
/// closing punctuation attached):
/// - a wrap may NOT occur before closing punctuation;
/// - a wrap may occur after CJK wrap-break punctuation;
/// - a wrap may occur between any two CJK word characters;
/// - a wrap may occur at a CJK/ASCII word-run transition;
/// - a wrap may NOT occur between a CJK character and following punctuation,
///   so marks like U+3002 never start a line.
///
/// Whitespace breaks are handled separately by callers.
#[must_use]
pub fn allows_wrap_break_between(current: &str, next: &str) -> bool {
    let Some(c) = current.chars().next() else {
        return false;
    };
    let Some(n) = next.chars().next() else {
        return false;
    };

    if is_line_closing_punctuation(n) {
        return false;
    }

    if is_cjk_wrap_break_punct(c) {
        return true;
    }

    let c_cjk = is_cjk_word_char(c);
    let n_cjk = is_cjk_word_char(n);
    if c_cjk && n_cjk {
        return true;
    }

    (c_cjk && is_ascii_word_char(n)) || (is_ascii_word_char(c) && n_cjk)
}

/// Find position by column width.
///
/// Returns the byte offset of the grapheme at or just before the specified column.
#[must_use]
pub fn find_position_by_width(text: &str, target_column: u32, tab_width: u8) -> usize {
    if text.is_empty() || target_column == 0 {
        return 0;
    }

    // Ensure tab_width is at least 1 to prevent division by zero.
    let tab_width = u32::from(tab_width).max(1);

    let mut col = 0u32;

    for (byte_idx, grapheme) in text.grapheme_indices(true) {
        let width = if grapheme == "\t" {
            tab_width - (col % tab_width)
        } else {
            crate::unicode::text_width(grapheme)
        };

        // A character-width override can make `width` as large as
        // `u32::MAX`, so the column saturates instead of overflowing.
        if col.saturating_add(width) > target_column {
            return byte_idx;
        }

        col = col.saturating_add(width);

        if col >= target_column {
            return byte_idx + grapheme.len();
        }
    }

    text.len()
}

/// Find position by column width, honoring the active width model.
///
/// Each grapheme cluster's width comes from [`crate::unicode::text_width`],
/// so the cut agrees with the active [`crate::unicode::WidthMethod`], any
/// per-thread [`crate::unicode::WidthProfile`], and any character-width
/// override — the same width model [`crate::unicode::text_width`] and
/// [`crate::buffer::OptimizedBuffer::draw_text_aligned`] use.
///
/// [`find_position_by_width`], [`find_wrap_position`],
/// [`get_prev_grapheme_start`] and [`calculate_text_width`] in this module
/// use the same width model, so this function now returns what
/// [`find_position_by_width`] returns.
///
/// Returns the byte offset of the grapheme at or just before the specified
/// column.
#[must_use]
pub fn find_position_by_display_width(text: &str, target_column: u32, tab_width: u8) -> usize {
    if text.is_empty() || target_column == 0 {
        return 0;
    }

    // Ensure tab_width is at least 1 to prevent division by zero.
    let tab_width = u32::from(tab_width).max(1);

    let mut col = 0u32;

    for (byte_idx, grapheme) in text.grapheme_indices(true) {
        let width = if grapheme == "\t" {
            tab_width - (col % tab_width)
        } else {
            crate::unicode::text_width(grapheme)
        };

        // A character-width override can make `width` as large as
        // `u32::MAX`, so the column saturates instead of overflowing.
        if col.saturating_add(width) > target_column {
            return byte_idx;
        }

        col = col.saturating_add(width);

        if col >= target_column {
            return byte_idx + grapheme.len();
        }
    }

    text.len()
}

/// Get the previous grapheme start position.
///
/// Returns the byte offset and width of the grapheme before the given position.
#[must_use]
pub fn get_prev_grapheme_start(
    text: &str,
    byte_offset: usize,
    tab_width: u8,
) -> Option<(usize, u32)> {
    if byte_offset == 0 || text.is_empty() {
        return None;
    }

    // Ensure tab_width is at least 1 to prevent division by zero.
    let tab_width = u32::from(tab_width).max(1);

    // `byte_offset.min(text.len())` only guards length, not char boundary;
    // an offset that lands inside a multi-byte character would panic on
    // the slice below. Round down to the nearest valid boundary instead.
    let mut end = byte_offset.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let prefix = &text[..end];
    let graphemes: Vec<_> = prefix.grapheme_indices(true).collect();

    if graphemes.is_empty() {
        return None;
    }

    let (start, grapheme) = graphemes.last()?;
    let width = if *grapheme == "\t" {
        // Calculate tab width at this position
        let mut col = 0u32;
        for (_, g) in &graphemes[..graphemes.len() - 1] {
            if *g == "\t" {
                col = col.saturating_add(tab_width - (col % tab_width));
            } else {
                col = col.saturating_add(crate::unicode::text_width(g));
            }
        }
        tab_width - (col % tab_width)
    } else {
        crate::unicode::text_width(grapheme)
    };

    Some((*start, width))
}

/// Calculate text width in columns.
///
/// Tabs advance to the next multiple of `tab_width`; every other grapheme
/// cluster takes its [`crate::unicode::text_width`].
#[must_use]
pub fn calculate_text_width(text: &str, tab_width: u8) -> u32 {
    if text.is_empty() {
        return 0;
    }

    // Ensure tab_width is at least 1 to prevent division by zero.
    let tab_width = u32::from(tab_width).max(1);

    let mut col = 0u32;

    for grapheme in text.graphemes(true) {
        if grapheme == "\t" {
            col = col.saturating_add(tab_width - (col % tab_width));
        } else {
            col = col.saturating_add(crate::unicode::text_width(grapheme));
        }
    }

    col
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_ascii_only_fast() {
        assert!(is_ascii_only_fast("hello world"));
        assert!(is_ascii_only_fast(""));
        assert!(!is_ascii_only_fast("héllo"));
        assert!(!is_ascii_only_fast("hello 🌍"));
    }

    #[test]
    fn test_is_printable_ascii_only() {
        assert!(is_printable_ascii_only("hello world"));
        assert!(is_printable_ascii_only(""));
        assert!(!is_printable_ascii_only("hello\tworld")); // tab is not printable
        assert!(!is_printable_ascii_only("hello\nworld")); // newline is not printable
    }

    #[test]
    fn test_find_line_breaks() {
        let result = find_line_breaks("a\nb\r\nc\rd");
        assert_eq!(result.positions, vec![1, 3, 6]);
        assert_eq!(result.lengths, vec![1, 2, 1]);
    }

    #[test]
    fn test_find_line_breaks_empty() {
        let result = find_line_breaks("");
        assert!(
            result.positions.is_empty(),
            "expected empty, got {:?}",
            result.positions
        );
    }

    #[test]
    fn test_find_tab_stops() {
        let result = find_tab_stops("a\tb\tc");
        assert_eq!(result.positions, vec![1, 3]);
    }

    #[test]
    fn test_find_wrap_breaks() {
        let result = find_wrap_breaks("hello, world!");
        assert!(!result.positions.is_empty(), "expected a non-empty value");
        assert!(result.break_types.contains(&BreakType::Whitespace));
        assert!(result.break_types.contains(&BreakType::Punctuation));
    }

    #[test]
    fn test_find_wrap_breaks_cjk_punctuation() {
        // CJK/fullwidth punctuation must be treated as break-after points
        // (anomalyco/opentui 9fe5ac6b). Previously this set was ASCII-only.
        for cp in [
            '\u{3001}', '\u{3002}', '\u{FF01}', '\u{FF0C}', '\u{FF1A}', '\u{FF1F}',
        ] {
            // is_break_char drives find_wrap_position.
            assert!(
                is_break_char(cp),
                "U+{:04X} should be a break char",
                cp as u32
            );

            // find_wrap_breaks should classify it as Punctuation, breaking after it.
            let s = format!("a{cp}b");
            let result = find_wrap_breaks(&s);
            assert!(
                result.break_types.contains(&BreakType::Punctuation),
                "U+{:04X} should yield a punctuation wrap break",
                cp as u32
            );
            // Break position is immediately after the multi-byte char.
            let expected = 'a'.len_utf8() + cp.len_utf8();
            assert!(
                result.positions.contains(&expected),
                "U+{:04X} should break after the char at byte {expected}",
                cp as u32
            );
        }
    }

    #[test]
    fn test_find_wrap_breaks_pr1226_punctuation_tables() {
        // Port of upstream PR #1226 test vectors (utf8_test.zig): each of the
        // 27 added codepoints must yield a wrap break. Upstream records the
        // break AT the punctuation char and its consumer includes the char in
        // the line; we record the equivalent break-after byte offset directly.
        let pairs: &[(&str, char, Option<char>)] = &[
            // General Punctuation.
            ("你好‘世界’", '\u{2018}', Some('\u{2019}')),
            ("你好“世界”", '\u{201C}', Some('\u{201D}')),
            // CJK Symbols and Punctuation.
            ("你好、世界", '\u{3001}', None),
            ("你好。世界", '\u{3002}', None),
            ("你好〈世界〉", '\u{3008}', Some('\u{3009}')),
            ("你好《世界》", '\u{300A}', Some('\u{300B}')),
            ("你好「世界」", '\u{300C}', Some('\u{300D}')),
            ("你好『世界』", '\u{300E}', Some('\u{300F}')),
            ("你好【世界】", '\u{3010}', Some('\u{3011}')),
            ("你好〔世界〕", '\u{3014}', Some('\u{3015}')),
            ("你好〖世界〗", '\u{3016}', Some('\u{3017}')),
            // Halfwidth and Fullwidth Forms.
            ("你好！世界", '\u{FF01}', None),
            ("你好（世界）", '\u{FF08}', Some('\u{FF09}')),
            ("你好，世界", '\u{FF0C}', None),
            ("你好．世界", '\u{FF0E}', None),
            ("你好：世界", '\u{FF1A}', None),
            ("你好；世界", '\u{FF1B}', None),
            ("你好？世界", '\u{FF1F}', None),
            ("你好［世界］", '\u{FF3B}', Some('\u{FF3D}')),
            ("你好｛世界｝", '\u{FF5B}', Some('\u{FF5D}')),
            ("你好｜世界", '\u{FF5C}', None),
        ];

        for (text, first, second) in pairs {
            let result = find_wrap_breaks(text);
            // "你好" is 6 bytes; the first punctuation char follows it.
            let first_after = 6 + first.len_utf8();
            assert!(
                result.positions.contains(&first_after),
                "U+{:04X} in {text:?} should break after byte {first_after}, got {:?}",
                *first as u32,
                result.positions
            );
            if let Some(second) = second {
                // "你好X世界" puts the closing mark after byte 6+3+6.
                let second_after = 6 + first.len_utf8() + 6 + second.len_utf8();
                assert!(
                    result.positions.contains(&second_after),
                    "U+{:04X} in {text:?} should break after byte {second_after}, got {:?}",
                    *second as u32,
                    result.positions
                );
            }
            // All 33 codepoints must also register with is_break_char.
            assert!(is_break_char(*first));
            if let Some(second) = second {
                assert!(is_break_char(*second));
            }
        }
    }

    #[test]
    fn test_allows_wrap_break_between_cjk_rules() {
        // PR #1143: a wrap may occur between any two CJK characters.
        assert!(allows_wrap_break_between("一", "二"));
        assert!(allows_wrap_break_between("か", "な")); // kana
        assert!(allows_wrap_break_between("한", "글")); // Hangul
        // PR #1226/issue #1183: a wrap may occur after CJK punctuation...
        assert!(allows_wrap_break_between("，", "三"));
        assert!(allows_wrap_break_between("。", "a"));
        // ...but never between a CJK character and following punctuation,
        // so the mark cannot start a line.
        assert!(!allows_wrap_break_between("好", "。"));
        assert!(!allows_wrap_break_between("好", "，"));
        // CJK/ASCII word-run transitions are wrap opportunities.
        assert!(allows_wrap_break_between("好", "a"));
        assert!(allows_wrap_break_between("c", "你"));
        // Plain ASCII words never gain new break points from this rule.
        assert!(!allows_wrap_break_between("a", "b"));
        assert!(!allows_wrap_break_between("a", " "));
    }

    #[test]
    fn test_find_wrap_position_cjk() {
        // Wide CJK text with a fullwidth comma should prefer breaking at the
        // comma rather than mid-run. Each CJK char is 2 columns wide.
        // "漢字，漢字" -> after the comma we're at column 6.
        let pos = find_wrap_position("漢字，漢字", 7, 4);
        let comma_end = "漢字，".len();
        assert_eq!(pos, Some(comma_end));
    }

    #[test]
    fn test_find_wrap_position() {
        // "hello world" with max 6 columns should wrap after "hello "
        let pos = find_wrap_position("hello world", 6, 4);
        assert_eq!(pos, Some(6)); // After "hello "
    }

    #[test]
    fn test_find_wrap_position_no_wrap_needed() {
        let pos = find_wrap_position("hello", 10, 4);
        assert_eq!(pos, None);
    }

    #[test]
    fn test_find_position_by_width() {
        assert_eq!(find_position_by_width("hello", 0, 4), 0);
        assert_eq!(find_position_by_width("hello", 3, 4), 3);
        assert_eq!(find_position_by_width("hello", 10, 4), 5);
    }

    #[test]
    fn test_find_position_by_width_with_tab() {
        // "a\tb" with tab_width=4: a=col0, tab fills cols 1-3, b=col4
        // At col 3, we're still within the tab, so we get position 1 (start of tab)
        let pos = find_position_by_width("a\tb", 3, 4);
        assert_eq!(pos, 1); // Within the tab

        // At col 4, we should be at 'b'
        let pos = find_position_by_width("a\tb", 4, 4);
        assert_eq!(pos, 2); // After the tab, at 'b'
    }

    #[test]
    fn test_get_prev_grapheme_start() {
        let result = get_prev_grapheme_start("hello", 3, 4);
        assert_eq!(result, Some((2, 1))); // 'l' at position 2, width 1

        let result = get_prev_grapheme_start("hello", 0, 4);
        assert_eq!(result, None);
    }

    #[test]
    fn test_get_prev_grapheme_start_non_boundary_offset_does_not_panic() {
        // Byte 1 lands inside the first 3-byte CJK character; the function
        // must round down to a valid boundary instead of panicking.
        let result = get_prev_grapheme_start("日本語", 1, 4);
        assert_eq!(result, None);

        // Byte 4 lands inside the second character (which starts at byte 3);
        // rounding down clamps to byte 3, so the previous grapheme is "日".
        let result = get_prev_grapheme_start("日本語", 4, 4);
        assert_eq!(result, Some((0, 2)));
    }

    #[test]
    fn test_calculate_text_width() {
        assert_eq!(calculate_text_width("hello", 4), 5);
        assert_eq!(calculate_text_width("", 4), 0);
        assert_eq!(calculate_text_width("\t", 4), 4); // Tab at col 0 -> 4 spaces
        assert_eq!(calculate_text_width("a\t", 4), 4); // 'a' + tab fills to col 4
    }

    #[test]
    fn test_calculate_text_width_wide_chars() {
        // CJK characters are typically 2 columns wide
        assert_eq!(calculate_text_width("漢字", 4), 4); // 2 chars × 2 width
    }

    #[test]
    fn test_tab_width_zero_does_not_panic() {
        // tab_width=0 should be treated as 1 to avoid division by zero.
        // These should not panic and should produce reasonable results.
        assert_eq!(calculate_text_width("a\tb", 0), 3); // 'a' + tab(1) + 'b'
        assert_eq!(find_position_by_width("a\tb", 2, 0), 2);
        assert!(find_wrap_position("a\tb", 10, 0).is_none()); // Fits
        assert!(get_prev_grapheme_start("a\tb", 2, 0).is_some());
    }
}
