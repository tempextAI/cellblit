//! Highlights to styled text chunks.
//!
//! Port of upstream `treeSitterToTextChunks`
//! (`lib/tree-sitter-styled-text.ts`, lines 40-285, `anomalyco/opentui`).
//! [`highlights_to_text_chunks_with_conceal`] applies conceal when asked;
//! [`highlights_to_text_chunks`] is the same builder with conceal off, so
//! concealing highlights are styled like any other group there.
//!
//! The rules follow upstream:
//!
//! - Zero-length highlights are skipped.
//! - Text that no highlight covers becomes one chunk with the base
//!   highlight's style, or the theme's default style when no base highlight
//!   is set.
//! - Where highlights overlap, every active group is merged into one style.
//!   Groups are ordered by specificity (the number of dot-separated parts,
//!   fewest first), then by their index in the list (earlier first). A later
//!   group's foreground and background override an earlier group's. So the
//!   most specific group wins, and a tie goes to the highlight listed later.
//! - The merge starts from the base highlight's style when one is set. When
//!   nothing was merged, the theme's default style is used.
//! - With conceal on, a segment under a concealing highlight (one with
//!   `meta.conceal` set, or group `conceal`, or a group starting with
//!   `conceal.`) is replaced. The first such highlight in the order the
//!   active highlights opened decides. The replacement is `meta.conceal`
//!   when set, else one space for group `conceal.with.space`, else nothing.
//!   A non-empty replacement is one chunk in the theme's default style, not
//!   the base highlight's, and its source range is the replaced segment; an
//!   empty one emits no chunk and no range.
//! - With conceal on, where a highlight ends, one following byte is skipped:
//!   a newline when `meta.conceal_lines` is set; else a space when
//!   `meta.conceal` is `" "`; else a space when `meta.conceal` is empty, the
//!   group is exactly `conceal` and the highlight is not from an injection.
//!
//! Written differences from upstream:
//!
//! - A group name resolves to a style through
//!   [`TokenKind::from_scope_name`], which picks the longest known scope the
//!   name starts with. When that kind has no style of its own in the
//!   [`Theme`], the first dot-separated part is tried, as upstream tries the
//!   whole name and then its first part; a bare parent such as `comment`
//!   resolves to the first kind whose scope starts with `comment.`. A group
//!   that still finds no style adds nothing, as an unknown group adds
//!   nothing upstream.
//! - Text attributes are a bit set with no "unset" state, so attributes are
//!   combined with a bitwise OR. Upstream lets a later `bold: false` clear an
//!   earlier `bold: true`; here it cannot.
//! - Offsets are byte offsets. An end past the content is clamped to its
//!   length, a start past its end counts as zero length, an offset strictly
//!   inside a multi-codepoint non-CRLF grapheme cluster snaps to that
//!   cluster's end so adjacent highlights never split a cluster across chunks,
//!   and any remaining non-char-boundary segment is dropped instead of
//!   panicking. Upstream slices UTF-16 strings and never fails.
//! - Injection suppression (`containsInjection`, `markup.raw.block`) is not
//!   applied; no highlighter in this crate produces injections yet.

use std::ops::Range;

use crate::highlight::{Theme, TokenKind};
use crate::retained::code_highlight::SimpleHighlight;
use crate::style::Style;
use crate::text::TextChunk;
use crate::unicode::grapheme_indices;

/// Collect sorted `(start, end)` byte intervals for non-CRLF multi-codepoint
/// grapheme clusters in `content` in one O(N) pass.
///
/// Pure-ASCII text returns an empty vector with no segmentation scan.
fn multi_codepoint_clusters(content: &str) -> Vec<(usize, usize)> {
    if content.is_ascii() {
        return Vec::new();
    }
    let mut clusters = Vec::new();
    for (g_start, g) in grapheme_indices(content) {
        if g != "\r\n" && g.chars().nth(1).is_some() {
            clusters.push((g_start, g_start + g.len()));
        }
    }
    clusters
}

/// Snap a byte offset that lands strictly inside a non-CRLF multi-codepoint
/// grapheme cluster to the cluster's exclusive end byte in O(log K) time so
/// two adjacent highlights never tear a combining-mark or ZWJ cluster across
/// chunks (GH #79 / upstream PRs #2030, #2036).
fn snap_grapheme_boundary(offset: usize, clusters: &[(usize, usize)]) -> usize {
    if clusters.is_empty() {
        return offset;
    }
    let idx = clusters.partition_point(|&(g_start, _)| g_start < offset);
    if idx > 0 {
        let (_, g_end) = clusters[idx - 1];
        if offset < g_end {
            return g_end;
        }
    }
    offset
}

