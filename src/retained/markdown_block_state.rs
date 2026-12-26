//! Read-only per-block state of a [`MarkdownRenderable`].
//!
//! Mirrors upstream `BlockState` (`Markdown.ts`) and its stable block count.
//! The view is built from the current content on each call, with the blocks
//! split as the render-node hook is offered them. A hosted child handle comes
//! from the last render and is shown only while the block at its index keeps
//! the same kind and raw text, which is when the next render keeps the child.
//! In block-children mode the next render also keeps the handle of a block
//! whose kind alone is unchanged.
//!
//! [`MarkdownRenderable`]: super::MarkdownRenderable

use super::base::RenderableHandle;
use super::markdown_node::{MarkdownToken, MarkdownTokenKind};
use super::markdown_parse_state::{ParsedToken, parse_incremental};

/// Upstream `trailingUnstable` while streaming.
pub(crate) const STREAMING_TRAILING_UNSTABLE: usize = 2;

/// One top-level block of a [`MarkdownRenderable`]: upstream `BlockState`.
///
/// Upstream's `tableContentCache` has no counterpart: the widget keeps no
/// table cache.
///
/// [`MarkdownRenderable`]: super::MarkdownRenderable
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BlockState {
    token: MarkdownToken,
    margin_top: u32,
    hosted: Option<RenderableHandle>,
    /// The hosted child is a render-node hook's, not one the widget built.
    custom: bool,
}

impl BlockState {
    /// The block's token.
    #[must_use]
    pub const fn token(&self) -> &MarkdownToken {
        &self.token
    }

    /// The block's source text: upstream `tokenRaw`.
    #[must_use]
    pub fn raw(&self) -> &str {
        &self.token.raw
    }

    /// Blank rows above the block by upstream's top-level rule
    /// (`shouldAddTopLevelMargin`): 0 for the first block; 1 when this block
    /// or the one before is a heading, list, code block, table, block quote
    /// or thematic break; 1 between two paragraphs separated by a blank
    /// line; otherwise 0. A display-math block counts as a paragraph.
    ///
    /// The widget does not yet apply this margin to hosted children.
    #[must_use]
    pub const fn margin_top(&self) -> u32 {
        self.margin_top
    }

    /// The child a render-node hook returned for this block, if any.
    #[must_use]
    pub const fn hosted(&self) -> Option<RenderableHandle> {
        self.hosted
    }

    /// Upstream `tracksInterBlockMargin`: false for a hook's custom child,
    /// which gets no blank rows after it. A block drawn flat, or by a child
    /// that block-children mode built, takes the rows the flat draw gives it.
    #[must_use]
    pub const fn tracks_inter_block_margin(&self) -> bool {
        !(self.custom && self.hosted.is_some())
    }

    /// Upstream `canUpdateInPlace`: false for a hook's custom child, which
    /// is replaced rather than updated. A block drawn flat is redrawn from
    /// the content, and a child that block-children mode built keeps its
    /// handle and position across an edit that keeps the block's kind, so it
    /// is true there.
    #[must_use]
    pub const fn can_update_in_place(&self) -> bool {
        !(self.custom && self.hosted.is_some())
    }
}

/// Build the block states of `content` from its `blocks`, attaching each
/// `tracked` handle whose block at the same index has the same kind and raw
/// text.
pub(crate) fn block_states(
    content: &str,
    blocks: Vec<MarkdownToken>,
    tracked: &[(&MarkdownToken, Option<RenderableHandle>)],
    custom: bool,
) -> Vec<BlockState> {
    let mut states: Vec<BlockState> = Vec::with_capacity(blocks.len());
    for (index, token) in blocks.into_iter().enumerate() {
        let margin_top = states
            .last()
            .map_or(0, |prev| top_level_margin(content, &prev.token, &token));
        let hosted = tracked
            .get(index)
            .filter(|(old, _)| old.kind == token.kind && old.raw == token.raw)
            .and_then(|(_, handle)| *handle);
        states.push(BlockState {
            token,
            margin_top,
            hosted,
            custom,
        });
    }
    states
}

/// How many leading `blocks` a streaming update treats as final.
///
/// A parse of `content` holds back the last two top-level tokens while
/// `streaming` and none otherwise; a block is stable when it ends at or
/// before the end of the last stable token.
pub(crate) fn stable_block_count(
    content: &str,
    blocks: &[MarkdownToken],
    math: bool,
    streaming: bool,
) -> usize {
    let trailing = if streaming {
        STREAMING_TRAILING_UNSTABLE
    } else {
        0
    };
    let parsed = parse_incremental(content, None, trailing, math);
    stable_block_count_of(&parsed.tokens, blocks, streaming)
}

/// [`stable_block_count`] for a text whose top-level tokens are `tokens`.
///
/// The stable tokens are all but the last two while `streaming` and all
/// otherwise, as a new parse of the text gives them.
pub(crate) fn stable_block_count_of(
    tokens: &[ParsedToken],
    blocks: &[MarkdownToken],
    streaming: bool,
) -> usize {
    let trailing = if streaming {
        STREAMING_TRAILING_UNSTABLE
    } else {
        0
    };
    let Some(stable_end) = tokens
        .len()
        .saturating_sub(trailing)
        .checked_sub(1)
        .and_then(|last| tokens.get(last))
        .map(|token| token.end)
    else {
        return 0;
    };
    blocks
        .iter()
        .take_while(|block| block.source.end <= stable_end)
        .count()
}

/// Upstream `shouldAddTopLevelMargin` for `current` after `prev`.
fn top_level_margin(content: &str, prev: &MarkdownToken, current: &MarkdownToken) -> u32 {
    if separated(prev.kind) || separated(current.kind) {
        return 1;
    }
    if !paragraph(prev.kind) || !paragraph(current.kind) {
        return 0;
    }
    // Blank lines belong to no token here, so the source from the start of
    // `prev` to the start of `current` is upstream's `prev.raw + gapBefore`.
    let before = content
        .get(prev.source.start..current.source.start)
        .unwrap_or_default();
    u32::from(trailing_line_breaks(before) >= 2)
}

const fn separated(kind: MarkdownTokenKind) -> bool {
    matches!(
        kind,
        MarkdownTokenKind::Heading
            | MarkdownTokenKind::List
            | MarkdownTokenKind::Code
            | MarkdownTokenKind::Table
            | MarkdownTokenKind::BlockQuote
            | MarkdownTokenKind::HorizontalRule
    )
}

const fn paragraph(kind: MarkdownTokenKind) -> bool {
    matches!(kind, MarkdownTokenKind::Paragraph | MarkdownTokenKind::Math)
}

/// The number of line breaks (`\n` or `\r\n`) that end `text`.
fn trailing_line_breaks(text: &str) -> usize {
    let mut rest = text;
    let mut count = 0;
    while let Some(stripped) = rest.strip_suffix('\n') {
        rest = stripped.strip_suffix('\r').unwrap_or(stripped);
        count += 1;
    }
    count
}
