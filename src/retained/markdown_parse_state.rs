//! Incremental parse state for streaming Markdown.
//!
//! Mirrors upstream `ParseState` and `parseMarkdownIncremental`
//! (`markdown-parser.ts`). A new parse keeps the leading top-level tokens of
//! the previous parse whose source text is unchanged, holds back the last
//! `trailing_unstable` of them, and parses only the text after the kept
//! tokens.
//!
//! Upstream's lexer emits tokens for blank space, so its tokens cover the
//! whole text and it walks their `raw` lengths. Here blank lines between
//! blocks belong to no token, so each token records its end offset, and a
//! token is kept when the new text starts with the previous text up to that
//! end.

use super::markdown::top_level_tokens;
use super::markdown_node::MarkdownToken;

/// One top-level token of a [`ParseState`] with its end offset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedToken {
    /// The top-level block.
    pub token: MarkdownToken,
    /// Byte offset in [`ParseState::content`] just past the block's source.
    pub end: usize,
}

/// The result of one Markdown parse: upstream `ParseState`.
///
/// Pass it back to [`parse_markdown_incremental`] with the next text to
/// reuse its unchanged leading tokens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseState {
    /// The parsed text.
    pub content: String,
    /// The top-level tokens of `content`, in source order.
    pub tokens: Vec<ParsedToken>,
    /// Upstream `stableTokenCount`: how many leading tokens the caller may
    /// treat as final.
    pub stable_token_count: usize,
    /// Whether math was parsed; a state parsed with other settings is never
    /// reused.
    math: bool,
}

/// Parse `new` and reuse the unchanged leading tokens of `prev`: upstream
/// `parseMarkdownIncremental`.
///
/// With no `prev`, or a `prev` without tokens, the whole text is parsed and
/// `stable_token_count` is the token count less `trailing_unstable`.
/// Otherwise the leading tokens of `prev` whose source is unchanged in `new`
/// are kept, the last `trailing_unstable` of them are dropped, and the rest
/// of `new` is parsed. `stable_token_count` is then the kept count, or every
/// token when `trailing_unstable` is 0. Upstream streaming passes 2 and a
/// finished document 0.
///
/// The parse follows the flat Markdown renderer's options without math.
#[must_use]
pub fn parse_markdown_incremental(
    new: &str,
    prev: Option<ParseState>,
    trailing_unstable: usize,
) -> ParseState {
    parse_incremental(new, prev, trailing_unstable, false)
}

/// [`parse_markdown_incremental`] with math parsing set by `math`. A `prev`
/// parsed with a different `math` setting is not reused.
pub(crate) fn parse_incremental(
    new: &str,
    prev: Option<ParseState>,
    trailing_unstable: usize,
    math: bool,
) -> ParseState {
    let Some(prev) = prev.filter(|prev| !prev.tokens.is_empty() && prev.math == math) else {
        let tokens = parse_from(new, 0, math);
        let stable_token_count = tokens.len().saturating_sub(trailing_unstable);
        return ParseState {
            content: new.to_owned(),
            tokens,
            stable_token_count,
            math,
        };
    };

    let common = common_prefix_len(&prev.content, new);
    let matching = prev
        .tokens
        .iter()
        .take_while(|parsed| parsed.end <= common)
        .count();
    let reuse_count = matching.saturating_sub(trailing_unstable);
    let mut tokens = prev.tokens;
    tokens.truncate(reuse_count);
    let offset = tokens.last().map_or(0, |parsed| parsed.end);

    let remaining = new.get(offset..).unwrap_or_default();
    if remaining.is_empty() {
        let stable_token_count = tokens.len();
        return ParseState {
            content: new.to_owned(),
            tokens,
            stable_token_count,
            math,
        };
    }

    tokens.extend(parse_from(new, offset, math));
    let stable_token_count = if trailing_unstable == 0 {
        tokens.len()
    } else {
        reuse_count
    };
    ParseState {
        content: new.to_owned(),
        tokens,
        stable_token_count,
        math,
    }
}

/// Parse `content` from byte `offset` on, with offsets relative to the
/// whole of `content`.
fn parse_from(content: &str, offset: usize, math: bool) -> Vec<ParsedToken> {
    let tail = content.get(offset..).unwrap_or_default();
    top_level_tokens(tail, math)
        .into_iter()
        .map(|mut token| {
            token.source = token.source.start + offset..token.source.end + offset;
            let end = token.source.end;
            ParsedToken { token, end }
        })
        .collect()
}

/// The length in bytes of the longest common prefix of `a` and `b`.
fn common_prefix_len(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}
