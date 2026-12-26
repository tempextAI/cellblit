use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::{
    MarkdownInlineHook, MarkdownInlineSpan, MarkdownRenderer, MarkdownStyle,
};
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownRenderNode, MarkdownRenderable, MarkdownTokenKind,
    RenderContext, Renderable, RenderableOptions, RenderableState, TextRenderable,
    create_headless_renderer,
};

use crate::{
    BG, assert_same_cells, assert_widget_matches_fresh, fresh_widget, o1, o2, o3, render_widget,
    split_chunks,
};

#[derive(Debug)]
struct StreamHost {
    state: RenderableState,
    markdown: MarkdownRenderable,
    pending: Rc<RefCell<Vec<String>>>,
}

impl StreamHost {
    fn new(markdown: MarkdownRenderable, pending: Rc<RefCell<Vec<String>>>) -> Self {
        let state = RenderableState {
            id: "stream-host".to_owned(),
            dirty: true,
            ..RenderableState::default()
        };
        Self {
            state,
            markdown,
            pending,
        }
    }
}

impl Renderable for StreamHost {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        for chunk in self.pending.borrow_mut().drain(..) {
            self.markdown.append_content(&chunk);
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        self.state.dirty = true;
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render(buffer, delta_time);
        for child in self.markdown.children() {
            if child.visible() {
                child.render(buffer, delta_time);
            }
        }
    }
}

/// Widget W5: block-children mode and `render_node` hook mode through headless `CliRenderer`.
#[test]
fn w5_block_children_and_render_node_hook_match_fresh_renderer() {
    let doc = concat!(
        "# Title\n\n",
        "Intro paragraph.\n\n",
        "```rust\n",
        "let n = 1;\n",
        "```\n\n",
        "Closing paragraph.\n",
    );

    // Block-children mode.
    {
        let pending = Rc::new(RefCell::new(Vec::new()));
        let mut live_renderer: CliRenderer = create_headless_renderer(40, 24);
        let mut md = fresh_widget("", MarkdownStyle::default(), o2(), true, 40, None);
        md.set_block_children(true);
        live_renderer
            .root()
            .add(Box::new(StreamHost::new(md, Rc::clone(&pending))));

        let mut acc = String::new();
        for chunk in split_chunks(doc, &[15, 20]) {
            acc.push_str(chunk);
            pending.borrow_mut().push(chunk.to_owned());
            let live_frame = live_renderer.render_frame_headless();

            let mut fresh_renderer = create_headless_renderer(40, 24);
            let mut fresh_md = fresh_widget(&acc, MarkdownStyle::default(), o2(), true, 40, None);
            fresh_md.set_block_children(true);
            fresh_renderer.root().add(Box::new(fresh_md));
            let fresh_frame = fresh_renderer.render_frame_headless();

            assert_same_cells(
                live_frame,
                fresh_frame,
                &format!("W5 block_children len={}", acc.len()),
            );
        }
    }

    // Render-node hook mode.
    {
        let make_hook = || {
            MarkdownRenderNode::new(|token, _ctx| {
                if token.kind != MarkdownTokenKind::Code {
                    return None;
                }
                let mut text = TextRenderable::new(
                    "custom-code",
                    format!("[CODE:{}]", token.text.lines().count()),
                    RenderableOptions {
                        height: Some(1),
                        ..RenderableOptions::default()
                    },
                );
                text.state.width = Some(36);
                Some(Box::new(text))
            })
        };

        let pending = Rc::new(RefCell::new(Vec::new()));
        let mut live_renderer = create_headless_renderer(40, 24);
        let mut md = fresh_widget("", MarkdownStyle::default(), o2(), true, 40, None);
        md.set_render_node(Some(make_hook()));
        live_renderer
            .root()
            .add(Box::new(StreamHost::new(md, Rc::clone(&pending))));

        let mut acc = String::new();
        for chunk in split_chunks(doc, &[15, 20]) {
            acc.push_str(chunk);
            pending.borrow_mut().push(chunk.to_owned());
            let live_frame = live_renderer.render_frame_headless();

            let mut fresh_renderer = create_headless_renderer(40, 24);
            let mut fresh_md = fresh_widget(&acc, MarkdownStyle::default(), o2(), true, 40, None);
            fresh_md.set_render_node(Some(make_hook()));
            fresh_renderer.root().add(Box::new(fresh_md));
            let fresh_frame = fresh_renderer.render_frame_headless();

            assert_same_cells(
                live_frame,
                fresh_frame,
                &format!("W5 render_node len={}", acc.len()),
            );
        }
    }
}