/// One end of a highlight range, upstream's `Boundary`.
#[derive(Clone, Copy)]
struct Boundary {
    offset: usize,
    is_start: bool,
    index: usize,
}

/// Turn `content` and its highlights into styled chunks, upstream's
/// `treeSitterToTextChunks` with conceal off.
///
/// `base_highlight` names the group whose style plain text takes and every
/// highlighted run starts from, upstream's `baseHighlight`. When
/// `source_ranges` is `Some`, the byte range of `content` behind each
/// emitted chunk is pushed onto it, one range per chunk in order, upstream's
/// `options.ranges`. Empty content gives no chunks. Same as
/// [`highlights_to_text_chunks_with_conceal`] with `conceal` false.
#[must_use]
pub fn highlights_to_text_chunks(
    content: &str,
    highlights: &[SimpleHighlight],
    theme: &Theme,
    base_highlight: Option<&str>,
    source_ranges: Option<&mut Vec<Range<usize>>>,
) -> Vec<TextChunk> {
    highlights_to_text_chunks_with_conceal(
        content,
        highlights,
        theme,
        base_highlight,
        false,
        source_ranges,
    )
}

/// Turn `content` and its highlights into styled chunks, upstream's
/// `treeSitterToTextChunks`, with conceal applied when `conceal` is true
/// (upstream's `options.enabled`).
///
/// The other arguments are as for [`highlights_to_text_chunks`]. See the
/// module documentation for the conceal rules.
#[doc(alias = "treeSitterToTextChunks")]
#[must_use]
pub fn highlights_to_text_chunks_with_conceal(
    content: &str,
    highlights: &[SimpleHighlight],
    theme: &Theme,
    base_highlight: Option<&str>,
    conceal: bool,
    mut source_ranges: Option<&mut Vec<Range<usize>>>,
) -> Vec<TextChunk> {
    let len = content.len();
    let default_style = theme.default_style();
    let base_style = base_highlight.and_then(|group| group_style(theme, group));
    let plain_style = base_style.unwrap_or(default_style);

    let clusters = multi_codepoint_clusters(content);

    let mut boundaries: Vec<Boundary> = Vec::with_capacity(highlights.len() * 2);
    for (index, highlight) in highlights.iter().enumerate() {
        let raw_end = highlight.end.min(len);
        let raw_start = highlight.start.min(raw_end);
        if raw_start == raw_end {
            continue;
        }
        let start = snap_grapheme_boundary(raw_start, &clusters);
        let end = snap_grapheme_boundary(raw_end, &clusters);
        if start >= end {
            continue;
        }
        boundaries.push(Boundary {
            offset: start,
            is_start: true,
            index,
        });
        boundaries.push(Boundary {
            offset: end,
            is_start: false,
            index,
        });
    }
    // Ends sort before starts at one offset, so old ranges close before new
    // ones open there. The sort is stable, as upstream's is.
    boundaries.sort_by_key(|boundary| (boundary.offset, boundary.is_start));

    let mut chunks = Vec::new();
    let mut active: Vec<usize> = Vec::new();
    let mut current = 0;

    for boundary in &boundaries {
        if current < boundary.offset {
            let segment = current..boundary.offset;
            let concealer = if conceal {
                active
                    .iter()
                    .filter_map(|&index| highlights.get(index))
                    .find(|highlight| is_concealing(highlight))
            } else {
                None
            };
            if let Some(concealer) = concealer {
                let replacement = replacement_text(concealer);
                if !replacement.is_empty() {
                    push_text(
                        &mut chunks,
                        &mut source_ranges,
                        replacement,
                        segment,
                        default_style,
                    );
                }
            } else {
                let style = if active.is_empty() {
                    plain_style
                } else {
                    merged_style(theme, highlights, &active, base_style, default_style)
                };
                push_chunk(&mut chunks, &mut source_ranges, content, segment, style);
            }
        }
        if boundary.is_start {
            active.push(boundary.index);
        } else {
            active.retain(|&index| index != boundary.index);
            if conceal
                && highlights
                    .get(boundary.index)
                    .is_some_and(|highlight| skips_next_byte(highlight, content, boundary.offset))
            {
                let skipped = boundary.offset + 1;
                // Do not split a multi-codepoint cluster whose base is the
                // space after a conceal marker (for example `"# \u{0301}Title"`).
                if snap_grapheme_boundary(skipped, &clusters) == skipped {
                    current = skipped;
                    continue;
                }
            }
        }
        current = boundary.offset;
    }

    if current < len {
        push_chunk(
            &mut chunks,
            &mut source_ranges,
            content,
            current..len,
            plain_style,
        );
    }
    chunks
}

