//! Bidirectional (BiDi) text resolution.
//!
//! This module provides a small wrapper around the Unicode Bidirectional Algorithm
//! (UAX #9), exposing a compact [`BidiInfo`] structure that is convenient for
//! terminal rendering and text layout.

use std::borrow::Cow;

use unicode_bidi::{BidiClass, BidiInfo as UnicodeBidiInfo};

/// Base paragraph direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// Left to right: the first strong character has bidi class `L`.
    Ltr,
    /// Right to left: the first strong character has bidi class `R` or `AL`.
    Rtl,
    /// No strong direction could be determined.
    Neutral,
}

/// Result of resolving BiDi embedding levels for a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BidiInfo {
    /// Detected base direction.
    pub base_direction: Direction,
    /// Embedding level per Unicode scalar value (`char`).
    pub levels: Vec<u8>,
}

/// Determine the base/paragraph direction of `text` by finding the first strong
/// directional character.
#[must_use]
pub fn get_base_direction(text: &str) -> Direction {
    for ch in text.chars() {
        match unicode_bidi::bidi_class(ch) {
            BidiClass::L => return Direction::Ltr,
            BidiClass::R | BidiClass::AL => return Direction::Rtl,
            _ => {}
        }
    }
    Direction::Neutral
}

/// Return BiDi embedding levels for each `char` in `text` (UAX #9).
///
/// Even levels are LTR, odd levels are RTL. Levels are returned per Unicode
/// scalar value (`char`), not per byte.
#[must_use]
pub fn get_bidi_embedding_levels(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }

    let bidi = UnicodeBidiInfo::new(text, None);

    let mut levels = Vec::with_capacity(text.chars().count());
    for (byte_idx, _) in text.char_indices() {
        // `unicode-bidi` stores one level per byte; the level is repeated for all
        // bytes in a multi-byte code point. Using the starting byte index yields
        // a stable per-`char` level without additional lookups.
        levels.push(bidi.levels[byte_idx].number());
    }

    levels
}

/// Resolve bidirectional embedding levels for `text` (UAX #9).
///
/// The returned `levels` are per `char` (Unicode scalar value), not per byte.
#[must_use]
pub fn resolve_bidi(text: &str) -> BidiInfo {
    BidiInfo {
        base_direction: get_base_direction(text),
        levels: get_bidi_embedding_levels(text),
    }
}

/// Reorder text from logical order into visual display order (UAX #9),
/// borrowing `text` without allocating when it is empty or contains no RTL
/// content.
#[must_use]
pub fn reorder_for_display_cow(text: &str) -> Cow<'_, str> {
    if text.is_empty() {
        return Cow::Borrowed(text);
    }

    let bidi = UnicodeBidiInfo::new(text, None);

    // Fast path: no RTL content means the display order is identical.
    if !bidi.has_rtl() {
        return Cow::Borrowed(text);
    }

    let mut out = String::with_capacity(text.len());

    for para in &bidi.paragraphs {
        let range = para.range.clone();

        // If this paragraph has no RTL levels, copy as-is.
        if !bidi.levels[range.clone()]
            .iter()
            .any(unicode_bidi::Level::is_rtl)
        {
            out.push_str(&text[range]);
            continue;
        }

        let (levels, runs) = bidi.visual_runs(para, range);

        for run in runs {
            if levels[run.start].is_rtl() {
                // Reverse by grapheme cluster, not by `char`: reversing chars
                // would split a base character from its combining marks and
                // emit the mark before the base it modifies.
                let clusters: Vec<&str> = crate::unicode::graphemes(&text[run]).collect();
                for cluster in clusters.into_iter().rev() {
                    let mut chars = cluster.chars();
                    match (chars.next(), chars.next()) {
                        (Some(ch), None) => out.push(mirror_bracket_ascii(ch)),
                        _ => out.push_str(cluster),
                    }
                }
            } else {
                out.push_str(&text[run]);
            }
        }
    }

    Cow::Owned(out)
}

/// Reorder text from logical order into visual display order (UAX #9).
///
/// This is a convenience wrapper intended for rendering: it applies BiDi line
/// reordering and also mirrors common bracket characters in RTL runs.
///
/// Notes:
/// - Reordering is done per paragraph as detected by `unicode-bidi`.
/// - Only a small ASCII bracket subset is mirrored (`()[]{}` and `<>`).
#[must_use]
pub fn reorder_for_display(text: &str) -> String {
    reorder_for_display_cow(text).into_owned()
}

