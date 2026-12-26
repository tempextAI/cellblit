//! One stored log line and the ANSI handling around it.

use std::borrow::Cow;
use std::ops::Range;

use crate::ansi::{parse_sgr_spans, strip_ansi_sequences};
use crate::event::LogLevel;
use crate::style::Style;
use crate::unicode::{display_width, grapheme_indices};

/// A single line in a [`LogConsole`](super::LogConsole).
///
/// An entry keeps the text exactly as it was appended, escape sequences and
/// all, and separately keeps the ANSI-stripped form used for measuring and
/// drawing. Upstream PR #1108 is the reason for the split: in external-output
/// mode the raw bytes must reach the terminal untransformed, while layout has
/// to be computed from the stripped width or every colored line is measured too
/// wide. [`raw`](Self::raw) is the pass-through form; [`plain`](Self::plain)
/// and [`display_width`](Self::display_width) are the layout form.
///
/// The stripped form is only allocated when the raw text actually contains an
/// escape, so plain log lines cost one `String`.
#[derive(Clone, Debug)]
pub struct LogEntry {
    level: LogLevel,
    raw: String,
    /// Stripped text, or `None` when the raw text held no escape sequences.
    stripped: Option<String>,
    width: usize,
    /// Styled runs over the stripped text, empty when there are no escapes.
    spans: Vec<(Range<usize>, Style)>,
}

/// Level and text decide equality. Everything else an entry holds — the
/// stripped copy, the width, the parsed spans — is computed from the text, so
/// equal text cannot disagree on them. This is written out rather than derived
/// because [`Style`] holds floats and is not `Eq`, and an entry that lost `Eq`
/// would be a break for callers comparing captured output.
impl PartialEq for LogEntry {
    fn eq(&self, other: &Self) -> bool {
        self.level == other.level && self.raw == other.raw
    }
}

impl Eq for LogEntry {}

impl LogEntry {
    /// Create an entry from `text`, measuring it once at construction.
    ///
    /// Embedded newlines are not split: a console row is one entry, so a
    /// multi-line string draws as one row. Callers that want one row per line
    /// should push each line separately.
    #[must_use]
    pub fn new(level: LogLevel, text: impl Into<String>) -> Self {
        let raw = text.into();
        // The stripper borrows exactly when the text holds no `ESC`, so an
        // owned result is the stripped copy of a line that carried escapes.
        let stripped = match strip_ansi_sequences(&raw) {
            Cow::Borrowed(_) => None,
            Cow::Owned(stripped) => Some(stripped),
        };
        let width = display_width(stripped.as_deref().unwrap_or(&raw));
        // Parse the styled runs here, once, because the console re-reads them
        // for every visible entry on every frame: re-parsing a long captured
        // line at frame rate costs more than drawing it, and the entry is
        // immutable after construction, so the cache cannot go stale.
        let spans = if stripped.is_some() {
            parse_sgr_spans(&raw)
        } else {
            Vec::new()
        };
        Self {
            level,
            raw,
            stripped,
            width,
            spans,
        }
    }

    /// The level this entry was logged at.
    #[must_use]
    pub const fn level(&self) -> LogLevel {
        self.level
    }

    /// The text exactly as appended, escape sequences included. This is what a
    /// caller writing to an external terminal should pass through untouched.
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// The text with ANSI escape sequences removed — the form that is measured
    /// and drawn into a cell buffer.
    #[must_use]
    pub fn plain(&self) -> &str {
        self.stripped.as_deref().unwrap_or(&self.raw)
    }

    /// Whether the raw text carried escape sequences that were stripped for
    /// layout.
    #[must_use]
    pub const fn has_ansi(&self) -> bool {
        self.stripped.is_some()
    }

    /// Display width of the stripped text in terminal cells. Wide (CJK,
    /// full-width) clusters count as two cells; escape sequences count as none.
    #[must_use]
    pub const fn display_width(&self) -> usize {
        self.width
    }

    /// The styled runs the entry's escape sequences describe, in order, with
    /// ranges over [`plain`](Self::plain). Empty when the entry carries no
    /// escapes.
    pub(crate) fn spans(&self) -> &[(Range<usize>, Style)] {
        &self.spans
    }

