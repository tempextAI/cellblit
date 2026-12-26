//! Behaviour tests for incremental streaming Markdown rendering entries.
//!
//! A client that streams a reply keeps the rows it already drew and draws
//! only what follows. These tests check three entries against the renderer's
//! existing whole render, cell for cell:
//!
//! - `markdown_stable_boundary`: the settled offset of a growing text,
//!   without a `MarkdownRenderable`.
//! - `MarkdownRenderer::render_from`: the rows after a top-level block end.
//!   Drawn after the rows of the text before that end, they complete the
//!   whole render.
//! - `MarkdownRenderer::render_fitted`: a buffer exactly as tall as the
//!   drawn rows, equal to measuring with a one-row buffer and then drawing.
//!
//! Each property runs over six documents (C1 to C6) and two option sets: the
//! defaults (O1) and transcript-style options without footnotes (O2).

#![cfg(feature = "markdown")]

use cellblit::LinkPool;
use cellblit::Rgba;
use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::{MarkdownOptions, MarkdownRenderer, MarkdownStyle};
use cellblit::retained::{markdown_stable_boundary, parse_markdown_incremental};

const WIDTH: u32 = 40;
const BACKGROUND: Rgba = Rgba::from_rgba_u8(10, 20, 30, 255);

/// C1: headings and paragraphs that wrap at width 40.
const C1: &str = concat!(
    "# Streaming replies\n",
    "\n",
    "A paragraph long enough to wrap at forty columns, so that its second row starts under the first.\n",
    "\n",
    "## A second heading\n",
    "\n",
    "Another paragraph that also runs past the right edge of a forty column buffer.\n",
);

/// C2: a fenced code block with a language, then a paragraph.
const C2: &str = concat!(
    "Intro line before the code.\n",
    "\n",
    "```rust\n",
    "fn main() {\n",
    "    println!(\"a line long enough to pass forty columns of width\");\n",
    "}\n",
    "```\n",
    "\n",
    "A paragraph after the code block.\n",
);

/// C3: a bullet list, an ordered list and a task list, with no indented
/// continuation lines.
const C3: &str = concat!(
    "- first bullet\n",
    "- a second bullet that is long enough to wrap at forty columns\n",
    "\n",
    "1. first step\n",
    "2. second step\n",
    "\n",
    "Between the lists.\n",
    "\n",
    "- [ ] an open task\n",
    "- [x] a finished task\n",
);

/// C4: a block quote, a thematic break, then a paragraph.
const C4: &str = concat!(
    "> A quoted line that is long enough to wrap at forty columns.\n",
    "\n",
    "---\n",
    "\n",
    "A paragraph after the rule.\n",
);

/// C5: a GFM table between two paragraphs.
const C5: &str = concat!(
    "Before the table.\n",
    "\n",
    "| Name | Value |\n",
    "|------|------:|\n",
    "| alpha | 1 |\n",
    "| beta | 22 |\n",
    "\n",
    "After the table.\n",
);

/// C6: a link reference defined at the start and used in a later
/// paragraph, plus inline links and an autolink.
const C6: &str = concat!(
    "[docs]: https://example.com/docs\n",
    "\n",
    "See the [guide](https://example.com/guide) first.\n",
    "\n",
    "Then read [the docs][docs] and <https://example.com/auto>.\n",
);

/// C6 with one more link in a last paragraph, for the link tests.
const C6_MORE: &str = concat!(
    "[docs]: https://example.com/docs\n",
    "\n",
    "See the [guide](https://example.com/guide) first.\n",
    "\n",
    "Then read [the docs][docs] and <https://example.com/auto>.\n",
    "\n",
    "Last, [one more](https://example.com/more) and [the docs][docs] again.\n",
);

const CORPUS: [(&str, &str); 6] = [
    ("C1", C1),
    ("C2", C2),
    ("C3", C3),
    ("C4", C4),
    ("C5", C5),
    ("C6", C6),
];

/// O1: the default options.
fn o1() -> MarkdownOptions {
    MarkdownOptions::default()
}

