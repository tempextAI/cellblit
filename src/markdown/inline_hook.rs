//! Synchronous inline hook for rewriting Markdown prose and table-cell spans
//! (upstream `anomalyco/opentui` PR #2023 / GH #75).

use std::cmp::Reverse;
use std::fmt;
use std::ops::Range;
use std::rc::Rc;

use crate::color::Rgba;
use crate::markdown::MarkdownStyle;
use crate::style::TextAttributes;

/// A custom text-link match returned by [`MarkdownInlineHook::from_text_links`].
///
/// Matches apply only to plain prose spans outside inline code spans, code
/// blocks, and existing Markdown links. Ranges outside the span, empty ranges,
/// or ranges not on UTF-8 character boundaries are ignored safely.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct MarkdownTextLink {
    /// Byte range within the input prose span text (`start..end`).
    pub range: Range<usize>,
    /// Hyperlink destination URL attached to the matched span.
    pub url: String,
    /// Optional replacement display label shown instead of `&text[range]`.
    pub label: Option<String>,
    /// Optional application-defined click target (never emitted to the terminal).
    pub target: Option<String>,
}

impl MarkdownTextLink {
    /// Create a text link matching `range` in the span and targeting `url`.
    #[must_use]
    pub fn new(range: Range<usize>, url: impl Into<String>) -> Self {
        Self {
            range,
            url: url.into(),
            label: None,
            target: None,
        }
    }

    /// Replace the visible text of the matched range with `label`.
    #[must_use]
    pub fn with_label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Attach an application-defined click target to the matched span.
    #[must_use]
    pub fn with_target(mut self, target: impl Into<String>) -> Self {
        self.target = Some(target.into());
        self
    }
}

/// One piece of a prose block's or table cell's display text, as an inline
/// hook sees and returns it (upstream `MarkdownInlineSpan`).
#[derive(Clone, Debug, PartialEq)]
pub struct MarkdownInlineSpan {
    /// Display text for this span.
    pub text: String,
    /// Foreground override, if any.
    pub fg: Option<Rgba>,
    /// Background override, if any.
    pub bg: Option<Rgba>,
    /// Text attributes (bold, italic, underline, etc.), if any.
    pub attributes: Option<TextAttributes>,
    /// Hyperlink URL already detected by Markdown (explicit link, autolink, or
    /// bare URL), or assigned by the hook.
    pub link: Option<String>,
    /// Whether this span is an inline code span.
    pub code: bool,
    /// Application-defined click target (for example, a session ID). Never
    /// emitted to the terminal.
    pub target: Option<String>,
}

/// Metadata passed to a [`MarkdownInlineHook`] for one prose block or table
/// cell (upstream `MarkdownInlineContext`).
#[derive(Debug)]
pub struct MarkdownInlineContext<'a> {
    /// Markdown source for the prose block (heading markers stripped) or table
    /// cell.
    pub source: &'a str,
    /// Whether markdown syntax concealment is enabled.
    pub conceal: bool,
    /// Active Markdown style for the renderable/renderer.
    pub style: &'a MarkdownStyle,
    /// `true` when the spans come from a table cell; `false` for paragraphs,
    /// headings, list items, and blockquotes.
    pub table_cell: bool,
}

type InlineHookFn =
    dyn for<'a> Fn(Vec<MarkdownInlineSpan>, &MarkdownInlineContext<'a>) -> Vec<MarkdownInlineSpan>;

/// Cloneable synchronous callback that rewrites inline Markdown spans before
/// layout and painting (upstream `MarkdownInlineHook`).
#[derive(Clone)]
pub struct MarkdownInlineHook {
    callback: Rc<InlineHookFn>,
}

