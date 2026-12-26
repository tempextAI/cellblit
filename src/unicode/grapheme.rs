//! Grapheme cluster iteration.

use crate::unicode::width::display_width_with_method;
use crate::unicode::width::{WidthMethod, ZWJ};
use unicode_segmentation::UnicodeSegmentation;

/// Grapheme metadata for layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GraphemeInfo {
    /// Byte offset of the cluster from the start of the string.
    pub byte_offset: u32,
    /// Length of the cluster in bytes, clamped to 255.
    pub byte_len: u8,
    /// Column in cells where the cluster starts, with earlier tabs expanded.
    pub col_offset: u32,
    /// Display width in cells, clamped to 255; a tab spans to the next tab
    /// stop.
    pub width: u8,
}

/// Iterator over grapheme clusters in a string.
pub struct GraphemeIterator<'a> {
    inner: unicode_segmentation::Graphemes<'a>,
}

impl<'a> Iterator for GraphemeIterator<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        self.inner.next()
    }
}

/// Iterate over grapheme clusters in a string.
#[must_use]
pub fn graphemes(s: &str) -> GraphemeIterator<'_> {
    GraphemeIterator {
        inner: s.graphemes(true),
    }
}

/// Iterate over grapheme clusters with byte indices.
pub fn grapheme_indices(s: &str) -> impl Iterator<Item = (usize, &str)> {
    s.grapheme_indices(true)
}

// Stack-allocated iterator: boxing `GraphemeIndices` would heap-allocate on
// every non-ASCII line render.
#[allow(clippy::large_enum_variant)]
enum GraphemeIndicesInner<'a> {
    /// Fast path for ASCII strings: every byte is one grapheme cluster except
    /// CRLF (`\r\n`), which stays a single 2-byte cluster per UAX #29.
    Ascii { text: &'a str, pos: usize },
    /// General Unicode grapheme cluster iterator with optional ZWJ splitting.
    Unicode {
        inner: unicode_segmentation::GraphemeIndices<'a>,
        /// Tail of a cluster that is still being split at ZWJ boundaries.
        remainder: Option<(usize, &'a str)>,
        split_zwj: bool,
    },
}

/// Iterator over grapheme clusters that honours a [`WidthMethod`].
///
/// Under [`WidthMethod::NoZwj`] a cluster ends after every U+200D ZERO WIDTH
/// JOINER, so a ZWJ sequence yields one cluster per component. Every other
/// method yields standard Unicode grapheme clusters.
pub struct GraphemeIndicesWithMethod<'a> {
    inner: GraphemeIndicesInner<'a>,
}

impl<'a> GraphemeIndicesWithMethod<'a> {
    /// Emit the part of `cluster` up to and including its first ZWJ, holding
    /// the rest back for the next call.
    fn split_at_zwj(
        remainder: &mut Option<(usize, &'a str)>,
        offset: usize,
        cluster: &'a str,
    ) -> (usize, &'a str) {
        let Some(idx) = cluster.find(ZWJ) else {
            return (offset, cluster);
        };
        let end = idx + ZWJ.len_utf8();
        if end < cluster.len() {
            *remainder = Some((offset + end, &cluster[end..]));
        }
        (offset, &cluster[..end])
    }
}

impl<'a> Iterator for GraphemeIndicesWithMethod<'a> {
    type Item = (usize, &'a str);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.inner {
            GraphemeIndicesInner::Ascii { text, pos } => {
                let bytes = text.as_bytes();
                if *pos >= bytes.len() {
                    return None;
                }
                let start = *pos;
                let len = if bytes[start] == b'\r' && bytes.get(start + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                *pos = start + len;
                Some((start, &text[start..start + len]))
            }
            GraphemeIndicesInner::Unicode {
                inner,
                remainder,
                split_zwj,
            } => {
                if let Some((offset, rest)) = remainder.take() {
                    return Some(Self::split_at_zwj(remainder, offset, rest));
                }

                let (offset, cluster) = inner.next()?;
                if !*split_zwj || !cluster.contains(ZWJ) {
                    return Some((offset, cluster));
                }
                Some(Self::split_at_zwj(remainder, offset, cluster))
            }
        }
    }
}

/// Iterate over grapheme clusters with byte indices, honouring `method`.
///
/// Terminals that ignore ZWJ draw each component of a ZWJ sequence as its own
/// glyph. Cluster boundaries must agree with that or the pool, the cursor, and
/// the measured width would describe different screens.
#[must_use]
pub fn grapheme_indices_with_method(s: &str, method: WidthMethod) -> GraphemeIndicesWithMethod<'_> {
    if s.is_ascii() {
        return GraphemeIndicesWithMethod {
            inner: GraphemeIndicesInner::Ascii { text: s, pos: 0 },
        };
    }
    GraphemeIndicesWithMethod {
        inner: GraphemeIndicesInner::Unicode {
            inner: s.grapheme_indices(true),
            remainder: None,
            split_zwj: matches!(method, WidthMethod::NoZwj),
        },
    }
}