/// Upstream PR #2174: `MarkdownRenderable::block_rows()` reports per-top-level-block
/// `Range<u32>` spans matching the rendered rows in both fresh and streamed modes.
#[test]
fn pr_2174_block_rows_report_top_level_block_ranges_for_scrollback_commit() {
    let doc = concat!(
        "# Heading\n\n",
        "A wrapped paragraph that spans more than one row at width thirty columns.\n\n",
        "```rust\n",
        "let a = 1;\n",
        "let b = 2;\n",
        "```\n\n",
        "- item one\n",
        "- item two\n",
    );

    // Empty widget returns no block rows.
    let empty = fresh_widget("", MarkdownStyle::default(), o2(), true, 30, None);
    assert_eq!(empty.block_rows(), []);

    let mut streamed = fresh_widget("", MarkdownStyle::default(), o2(), true, 30, None);
    for chunk in split_chunks(doc, &[12, 19, 15]) {
        streamed.append_content(chunk);
        let _ = render_widget(&streamed, 30, 30);
    }

    let fresh = fresh_widget(doc, MarkdownStyle::default(), o2(), false, 30, None);
    let total_rows = fresh.measure(30);
    let fresh_rows = fresh.block_rows();
    let streamed_rows = streamed.block_rows();

    assert_eq!(
        streamed_rows, fresh_rows,
        "streamed block_rows() must equal fresh block_rows()"
    );
    assert_eq!(fresh_rows.len(), 4, "document has 4 top-level blocks");
    assert_eq!(fresh_rows[0].start, 0, "first block starts at row 0");
    for pair in fresh_rows.windows(2) {
        assert!(
            pair[0].end <= pair[1].start,
            "block row ranges must be monotonically non-overlapping: {fresh_rows:?}"
        );
    }
    assert!(
        fresh_rows[1].end - fresh_rows[1].start >= 2,
        "wrapped paragraph block must span at least 2 rows: {:?}",
        fresh_rows[1]
    );
    assert!(
        fresh_rows[3].end <= total_rows,
        "last block end must not exceed total measured rows"
    );
}

/// GH #78: streaming a large multi-block reply and a large growing list keeps
/// output cell-for-cell identical to a fresh render while avoiding quadratic
/// re-layout cost.
#[test]
fn gh_78_streaming_large_document_and_growing_list_are_exact_and_fast() {
    // 1. Multi-block 32 KB reply (preceded by a `<details><summary>` reasoning block
    // to verify D4 summary tracking stays O(1) after the summary is consumed) streamed in 160 chunks.
    let mut doc =
        String::from("<details><summary>Thought</summary>\n\nReasoning.\n\n</details>\n\n");
    for i in 0..160 {
        doc.push_str(&format!(
            "## Section {i}\n\nParagraph {i} with enough words to wrap across eighty columns and include `inline_code_{i}` and **bold_{i}**.\n\n"
        ));
    }
    let chunks = split_chunks(&doc, &[200]);
    let mut live = fresh_widget("", MarkdownStyle::default(), o2(), true, 80, None);
    let mut scratch_frame = OptimizedBuffer::new(80, 40);
    let start_stream = Instant::now();
    for chunk in chunks {
        live.append_content(chunk);
        let _ = live.measure(80);
        live.render(&mut scratch_frame, 0.0);
        let _ = live.hit_rect(80, 40);
    }
    let stream_elapsed = start_stream.elapsed();

    let fresh = fresh_widget(&doc, MarkdownStyle::default(), o2(), true, 80, None);
    assert_widget_matches_fresh(&live, &fresh, 80, "GH #78 32KB multi-block reply");

    // 2. Large single growing list (~18 KB, 600 items) in 30-byte appends.
    let mut list_doc = String::new();
    for i in 0..600 {
        list_doc.push_str(&format!("- list item number {i:04} text\n"));
    }
    let list_chunks = split_chunks(&list_doc, &[30]);
    let mut list_live = fresh_widget("", MarkdownStyle::default(), o2(), true, 80, None);
    let list_start = Instant::now();
    for chunk in list_chunks {
        list_live.append_content(chunk);
        let _ = list_live.measure(80);
        list_live.render(&mut scratch_frame, 0.0);
    }
    let list_elapsed = list_start.elapsed();
    let list_fresh = fresh_widget(&list_doc, MarkdownStyle::default(), o2(), true, 80, None);
    assert_widget_matches_fresh(&list_live, &list_fresh, 80, "GH #78 growing list");

    // Generous wall-clock sanity bound (prevents quadratic blowup regressions even in debug).
    assert!(
        stream_elapsed.as_secs() < 15 && list_elapsed.as_secs() < 15,
        "streaming stayed non-quadratic: multi-block={stream_elapsed:?}, list={list_elapsed:?}"
    );
}