/// The theme style a group name resolves to, or `None` when the group has
/// no style of its own.
///
/// As upstream does, the whole name is tried first and then only its first
/// dot-separated part, so a bare `comment` finds the comment style.
fn group_style(theme: &Theme, group: &str) -> Option<Style> {
    let explicit = |kind: TokenKind| theme.explicit_style(kind).copied();
    TokenKind::from_scope_name(group)
        .and_then(explicit)
        .or_else(|| {
            let parent = group.split('.').next()?;
            parent_kind(parent).and_then(explicit)
        })
}

/// The kind a bare parent group names: the kind whose scope is `parent`
/// itself, or else the first kind in [`TokenKind::ALL`] whose scope starts
/// with `parent.`. So `comment` gives [`TokenKind::Comment`].
fn parent_kind(parent: &str) -> Option<TokenKind> {
    TokenKind::from_scope_name(parent).or_else(|| {
        TokenKind::ALL.into_iter().find(|kind| {
            kind.scope_name()
                .strip_prefix(parent)
                .is_some_and(|rest| rest.starts_with('.'))
        })
    })
}

/// Upstream's `getSpecificity`: the number of dot-separated parts.
fn specificity(group: &str) -> usize {
    group.split('.').count()
}

/// Merge the styles of the active highlights in upstream's cascade order.
fn merged_style(
    theme: &Theme,
    highlights: &[SimpleHighlight],
    active: &[usize],
    base_style: Option<Style>,
    default_style: Style,
) -> Style {
    let mut order: Vec<(usize, usize)> = active
        .iter()
        .filter_map(|&index| {
            highlights
                .get(index)
                .map(|highlight| (specificity(&highlight.group), index))
        })
        .collect();
    order.sort_unstable();

    let mut merged = base_style.unwrap_or(Style::NONE);
    for (_, index) in order {
        let Some(style) = highlights
            .get(index)
            .and_then(|highlight| group_style(theme, &highlight.group))
        else {
            continue;
        };
        if style.fg.is_some() {
            merged.fg = style.fg;
        }
        if style.bg.is_some() {
            merged.bg = style.bg;
        }
        merged.attributes |= style.attributes;
    }

    if merged == Style::NONE {
        default_style
    } else {
        merged
    }
}

/// Whether a highlight conceals its text: `meta.conceal` is set, or the
/// group is `conceal` or starts with `conceal.`.
fn is_concealing(highlight: &SimpleHighlight) -> bool {
    highlight
        .meta
        .as_ref()
        .is_some_and(|meta| meta.conceal.is_some())
        || highlight.group == "conceal"
        || highlight.group.starts_with("conceal.")
}

/// The text a concealing highlight shows in place of its segment.
fn replacement_text(highlight: &SimpleHighlight) -> &str {
    match highlight
        .meta
        .as_ref()
        .and_then(|meta| meta.conceal.as_deref())
    {
        Some(text) => text,
        None if highlight.group == "conceal.with.space" => " ",
        None => "",
    }
}

/// Whether the byte at `offset`, just past the end of `highlight`, is
/// skipped, as upstream's end-boundary `continue`.
fn skips_next_byte(highlight: &SimpleHighlight, content: &str, offset: usize) -> bool {
    let Some(meta) = highlight.meta.as_ref() else {
        return false;
    };
    let next = content.as_bytes().get(offset).copied();
    if meta.conceal_lines.is_some() && next == Some(b'\n') {
        return true;
    }
    match meta.conceal.as_deref() {
        Some(" ") => next == Some(b' '),
        Some("") => highlight.group == "conceal" && !meta.is_injection && next == Some(b' '),
        _ => false,
    }
}

/// Push one chunk for `range` of `content`, and its range when asked.
fn push_chunk(
    chunks: &mut Vec<TextChunk>,
    source_ranges: &mut Option<&mut Vec<Range<usize>>>,
    content: &str,
    range: Range<usize>,
    style: Style,
) {
    let Some(text) = content.get(range.clone()) else {
        return;
    };
    push_text(chunks, source_ranges, text, range, style);
}

/// Push one chunk showing `text` for `range`, and its range when asked.
fn push_text(
    chunks: &mut Vec<TextChunk>,
    source_ranges: &mut Option<&mut Vec<Range<usize>>>,
    text: &str,
    range: Range<usize>,
    style: Style,
) {
    chunks.push(TextChunk {
        text: text.to_owned(),
        fg: style.fg,
        bg: style.bg,
        attributes: Some(style.attributes),
        link: None,
    });
    if let Some(ranges) = source_ranges.as_deref_mut() {
        ranges.push(range);
    }
}