/// Iterate over grapheme clusters, honouring `method`.
///
/// See [`grapheme_indices_with_method`].
pub fn graphemes_with_method(s: &str, method: WidthMethod) -> impl Iterator<Item = &str> {
    grapheme_indices_with_method(s, method).map(|(_, cluster)| cluster)
}

/// Check if a string is ASCII-only.
#[must_use]
pub fn is_ascii_only(s: &str) -> bool {
    s.is_ascii()
}

/// Compute grapheme info for a string.
///
/// Note: `byte_len` and `width` are stored as `u8` for memory efficiency.
/// Values are clamped to `u8::MAX` (255) to prevent silent truncation.
/// This is safe because:
/// - Grapheme clusters rarely exceed 255 bytes (even complex ZWJ emoji are ~30 bytes)
/// - Display widths are almost always 0, 1, or 2 (tab stops are bounded)
#[must_use]
pub fn grapheme_info(s: &str, tab_width: u32, method: WidthMethod) -> Vec<GraphemeInfo> {
    let mut infos = Vec::with_capacity(s.len());
    let mut col = 0u32;
    let tab_width = tab_width.max(1);

    for (byte_offset, grapheme) in grapheme_indices_with_method(s, method) {
        let width = if grapheme == "\t" {
            let spaces = tab_width - (col % tab_width);
            // Saturate to u8::MAX to prevent silent truncation
            spaces.min(u32::from(u8::MAX)) as u8
        } else {
            let w = display_width_with_method(grapheme, method);
            // Saturate to u8::MAX (display widths are typically 0-2)
            w.min(usize::from(u8::MAX)) as u8
        };

        let info = GraphemeInfo {
            byte_offset: byte_offset as u32,
            // Saturate byte_len to u8::MAX - graphemes are rarely >255 bytes
            byte_len: grapheme.len().min(usize::from(u8::MAX)) as u8,
            col_offset: col,
            width,
        };
        infos.push(info);
        col += u32::from(width);
    }

    infos
}

/// Split text into grapheme clusters with their display widths.
///
/// Returns a vector of `(grapheme, width)` pairs where:
/// - `grapheme` is a string slice of the grapheme cluster
/// - `width` is the display width in terminal columns
///
/// This is useful for rendering and cursor positioning where you need
/// both the grapheme text and its display width.
///
/// Segmentation follows the global width method, so under
/// [`WidthMethod::NoZwj`] a ZWJ sequence yields one pair per component.
///
/// # Example
///
/// ```
/// use cellblit::unicode::split_graphemes_with_widths;
///
/// let pairs = split_graphemes_with_widths("A世界");
/// assert_eq!(pairs.len(), 3);
/// assert_eq!(pairs[0], ("A", 1));
/// assert_eq!(pairs[1], ("世", 2));
/// assert_eq!(pairs[2], ("界", 2));
/// ```
#[must_use]
pub fn split_graphemes_with_widths(text: &str) -> Vec<(&str, usize)> {
    use crate::unicode::{display_width, width_method};

    graphemes_with_method(text, width_method())
        .map(|g| (g, display_width(g)))
        .collect()
}