#[inline]
fn mirror_bracket_ascii(ch: char) -> char {
    match ch {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        _ => ch,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_base_direction_empty_is_neutral() {
        assert_eq!(get_base_direction(""), Direction::Neutral);
    }

    #[test]
    fn get_base_direction_pure_ltr_is_ltr() {
        assert_eq!(get_base_direction("Hello"), Direction::Ltr);
    }

    #[test]
    fn get_base_direction_pure_rtl_is_rtl() {
        assert_eq!(get_base_direction("שלום"), Direction::Rtl);
    }

    #[test]
    fn get_base_direction_neutral_only_is_neutral() {
        assert_eq!(get_base_direction("123 !?"), Direction::Neutral);
    }

    #[test]
    fn get_base_direction_mixed_ltr_first_is_ltr() {
        assert_eq!(get_base_direction("Hello שלום"), Direction::Ltr);
    }

    #[test]
    fn get_base_direction_mixed_rtl_first_is_rtl() {
        assert_eq!(get_base_direction("שלום Hello"), Direction::Rtl);
    }

    #[test]
    fn get_bidi_embedding_levels_empty_is_empty() {
        assert!(
            get_bidi_embedding_levels("").is_empty(),
            "expected empty, got {:?}",
            get_bidi_embedding_levels("")
        );
    }

    #[test]
    fn get_bidi_embedding_levels_pure_ltr_levels_zero() {
        let text = "Hello, world!";
        let levels = get_bidi_embedding_levels(text);
        assert_eq!(levels, vec![0; 13]);
        assert_eq!(levels.len(), text.chars().count());
        assert_eq!(get_bidi_embedding_levels("café"), vec![0, 0, 0, 0]);
        assert_ne!(
            get_bidi_embedding_levels("abcd"),
            get_bidi_embedding_levels("שלום")
        );
    }

    #[test]
    fn get_bidi_embedding_levels_pure_rtl_hebrew_levels_one() {
        let text = "שלום";
        let levels = get_bidi_embedding_levels(text);
        assert_eq!(levels, vec![1, 1, 1, 1]);
        assert_eq!(levels.len(), text.chars().count());
        assert_eq!(get_bidi_embedding_levels("אבג"), vec![1, 1, 1]);
        assert_ne!(levels, get_bidi_embedding_levels("test"));
    }

    #[test]
    fn get_bidi_embedding_levels_mixed_contains_rtl_levels() {
        let text = "Hello שלום";
        let levels = get_bidi_embedding_levels(text);
        assert_eq!(levels.len(), text.chars().count());
        assert!(levels.contains(&1));
        assert!(levels.contains(&0));
    }

    #[test]
    fn resolve_bidi_empty_is_neutral() {
        let info = resolve_bidi("");
        assert_eq!(info.base_direction, Direction::Neutral);
        assert!(
            info.levels.is_empty(),
            "expected empty, got {:?}",
            info.levels
        );
    }

    #[test]
    fn resolve_bidi_pure_ltr_levels_zero() {
        let text = "Hello, world!";
        let info = resolve_bidi(text);
        assert_eq!(info.base_direction, Direction::Ltr);
        assert_eq!(info.levels.len(), text.chars().count());
        assert!(info.levels.iter().all(|&l| l == 0));
    }

    #[test]
    fn resolve_bidi_pure_rtl_hebrew_levels_one() {
        let text = "שלום";
        let info = resolve_bidi(text);
        assert_eq!(info.base_direction, Direction::Rtl);
        assert_eq!(info.levels.len(), text.chars().count());
        assert!(info.levels.iter().all(|&l| l == 1));
    }

    #[test]
    fn resolve_bidi_numbers_are_neutral_base() {
        let text = "12345";
        let info = resolve_bidi(text);
        assert_eq!(info.base_direction, Direction::Neutral);
        assert_eq!(info.levels.len(), text.chars().count());
    }

    #[test]
    fn resolve_bidi_mixed_contains_rtl_levels() {
        let text = "Hello שלום";
        let info = resolve_bidi(text);
        assert_eq!(info.base_direction, Direction::Ltr);
        assert_eq!(info.levels.len(), text.chars().count());
        assert!(info.levels.contains(&1));
        assert!(info.levels.contains(&0));
    }

    #[test]
    fn resolve_bidi_explicit_controls_do_not_panic() {
        // RLO ... PDF
        let text = "abc\u{202E}def\u{202C}ghi";
        let info = resolve_bidi(text);
        assert_eq!(info.base_direction, Direction::Ltr);
        assert_eq!(info.levels.len(), text.chars().count());
        assert_eq!(info.levels.get(0..3), Some([0_u8, 0, 0].as_slice()));
        assert_eq!(info.levels.get(4..7), Some([1_u8, 1, 1].as_slice()));
        assert_eq!(info.levels.get(8..11), Some([0_u8, 0, 0].as_slice()));
        assert_ne!(info.levels.get(4..7), info.levels.get(0..3));
    }

    // =========================================================================
    // reorder_for_display() Tests
    // =========================================================================

    #[test]
    fn reorder_for_display_empty_is_empty() {
        assert_eq!(reorder_for_display(""), "");
    }

    #[test]
    fn reorder_for_display_pure_rtl_hebrew_reverses() {
        // Logical order "שלום" → visual order should be reversed.
        assert_eq!(reorder_for_display("שלום"), "םולש");
    }

    #[test]
    fn reorder_for_display_mixed_ltr_rtl_reorders_rtl_run() {
        assert_eq!(reorder_for_display("abc אבג"), "abc גבא");
    }

    #[test]
    fn reorder_for_display_mirrors_parentheses_in_rtl_run() {
        // Without mirroring, `unicode-bidi` would produce ".ג)ב(א".
        // With mirroring applied in RTL runs, parentheses should flip.
        assert_eq!(reorder_for_display("\u{05D0}(ב)ג."), ".ג(ב)א");
    }

    #[test]
    fn reorder_for_display_mirrors_square_brackets_in_rtl_run() {
        assert_eq!(reorder_for_display("\u{05D0}[ב]ג"), "ג[ב]א");
    }

    #[test]
    fn reorder_for_display_keeps_combining_mark_on_its_base() {
        // Alef (U+05D0) with a combining Hebrew point (sheva, U+05B0)
        // attached, followed by Bet (U+05D1). Reversing by `char` would
        // split the mark from its base and reattach it to Bet instead;
        // reversing by grapheme cluster keeps the base and its mark
        // together as one unit.
        let base = '\u{05D0}';
        let mark = '\u{05B0}';
        let second = '\u{05D1}';
        let text = format!("{base}{mark}{second}");
        let expected = format!("{second}{base}{mark}");
        assert_eq!(reorder_for_display(&text), expected);
    }

    #[test]
    fn reorder_for_display_preserves_newlines_and_reorders_each_paragraph() {
        assert_eq!(reorder_for_display("abc\nאבג"), "abc\nגבא");
    }
}
