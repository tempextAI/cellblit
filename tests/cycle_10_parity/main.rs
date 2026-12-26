//! Behavioral parity tests for Cycle 10 (GH #78,
//! , upstream PRs #2037, #2049, #2079, #2102, #2174):
//!
//! - Library rows L1-L4 (`STREAMING_MARKDOWN_DESIGN.md` D3, D4, D5):
//!   footnote numbering in `render_from`, multi-block HTML `<summary>` carry
//!   across comment blocks, `MarkdownRenderer::block_end_at_or_before`, and
//!   the streaming client cutback recipe on loose lists.
//! - Widget rows W1-W6 (`STREAMING_MARKDOWN_DESIGN.md` D1, D2, D6, D7, D8):
//!   every streaming frame matches a fresh `MarkdownRenderable` cell-for-cell
//!   plus `measure` and `hit_rect` across R1/F1/T1/S1/C1/H1, all drop causes,
//!   height limits, block children and `render_node` hooks, and stream end.
//! - Upstream PR #2174: `MarkdownRenderable::block_rows()` returns per-block
//!   `Range<u32>` row spans matching the rendered rows.
//! - GH #78: streaming work bound on growing documents and lists, plus
//!   `- - -` thematic break and setext heading parity.

#![cfg(feature = "markdown")]

use cellblit::Rgba;
use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::{MarkdownOptions, MarkdownStyle};
use cellblit::retained::{
    MarkdownOptions as WidgetMarkdownOptions, MarkdownRenderable, Renderable, RenderableOptions,
};

mod library_and_corpus;
mod widget_and_regressions;

pub(crate) const BG: Rgba = Rgba::from_rgba_u8(12, 16, 24, 255);

pub(crate) fn o1() -> MarkdownOptions {
    MarkdownOptions::default()
}

pub(crate) fn o2() -> MarkdownOptions {
    MarkdownOptions {
        table_header_rule: true,
        table_cell_padding: true,
        show_link_destinations: true,
        upstream_block_layout: true,
        html_subset: true,
        table_outer_border: true,
        wrap_code_blocks: true,
        quote_bar: true,
        task_list_glyphs: true,
        ..MarkdownOptions::default()
    }
}

pub(crate) fn o3() -> MarkdownOptions {
    MarkdownOptions {
        footnotes: true,
        ..o2()
    }
}

pub(crate) fn block_spacing_opts() -> MarkdownOptions {
    MarkdownOptions {
        block_spacing: true,
        ..MarkdownOptions::default()
    }
}

/// R1: early link reference whose definition arrives later, across chunks,
/// with a title on the next line.
pub(crate) const R1: &str = concat!(
    "Read [the guide][g] first.\n\n",
    "Middle paragraph that settles before the definition.\n\n",
    "Another settled paragraph.\n\n",
    "[g]: https://example.com/guide\n",
    "\"The Guide Title\"\n\n",
    "Final paragraph using [the guide][g] again.\n",
);

/// F1: footnotes with early ref + late def, reordered labels, duplicate def,
/// multi-paragraph def, and tail ref to an earlier label.
pub(crate) const F1: &str = concat!(
    "First ref[^late] and second[^early].\n\n",
    "[^early]: Early definition.\n\n",
    "    Indented continuation paragraph of early definition.\n\n",
    "Middle paragraph before late def.\n\n",
    "[^late]: Late definition arriving at the end.\n\n",
    "[^early]: Duplicate definition stays literal.\n\n",
    "Tail cites [^early] and [^late] again.\n",
);

/// T1: lists that transition from tight to loose, plus ordered and continuation.
pub(crate) const T1: &str = concat!(
    "- alpha\n",
    "- beta\n\n",
    "- gamma\n\n",
    "    continuation paragraph inside gamma\n\n",
    "1. first\n",
    "2. second\n\n",
    "3. third\n",
);