/// Find the nearest grapheme cluster boundary at or before a byte position.
///
/// Given a byte position in a string, returns the byte index of the start
/// of the grapheme cluster that contains (or starts at) that position.
/// This prevents splitting grapheme clusters during cursor movement or editing.
///
/// # Arguments
///
/// * `text` - The text to search
/// * `pos` - The byte position to find the boundary for
///
/// # Returns
///
/// The byte index of the grapheme boundary at or before `pos`.
/// - If `pos` is at a grapheme boundary, returns `pos`
/// - If `pos` is within a grapheme, returns the start of that grapheme
/// - If `pos` is beyond the string, returns `text.len()`
/// - If `text` is empty, returns 0
///
/// # Example
///
/// ```
/// use cellblit::unicode::find_grapheme_boundary;
///
/// // ASCII: each byte is a boundary
/// assert_eq!(find_grapheme_boundary("hello", 2), 2);
///
/// // Multi-byte char: position within returns start
/// let text = "世界"; // "世" is 3 bytes
/// assert_eq!(find_grapheme_boundary(text, 0), 0);
/// assert_eq!(find_grapheme_boundary(text, 1), 0); // Within "世"
/// assert_eq!(find_grapheme_boundary(text, 3), 3); // Start of "界"
///
/// // Combining character: treated as part of base
/// let combined = "e\u{0301}"; // e + combining acute = 3 bytes
/// assert_eq!(find_grapheme_boundary(combined, 0), 0);
/// assert_eq!(find_grapheme_boundary(combined, 1), 0); // Within grapheme
/// assert_eq!(find_grapheme_boundary(combined, 2), 0); // Within grapheme
/// ```
#[must_use]
pub fn find_grapheme_boundary(text: &str, pos: usize) -> usize {
    if text.is_empty() || pos == 0 {
        return 0;
    }

    if pos >= text.len() {
        return text.len();
    }

    // Find the grapheme that contains this position
    let mut last_boundary = 0;
    for (byte_offset, _grapheme) in text.grapheme_indices(true) {
        if byte_offset > pos {
            // We've passed the position, return the previous boundary
            return last_boundary;
        }
        if byte_offset == pos {
            // Exact match - this is a boundary
            return pos;
        }
        last_boundary = byte_offset;
    }

    // Position is in the last grapheme or beyond
    last_boundary
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_graphemes_ascii() {
        let g: Vec<_> = graphemes("hello").collect();
        assert_eq!(g, vec!["h", "e", "l", "l", "o"]);
    }

    #[test]
    fn test_graphemes_emoji() {
        // Family emoji (ZWJ sequence)
        assert_eq!(graphemes("👨‍👩‍👧").count(), 1);
    }

    #[test]
    fn test_graphemes_combining() {
        // e + combining acute accent
        assert_eq!(graphemes("e\u{0301}").count(), 1);
    }

    #[test]
    fn test_grapheme_info_basic() {
        let infos = grapheme_info("ab\tc", 4, WidthMethod::WcWidth);
        assert!(!infos.is_empty(), "expected a non-empty value");
        assert_eq!(infos[0].byte_offset, 0);
        assert_eq!(infos[0].width, 1);
    }

    #[test]
    fn test_grapheme_info_clamping() {
        // Test clamping of byte_len
        // Create a fake grapheme > 255 bytes (not a real unicode grapheme, but treated as one block if we force it,
        // actually unicode segmentation will split it. So we construct a string where a single grapheme is huge.
        // A huge sequence of combining marks on a base char.
        let mut huge_grapheme = String::from("a");
        for _ in 0..300 {
            huge_grapheme.push('\u{0301}'); // combining acute accent
        }

        let infos = grapheme_info(&huge_grapheme, 4, WidthMethod::WcWidth);
        assert_eq!(infos.len(), 1); // Should be one huge grapheme
        assert_eq!(infos[0].byte_len, 255); // Clamped to u8::MAX

        // Test clamping of width (tab width > 255)
        // If tab width is huge, a single tab character should report width 255 max
        let infos_tab = grapheme_info("\t", 300, WidthMethod::WcWidth);
        assert_eq!(infos_tab.len(), 1);
        assert_eq!(infos_tab[0].width, 255); // Clamped to u8::MAX
    }

    #[test]
    fn test_split_graphemes_with_widths_empty() {
        let pairs = split_graphemes_with_widths("");
        assert!(pairs.is_empty(), "expected empty, got {pairs:?}");
    }

    #[test]
    fn test_split_graphemes_with_widths_ascii() {
        let pairs = split_graphemes_with_widths("hello");
        assert_eq!(pairs.len(), 5);
        assert_eq!(pairs[0], ("h", 1));
        assert_eq!(pairs[1], ("e", 1));
        assert_eq!(pairs[2], ("l", 1));
        assert_eq!(pairs[3], ("l", 1));
        assert_eq!(pairs[4], ("o", 1));
    }

    #[test]
    fn test_split_graphemes_with_widths_cjk() {
        let pairs = split_graphemes_with_widths("世界");
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0], ("世", 2));
        assert_eq!(pairs[1], ("界", 2));
    }

    #[test]
    fn test_split_graphemes_with_widths_emoji() {
        let pairs = split_graphemes_with_widths("👍");
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, "👍");
        assert_eq!(pairs[0].1, 2);
    }

    #[test]
    fn test_split_graphemes_with_widths_zwj() {
        // Family emoji is a single grapheme
        let pairs = split_graphemes_with_widths("👨‍👩‍👧");
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, "👨‍👩‍👧");
        // Width is 2 (displayed as single wide char)
        assert_eq!(pairs[0].1, 2);
    }

    #[test]
    fn test_split_graphemes_with_widths_mixed() {
        let pairs = split_graphemes_with_widths("A世👍");
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[0], ("A", 1));
        assert_eq!(pairs[1], ("世", 2));
        assert_eq!(pairs[2].0, "👍");
        assert_eq!(pairs[2].1, 2);
    }

    #[test]
    fn test_split_graphemes_with_widths_combining() {
        // e + combining acute accent = single grapheme
        let pairs = split_graphemes_with_widths("e\u{0301}");
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0, "e\u{0301}");
        // Width is 1 (base char width)
        assert_eq!(pairs[0].1, 1);
    }

    /// U+1F468 U+200D U+1F469 U+200D U+1F467 — man, woman, girl.
    const FAMILY: &str = "👨‍👩‍👧";
    /// U+1F468 U+200D U+1F4BC — man + briefcase.
    const OFFICE_WORKER: &str = "👨‍💼";
    /// U+1F1FA U+1F1F8 — regional indicator pair, no joiner.
    const FLAG_US: &str = "🇺🇸";
    /// U+1F44B U+1F3FF — waving hand + dark skin tone, no joiner.
    const WAVE_DARK: &str = "👋🏿";

    #[test]
    fn test_graphemes_with_method_no_zwj_splits_family() {
        // Terminals that ignore U+200D draw one glyph per component. Cluster
        // boundaries have to match, or the grapheme pool and cursor movement
        // would describe a screen the terminal never drew.
        let joined: Vec<_> = graphemes_with_method(FAMILY, WidthMethod::WcWidth).collect();
        assert_eq!(joined, vec![FAMILY]);

        let split: Vec<_> = graphemes_with_method(FAMILY, WidthMethod::NoZwj).collect();
        assert_eq!(split, vec!["👨\u{200D}", "👩\u{200D}", "👧"]);
    }

    #[test]
    fn test_graphemes_with_method_no_zwj_splits_profession() {
        let split: Vec<_> = graphemes_with_method(OFFICE_WORKER, WidthMethod::NoZwj).collect();
        assert_eq!(split, vec!["👨\u{200D}", "💼"]);
    }

    #[test]
    fn test_graphemes_with_method_no_zwj_keeps_flags_and_skin_tones_whole() {
        // Neither construction uses a joiner, so a no-ZWJ terminal still
        // renders each as one glyph and the clusters must not split.
        for text in [FLAG_US, WAVE_DARK] {
            let split: Vec<_> = graphemes_with_method(text, WidthMethod::NoZwj).collect();
            assert_eq!(split, vec![text], "{text:?} must stay one cluster");
        }
    }

    #[test]
    fn test_graphemes_with_method_matches_standard_without_zwj() {
        // Control case: with no joiner present, the opt-in method must
        // segment exactly like standard grapheme clustering.
        let text = "abc 世界 e\u{0301} 🇺🇸 👋🏿";
        let standard: Vec<_> = graphemes(text).collect();
        let no_zwj: Vec<_> = graphemes_with_method(text, WidthMethod::NoZwj).collect();
        assert_eq!(standard, no_zwj);
    }

    #[test]
    fn test_grapheme_indices_with_method_covers_every_byte() {
        // Splitting must partition the string: offsets contiguous, nothing
        // dropped. A lost byte here would silently corrupt stored text.
        let text = "a👨‍👩‍👧b";
        let mut expected_offset = 0;
        let mut rebuilt = String::new();
        for (offset, cluster) in grapheme_indices_with_method(text, WidthMethod::NoZwj) {
            assert_eq!(offset, expected_offset);
            expected_offset += cluster.len();
            rebuilt.push_str(cluster);
        }
        assert_eq!(rebuilt, text);
        assert_eq!(expected_offset, text.len());
    }

    #[test]
    fn test_grapheme_info_no_zwj_advances_columns_per_component() {
        // Column offsets are what callers use to place cells; under NoZwj the
        // three components must land on columns 0, 2 and 4.
        let joined = grapheme_info(FAMILY, 4, WidthMethod::WcWidth);
        assert_eq!(joined.len(), 1);
        assert_eq!(joined[0].width, 2);

        let split = grapheme_info(FAMILY, 4, WidthMethod::NoZwj);
        assert_eq!(split.len(), 3);
        assert_eq!(
            split.iter().map(|i| i.col_offset).collect::<Vec<_>>(),
            vec![0, 2, 4]
        );
        assert!(split.iter().all(|i| i.width == 2));
    }

    #[test]
    fn test_find_grapheme_boundary_empty() {
        assert_eq!(find_grapheme_boundary("", 0), 0);
        assert_eq!(find_grapheme_boundary("", 5), 0);
    }

    #[test]
    fn test_find_grapheme_boundary_ascii() {
        let text = "hello";
        assert_eq!(find_grapheme_boundary(text, 0), 0);
        assert_eq!(find_grapheme_boundary(text, 1), 1);
        assert_eq!(find_grapheme_boundary(text, 2), 2);
        assert_eq!(find_grapheme_boundary(text, 5), 5); // End of string
    }

    #[test]
    fn test_find_grapheme_boundary_beyond_string() {
        assert_eq!(find_grapheme_boundary("abc", 10), 3);
    }

    #[test]
    fn test_find_grapheme_boundary_multibyte() {
        // "世界" - each character is 3 bytes
        let text = "世界";
        assert_eq!(find_grapheme_boundary(text, 0), 0); // Start of "世"
        assert_eq!(find_grapheme_boundary(text, 1), 0); // Within "世"
        assert_eq!(find_grapheme_boundary(text, 2), 0); // Within "世"
        assert_eq!(find_grapheme_boundary(text, 3), 3); // Start of "界"
        assert_eq!(find_grapheme_boundary(text, 4), 3); // Within "界"
        assert_eq!(find_grapheme_boundary(text, 5), 3); // Within "界"
        assert_eq!(find_grapheme_boundary(text, 6), 6); // End of string
    }

    #[test]
    fn test_find_grapheme_boundary_combining() {
        // e + combining acute accent = 3 bytes total, single grapheme
        let text = "e\u{0301}";
        assert_eq!(text.len(), 3); // Verify length
        assert_eq!(find_grapheme_boundary(text, 0), 0);
        assert_eq!(find_grapheme_boundary(text, 1), 0); // Within grapheme
        assert_eq!(find_grapheme_boundary(text, 2), 0); // Within grapheme
        assert_eq!(find_grapheme_boundary(text, 3), 3); // End
    }

    #[test]
    fn test_find_grapheme_boundary_emoji() {
        // 👍 is 4 bytes
        let text = "👍";
        assert_eq!(find_grapheme_boundary(text, 0), 0);
        assert_eq!(find_grapheme_boundary(text, 1), 0);
        assert_eq!(find_grapheme_boundary(text, 2), 0);
        assert_eq!(find_grapheme_boundary(text, 3), 0);
        assert_eq!(find_grapheme_boundary(text, 4), 4); // End
    }

    #[test]
    fn test_find_grapheme_boundary_zwj() {
        // Family emoji is a single grapheme but many bytes
        let text = "👨‍👩‍👧";
        let len = text.len();
        assert!(len > 4); // ZWJ sequences are long

        // Position 0 is always 0
        assert_eq!(find_grapheme_boundary(text, 0), 0);

        // Any position within the grapheme should return 0
        for pos in 1..len {
            assert_eq!(
                find_grapheme_boundary(text, pos),
                0,
                "Position {pos} should return 0"
            );
        }

        // Position at end returns len
        assert_eq!(find_grapheme_boundary(text, len), len);
    }

    #[test]
    fn test_find_grapheme_boundary_mixed() {
        // "A世👍" - 1 + 3 + 4 = 8 bytes
        let text = "A世👍";
        assert_eq!(find_grapheme_boundary(text, 0), 0); // Start of "A"
        assert_eq!(find_grapheme_boundary(text, 1), 1); // Start of "世"
        assert_eq!(find_grapheme_boundary(text, 2), 1); // Within "世"
        assert_eq!(find_grapheme_boundary(text, 3), 1); // Within "世"
        assert_eq!(find_grapheme_boundary(text, 4), 4); // Start of "👍"
        assert_eq!(find_grapheme_boundary(text, 5), 4); // Within "👍"
        assert_eq!(find_grapheme_boundary(text, 7), 4); // Within "👍"
        assert_eq!(find_grapheme_boundary(text, 8), 8); // End
    }
}
