use super::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellContent;

    fn renderable(content: &str) -> MarkdownRenderable {
        MarkdownRenderable::from_content("md", content, RenderableOptions::default())
    }

    fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
        (0..buffer.width())
            .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            })
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn an_empty_document_measures_zero_rows() {
        assert_eq!(renderable("").measure(40), 0);
    }

    #[test]
    fn a_zero_width_box_measures_zero_rows() {
        assert_eq!(renderable("# Title").measure(0), 0);
    }

    #[test]
    fn a_longer_document_measures_more_rows_than_a_shorter_one() {
        let short = renderable("one").measure(40);
        let long = renderable("one\n\ntwo\n\nthree").measure(40);
        assert!(long > short, "{long} should exceed {short}");
    }

    #[test]
    fn a_narrower_box_wraps_into_more_rows() {
        let text = "the quick brown fox jumps over the lazy dog again and again";
        let wide = renderable(text).measure(80);
        let narrow = renderable(text).measure(20);
        assert!(narrow > wide, "{narrow} should exceed {wide}");
    }

    #[test]
    fn rendering_paints_the_document_at_the_renderable_position() {
        let mut buffer = OptimizedBuffer::new(40, 12);
        let md = MarkdownRenderable::from_content(
            "md",
            "hello",
            RenderableOptions {
                left: 3,
                top: 2,
                ..RenderableOptions::default()
            },
        );
        md.render(&mut buffer, 0.0);

        let row = row_text(&buffer, 2);
        assert!(row.contains("hello"), "{row:?}");
        assert!(row.starts_with("   "), "{row:?}");
    }

    #[test]
    fn an_empty_document_paints_nothing() {
        let mut buffer = OptimizedBuffer::new(20, 4);
        renderable("").render(&mut buffer, 0.0);
        assert_eq!(
            buffer.get(0, 0).map(|cell| cell.content),
            Some(CellContent::Empty)
        );
    }

    #[test]
    fn an_explicit_height_clips_the_document() {
        let mut buffer = OptimizedBuffer::new(40, 12);
        let md = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: "one\n\ntwo\n\nthree\n\nfour".into(),
                renderable: RenderableOptions {
                    height: Some(2),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        md.render(&mut buffer, 0.0);

        assert!(
            !row_text(&buffer, 0).is_empty(),
            "expected a non-empty value"
        );
        for y in 2..12 {
            assert_eq!(row_text(&buffer, y), "", "row {y} should be clipped away");
        }
    }

    #[test]
    fn an_explicit_width_wraps_inside_the_box_instead_of_the_frame() {
        let text = "the quick brown fox jumps over the lazy dog again and again";
        let mut wide_buffer = OptimizedBuffer::new(80, 24);
        let md = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: text.into(),
                renderable: RenderableOptions {
                    width: Some(20),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        md.render(&mut wide_buffer, 0.0);

        let wrapped_rows: Vec<String> = (0..24)
            .map(|y| row_text(&wide_buffer, y))
            .filter(|row| !row.is_empty())
            .collect();
        for (y, row) in wrapped_rows.iter().enumerate() {
            assert!(row.len() <= 20, "row {y} ran past the box: {row:?}");
        }
        assert!(
            wrapped_rows.len() >= 3,
            "60-char paragraph in a 20-col box must wrap across rows: {wrapped_rows:?}"
        );
        let rejoined = wrapped_rows
            .iter()
            .map(|row| row.trim())
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(rejoined, text);

        let mut unconstrained_buffer = OptimizedBuffer::new(80, 24);
        renderable(text).render(&mut unconstrained_buffer, 0.0);
        let unconstrained_rows: Vec<String> = (0..24)
            .map(|y| row_text(&unconstrained_buffer, y))
            .filter(|row| !row.is_empty())
            .collect();
        assert_ne!(wrapped_rows, unconstrained_rows);
    }

    #[test]
    fn setting_the_same_content_does_not_dirty_the_renderable() {
        let mut md = renderable("same");
        md.mark_clean();
        md.set_content("same");
        assert!(!md.is_dirty());
    }

    #[test]
    fn setting_new_content_dirties_the_renderable() {
        let mut md = renderable("before");
        md.mark_clean();
        md.set_content("after");
        assert!(md.is_dirty());
    }

    #[test]
    fn appending_grows_the_document_and_dirties_it() {
        let mut md = renderable("one");
        md.mark_clean();
        md.append_content(" two");
        assert_eq!(md.content(), "one two");
        assert!(md.is_dirty());
    }

    #[test]
    fn appending_nothing_does_not_dirty_the_renderable() {
        let mut md = renderable("one");
        md.mark_clean();
        md.append_content("");
        assert!(!md.is_dirty());
    }

    #[test]
    fn a_streamed_document_measures_more_rows_as_it_grows() {
        let mut md = MarkdownRenderable::new(
            "md",
            MarkdownOptions {
                content: "first".into(),
                streaming: true,
                ..MarkdownOptions::default()
            },
        );
        let before = md.measure(40);
        md.append_content("\n\nsecond\n\nthird");
        assert!(md.measure(40) > before);
    }

    #[test]
    fn an_unterminated_fence_still_renders_while_streaming() {
        let md = renderable("```rust\nfn main() {}\n");
        assert!(md.measure(40) >= 1);

        let mut buffer = OptimizedBuffer::new(40, 8);
        md.render(&mut buffer, 0.0);
        let text: String = (0..8).map(|y| row_text(&buffer, y)).collect();
        assert!(text.contains("fn main"), "{text:?}");
    }

    #[test]
    fn clearing_empties_the_document() {
        let mut md = renderable("something");
        md.clear_content();
        assert_eq!(md.content(), "");
        assert_eq!(md.measure(40), 0);
    }

    #[test]
    fn conceal_is_carried_not_applied() {
        let mut md = renderable("**bold**");
        md.set_conceal(false);
        assert!(!md.conceal());

        // The markers are gone either way: the document is parsed, not styled
        // in place, so there is nothing for conceal to reveal.
        let mut buffer = OptimizedBuffer::new(40, 4);
        md.render(&mut buffer, 0.0);
        let row = row_text(&buffer, 0);
        assert!(row.contains("bold"), "{row:?}");
        assert!(!row.contains('*'), "{row:?}");
    }

    #[test]
    fn a_hidden_renderable_paints_nothing() {
        let mut buffer = OptimizedBuffer::new(40, 8);
        let mut md = renderable("hidden");
        md.set_visible(false);
        md.render_recursive(&mut buffer, 0.0);
        assert_eq!(row_text(&buffer, 0), "");
    }

    /// GH #53 (upstream PR #1903): editing an earlier block when `streaming`
    /// is off must re-lex the entire document rather than retaining stale
    /// incremental prefix blocks.
    #[test]
    fn non_streaming_edit_to_earlier_block_relexes_full_document() {
        let mut md = renderable("# First\n\nSecond\n\nThird\n\nFourth");
        assert!(!md.is_streaming());
        let before = md.top_level();
        assert_eq!(before.len(), 4);
        assert_eq!(before[0].kind, MarkdownTokenKind::Heading);

        // Edit the first block from a heading into a paragraph while streaming is off.
        md.set_content("Plain first\n\nSecond\n\nThird\n\nFourth");
        let after = md.top_level();
        assert_eq!(after.len(), 4);
        assert_eq!(
            after[0].kind,
            MarkdownTokenKind::Paragraph,
            "non-streaming edit to earlier block must re-lex full document"
        );
        assert!(after[0].raw.contains("Plain first"));

        // Verify the rendered first row reflects the edited block, not the old heading.
        let mut buf = OptimizedBuffer::new(40, 10);
        md.render(&mut buf, 0.0);
        assert!(row_text(&buf, 0).contains("Plain first"));
    }

    /// GH #54 (upstream PR #1904): changing style on a MarkdownRenderable with
    /// a custom `render_node` hook must rerun `render_node` for custom blocks
    /// rather than replacing them with default renders.
    #[test]
    fn custom_render_node_reruns_on_style_change() {
        use crate::retained::TextRenderable;
        use std::sync::{Arc, Mutex};

        let calls = Arc::new(Mutex::new(0usize));
        let calls_ref = Arc::clone(&calls);
        let hook = MarkdownRenderNode::new(move |_token, ctx| {
            if let Ok(mut c) = calls_ref.lock() {
                *c += 1;
            }
            Some(Box::new(TextRenderable::new(
                ctx.block_id(),
                "CUSTOM-BLOCK",
                RenderableOptions {
                    width: Some(20),
                    height: Some(1),
                    ..Default::default()
                },
            )))
        });

        let mut md = MarkdownRenderable::new(
            "md-hook",
            MarkdownOptions {
                content: "Hello world".to_owned(),
                render_node: Some(hook),
                renderable: RenderableOptions {
                    width: Some(40),
                    height: Some(4),
                    ..Default::default()
                },
                ..MarkdownOptions::default()
            },
        );
        let mut ctx = RenderContext::new(
            40,
            4,
            40,
            4,
            0,
            crate::terminal::Capabilities::default(),
            false,
        );
        md.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 1,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        let first_calls = calls.lock().map_or(0, |g| *g);
        assert_eq!(first_calls, 1);

        let new_style = MarkdownStyle {
            margin: 2,
            ..MarkdownStyle::default()
        };
        md.set_style(new_style);
        md.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 2,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        let second_calls = calls.lock().map_or(0, |g| *g);
        assert_eq!(
            second_calls, 2,
            "set_style must rerun custom render_node hook"
        );
        let mut buf = OptimizedBuffer::new(40, 4);
        md.render_recursive(&mut buf, 0.0);
        assert!(
            row_text(&buf, 0).contains("CUSTOM-BLOCK"),
            "custom block must remain rendered after style change"
        );
    }

    // -- stable_block_boundary ------------------------------------------

    /// Renders `content` alone (not through a `MarkdownRenderable`) into a
    /// scratch buffer, returning both the row count `render_to` reports (the
    /// same count `measure` uses) and the rendered rows. Used to compare a
    /// committed prefix's own rows against the same rows of a later, larger
    /// render, which is the real contract: the caller only ever keeps the
    /// rows the prefix itself occupies.
    fn render_into(content: &str, width: u32, height: u32) -> (usize, Vec<String>) {
        let mut buffer = OptimizedBuffer::new(width, height);
        let used =
            MarkdownRenderer::new(MarkdownStyle::default()).render_to(&mut buffer, 0, 0, content)
                as usize;
        (used, (0..height).map(|y| row_text(&buffer, y)).collect())
    }

    #[test]
    fn empty_content_has_no_stable_boundary() {
        assert_eq!(renderable("").stable_block_boundary(), 0);
    }

    #[test]
    fn a_paragraph_closed_by_a_blank_line_is_immune_to_a_later_setext_underline() {
        let mut md = renderable("Hello world.\n\n");
        let boundary = md.stable_block_boundary();
        assert_eq!(
            boundary,
            md.content().len(),
            "the blank line should close the paragraph"
        );

        // The row count and rows the committed prefix occupies on its own.
        let (used, committed) = render_into(&md.content()[..boundary], 40, 8);

        // A setext underline only converts a paragraph when it is adjacent
        // to it; the blank line already present settles that this one
        // cannot be reinterpreted as a heading. Prove it against the real
        // contract: the committed rows must equal the same rows of the
        // whole, newly grown document rendered fresh — not the same fixed
        // byte slice rendered twice, which could not fail regardless of
        // where the boundary landed.
        md.append_content("===\n");
        let (_, whole) = render_into(md.content(), 40, 8);
        assert_eq!(committed[..used], whole[..used]);
    }

    #[test]
    fn an_open_fence_is_not_covered_until_it_closes() {
        let mut md = renderable("```rust\nfn main() {}\n");
        assert_eq!(md.stable_block_boundary(), 0);

        md.append_content("```\n");
        let boundary = md.stable_block_boundary();
        assert_eq!(boundary, md.content().len());
    }

    #[test]
    fn a_fence_opened_after_a_settled_paragraph_leaves_the_paragraph_covered() {
        let intro = "Intro.\n\n";
        let open_fence = "```rust\nfn main() {}\n";
        let mut md = renderable(&format!("{intro}{open_fence}"));
        let boundary = md.stable_block_boundary();
        assert_eq!(boundary, intro.len());
        assert_eq!(&md.content()[..boundary], intro);
        assert_eq!(&md.content()[boundary..], open_fence);

        md.append_content("```\n");
        let after_close = md.stable_block_boundary();
        assert_eq!(after_close, md.content().len());
        assert_ne!(after_close, boundary);
    }

    #[test]
    fn a_paragraph_without_a_trailing_blank_line_is_not_covered() {
        let mut md = renderable("hello\nworld");
        assert_eq!(md.stable_block_boundary(), 0);

        md.append_content(" again");
        assert_eq!(
            md.stable_block_boundary(),
            0,
            "a lazy continuation must not advance an uncommitted boundary"
        );
    }

    #[test]
    fn a_setext_underline_candidate_before_a_fence_is_not_covered() {
        // "-" right after a paragraph, with no blank line between them, is
        // ambiguous between an empty list item and a setext H2 underline;
        // CommonMark resolves it as the heading. The scanner makes no such
        // judgment call — it only tracks blank-line and fence closure — so
        // it must not treat "para" as covered just because a
        // container-shaped line happens to follow it. Regression for a bug
        // where the fence-in-container guard returned the position *after*
        // "para\n" (the container's start) instead of the last position
        // actually proven closed, which was 0 here.
        assert_eq!(renderable("para\n-\n```\n").stable_block_boundary(), 0);
    }

    #[test]
    fn a_fence_inside_a_container_freezes_the_boundary_for_the_rest_of_the_call() {
        // Once a bare fence marker turns up while a container is open, the
        // scanner stops rather than resume guessing after it — even content
        // that is obviously safe on its own later (a closed fence, a blank
        // line, a whole new paragraph) does not move the boundary again,
        // because a fresh call always rescans from byte 0 and hits the same
        // line first. This is the documented, deliberate trade of latency
        // for staying a single unconditional line scan.
        let content = "Intro.\n\n> q\n```\ncode\n```\n\npara\n\n";
        let mut md = renderable(content);
        let boundary = md.stable_block_boundary();
        assert_eq!(boundary, "Intro.\n\n".len());
        assert_eq!(&md.content()[..boundary], "Intro.\n\n");
        assert!(md.content()[boundary..].starts_with("> q\n"));

        md.append_content("more\n\n");
        assert_eq!(md.stable_block_boundary(), boundary);
    }

    #[test]
    fn a_fence_nested_inside_a_blockquote_is_invisible_to_the_scanner() {
        // Both fence lines still carry the blockquote marker, so
        // `parse_fence_open` never matches them (a `>` prefix is not a
        // fence marker) and no fence is ever opened or tracked. The blank
        // line that ends the blockquote settles the whole thing under the
        // ordinary blank-line rule, the same as any other quoted content —
        // a genuinely nested fence is never distinguished from plain text.
        let content = "> ```\n> code\n\n";
        let boundary = renderable(content).stable_block_boundary();
        assert_eq!(boundary, content.len());
        assert_eq!(&content[..boundary], content);

        let unclosed = "> ```\n> code\n";
        let unclosed_boundary = renderable(unclosed).stable_block_boundary();
        assert_eq!(unclosed_boundary, 0);
        assert_ne!(boundary, unclosed_boundary);
    }

    #[test]
    fn a_reference_used_before_its_definition_freezes_as_written_at_the_boundary() {
        let mut md = renderable("See [x].\n\n");
        let boundary = md.stable_block_boundary();
        assert_eq!(boundary, md.content().len());

        let (used, committed) = render_into(&md.content()[..boundary], 40, 8);

        // The documented deviation: `[x]` resolves only against definitions
        // seen before the boundary. Once the definition arrives, the whole
        // (live) document resolves the reference into a real link, which
        // renders differently — the committed rows, frozen at the boundary,
        // do not follow. If they matched, the boundary would not actually
        // be excluding the definition from what it covers.
        md.append_content("[x]: https://example.com\n");
        let (_, whole) = render_into(md.content(), 40, 8);
        assert_ne!(committed[..used], whole[..used]);
    }

    #[test]
    fn the_boundary_always_lands_on_a_char_boundary() {
        for content in [
            "héllo wörld 🎉\n\n",
            "```rust\ncafé 日本語\n",
            "> quøte\nmore\n",
            "no closing blank line 日本語",
        ] {
            let boundary = renderable(content).stable_block_boundary();
            assert!(
                content.get(..boundary).is_some(),
                "boundary {boundary} split a char in {content:?}"
            );
        }
    }

    #[test]
    fn crlf_line_endings_do_not_jam_the_boundary() {
        // Regression: the closing-fence check did not strip the trailing
        // '\r' a CRLF document leaves on every line, so it could never
        // match the opening fence's line, and the boundary stuck at 0
        // forever.
        let content = "```rust\r\ncode\r\n```\r\n\r\n";
        let boundary = renderable(content).stable_block_boundary();
        assert_eq!(boundary, content.len());
        assert_eq!(&content[..boundary], content);

        let open_crlf = "```rust\r\ncode\r\n";
        let open_boundary = renderable(open_crlf).stable_block_boundary();
        assert_eq!(open_boundary, 0);
        assert_ne!(boundary, open_boundary);
    }

    #[test]
    fn fence_open_requires_at_least_three_repeats() {
        assert!(parse_fence_open("``").is_none());
        assert_eq!(parse_fence_open("```"), Some(('`', 3)));
        assert_eq!(parse_fence_open("````"), Some(('`', 4)));
        assert_eq!(parse_fence_open("~~~"), Some(('~', 3)));
    }

    #[test]
    fn closing_fence_requires_the_same_marker_character() {
        assert!(
            !is_closing_fence("~~~", '`', 3),
            "tildes cannot close a backtick fence"
        );
        assert!(is_closing_fence("```", '`', 3));
    }

    #[test]
    fn closing_fence_requires_at_least_the_opening_length() {
        assert!(
            !is_closing_fence("```", '`', 4),
            "3 backticks cannot close a 4-backtick fence"
        );
        assert!(is_closing_fence("````", '`', 4));
        assert!(
            is_closing_fence("`````", '`', 4),
            "a longer closer is still valid"
        );
    }

    #[test]
    fn fence_indentation_rules_apply_on_both_sides() {
        assert!(
            parse_fence_open("   ```").is_some(),
            "3 spaces of indentation is still a fence opener"
        );
        assert!(
            parse_fence_open("    ```").is_none(),
            "4 spaces is indented code, not a fence"
        );
        assert!(is_closing_fence("   ```", '`', 3));
        assert!(
            !is_closing_fence("    ```", '`', 3),
            "4 spaces of indentation disqualifies a closer too"
        );
    }

    #[test]
    fn is_container_start_requires_the_marker_to_stand_alone() {
        assert!(!is_container_start("-x"), "no space after the bullet");
        assert!(
            !is_container_start("1.x"),
            "no space after the ordinal marker"
        );
        assert!(is_container_start("- x"));
        assert!(is_container_start("1. x"));
        assert!(is_container_start("> quote"));
    }

    #[test]
    fn the_boundary_never_covers_content_a_later_legal_append_could_still_restyle() {
        // Streaming the ambiguous "-"-before-a-fence family one character at
        // a time: the boundary must never advance past the unclosed
        // paragraph, since the pending "-" could still resolve as either a
        // setext underline or a list item, and once a fence marker follows
        // it the whole thing is out of scope besides.
        let full = "para\n-\n```\n";
        let mut md = renderable("");
        let mut previous = 0usize;
        for ch in full.chars() {
            md.append_content(&ch.to_string());
            let boundary = md.stable_block_boundary();
            assert!(
                boundary >= previous,
                "boundary decreased: {previous} -> {boundary}"
            );
            assert_eq!(
                boundary, 0,
                "boundary {boundary} covered content before the ambiguity resolved"
            );
            previous = boundary;
        }
    }

    #[test]
    fn the_boundary_never_decreases_while_an_ordinary_document_grows() {
        let full = "Hello.\n\n```rust\ncode\n```\n\nWorld.\n\n";
        let mut md = renderable("");
        let mut previous = 0usize;
        for ch in full.chars() {
            md.append_content(&ch.to_string());
            let boundary = md.stable_block_boundary();
            assert!(
                boundary >= previous,
                "boundary decreased: {previous} -> {boundary} appending {ch:?}"
            );
            previous = boundary;
        }
        assert_eq!(previous, full.len());
    }

    /// GH #85 (upstream PR #2112): hosted Markdown tables forward GFM
    /// delimiter-row column alignments (left, center, right), including when
    /// the delimiter row arrives late while streaming.
    #[test]
    fn hosted_markdown_table_applies_gfm_column_alignments() {
        let mut md = MarkdownRenderable::new(
            "md-table-align",
            MarkdownOptions {
                content: "| Left | Center | Right |\n".to_owned(),
                streaming: true,
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                layout: crate::markdown::MarkdownOptions {
                    block_spacing: true,
                    ..crate::markdown::MarkdownOptions::default()
                },
                renderable: RenderableOptions {
                    width: Some(30),
                    height: Some(6),
                    ..Default::default()
                },
                ..MarkdownOptions::default()
            },
        );
        md.set_block_children(true);
        let mut ctx = RenderContext::new(
            30,
            6,
            30,
            6,
            0,
            crate::terminal::Capabilities::default(),
            false,
        );
        md.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 1,
                delta_time: 0.0,
            },
            &mut ctx,
        );

        // Late delimiter row and body arrive while streaming.
        md.append_content("| :--- | :---: | ---: |\n| a | b | c |\n");
        md.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 2,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        let mut buf = OptimizedBuffer::new(30, 6);
        md.render_recursive(&mut buf, 0.0);

        let header = row_text(&buf, 0);
        let body = row_text(&buf, 1);
        let right_header_end = header.find("Right").map(|i| i + "Right".len());
        let right_body_pos = body.find('c');
        assert_eq!(
            right_body_pos.map(|p| p + 1),
            right_header_end,
            "right-aligned cell 'c' must align with right edge of 'Right'; header={header:?}, body={body:?}"
        );
        let center_header_start = header.find("Center").unwrap_or(0);
        let center_body_pos = body.find('b').unwrap_or(0);
        assert!(
            center_body_pos > center_header_start,
            "center-aligned cell 'b' must sit inside 'Center', not flush left; header={header:?}, body={body:?}"
        );
    }

    /// GH #88 (upstream PR #2173): concealed task boxes use defaults (`☐`/`☑`)
    /// or configured `TaskMarkers`, align wrapped lines under the first word
    /// (column 6 for a 3-cell marker like `[ ]`), update live while streaming,
    /// and leave raw `[ ]`/`[x]` untouched when `conceal` is false.
    #[test]
    fn concealed_markdown_draws_default_and_custom_task_markers() {
        use crate::markdown::TaskMarkers;

        let make = |conceal: bool, streaming: bool, content: &str, width: u32| {
            MarkdownRenderable::new(
                "md-task",
                MarkdownOptions {
                    content: content.to_owned(),
                    conceal,
                    streaming,
                    style: MarkdownStyle {
                        margin: 0,
                        ..MarkdownStyle::default()
                    },
                    layout: crate::markdown::MarkdownOptions {
                        upstream_block_layout: true,
                        ..crate::markdown::MarkdownOptions::default()
                    },
                    renderable: RenderableOptions {
                        width: Some(width),
                        height: Some(6),
                        ..Default::default()
                    },
                    ..MarkdownOptions::default()
                },
            )
        };

        // 1. Default concealed markers draw ☐ and ☑; custom markers replace them.
        let mut md = make(true, true, "- [ ] open task\n- [x] done task\n", 30);
        let mut buf = OptimizedBuffer::new(30, 6);
        md.render(&mut buf, 0.0);
        assert!(row_text(&buf, 0).contains('☐'));
        assert!(row_text(&buf, 1).contains('☑'));

        // 3. Changing task_markers while streaming updates already-rendered items.
        md.set_task_markers(Some(TaskMarkers::new("( )", "(v)")));
        let mut buf2 = OptimizedBuffer::new(30, 6);
        md.render(&mut buf2, 0.0);
        let r0 = row_text(&buf2, 0);
        let r1 = row_text(&buf2, 1);
        assert!(r0.contains("( )") && !r0.contains('☐'), "got {r0:?}");
        assert!(r1.contains("(v)") && !r1.contains('☑'), "got {r1:?}");

        // 2. Wrapped text with a 3-cell marker `[ ]` continues at column 6.
        let mut wrapped = make(true, false, "- [ ] alpha beta gamma\n", 14);
        wrapped.set_task_markers(Some(TaskMarkers::new("[ ]", "[x]")));
        let mut wbuf = OptimizedBuffer::new(14, 4);
        wrapped.render(&mut wbuf, 0.0);
        let w1 = row_text(&wbuf, 1);
        assert_eq!(
            w1.find("beta"),
            Some(6),
            "wrapped continuation after '- [ ] ' must start at column 6, got {w1:?}"
        );

        // 4. Without conceal, task_markers has no effect and raw source markers show.
        let mut raw = make(false, false, "- [ ] open\n- [x] done\n", 30);
        raw.set_task_markers(Some(TaskMarkers::new("NOPE", "BAD")));
        let mut rbuf = OptimizedBuffer::new(30, 4);
        raw.render(&mut rbuf, 0.0);
        assert!(row_text(&rbuf, 0).contains("[ ]"));
        assert!(row_text(&rbuf, 1).contains("[x]"));
        assert!(!row_text(&rbuf, 0).contains("NOPE"));
    }

    #[test]
    fn markdown_options_table_options_apply_at_construction() {
        use crate::retained::markdown_table_options::MarkdownTableStyle;

        let doc = "| Name | Value |\n| --- | --- |\n| alpha | 1 |\n";
        let borderless_opts = MarkdownTableOptions {
            style: Some(MarkdownTableStyle::Columns),
            borders: Some(false),
            outer_border: Some(false),
            ..MarkdownTableOptions::default()
        };
        let borderless = MarkdownRenderable::new(
            "md-table-opts",
            MarkdownOptions {
                content: doc.to_owned(),
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                table_options: borderless_opts.clone(),
                renderable: RenderableOptions {
                    width: Some(30),
                    height: Some(8),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert_eq!(borderless.table_options(), &borderless_opts);
        let mut borderless_buf = OptimizedBuffer::new(30, 8);
        borderless.render(&mut borderless_buf, 0.0);
        let borderless_rows: Vec<String> = (0..8)
            .map(|y| row_text(&borderless_buf, y))
            .filter(|row| !row.is_empty())
            .collect();
        assert!(
            borderless_rows.iter().all(|row| !row.contains('│')),
            "borderless table options at construction must omit vertical borders: {borderless_rows:?}"
        );

        // Negative control: default MarkdownOptions leaves table_options unset and draws borders.
        let default_md = MarkdownRenderable::new(
            "md-table-default",
            MarkdownOptions {
                content: doc.to_owned(),
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                renderable: RenderableOptions {
                    width: Some(30),
                    height: Some(8),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert_eq!(default_md.table_options(), &MarkdownTableOptions::default());
        let mut default_buf = OptimizedBuffer::new(30, 8);
        default_md.render(&mut default_buf, 0.0);
        let default_rows: Vec<String> = (0..8)
            .map(|y| row_text(&default_buf, y))
            .filter(|row| !row.is_empty())
            .collect();
        assert!(
            default_rows.iter().any(|row| row.contains('│')),
            "default markdown table must draw vertical borders: {default_rows:?}"
        );
        assert_ne!(borderless_rows, default_rows);
    }

    #[test]
    fn markdown_options_conceal_code_wires_to_renderable_and_hook() {
        use std::cell::Cell;

        let seen = Rc::new(Cell::new(None));
        let recorder = Rc::clone(&seen);
        let mut md = MarkdownRenderable::new(
            "md-conceal-code",
            MarkdownOptions {
                content: "```rust\nlet x = 1;\n```\n".to_owned(),
                conceal_code: true,
                render_node: Some(MarkdownRenderNode::new(move |_token, ctx| {
                    recorder.set(Some(ctx.conceal_code()));
                    None
                })),
                renderable: RenderableOptions {
                    width: Some(30),
                    height: Some(6),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert!(md.conceal_code());

        let mut ctx = RenderContext::new(
            30,
            6,
            30,
            6,
            1,
            crate::terminal::Capabilities::default(),
            false,
        );
        md.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 1,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        assert_eq!(seen.get(), Some(true));

        // Negative control: default MarkdownOptions leaves conceal_code false.
        let default_seen = Rc::new(Cell::new(None));
        let default_recorder = Rc::clone(&default_seen);
        let mut default_md = MarkdownRenderable::new(
            "md-conceal-code-default",
            MarkdownOptions {
                content: "```rust\nlet x = 1;\n```\n".to_owned(),
                render_node: Some(MarkdownRenderNode::new(move |_token, ctx| {
                    default_recorder.set(Some(ctx.conceal_code()));
                    None
                })),
                renderable: RenderableOptions {
                    width: Some(30),
                    height: Some(6),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert!(!default_md.conceal_code());
        default_md.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 2,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        assert_eq!(default_seen.get(), Some(false));
        assert_ne!(seen.get(), default_seen.get());
    }

    #[test]
    fn markdown_options_block_children_hosts_blocks_at_construction() {
        let doc = "# Heading\n\nParagraph text.\n\n| A | B |\n|---|---|\n| 1 | 2 |\n";
        let mut hosted = MarkdownRenderable::new(
            "md-block-children",
            MarkdownOptions {
                content: doc.to_owned(),
                block_children: true,
                renderable: RenderableOptions {
                    width: Some(40),
                    height: Some(12),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert!(hosted.block_children());

        let mut ctx = RenderContext::new(
            40,
            12,
            40,
            12,
            1,
            crate::terminal::Capabilities::default(),
            false,
        );
        hosted.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 1,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        assert_eq!(hosted.children().len(), 3);
        let states = hosted.block_states();
        assert_eq!(states.len(), 3);
        assert!(
            states.iter().all(|state| state.hosted().is_some()),
            "every top-level block must have a hosted child handle"
        );

        // Negative control: default MarkdownOptions leaves block_children false and hosts no children.
        let mut flat = MarkdownRenderable::new(
            "md-flat",
            MarkdownOptions {
                content: doc.to_owned(),
                renderable: RenderableOptions {
                    width: Some(40),
                    height: Some(12),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert!(!flat.block_children());
        flat.on_lifecycle_pass_with_context(
            LifecyclePass {
                frame_id: 2,
                delta_time: 0.0,
            },
            &mut ctx,
        );
        assert!(
            flat.children().is_empty(),
            "flat mode without block_children must host no children"
        );
        assert_ne!(hosted.children().len(), flat.children().len());
    }

    #[test]
    fn streaming_isolated_tail_matches_single_shot_render_and_handles_ref_cutback() {
        let mut doc = String::new();
        for i in 0..40 {
            doc.push_str(&format!(
                "## Section {i}\n\nParagraph {i} with **bold**, `code`, and a [ref][r{i}] candidate.\n\n```rust\nlet x_{i} = {i};\n```\n\n> Quote line {i}\n\n| Col A | Col B |\n| --- | --- |\n| {i} | ok |\n\n---\n\n"
            ));
        }

        let mut streamed = MarkdownRenderable::new(
            "streamed",
            MarkdownOptions {
                streaming: true,
                layout: crate::markdown::MarkdownOptions {
                    block_spacing: true,
                    upstream_block_layout: true,
                    quote_bar: true,
                    ..crate::markdown::MarkdownOptions::default()
                },
                renderable: RenderableOptions {
                    width: Some(64),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        // Stream in 11-byte chunks (300+ chunks) measuring/rendering on every chunk.
        let mut cursor = 0usize;
        let mut chunks = 0usize;
        while cursor < doc.len() {
            let mut next = (cursor + 11).min(doc.len());
            while !doc.is_char_boundary(next) {
                next += 1;
            }
            streamed.append_content(&doc[cursor..next]);
            let _ = streamed.measure(64);
            cursor = next;
            chunks += 1;
        }
        assert!(chunks >= 300, "expected >=300 chunks, got {chunks}");

        let height = streamed.measure(64);
        let mut streamed_buf = OptimizedBuffer::new(64, height);
        streamed.render(&mut streamed_buf, 0.0);

        let one_shot = MarkdownRenderable::new(
            "oneshot",
            MarkdownOptions {
                content: doc.clone(),
                streaming: false,
                layout: crate::markdown::MarkdownOptions {
                    block_spacing: true,
                    upstream_block_layout: true,
                    quote_bar: true,
                    ..crate::markdown::MarkdownOptions::default()
                },
                renderable: RenderableOptions {
                    width: Some(64),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        assert_eq!(one_shot.measure(64), height);
        let mut oneshot_buf = OptimizedBuffer::new(64, height);
        one_shot.render(&mut oneshot_buf, 0.0);
        assert_eq!(
            streamed_buf.cells(),
            oneshot_buf.cells(),
            "isolated tail streaming must match one-shot render cell-for-cell"
        );
        assert_eq!(streamed.block_rows(), one_shot.block_rows());

        // Negative control: appending a late link reference definition invalidates
        // kept prefix rows and updates the earlier `[ref][r0]` link styling.
        streamed.append_content("[r0]: https://example.com\n");
        let after_ref_h = streamed.measure(64);
        let mut after_ref_buf = OptimizedBuffer::new(64, after_ref_h);
        streamed.render(&mut after_ref_buf, 0.0);

        let mut expected_doc = doc;
        expected_doc.push_str("[r0]: https://example.com\n");
        let expected_after_ref = MarkdownRenderable::new(
            "oneshot-ref",
            MarkdownOptions {
                content: expected_doc,
                streaming: false,
                layout: crate::markdown::MarkdownOptions {
                    block_spacing: true,
                    upstream_block_layout: true,
                    quote_bar: true,
                    ..crate::markdown::MarkdownOptions::default()
                },
                renderable: RenderableOptions {
                    width: Some(64),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        let mut expected_ref_buf = OptimizedBuffer::new(64, expected_after_ref.measure(64));
        expected_after_ref.render(&mut expected_ref_buf, 0.0);
        assert_eq!(after_ref_buf.cells(), expected_ref_buf.cells());
        assert_ne!(
            &after_ref_buf.cells()[..64 * 4],
            &oneshot_buf.cells()[..64 * 4],
            "late link reference definition must visibly restyle earlier block"
        );
    }
}