    /// Bytes of stored text charged against the console's byte bound. Counts
    /// the raw text, the stripped copy's held capacity when one exists, and the
    /// parsed spans; it does not include per-entry struct overhead. The stripped
    /// copy is charged by capacity, not length: `strip_ansi_sequences` reserves
    /// the raw byte length and never shrinks, so an escape-heavy line holds far
    /// more than its visible text — charging length would let the cap bound
    /// half the real memory. The spans count because a heavily colored line
    /// allocates more of them than it has text, and the byte bound is there to
    /// bound memory rather than characters.
    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.raw.len()
            + self.stripped.as_ref().map_or(0, String::capacity)
            + self.spans.capacity() * size_of::<(Range<usize>, Style)>()
    }

    /// The longest prefix of [`plain`](Self::plain) that fits in `max_width`
    /// cells, cut on a grapheme boundary.
    ///
    /// A cluster that would straddle the right edge is dropped rather than
    /// split, so a wide character never leaves half a cell behind.
    #[must_use]
    pub fn truncated(&self, max_width: usize) -> &str {
        let text = self.plain();
        if self.width <= max_width {
            return text;
        }
        let mut used = 0usize;
        for (offset, cluster) in grapheme_indices(text) {
            let cluster_width = display_width(cluster);
            if used + cluster_width > max_width {
                return &text[..offset];
            }
            used += cluster_width;
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_is_stored_once() {
        // A log stream is mostly uncolored lines; paying for a second copy of
        // every one of them would double the memory the scrollback bound is
        // meant to cap.
        let entry = LogEntry::new(LogLevel::Info, "renderer started");
        assert!(!entry.has_ansi());
        assert_eq!(entry.plain(), entry.raw());
        assert_eq!(entry.byte_size(), "renderer started".len());
    }

    #[test]
    fn ansi_is_kept_raw_but_excluded_from_layout_width() {
        // Upstream PR #1108: the bytes must survive untransformed for
        // pass-through output, while layout is computed from stripped widths.
        // Measuring the raw text would push a colored line off the viewport.
        let entry = LogEntry::new(LogLevel::Warn, "\x1b[33mdisk almost full\x1b[0m");
        assert!(entry.has_ansi());
        assert_eq!(entry.raw(), "\x1b[33mdisk almost full\x1b[0m");
        assert_eq!(entry.plain(), "disk almost full");
        assert_eq!(entry.display_width(), 16);
    }

    #[test]
    fn osc_and_short_escapes_are_stripped() {
        // Captured program output carries more than SGR: title sets (OSC) and
        // charset selects (ESC ( B) would otherwise be measured as text and
        // drawn as garbage cells.
        let osc = LogEntry::new(LogLevel::Debug, "\x1b]0;title\x07ready");
        assert_eq!(osc.plain(), "ready");
        let st = LogEntry::new(LogLevel::Debug, "\x1b]8;;http://x\x1b\\link");
        assert_eq!(st.plain(), "link");
        let charset = LogEntry::new(LogLevel::Debug, "\x1b(Bplain");
        assert_eq!(charset.plain(), "plain");
        // An escape cut off mid-sequence must not leak its bytes into the row.
        let truncated = LogEntry::new(LogLevel::Debug, "tail\x1b[38;2;1");
        assert_eq!(truncated.plain(), "tail");
    }

    #[test]
    fn a_stray_escape_before_a_multibyte_character_does_not_abort_the_process() {
        // `OutputCapture` feeds this console arbitrary bytes from any library
        // or child process, so an `ESC` can land in front of any character. The
        // scanner used to step over the character's first byte, and stripping
        // then sliced inside it: a panic, which in release builds aborts, with
        // the terminal left in raw mode, the alternate screen on and mouse
        // tracking on. The character has to survive and the `ESC` has to go.
        let cases = [
            ("\x1b日本語", "日本語"),
            ("\x1b(日本語", "日本語"),
            ("\x1b🎉 shipped", "🎉 shipped"),
            ("\x1béclair", "éclair"),
            ("\x1b[日本語", "日本語"),
            ("tail\x1b", "tail"),
        ];
        for (raw, plain) in cases {
            let entry = LogEntry::new(LogLevel::Info, raw);
            assert_eq!(entry.plain(), plain, "for {raw:?}");
        }
    }

    #[test]
    fn escapes_are_parsed_once_at_construction() {
        // The console reads the spans of every visible entry on every frame.
        // Parsing them there re-scanned the whole raw line at frame rate, which
        // for a captured megabyte line cost more than the entire rest of the
        // frame, so they have to be ready before the first draw. The entry is
        // immutable, so parsing once is also always correct.
        let raw = "ok \x1b[31mfail\x1b[0m";
        let entry = LogEntry::new(LogLevel::Info, raw);
        assert_eq!(entry.spans(), parse_sgr_spans(raw));
        assert_eq!(entry.spans().len(), 2);
        // A line without escapes has nothing to cache and must not start paying
        // for a second allocation.
        let plain = LogEntry::new(LogLevel::Info, "renderer started");
        assert!(
            plain.spans().is_empty(),
            "expected empty, got {:?}",
            plain.spans()
        );
        assert_eq!(plain.byte_size(), "renderer started".len());
    }

    #[test]
    fn spans_slice_the_stripped_text_of_an_entry_with_a_stray_escape() {
        // The spans are cached on the entry and the console slices `plain()`
        // with them, so an offset that landed inside a character would panic at
        // draw time rather than here. Slicing every span proves the two agree.
        let entry = LogEntry::new(LogLevel::Info, "\x1b日本\x1b[31m語");
        let pieces: Vec<&str> = entry
            .spans()
            .iter()
            .map(|(range, _)| &entry.plain()[range.clone()])
            .collect();
        assert_eq!(pieces, ["日本", "語"]);
        assert_eq!(pieces.concat(), entry.plain());
    }

    #[test]
    fn cjk_width_is_measured_in_cells_not_bytes() {
        // Byte length would report 15 for this line and the console would think
        // it needs 15 columns; it needs 10. Measuring through the unicode stack
        // is what keeps truncation and scrollbars honest for CJK logs.
        let entry = LogEntry::new(LogLevel::Info, "日本語テスト");
        assert_eq!(entry.raw().len(), 18);
        assert_eq!(entry.display_width(), 12);
    }

    #[test]
    fn truncation_never_splits_a_wide_cluster() {
        // Cutting a two-cell character in half writes a lone continuation cell
        // and smears the rest of the row, so the cluster is dropped instead.
        let entry = LogEntry::new(LogLevel::Info, "ab日本");
        assert_eq!(entry.truncated(10), "ab日本");
        assert_eq!(entry.truncated(4), "ab日");
        // Width 3 cannot fit the third cell of 日, so it stops before it.
        assert_eq!(entry.truncated(3), "ab");
        assert_eq!(entry.truncated(0), "");
    }

    #[test]
    fn truncation_measures_the_stripped_text() {
        // The escape bytes occupy no cells, so a styled line must be allowed to
        // keep all of its visible characters.
        let entry = LogEntry::new(LogLevel::Error, "\x1b[31mfail\x1b[0m");
        assert_eq!(entry.truncated(4), "fail");
    }

    #[test]
    fn byte_size_charges_the_stripped_copys_held_capacity() {
        // strip_ansi_sequences reserves the raw byte length and never shrinks,
        // so an escape-heavy line holds roughly the raw length in its stripped
        // copy even though the visible text is a fraction of it. byte_size must
        // charge that held capacity, not the shorter used length, or the byte
        // cap bounds about half the real memory.
        // Here the raw is many escapes around a single visible character.
        let raw = "\x1b[31m\x1b[1m\x1b[4mx\x1b[0m";
        let entry = LogEntry::new(LogLevel::Info, raw);
        let plain_only = LogEntry::new(LogLevel::Info, "x");
        assert!(entry.has_ansi());
        assert_eq!(entry.plain(), "x");
        assert_eq!(entry.raw(), raw);
        assert_eq!(entry.display_width(), 1);
        assert_eq!(plain_only.plain(), entry.plain());
        assert_eq!(plain_only.byte_size(), 1);

        let stripped_cap = entry.stripped.as_ref().map_or(0, String::capacity);
        let span_bytes = entry.spans.capacity() * size_of::<(Range<usize>, Style)>();
        assert!(
            stripped_cap >= raw.len(),
            "stripped capacity {stripped_cap} should reserve at least raw len {}",
            raw.len()
        );
        assert_eq!(entry.byte_size(), raw.len() + stripped_cap + span_bytes);
        assert_ne!(
            entry.byte_size(),
            raw.len() + entry.plain().len() + span_bytes
        );
        assert_ne!(entry.byte_size(), plain_only.byte_size());
        // raw term + stripped capacity (>= raw.len()) alone is at least twice
        // the raw byte length; charging stripped.len() (== 1) would report far
        // less than what is held.
        assert!(
            entry.byte_size() >= 2 * raw.len(),
            "byte_size {} under-counts the held stripped capacity for raw len {}",
            entry.byte_size(),
            raw.len()
        );
    }
}