/// O2: transcript-style Markdown options without `footnotes`.
fn o2() -> MarkdownOptions {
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

fn option_sets() -> [(&'static str, MarkdownOptions); 2] {
    [("O1", o1()), ("O2", o2())]
}

fn renderer(options: &MarkdownOptions) -> MarkdownRenderer {
    MarkdownRenderer::with_options(MarkdownStyle::default(), *options)
}

/// The rows `markdown` takes at `width`, read back from a one-row buffer.
fn measure(options: &MarkdownOptions, width: u32, markdown: &str) -> u32 {
    let mut probe = OptimizedBuffer::new(width, 1);
    renderer(options).render_to(&mut probe, 0, 0, markdown)
}

/// The end of every line of `doc`, and the end of `doc`: the prefixes a
/// stream delivers.
fn line_ends(doc: &str) -> Vec<usize> {
    let mut ends: Vec<usize> = doc
        .match_indices('\n')
        .map(|(at, _)| at.saturating_add(1))
        .collect();
    if ends.last() != Some(&doc.len()) {
        ends.push(doc.len());
    }
    ends
}

/// The end of every top-level block of `text`, from the incremental parser.
fn block_ends(text: &str) -> Vec<usize> {
    parse_markdown_incremental(text, None, 0)
        .tokens
        .iter()
        .map(|parsed| parsed.end)
        .collect()
}

/// Every cell of `actual` equals the cell of `expected` at the same place,
/// and the two have the same size.
fn assert_same_cells(actual: &OptimizedBuffer, expected: &OptimizedBuffer, context: &str) {
    assert_eq!(actual.size(), expected.size(), "buffer size, {context}");
    for y in 0..expected.height() {
        for x in 0..expected.width() {
            assert_eq!(
                actual.get(x, y),
                expected.get(x, y),
                "cell ({x}, {y}), {context}"
            );
        }
    }
}

/// Both pools hold the same destinations under the same IDs.
fn assert_same_destinations(actual: &LinkPool, expected: &LinkPool, context: &str) {
    assert_eq!(actual.len(), expected.len(), "pool size, {context}");
    let len = u32::try_from(expected.len()).unwrap_or(u32::MAX);
    for id in 1..=len {
        assert_eq!(
            actual.stored_url(id),
            expected.stored_url(id),
            "destination {id}, {context}"
        );
    }
}

/// A buffer for a whole render of `markdown`, with two spare rows so a draw
/// past the last row would show.
fn whole_buffer(options: &MarkdownOptions, markdown: &str) -> OptimizedBuffer {
    OptimizedBuffer::new(WIDTH, measure(options, WIDTH, markdown).saturating_add(2))
}

/// Draws `p[..b]` with `render_to` and then `render_from(p, b)` from the row
/// it returns, and checks the result against `render_to(p)` in a second
/// buffer: every cell and the returned row.
fn assert_tail_completes_whole(options: &MarkdownOptions, p: &str, b: usize, context: &str) {
    let mut whole = whole_buffer(options, p);
    let whole_end = renderer(options).render_to(&mut whole, 0, 0, p);

    let mut split = whole_buffer(options, p);
    let prefix = p.get(..b).expect("b is a char boundary");
    let resume = renderer(options).render_to(&mut split, 0, 0, prefix);
    let split_end = renderer(options).render_from(&mut split, 0, resume, p, b);

    assert_eq!(split_end, whole_end, "returned row, {context}");
    assert_same_cells(&split, &whole, context);
}

/// The two-pass method a client uses today: measure with a one-row buffer,
/// create a buffer of that height, clear it to `background`, draw.
fn measure_then_draw(
    options: &MarkdownOptions,
    width: u32,
    background: Rgba,
    markdown: &str,
) -> OptimizedBuffer {
    let rows = measure(options, width, markdown);
    let mut buffer = OptimizedBuffer::new(width, rows);
    buffer.clear(background);
    renderer(options).render_to(&mut buffer, 0, 0, markdown);
    buffer
}

/// The rows of `buffer`, or no rows for `None`.
fn rows_of(buffer: Option<&OptimizedBuffer>) -> Vec<Vec<cellblit::Cell>> {
    let Some(buffer) = buffer else {
        return Vec::new();
    };
    (0..buffer.height())
        .map(|y| {
            (0..buffer.width())
                .map(|x| *buffer.get(x, y).expect("cell in bounds"))
                .collect()
        })
        .collect()
}

/// The stable boundary is reachable as a function of the text alone, with
/// the values the `MarkdownRenderable::stable_block_boundary` unit tests
/// hold: empty text settles nothing, blank lines settle themselves, a blank
/// line settles the block before it, an open fence settles nothing after
/// its start, and a closed fence settles through its closing line.
#[test]
fn stable_boundary_is_reachable_without_a_widget() {
    assert_eq!(markdown_stable_boundary(""), 0, "empty text");
    assert_eq!(markdown_stable_boundary("\n\n\n"), 3, "only blank lines");
    assert_eq!(
        markdown_stable_boundary("Intro.\n\n```rust\nfn main() {}\n"),
        8,
        "a paragraph closed by a blank line, then an open fence"
    );
    assert_eq!(
        markdown_stable_boundary("hello\nworld"),
        0,
        "a paragraph with no blank line after it"
    );
    assert_eq!(
        markdown_stable_boundary("```rust\nfn main() {}\n```\n"),
        25,
        "a closed fence"
    );
}

/// For every line-end prefix `p` of every document, every top-level block
/// end `b` of `p` and both option sets: drawing `p[..b]` and then
/// `render_from(p, b)` from the row it returns gives the same cells and the
/// same returned row as drawing `p` whole.
#[test]
fn tail_after_each_block_end_completes_the_whole_render() {
    let mut checked = 0usize;
    for (options_name, options) in option_sets() {
        for (doc_name, doc) in CORPUS {
            for c in line_ends(doc) {
                let p = &doc[..c];
                for b in block_ends(p) {
                    let context = format!("{doc_name} {options_name} prefix {c} block end {b}");
                    assert_tail_completes_whole(&options, p, b, &context);
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 0, "no block-end prefix was checked");
}

/// For every document, both option sets and every character boundary `o`:
/// `render_from` from `o` draws exactly what it draws from the end of the
/// last top-level block ending at or before `o`, or from 0 when none does.
/// Offsets inside a block, which round down, are among those checked.
#[test]
fn an_offset_inside_a_block_rounds_down_to_a_block_end() {
    let mut rounded = 0usize;
    for (options_name, options) in option_sets() {
        for (doc_name, doc) in CORPUS {
            let ends = block_ends(doc);
            for o in (0..=doc.len()).filter(|&o| doc.is_char_boundary(o)) {
                let e = ends
                    .iter()
                    .copied()
                    .filter(|&end| end <= o)
                    .max()
                    .unwrap_or(0);
                let context = format!("{doc_name} {options_name} offset {o} rounds to {e}");

                let mut from_offset = whole_buffer(&options, doc);
                let offset_end = renderer(&options).render_from(&mut from_offset, 0, 0, doc, o);
                let mut from_end = whole_buffer(&options, doc);
                let block_end = renderer(&options).render_from(&mut from_end, 0, 0, doc, e);

                assert_eq!(offset_end, block_end, "returned row, {context}");
                assert_same_cells(&from_offset, &from_end, &context);
                rounded += usize::from(o != e);
            }
        }
    }
    assert!(rounded > 0, "no offset rounded down to a block end");
}

/// For every line-end prefix `p` of every document and both option sets,
/// with `b` the stable boundary of `p`: drawing `p[..b]` and then
/// `render_from(p, b)` gives the same cells and returned row as drawing `p`
/// whole. The boundary lies after the blank lines that close a block, so
/// this also checks the rounding.
#[test]
fn tail_from_a_stable_boundary_completes_the_whole_render() {
    let mut checked = 0usize;
    for (options_name, options) in option_sets() {
        for (doc_name, doc) in CORPUS {
            for c in line_ends(doc) {
                let p = &doc[..c];
                let b = markdown_stable_boundary(p);
                let context = format!("{doc_name} {options_name} prefix {c} stable boundary {b}");
                assert_tail_completes_whole(&options, p, b, &context);
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no stable-boundary prefix was checked");
}

/// With one link pool shared by the prefix draw and the tail draw, every
/// cell, link ID included, equals the whole draw into a fresh pool, and the
/// two pools hold the same destinations in the same order. Checked at every
/// block end of a document with links before and after each end.
#[test]
fn tail_with_links_keeps_the_whole_render_link_ids() {
    let mut checked_splits = 0usize;
    for (options_name, options) in option_sets() {
        for b in block_ends(C6_MORE) {
            let context = format!("C6_MORE {options_name} block end {b}");

            let mut whole_links = LinkPool::new();
            let mut whole = whole_buffer(&options, C6_MORE);
            let whole_end = renderer(&options).render_to_with_links(
                &mut whole,
                0,
                0,
                C6_MORE,
                &mut whole_links,
            );

            let mut split_links = LinkPool::new();
            let mut split = whole_buffer(&options, C6_MORE);
            let resume = renderer(&options).render_to_with_links(
                &mut split,
                0,
                0,
                &C6_MORE[..b],
                &mut split_links,
            );
            let split_end = renderer(&options).render_from_with_links(
                &mut split,
                0,
                resume,
                C6_MORE,
                b,
                &mut split_links,
            );

            assert!(!whole_links.is_empty(), "the document registers links");
            assert_eq!(split_end, whole_end, "returned row, {context}");
            assert_same_cells(&split, &whole, &context);
            assert_same_destinations(&split_links, &whole_links, &context);
            checked_splits += 1;
        }
    }
    assert!(
        checked_splits > 0,
        "at least one option-set and block-end split must be verified"
    );
}

/// For every document, widths 20, 40 and 80 and both option sets: the
/// fitted render is as wide as asked and as tall as the measured rows, and
/// its cells equal measuring with a one-row buffer, clearing a buffer of
/// that height to the background and drawing.
#[test]
fn fitted_render_equals_measure_then_draw() -> Result<(), Box<dyn std::error::Error>> {
    for (options_name, options) in option_sets() {
        for (doc_name, doc) in CORPUS {
            for width in [20, 40, 80] {
                let context = format!("{doc_name} {options_name} width {width}");
                let fitted = renderer(&options)
                    .render_fitted(width, BACKGROUND, doc, 0)
                    .ok_or_else(|| format!("a document draws rows: {context}"))?;
                let rows = measure(&options, width, doc);
                assert_eq!(fitted.width(), width, "width, {context}");
                assert_eq!(fitted.height(), rows, "height, {context}");
                let expected = measure_then_draw(&options, width, BACKGROUND, doc);
                assert_same_cells(&fitted, &expected, &context);
            }
        }
    }
    Ok(())
}

/// For every line-end prefix `p` of every document, every block end `b` of
/// `p` and both option sets: the rows of the fitted render of `p[..b]`,
/// followed by the rows of the fitted render of `p` from `b`, equal the rows
/// of the fitted render of `p` from 0. A render that draws no rows adds none.
/// Splits with rows on both sides are among those checked.
#[test]
fn fitted_prefix_and_tail_stack_to_the_whole() {
    let mut two_sided = 0usize;
    for (options_name, options) in option_sets() {
        for (doc_name, doc) in CORPUS {
            for c in line_ends(doc) {
                let p = &doc[..c];
                let whole = renderer(&options).render_fitted(WIDTH, BACKGROUND, p, 0);
                for b in block_ends(p) {
                    let context = format!("{doc_name} {options_name} prefix {c} block end {b}");
                    let top = renderer(&options).render_fitted(WIDTH, BACKGROUND, &p[..b], 0);
                    let tail = renderer(&options).render_fitted(WIDTH, BACKGROUND, p, b);
                    let mut stacked = rows_of(top.as_ref());
                    stacked.extend(rows_of(tail.as_ref()));
                    assert_eq!(stacked, rows_of(whole.as_ref()), "{context}");
                    two_sided += usize::from(top.is_some() && tail.is_some());
                }
            }
        }
    }
    assert!(two_sided > 0, "no split had rows on both sides");
}

/// A fitted render of empty text, or at width 0, has no rows: it returns
/// no buffer.
#[test]
fn fitted_render_of_nothing_has_no_rows() {
    for (options_name, options) in option_sets() {
        assert!(
            renderer(&options)
                .render_fitted(WIDTH, BACKGROUND, "", 0)
                .is_none(),
            "empty text, {options_name}"
        );
        assert!(
            renderer(&options)
                .render_fitted(0, BACKGROUND, C1, 0)
                .is_none(),
            "width 0, {options_name}"
        );
    }
}

/// The fitted render with links equals the two-pass method that draws with
/// `render_to_with_links`, every cell and link ID included, and the two
/// pools hold the same destinations in the same order.
#[test]
fn fitted_render_with_links_equals_measure_then_draw_with_links()
-> Result<(), Box<dyn std::error::Error>> {
    for (options_name, options) in option_sets() {
        let context = format!("C6_MORE {options_name}");
        let mut fitted_links = LinkPool::new();
        let fitted = renderer(&options)
            .render_fitted_with_links(WIDTH, BACKGROUND, C6_MORE, 0, &mut fitted_links)
            .ok_or_else(|| format!("the document draws rows: {context}"))?;

        let mut expected_links = LinkPool::new();
        let rows = measure(&options, WIDTH, C6_MORE);
        let mut expected = OptimizedBuffer::new(WIDTH, rows);
        expected.clear(BACKGROUND);
        renderer(&options).render_to_with_links(&mut expected, 0, 0, C6_MORE, &mut expected_links);

        assert_eq!(fitted.width(), WIDTH, "width, {context}");
        assert_eq!(fitted.height(), rows, "height, {context}");
        assert_eq!(
            fitted_links.len(),
            expected_links.len(),
            "pool size, {context}"
        );
        assert!(!expected_links.is_empty(), "the document registers links");
        assert_same_cells(&fitted, &expected, &context);
        assert_same_destinations(&fitted_links, &expected_links, &context);
    }
    Ok(())
}

/// A bounded fitted render lays out once, caps the returned buffer at
/// `max_rows`, and still returns the full document row count. The kept top
/// rows match `render_fitted` cell for cell, and a larger document never
/// allocates past `max_rows`.
#[test]
fn fitted_bounded_caps_allocation_and_returns_full_height() {
    let mut long_doc = String::new();
    for i in 0..80 {
        long_doc.push_str(&format!(
            "Paragraph {i} with a [link](https://example.com/{i}) and enough words to wrap.\n\n"
        ));
    }

    for (options_name, options) in option_sets() {
        let context = format!("long_doc {options_name}");
        let full_rows = measure(&options, WIDTH, &long_doc);
        assert!(
            full_rows > 100,
            "fixture must exceed the row cap, got {full_rows} ({context})"
        );

        let full_buf = renderer(&options).render_fitted(WIDTH, BACKGROUND, &long_doc, 0);
        assert!(
            full_buf.is_some(),
            "full render must return a buffer ({context})"
        );
        let Some(full_buf) = full_buf else {
            return;
        };
        assert_eq!(full_buf.height(), full_rows, "full height ({context})");

        let cap = 24;
        let (bounded, reported_rows) =
            renderer(&options).render_fitted_bounded(WIDTH, BACKGROUND, &long_doc, 0, cap);
        assert_eq!(
            reported_rows, full_rows,
            "full height must be reported even when capped ({context})"
        );
        assert!(
            bounded.is_some(),
            "bounded render with positive cap must return a buffer ({context})"
        );
        let Some(bounded) = bounded else {
            return;
        };
        assert_eq!(bounded.width(), WIDTH, "bounded width ({context})");
        assert_eq!(
            bounded.height(),
            cap,
            "bounded height must equal cap ({context})"
        );
        assert!(
            bounded.height() < full_rows,
            "negative control: bounded buffer must stay strictly below full height ({context})"
        );
        for y in 0..cap {
            for x in 0..WIDTH {
                assert_eq!(
                    bounded.get(x, y),
                    full_buf.get(x, y),
                    "cell mismatch at ({x}, {y}) ({context})"
                );
            }
        }

        // Uncapped bound (max_rows >= full_rows) matches `render_fitted` exactly.
        let (uncapped, uncapped_rows) = renderer(&options).render_fitted_bounded(
            WIDTH,
            BACKGROUND,
            &long_doc,
            0,
            full_rows + 10,
        );
        assert_eq!(uncapped_rows, full_rows, "uncapped height ({context})");
        assert!(
            uncapped.is_some(),
            "uncapped bounded render must return a buffer ({context})"
        );
        let Some(uncapped) = uncapped else {
            return;
        };
        assert_same_cells(&uncapped, &full_buf, &format!("uncapped {context}"));

        // Zero cap returns no buffer while still reporting full layout height.
        let (zero_buf, zero_rows) =
            renderer(&options).render_fitted_bounded(WIDTH, BACKGROUND, &long_doc, 0, 0);
        assert!(
            zero_buf.is_none(),
            "max_rows=0 must return None ({context})"
        );
        assert_eq!(
            zero_rows, full_rows,
            "max_rows=0 still reports full height ({context})"
        );

        // Empty text and width 0 return (None, 0).
        let (empty_buf, empty_rows) =
            renderer(&options).render_fitted_bounded(WIDTH, BACKGROUND, "", 0, cap);
        assert!(
            empty_buf.is_none() && empty_rows == 0,
            "empty doc ({context})"
        );
        let (zero_w_buf, zero_w_rows) =
            renderer(&options).render_fitted_bounded(0, BACKGROUND, &long_doc, 0, cap);
        assert!(
            zero_w_buf.is_none() && zero_w_rows == 0,
            "width 0 ({context})"
        );
    }
}

/// Bounded fitted render with links matches a two-pass capped render for both
/// cells and registered destinations.
#[test]
fn fitted_bounded_with_links_matches_two_pass_capped_render() {
    for (options_name, options) in option_sets() {
        let context = format!("C6_MORE bounded {options_name}");
        let full_rows = measure(&options, WIDTH, C6_MORE);
        assert!(
            full_rows >= 2,
            "C6_MORE must draw at least 2 rows ({context})"
        );
        let cap = (full_rows / 2).max(1);
        assert!(
            cap < full_rows,
            "cap must sit strictly below full_rows ({context})"
        );

        let mut bounded_links = LinkPool::new();
        let (bounded, reported_rows) = renderer(&options).render_fitted_with_links_bounded(
            WIDTH,
            BACKGROUND,
            C6_MORE,
            0,
            cap,
            &mut bounded_links,
        );
        assert_eq!(reported_rows, full_rows, "reported height ({context})");
        assert!(
            bounded.is_some(),
            "bounded with links must return a buffer ({context})"
        );
        let Some(bounded) = bounded else {
            return;
        };
        assert_eq!(bounded.height(), cap, "bounded height ({context})");

        let mut expected_links = LinkPool::new();
        let mut expected = OptimizedBuffer::new(WIDTH, cap);
        expected.clear(BACKGROUND);
        let two_pass_rows = renderer(&options).render_to_with_links(
            &mut expected,
            0,
            0,
            C6_MORE,
            &mut expected_links,
        );
        assert_eq!(two_pass_rows, full_rows, "two-pass height ({context})");
        assert!(
            !expected_links.is_empty(),
            "fixture must register links ({context})"
        );
        assert_same_cells(&bounded, &expected, &context);
        assert_same_destinations(&bounded_links, &expected_links, &context);
    }
}
