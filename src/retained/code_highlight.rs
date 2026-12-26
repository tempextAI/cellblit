//! Highlight values and callback types for the code renderable.
//!
//! Port of the upstream highlight shapes from `anomalyco/opentui`:
//! `SimpleHighlight` and `HighlightMeta` (`lib/tree-sitter/types.ts`), and
//! `HighlightContext`, `OnHighlightCallback`, `ChunkRenderContext` and
//! `OnChunksCallback` (`renderables/Code.ts`).
//!
//! Written differences from upstream:
//!
//! - Offsets are byte offsets into the whole content. Upstream counts UTF-16
//!   code units, because JavaScript strings index that way. A Rust `&str`
//!   slices by byte, so `&content[h.start..h.end]` is the highlighted text.
//! - `syntaxStyle` becomes the crate's [`Theme`]; `CodeRenderable` styles
//!   tokens through a theme, not a `SyntaxStyle`.
//! - The callbacks return their result directly. Upstream may also return a
//!   promise; this crate highlights synchronously, so there is nothing to
//!   wait for.
//!
//! [`tokens_to_highlights`] turns the per-line tokens of a
//! [`CodeView`](crate::text::CodeView) into upstream-shaped highlights.

use std::ops::Range;

use crate::highlight::{Theme, Token, TokenKind};
use crate::text::TextChunk;

/// Extra data on a highlight, upstream's `HighlightMeta`.
///
/// The tokenizers in this crate never set these fields. They exist so a
/// highlight callback can pass injection and conceal data through, as
/// upstream's tree-sitter client does.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HighlightMeta {
    /// The highlight comes from an injected language, upstream's
    /// `isInjection`. Absent upstream reads as `false`.
    pub is_injection: bool,
    /// The injected language name, upstream's `injectionLang`.
    pub injection_lang: Option<String>,
    /// The highlighted range contains an injected language, upstream's
    /// `containsInjection`. Absent upstream reads as `false`.
    pub contains_injection: bool,
    /// Replacement text when the range is concealed, upstream's `conceal`.
    /// Upstream's type is `string | null` and optional, and it treats an
    /// explicit `null` as set; `None` here means absent only.
    pub conceal: Option<String>,
    /// Replacement for concealed lines, upstream's `concealLines`. Same
    /// absent-only rule as [`conceal`](Self::conceal).
    pub conceal_lines: Option<String>,
}

/// One highlighted range of the content, upstream's `SimpleHighlight`
/// tuple `[start, end, group, meta?]`.
///
/// `start..end` is a byte range into the whole content, not into one line.
/// Upstream counts UTF-16 code units instead; the two agree only for ASCII.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimpleHighlight {
    /// Byte offset of the first highlighted byte in the whole content.
    pub start: usize,
    /// Byte offset one past the last highlighted byte in the whole content.
    pub end: usize,
    /// The highlight group, a scope name such as `keyword` or
    /// `constant.numeric`.
    pub group: String,
    /// Optional injection and conceal data.
    pub meta: Option<HighlightMeta>,
}

impl SimpleHighlight {
    /// A highlight over the byte range `start..end` with `group` and no meta.
    #[must_use]
    pub fn new(start: usize, end: usize, group: impl Into<String>) -> Self {
        debug_assert!(start <= end, "highlight range must be start <= end");
        Self {
            start,
            end,
            group: group.into(),
            meta: None,
        }
    }
}

/// What a highlight callback receives besides the highlights, upstream's
/// `HighlightContext`.
///
/// It derives no `PartialEq` because [`Theme`] has none.
#[derive(Clone, Copy, Debug)]
pub struct HighlightContext<'a> {
    /// The whole content the highlights index into.
    pub content: &'a str,
    /// The filetype the content was highlighted as.
    pub filetype: &'a str,
    /// The theme in use, upstream's `syntaxStyle`.
    pub syntax_style: &'a Theme,
}

/// What a chunk callback receives besides the chunks, upstream's
/// `ChunkRenderContext`. It carries the [`HighlightContext`] fields plus the
/// highlights the chunks were built from.
///
/// It derives no `PartialEq` because [`Theme`] has none.
#[derive(Clone, Copy, Debug)]
pub struct ChunkRenderContext<'a> {
    /// The whole content the highlights index into.
    pub content: &'a str,
    /// The filetype the content was highlighted as.
    pub filetype: &'a str,
    /// The theme in use, upstream's `syntaxStyle`.
    pub syntax_style: &'a Theme,
    /// The highlights the chunks were built from.
    pub highlights: &'a [SimpleHighlight],
    /// The byte range of the content behind each chunk, upstream's
    /// `sourceRanges`. Upstream fills it only when a chunk callback is set.
    pub source_ranges: Option<&'a [Range<usize>]>,
}

/// Rewrites highlights before chunks are built, upstream's
/// `OnHighlightCallback`. `Some` replaces the highlights; `None` keeps them,
/// as upstream keeps them on `undefined`.
pub type OnHighlightCallback =
    Box<dyn FnMut(&[SimpleHighlight], &HighlightContext<'_>) -> Option<Vec<SimpleHighlight>>>;

/// Rewrites the styled chunks before they are drawn, upstream's
/// `OnChunksCallback`. `Some` replaces the chunks; `None` keeps them, as
/// upstream keeps them on `undefined`.
pub type OnChunksCallback =
    Box<dyn FnMut(&[TextChunk], &ChunkRenderContext<'_>) -> Option<Vec<TextChunk>>>;

/// Byte offset of the start of each line of `content`.
///
/// Lines are the ones [`str::lines`] yields, which is how
/// [`CodeView`](crate::text::CodeView) splits content: a `\r\n` ending counts
/// both bytes, and a final line ending does not start another line. Empty
/// content has no lines.
#[must_use]
pub fn line_start_offsets(content: &str) -> Vec<usize> {
    let mut offset = 0;
    content
        .split_inclusive('\n')
        .map(|line| {
            let start = offset;
            offset += line.len();
            start
        })
        .collect()
}

/// Turn per-line tokens into highlights over the whole content.
///
/// `line_tokens[i]` holds the tokens of line `i` with byte offsets into that
/// line, which is how [`CodeView`](crate::text::CodeView) stores them.
/// `line_starts[i]` is the byte offset where line `i` begins in the whole
/// content, as [`line_start_offsets`] returns it. Plain-text tokens
/// ([`TokenKind::Text`]) give no highlight, because upstream's highlights
/// hold only tree-sitter captures. Every other token becomes one
/// [`SimpleHighlight`] whose range is moved by its line start and whose group
/// is [`TokenKind::scope_name`](crate::highlight::TokenKind::scope_name).
/// Order is kept and `meta` is `None`. Lines past the end of the shorter slice
/// are ignored.
#[must_use]
pub fn tokens_to_highlights(
    line_tokens: &[Vec<Token>],
    line_starts: &[usize],
) -> Vec<SimpleHighlight> {
    line_tokens
        .iter()
        .zip(line_starts)
        .flat_map(|(tokens, &line_start)| {
            tokens
                .iter()
                .filter(|token| token.kind != TokenKind::Text)
                .map(move |token| {
                    SimpleHighlight::new(
                        line_start + token.start,
                        line_start + token.end,
                        token.kind.scope_name(),
                    )
                })
        })
        .collect()
}
