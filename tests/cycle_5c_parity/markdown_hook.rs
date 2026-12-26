use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::MarkdownStyle;
use cellblit::retained::{
    MarkdownInlineContext, MarkdownInlineHook, MarkdownInlineSpan, MarkdownOptions,
    MarkdownRenderNode, MarkdownRenderable, Renderable, RenderableOptions, TextRenderable,
    create_headless_renderer,
};

use crate::buffer_text;

// ============================================================================
// Gap #17 — Upstream PR #2023 (8bb0c6fc) / GH #75: MarkdownRenderable inline
// hook (inline_hook, inline_hook_filter, rerun_inline_hook)
// ============================================================================

#[test]
fn markdown_inline_hook_rewrites_prose_and_tables_never_code_or_render_node() {
    let title = Rc::new(RefCell::new("TitleA".to_string()));
    let seen_table_cell = Rc::new(RefCell::new(Vec::<bool>::new()));
    let seen_sources = Rc::new(RefCell::new(Vec::<String>::new()));
    let hook_calls = Rc::new(AtomicUsize::new(0));

    let title_for_hook = Rc::clone(&title);
    let table_flags = Rc::clone(&seen_table_cell);
    let sources = Rc::clone(&seen_sources);
    let calls = Rc::clone(&hook_calls);

    let hook = MarkdownInlineHook::new(
        move |spans: Vec<MarkdownInlineSpan>, ctx: &MarkdownInlineContext<'_>| {
            calls.fetch_add(1, Ordering::Relaxed);
            table_flags.borrow_mut().push(ctx.table_cell);
            sources.borrow_mut().push(ctx.source.to_string());
            let replacement = title_for_hook.borrow().clone();
            spans
                .into_iter()
                .map(|mut span| {
                    if !span.code && span.text.contains("TOK-42") {
                        span.text = span.text.replace("TOK-42", &replacement);
                        span.target = Some("session:42".to_string());
                    }
                    span
                })
                .collect()
        },
    );

    let mut md = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            style: MarkdownStyle::default(),
            streaming: true,
            renderable: RenderableOptions {
                left: 0,
                top: 0,
                width: Some(60),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    md.set_inline_hook(Some(hook.clone()));

    let doc = concat!(
        "# Heading TOK-42\n\n",
        "Para TOK-42 and `TOK-42` end.\n\n",
        "- List TOK-42\n\n",
        "> Quote TOK-42\n\n",
        "| Col TOK-42 |\n| --- |\n| Val TOK-42 |\n\n",
        "```rust\nlet x = \"TOK-42\";\n```\n",
    );

    // Stream the document in chunks; verify NO prose frame shows raw TOK-42 outside inline code / fence.
    let mut buf = OptimizedBuffer::new(60, 24);
    for chunk in doc.as_bytes().chunks(7) {
        let s = std::str::from_utf8(chunk).unwrap();
        md.append_content(s);
        buf.clear(cellblit::color::Rgba::TRANSPARENT);
        md.render(&mut buf, 0.0);
    }

    let rendered = buffer_text(&buf);
    assert!(
        rendered.contains("Heading TitleA"),
        "heading not rewritten:\n{rendered}"
    );
    assert!(
        rendered.contains("Para TitleA and TOK-42 end."),
        "para/inline-code mismatch:\n{rendered}"
    );
    assert!(
        rendered.contains("List TitleA"),
        "list item not rewritten:\n{rendered}"
    );
    assert!(
        rendered.contains("Quote TitleA"),
        "blockquote not rewritten:\n{rendered}"
    );
    assert!(
        rendered.contains("Col TitleA"),
        "table header not rewritten:\n{rendered}"
    );
    assert!(
        rendered.contains("Val TitleA"),
        "table cell not rewritten:\n{rendered}"
    );
    assert!(
        rendered.contains("let x = \"TOK-42\";"),
        "fenced code block must NEVER be rewritten:\n{rendered}"
    );

    assert!(
        seen_table_cell.borrow().contains(&true),
        "table cells must set table_cell=true"
    );
    assert!(
        seen_table_cell.borrow().contains(&false),
        "prose blocks must set table_cell=false"
    );
    assert!(
        seen_sources.borrow().iter().any(|s| s == "Heading TOK-42"),
        "heading context source must omit ATX markers, saw: {:?}",
        *seen_sources.borrow()
    );

    // rerun_inline_hook selectivity in flat mode: rejecting all sources invokes
    // the hook zero times; accepting only "Heading" updates the heading while
    // keeping other blocks at their previously cached rewritten output.
    *title.borrow_mut() = "TitleSkip".to_string();
    md.mark_clean();
    let calls_before_reject = hook_calls.load(Ordering::Relaxed);
    md.rerun_inline_hook(|_src| false);
    assert!(!md.is_dirty(), "rejecting all blocks should not mark dirty");
    buf.clear(cellblit::color::Rgba::TRANSPARENT);
    md.render(&mut buf, 0.0);
    assert_eq!(
        hook_calls.load(Ordering::Relaxed),
        calls_before_reject,
        "rejected rerun must not re-invoke hook"
    );

    *title.borrow_mut() = "TitleHeadingOnly".to_string();
    md.rerun_inline_hook(|src| src.contains("Heading"));
    assert!(md.is_dirty());
    buf.clear(cellblit::color::Rgba::TRANSPARENT);
    md.render(&mut buf, 0.0);
    let partial = buffer_text(&buf);
    assert!(
        partial.contains("Heading TitleHeadingOnly"),
        "selected heading did not update:\n{partial}"
    );
    assert!(
        partial.contains("Para TitleA"),
        "non-selected paragraph must keep cached TitleA:\n{partial}"
    );

    // Now accept all TOK-42 blocks and verify every prose/table block updates.
    *title.borrow_mut() = "TitleB".to_string();
    md.mark_clean();
    md.rerun_inline_hook(|src| src.contains("TOK-42"));
    assert!(md.is_dirty());
    buf.clear(cellblit::color::Rgba::TRANSPARENT);
    md.render(&mut buf, 0.0);
    let rerendered = buffer_text(&buf);
    assert!(
        rerendered.contains("Heading TitleB"),
        "rerun did not update heading:\n{rerendered}"
    );
    assert!(
        rerendered.contains("Para TitleB"),
        "rerun did not update paragraph:\n{rerendered}"
    );
    assert!(
        rerendered.contains("Val TitleB"),
        "rerun did not update table cell:\n{rerendered}"
    );

    // inline_hook_filter skips blocks whose source does not contain any filter substring.
    md.set_inline_hook_filter(Some(vec!["ONLY-MATCH".to_string()]));
    let before = hook_calls.load(Ordering::Relaxed);
    buf.clear(cellblit::color::Rgba::TRANSPARENT);
    md.render(&mut buf, 0.0);
    assert_eq!(
        hook_calls.load(Ordering::Relaxed),
        before,
        "hook must not run when filter matches no block"
    );
    let unfiltered_rendered = buffer_text(&buf);
    assert!(
        unfiltered_rendered.contains("Para TOK-42"),
        "filtered-out text should stay raw:\n{unfiltered_rendered}"
    );

    // Hosted block_children mode: inline code inside hosted table cells stays
    // code (never rewritten), and rerun_inline_hook selectively updates only
    // matching hosted blocks/table cells without reparsing.
    {
        type MarkdownOps = Rc<RefCell<Vec<Box<dyn FnOnce(&mut MarkdownRenderable)>>>>;

        struct DrivenMarkdown {
            inner: MarkdownRenderable,
            ops: MarkdownOps,
        }
        impl std::fmt::Debug for DrivenMarkdown {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct("DrivenMarkdown").finish_non_exhaustive()
            }
        }
        impl Renderable for DrivenMarkdown {
            fn state(&self) -> &cellblit::retained::RenderableState {
                self.inner.state()
            }
            fn state_mut(&mut self) -> &mut cellblit::retained::RenderableState {
                self.inner.state_mut()
            }
            fn on_lifecycle_pass_with_context(
                &mut self,
                pass: cellblit::retained::LifecyclePass,
                ctx: &mut cellblit::retained::RenderContext,
            ) {
                for op in self.ops.borrow_mut().drain(..) {
                    op(&mut self.inner);
                }
                self.inner.on_lifecycle_pass_with_context(pass, ctx);
            }
            fn render(&self, buf: &mut OptimizedBuffer, dt: f64) {
                self.inner.render(buf, dt);
            }
        }

        let mut renderer = create_headless_renderer(60, 14);
        let ops: MarkdownOps = Rc::new(RefCell::new(Vec::new()));
        let mut md_hosted = MarkdownRenderable::new(
            "md_hosted",
            MarkdownOptions {
                content: "Hosted TOK-42\n\n| H TOK-42 | Code |\n| --- | --- |\n| C TOK-42 | `run TOK-42` |\n".to_string(),
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(60),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        md_hosted.set_block_children(true);
        md_hosted.set_inline_hook(Some(hook.clone()));
        *title.borrow_mut() = "HostedA".to_string();
        renderer.root().add(Box::new(DrivenMarkdown {
            inner: md_hosted,
            ops: Rc::clone(&ops),
        }));
        let frame_a = buffer_text(renderer.render_frame_headless());
        assert!(
            frame_a.contains("Hosted HostedA"),
            "hosted prose not rewritten:\n{frame_a}"
        );
        assert!(
            frame_a.contains("H HostedA"),
            "hosted table header not rewritten:\n{frame_a}"
        );
        assert!(
            frame_a.contains("C HostedA"),
            "hosted table body not rewritten:\n{frame_a}"
        );
        assert!(
            frame_a.contains("run TOK-42"),
            "inline code inside hosted table cell must NOT be rewritten:\n{frame_a}"
        );

        // Selectively rerun ONLY the table cell ("C TOK-42"); hosted prose stays "Hosted HostedA".
        *title.borrow_mut() = "HostedB".to_string();
        ops.borrow_mut().push(Box::new(|m| {
            m.rerun_inline_hook(|src| src.contains("C TOK-42"));
        }));
        let frame_b = buffer_text(renderer.render_frame_headless());
        assert!(
            frame_b.contains("Hosted HostedA"),
            "unselected hosted prose must not re-run:\n{frame_b}"
        );
        assert!(
            frame_b.contains("C HostedB"),
            "selected hosted table cell did not update:\n{frame_b}"
        );
        assert!(
            frame_b.contains("run TOK-42"),
            "inline code cell must stay raw after rerun:\n{frame_b}"
        );
    }

    // Footnote reference stays in source order, html_subset prose still runs
    // through inline_hook, and hook-assigned links are not overwritten by GFM
    // autolink re-scanning.
    {
        let mut links = cellblit::link::LinkPool::new();
        let mut renderer = cellblit::markdown::MarkdownRenderer::with_options(
            MarkdownStyle::default(),
            cellblit::markdown::MarkdownOptions {
                footnotes: true,
                html_subset: true,
                ..Default::default()
            },
        );
        let link_hook = MarkdownInlineHook::new(|spans, _ctx| {
            spans
                .into_iter()
                .map(|mut span| {
                    if span.text.contains("https://example.com") {
                        span.link = Some("https://custom.invalid/hook".to_string());
                    }
                    span.text = span.text.replace("TOK-42", "@Known");
                    span
                })
                .collect()
        });
        let mut out = OptimizedBuffer::new(60, 4);
        renderer.render_to_with_links_and_inline_hook(
            &mut out,
            (0, 0),
            "hello[^1] TOK-42 https://example.com\n\n[^1]: note\n",
            &mut links,
            &link_hook,
            None,
        );
        let text = buffer_text(&out);
        assert!(
            text.contains("hello[1] @Known https://example.com"),
            "footnote/html_subset order or rewrite mismatch:\n{text}"
        );
        let mut saw_custom = false;
        let mut saw_example = false;
        for x in 0..out.width() {
            if let Some(cell) = out.get(x, 0)
                && let Some(id) = cell.attributes.link_id()
                && let Some(url) = links.get(id)
            {
                if url == "https://custom.invalid/hook" {
                    saw_custom = true;
                }
                if url == "https://example.com" {
                    saw_example = true;
                }
            }
        }
        assert!(
            saw_custom,
            "hook-assigned link URL must be registered in LinkPool"
        );
        assert!(
            !saw_example,
            "autolink re-scan must not overwrite hook-assigned link URL"
        );
    }

    // Negative control: render_node results never reach inline_hook.
    let mut renderer = create_headless_renderer(60, 12);
    let mut md_custom = MarkdownRenderable::new(
        "md_custom",
        MarkdownOptions {
            content: "Custom TOK-42".to_string(),
            render_node: Some(MarkdownRenderNode::new(|token, _ctx| {
                Some(Box::new(TextRenderable::new(
                    "custom-node",
                    token.raw.clone(),
                    RenderableOptions {
                        width: Some(40),
                        height: Some(1),
                        ..Default::default()
                    },
                )))
            })),
            renderable: RenderableOptions {
                left: 0,
                top: 0,
                width: Some(60),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    md_custom.set_inline_hook(Some(hook));
    let calls_before_custom = hook_calls.load(Ordering::Relaxed);
    renderer.root().add(Box::new(md_custom));
    let _ = renderer.render_frame_headless();
    assert_eq!(
        hook_calls.load(Ordering::Relaxed),
        calls_before_custom,
        "render_node result must not invoke inline_hook"
    );
}