impl MarkdownInlineHook {
    /// Wrap a synchronous span-rewriting closure.
    #[must_use]
    pub fn new(
        callback: impl for<'a> Fn(
            Vec<MarkdownInlineSpan>,
            &MarkdownInlineContext<'a>,
        ) -> Vec<MarkdownInlineSpan>
        + 'static,
    ) -> Self {
        Self {
            callback: Rc::new(callback),
        }
    }

    /// Build a [`MarkdownInlineHook`] from a custom text-link matcher
    /// (inspired by `anomalyco/rune` `#3575`).
    ///
    /// The matcher runs only on non-code spans that do not already carry a
    /// Markdown link (`!span.code && span.link.is_none()`). Invalid, empty,
    /// out-of-bounds, or non-UTF-8-boundary ranges are skipped safely. When
    /// multiple valid matches overlap, the earliest start (and longest span on
    /// a tie) wins and overlapping follow-ups are ignored. Matched spans adopt
    /// [`MarkdownStyle::link`] styling while preserving surrounding attributes.
    ///
    /// Render through `MarkdownRenderer::render_to_with_links_and_inline_hook`
    /// with a `LinkPool` to register the URLs. A `CliRenderer` registers URLs
    /// during retained paint if the presenting link policy permits them.
    #[must_use]
    pub fn from_text_links(
        matcher: impl for<'a> Fn(&str, &MarkdownInlineContext<'a>) -> Vec<MarkdownTextLink> + 'static,
    ) -> Self {
        Self::new(move |spans, ctx| {
            let mut out = Vec::with_capacity(spans.len());
            for span in spans {
                if span.code || span.link.is_some() || span.text.is_empty() {
                    out.push(span);
                    continue;
                }
                let text_len = span.text.len();
                let mut matches: Vec<MarkdownTextLink> = matcher(&span.text, ctx)
                    .into_iter()
                    .filter(|m| {
                        m.range.start < m.range.end
                            && m.range.end <= text_len
                            && span.text.is_char_boundary(m.range.start)
                            && span.text.is_char_boundary(m.range.end)
                    })
                    .collect();
                if matches.is_empty() {
                    out.push(span);
                    continue;
                }
                matches.sort_by_key(|m| (m.range.start, Reverse(m.range.end)));
                let mut cursor = 0_usize;
                for m in matches {
                    if m.range.start < cursor {
                        continue;
                    }
                    if m.range.start > cursor {
                        out.push(MarkdownInlineSpan {
                            text: span.text[cursor..m.range.start].to_owned(),
                            fg: span.fg,
                            bg: span.bg,
                            attributes: span.attributes,
                            link: None,
                            code: false,
                            target: span.target.clone(),
                        });
                    }
                    let mut linked = MarkdownInlineSpan {
                        text: m
                            .label
                            .unwrap_or_else(|| span.text[m.range.start..m.range.end].to_owned()),
                        fg: ctx.style.link.fg.or(span.fg),
                        bg: ctx.style.link.bg.or(span.bg),
                        attributes: span.attributes,
                        link: Some(m.url),
                        code: false,
                        target: m.target.or_else(|| span.target.clone()),
                    };
                    if !ctx.style.link.attributes.is_empty() {
                        let merged = linked.attributes.unwrap_or_else(TextAttributes::empty)
                            | ctx.style.link.attributes;
                        linked.attributes = Some(merged);
                    }
                    out.push(linked);
                    cursor = m.range.end;
                }
                if cursor < text_len {
                    let mut suffix = span;
                    suffix.text.drain(..cursor);
                    out.push(suffix);
                }
            }
            out
        })
    }

    /// Invoke the hook on `spans` with `context`.
    #[must_use]
    pub fn call(
        &self,
        spans: Vec<MarkdownInlineSpan>,
        context: &MarkdownInlineContext<'_>,
    ) -> Vec<MarkdownInlineSpan> {
        (self.callback)(spans, context)
    }

    /// Whether two hook handles point to the same underlying closure.
    #[must_use]
    pub fn same_callback(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.callback, &other.callback)
    }
}

impl fmt::Debug for MarkdownInlineHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarkdownInlineHook").finish_non_exhaustive()
    }
}

/// Normalize the source text offered to a [`MarkdownInlineHook`] for a prose
/// block: strips ATX heading prefixes/closing `#` runs and setext underlines,
/// matching upstream `hookSource`.
pub(crate) fn hook_source(raw: &str) -> String {
    let trimmed_end = raw.trim_end_matches(['\r', '\n']);
    let bytes = trimmed_end.as_bytes();
    let leading_spaces = bytes.iter().take(3).take_while(|&&b| b == b' ').count();
    let after_spaces = &trimmed_end[leading_spaces..];
    let hashes = after_spaces
        .as_bytes()
        .iter()
        .take(6)
        .take_while(|&&b| b == b'#')
        .count();
    if hashes > 0 {
        let after_hashes = &after_spaces[hashes..];
        if after_hashes.is_empty()
            || after_hashes.starts_with(' ')
            || after_hashes.starts_with('\t')
        {
            let body = after_hashes.trim_start_matches([' ', '\t']);
            let without_trailing_ws = body.trim_end_matches([' ', '\t']);
            let without_closing_hashes = without_trailing_ws.trim_end_matches('#');
            let cleaned = if without_closing_hashes.len() < without_trailing_ws.len()
                && (without_closing_hashes.is_empty()
                    || without_closing_hashes.ends_with([' ', '\t']))
            {
                without_closing_hashes
            } else {
                without_trailing_ws
            };
            return cleaned.trim().to_owned();
        }
    }

    // Strip a setext heading underline (`===` or `---`) on the final line.
    if let Some((head, tail)) = trimmed_end.rsplit_once('\n') {
        let tail_spaces = tail
            .as_bytes()
            .iter()
            .take(3)
            .take_while(|&&b| b == b' ')
            .count();
        let underline = tail[tail_spaces..].trim_end_matches([' ', '\t']);
        if !underline.is_empty()
            && (underline.bytes().all(|b| b == b'=') || underline.bytes().all(|b| b == b'-'))
        {
            return head.trim_end_matches('\r').to_owned();
        }
    }

    trimmed_end.to_owned()
}

/// Whether `source` matches `filter` (`None` matches every block/cell).
pub(crate) fn matches_inline_hook_filter(filter: Option<&[String]>, source: &str) -> bool {
    filter.is_none_or(|terms| terms.iter().any(|term| source.contains(term.as_str())))
}