fn buffer_row_text(buf: &OptimizedBuffer, y: u32) -> String {
    let mut out = String::new();
    for x in 0..buf.width() {
        if let Some(cell) = buf.get(x, y)
            && let Some(ch) = cell.content.as_char()
        {
            out.push(ch);
        }
    }
    out
}

/// Regression tests covering all 5 Cycle 10 independent verifier findings:
/// 1. `rerun_inline_hook` in `block_children` mode invalidates hosted prose cache.
/// 2. Disappearing link reference definition in the unsettled tail drops kept rows.
/// 3. `block_rows()` respects direct `state.width` changes and ignores unrelated probes.
/// 4. `plain_open_fence` inside a blockquote or list does not settle unhighlighted code.
/// 5. D4 `<summary>` wait carries across empty-output `Heading` and `Paragraph` blocks.
#[test]
fn verifier_regressions_inline_hook_disappearing_def_block_rows_open_fence_and_summary() {
    // 1. `rerun_inline_hook` in `block_children` mode rewrites hosted prose child.
    {
        #[derive(Debug)]
        struct RerunHost {
            state: RenderableState,
            markdown: MarkdownRenderable,
            rerun_trigger: Rc<RefCell<bool>>,
        }

        impl Renderable for RerunHost {
            fn state(&self) -> &RenderableState {
                &self.state
            }
            fn state_mut(&mut self) -> &mut RenderableState {
                &mut self.state
            }
            fn on_lifecycle_pass_with_context(
                &mut self,
                pass: LifecyclePass,
                ctx: &mut RenderContext,
            ) {
                if std::mem::take(&mut *self.rerun_trigger.borrow_mut()) {
                    self.markdown
                        .rerun_inline_hook(|src| src.contains("Hosted TOK-42"));
                }
                self.markdown.on_lifecycle_pass_with_context(pass, ctx);
                self.state.dirty = true;
            }
            fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
                self.markdown.render(buffer, delta_time);
                for child in self.markdown.children() {
                    if child.visible() {
                        child.render(buffer, delta_time);
                    }
                }
            }
        }

        let phase_b = Arc::new(AtomicBool::new(false));
        let phase_cb = Arc::clone(&phase_b);
        let hook = MarkdownInlineHook::new(move |spans, _ctx| {
            let label = if phase_cb.load(Ordering::SeqCst) {
                "B"
            } else {
                "A"
            };
            spans
                .iter()
                .map(|span| MarkdownInlineSpan {
                    text: span.text.replace("TOK-42", label),
                    ..span.clone()
                })
                .collect()
        });

        let mut md = fresh_widget(
            "Hosted TOK-42\n",
            MarkdownStyle::default(),
            o2(),
            false,
            40,
            None,
        );
        md.set_block_children(true);
        md.set_inline_hook(Some(hook));

        let rerun_trigger = Rc::new(RefCell::new(false));
        let mut renderer = create_headless_renderer(40, 10);
        renderer.root().add(Box::new(RerunHost {
            state: RenderableState {
                id: "rerun-host".to_owned(),
                dirty: true,
                ..RenderableState::default()
            },
            markdown: md,
            rerun_trigger: Rc::clone(&rerun_trigger),
        }));

        let frame1 = renderer.render_frame_headless();
        let text1 = (0..frame1.height())
            .map(|y| buffer_row_text(frame1, y))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text1.contains("Hosted A"),
            "frame 1 must render Hosted A, got:\n{text1}"
        );

        phase_b.store(true, Ordering::SeqCst);
        *rerun_trigger.borrow_mut() = true;
        let frame2 = renderer.render_frame_headless();
        let text2 = (0..frame2.height())
            .map(|y| buffer_row_text(frame2, y))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text2.contains("Hosted B"),
            "frame 2 after rerun_inline_hook must render Hosted B (not stale Hosted A), got:\n{text2}"
        );
    }

    // 2. Disappearing link reference definition in the unsettled tail drops kept rows.
    for opts in [o1(), o2(), o3()] {
        let mut live = fresh_widget("", MarkdownStyle::default(), opts, true, 40, None);
        live.append_content("Read [a].\n\n[a]: https://example.com");
        let _ = render_widget(&live, 40, 10);
        live.append_content(" extra\n");
        let fresh = fresh_widget(
            "Read [a].\n\n[a]: https://example.com extra\n",
            MarkdownStyle::default(),
            opts,
            true,
            40,
            None,
        );
        assert_widget_matches_fresh(
            &live,
            &fresh,
            40,
            "disappearing link ref def in unsettled tail",
        );
    }

    // 3. `block_rows()` respects direct `state.width` changes and ignores unrelated `measure(w)` probes.
    {
        let doc = "A paragraph that wraps at twenty columns but fits at eighty.\n";
        let mut md = fresh_widget(doc, MarkdownStyle::default(), o2(), false, 80, None);
        let rows80 = md.block_rows();
        assert_eq!(rows80.len(), 1);
        assert_eq!(rows80[0].end - rows80[0].start, 1);

        // Mutating `state.width` directly must update `block_rows()`.
        md.state.width = Some(20);
        let rows20 = md.block_rows();
        assert_eq!(rows20.len(), 1);
        assert!(
            rows20[0].end - rows20[0].start >= 3,
            "block_rows() must reflect state.width = Some(20), got {rows20:?}"
        );

        md.state.width = Some(0);
        assert_eq!(md.block_rows(), []);

        // Calling `measure(20)` first on a width-40 widget must not pollute `block_rows()`.
        let md40 = fresh_widget(doc, MarkdownStyle::default(), o2(), false, 40, None);
        let _ = md40.measure(20);
        let rows40 = md40.block_rows();
        let fresh40 = fresh_widget(doc, MarkdownStyle::default(), o2(), false, 40, None);
        let expected40 = fresh40.block_rows();
        assert_eq!(
            rows40, expected40,
            "measure(20) must not pollute block_rows() for a width-40 widget"
        );
    }

    // 4. `plain_open_fence` inside a blockquote or list does not settle unhighlighted code.
    for (name, prefix) in [
        ("blockquote", "> ```rust\n> let x = 1;\n\n"),
        ("list", "- ```rust\n  let x = 1;\n\n"),
    ] {
        let mut live = fresh_widget("", MarkdownStyle::default(), o2(), true, 40, None);
        live.set_plain_open_fence(true);
        live.append_content(prefix);
        let _ = render_widget(&live, 40, 10);
        live.append_content("After.\n");

        let full = format!("{prefix}After.\n");
        let mut fresh = fresh_widget(&full, MarkdownStyle::default(), o2(), true, 40, None);
        fresh.set_plain_open_fence(true);
        assert_widget_matches_fresh(
            &live,
            &fresh,
            40,
            &format!("plain_open_fence inside {name}"),
        );
    }

    // 5. D4 `<summary>` wait carries across empty-output Heading/Paragraph blocks.
    for (name, doc) in [
        (
            "empty-heading",
            "<details>\n<summary>\n\n#\n\nTitle Paragraph\n",
        ),
        (
            "empty-kbd",
            "<details>\n<summary>\n\n<kbd></kbd>\n\nTitle Paragraph\n",
        ),
        (
            "empty-image",
            "<details>\n<summary>\n\n![](img.png)\n\nTitle Paragraph\n",
        ),
    ] {
        let opts = o2();
        let mut r = MarkdownRenderer::with_options(MarkdownStyle::default(), opts);
        let mut probe = OptimizedBuffer::new(40, 1);
        let whole_rows = r.render_to(&mut probe, 0, 0, doc);
        let mut whole = OptimizedBuffer::new(40, whole_rows + 2);
        whole.clear(BG);
        let whole_end = r.render_to(&mut whole, 0, 0, doc);

        let title_pos = doc.find("Title Paragraph").expect("title in doc");
        let b = r.block_end_at_or_before(doc, title_pos);
        assert!(b > 0, "expected block end before title for {name}");
        let mut split = OptimizedBuffer::new(40, whole_rows + 2);
        split.clear(BG);
        let resume = r.render_to(&mut split, 0, 0, &doc[..b]);
        let split_end = r.render_from(&mut split, 0, resume, doc, b);
        assert_eq!(split_end, whole_end, "D4 {name} returned row");
        assert_same_cells(&split, &whole, &format!("D4 render_from {name}"));

        // Also check streaming widget frame-by-frame.
        let mut live = fresh_widget("", MarkdownStyle::default(), opts, true, 40, None);
        let mut acc = String::new();
        for chunk in split_chunks(doc, &[12, 8, 9]) {
            live.append_content(chunk);
            acc.push_str(chunk);
            let fresh = fresh_widget(&acc, MarkdownStyle::default(), opts, true, 40, None);
            assert_widget_matches_fresh(
                &live,
                &fresh,
                40,
                &format!("D4 streaming {name} len={}", acc.len()),
            );
        }
    }
}