/// S1: setext headings, `para\n-\n`, `- - -` thematic break, table delimiter row,
/// and blockquote lazy continuation.
pub(crate) const S1: &str = concat!(
    "Setext heading\n===\n\n",
    "Not a heading\n\n===\n\n",
    "Para with dash\n-\n\n",
    "- - -\n\n",
    "Col A | Col B\n",
    "------|------\n",
    "val 1 | val 2\n\n",
    "> Quote start\n",
    "lazy continuation line\n",
);

/// C1: fences (tilde, list-followed fence, quoted fence, indented code with blank line).
pub(crate) const C1: &str = concat!(
    "- list item\n",
    "```rust\n",
    "fn main() {\n",
    "    let x = 42;\n",
    "}\n",
    "```\n\n",
    "~~~python\n",
    "def hi():\n",
    "    return 1\n",
    "~~~~~\n\n",
    "> ```sh\n",
    "> echo hi\n",
    "> ```\n\n",
    "    indented line 1\n\n",
    "    indented line 2\n\n",
    "After code.\n",
);

/// H1: `html_subset` with `<details><summary>`, comment block between summary and title,
/// multi-line comment spanning a blank line, and `<pre>` with blank lines.
pub(crate) const H1: &str = concat!(
    "Before details.\n\n",
    "<details>\n",
    "<summary>\n\n",
    "<!-- comment between summary and title -->\n\n",
    "Summary Title Paragraph\n\n",
    "<!-- multi-line\n\n",
    "comment spanning blank line -->\n\n",
    "Body after comment.\n",
    "</details>\n\n",
    "<pre>\n",
    "line a\n\n",
    "line b\n",
    "</pre>\n\n",
    "Closing paragraph.\n",
);

pub(crate) fn assert_same_cells(
    actual: &OptimizedBuffer,
    expected: &OptimizedBuffer,
    context: &str,
) {
    assert_eq!(actual.size(), expected.size(), "size mismatch: {context}");
    for y in 0..expected.height() {
        for x in 0..expected.width() {
            assert_eq!(
                actual.get(x, y),
                expected.get(x, y),
                "cell ({x}, {y}) mismatch: {context}"
            );
        }
    }
}

pub(crate) fn render_widget(
    widget: &MarkdownRenderable,
    width: u32,
    height: u32,
) -> OptimizedBuffer {
    let mut buf = OptimizedBuffer::new(width, height);
    buf.clear(BG);
    widget.render(&mut buf, 0.0);
    buf
}

pub(crate) fn fresh_widget(
    content: &str,
    style: MarkdownStyle,
    layout: MarkdownOptions,
    streaming: bool,
    width: u32,
    height: Option<u32>,
) -> MarkdownRenderable {
    MarkdownRenderable::new(
        "fresh",
        WidgetMarkdownOptions {
            content: content.to_owned(),
            style,
            streaming,
            layout,
            renderable: RenderableOptions {
                width: Some(width),
                height,
                ..RenderableOptions::default()
            },
            ..WidgetMarkdownOptions::default()
        },
    )
}

pub(crate) fn assert_widget_matches_fresh(
    live: &MarkdownRenderable,
    fresh: &MarkdownRenderable,
    width: u32,
    context: &str,
) {
    let live_h = live.measure(width);
    let fresh_h = fresh.measure(width);
    assert_eq!(live_h, fresh_h, "measure mismatch: {context}");

    let frame_h = live_h.max(fresh_h).max(1).saturating_add(2);
    assert_eq!(
        live.hit_rect(width, frame_h),
        fresh.hit_rect(width, frame_h),
        "hit_rect mismatch: {context}"
    );

    let live_buf = render_widget(live, width, frame_h);
    let fresh_buf = render_widget(fresh, width, frame_h);
    assert_same_cells(&live_buf, &fresh_buf, context);
}

pub(crate) fn split_chunks<'a>(doc: &'a str, sizes: &[usize]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut idx = 0usize;
    while pos < doc.len() {
        let step = sizes[idx % sizes.len()].max(1);
        let mut end = (pos + step).min(doc.len());
        while end < doc.len() && !doc.is_char_boundary(end) {
            end += 1;
        }
        out.push(&doc[pos..end]);
        pos = end;
        idx += 1;
    }
    out
}
