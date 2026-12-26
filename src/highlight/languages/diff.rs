//! Tokenizer for unified, context, and normal diffs (`diff`, `patch`).
//!
//! A diff line's role is fixed by its first characters, so every line is
//! classified on its own and no state crosses lines. The rules follow the
//! common editor grammars for diffs: a line starting `--- ` or `+++ ` is a
//! file header even inside a hunk, so a removed line whose text began `-- `
//! is drawn as a header. The one exception is the range line of a context
//! diff, `--- 1,3 ----`, which is drawn as a hunk range like its partner
//! `*** 1,3 ****`.
//!
//! The token kinds come from the existing set, chosen so that every built-in
//! color theme draws added lines green and removed lines red:
//!
//! | Line                                                  | Kind                    |
//! |-------------------------------------------------------|-------------------------|
//! | added (`+`, `>`)                                      | [`TokenKind::Function`] |
//! | removed (`-`, `<`)                                    | [`TokenKind::Error`]    |
//! | changed (`!`, context diffs)                          | [`TokenKind::Number`]   |
//! | hunk range (`@@ -1,3 +1,4 @@`, `3c3`, `*** 1,3 ****`) | [`TokenKind::Type`]     |
//! | file header (`diff`, `index`, `---`)                  | [`TokenKind::Keyword`]  |
//! | `\ No newline at end of file`, `---`                  | [`TokenKind::Comment`]  |
//!
//! A line that is exactly `---` is the separator of a normal diff, as in the
//! editor grammars, not a removed `--`. Context lines and any other text are
//! left unstyled.

use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{LineState, Tokenizer};

/// Line prefixes that open file-level metadata in `git diff` and `diff -u`
/// output.
const HEADER_PREFIXES: &[&str] = &[
    "diff ",
    "index ",
    "Index: ",
    "--- ",
    "+++ ",
    "*** ",
    "new file mode ",
    "deleted file mode ",
    "old mode ",
    "new mode ",
    "similarity index ",
    "dissimilarity index ",
    "rename from ",
    "rename to ",
    "copy from ",
    "copy to ",
    "Binary files ",
    "Only in ",
];

/// A line number or a `first,last` range of them: `3`, `5,7`, or `0`.
fn is_line_range(part: &str) -> bool {
    part.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && part.bytes().all(|b| b.is_ascii_digit() || b == b',')
}

/// Tokenizer for diffs and patches, registered as `Diff` for the `diff` and
/// `patch` extensions. It keeps no state between lines.
pub struct DiffTokenizer;

impl Default for DiffTokenizer {
    fn default() -> Self {
        Self
    }
}

impl DiffTokenizer {
    /// Create a diff tokenizer; the same value as `DiffTokenizer::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }

    /// End of a unified hunk range: the byte after the `@@` (or `@@@` for a
    /// combined diff) that closes `@@ -1,3 +1,4 @@`. The function context
    /// that git appends after it stays unstyled. A range that is never
    /// closed covers the whole line.
    fn hunk_range_end(line: &str) -> Option<usize> {
        let marker_len = line.bytes().take_while(|&b| b == b'@').count();
        if marker_len < 2 {
            return None;
        }
        let marker = &line[..marker_len];
        let rest = &line[marker_len..];
        Some(
            rest.find(marker)
                .map_or(line.len(), |close| marker_len + close + marker_len),
        )
    }

    /// A normal-diff command line such as `3c3`, `5,7d4`, or `10a11,12`.
    fn is_normal_range(line: &str) -> bool {
        let Some(op) = line.find(['a', 'c', 'd']) else {
            return false;
        };
        is_line_range(&line[..op]) && is_line_range(&line[op + 1..])
    }

    /// A context-diff hunk range: `*** 1,3 ****` over the old lines of a
    /// hunk and `--- 1,4 ----` over the new ones. Checked before the file
    /// headers, which start the same way.
    fn is_context_range(line: &str) -> bool {
        [("*** ", " ****"), ("--- ", " ----")]
            .iter()
            .any(|(open, close)| {
                line.strip_prefix(open)
                    .and_then(|rest| rest.strip_suffix(close))
                    .is_some_and(is_line_range)
            })
    }

    fn classify(line: &str) -> Option<(TokenKind, usize)> {
        let whole = line.len();
        if Self::is_context_range(line) {
            return Some((TokenKind::Type, whole));
        }
        if HEADER_PREFIXES
            .iter()
            .any(|prefix| line.starts_with(prefix))
        {
            return Some((TokenKind::Keyword, whole));
        }
        if let Some(end) = Self::hunk_range_end(line) {
            return Some((TokenKind::Type, end));
        }
        if line == "---" || (!line.is_empty() && line.bytes().all(|b| b == b'*')) {
            // The `---` between old and new lines of a normal diff, and the
            // `***************` between context-diff hunks.
            return Some((TokenKind::Comment, whole));
        }
        if Self::is_normal_range(line) {
            return Some((TokenKind::Type, whole));
        }
        let kind = match line.as_bytes().first()? {
            b'+' | b'>' => TokenKind::Function,
            b'-' | b'<' => TokenKind::Error,
            b'!' => TokenKind::Number,
            b'\\' => TokenKind::Comment,
            _ => return None,
        };
        Some((kind, whole))
    }
}

impl Tokenizer for DiffTokenizer {
    fn name(&self) -> &'static str {
        "Diff"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["diff", "patch"]
    }

    fn tokenize_line(&self, line: &str, _state: LineState) -> (Vec<Token>, LineState) {
        let tokens =
            Self::classify(line).map_or_default(|(kind, end)| vec![Token::new(kind, 0, end)]);
        (tokens, LineState::Normal)
    }
}
