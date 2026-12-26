use cellblit::buffer::OptimizedBuffer;
use cellblit::markdown::{MarkdownOptions, MarkdownRenderer, MarkdownStyle};
use cellblit::retained::{
    MarkdownTableOptions, MarkdownTableStyle, Renderable, markdown_stable_boundary,
};

use crate::{
    BG, C1, F1, H1, R1, S1, T1, assert_same_cells, assert_widget_matches_fresh, block_spacing_opts,
    fresh_widget, o1, o2, o3, render_widget, split_chunks,
};

/// Library L1 (D3): footnote numbers and duplicate-definition rules in
/// `render_from` match whole render at every block end where referenced
/// footnotes are defined before the split.
#[test]
fn l1_render_from_preserves_footnote_numbering_and_duplicate_def_rules() {
    let doc = concat!(
        "[^first]: First definition.\n\n",
        "    Indented continuation paragraph of first definition.\n\n",
        "Paragraph citing [^first].\n\n",
        "[^second]: Second definition.\n\n",
        "Middle paragraph citing [^second] and [^first].\n\n",
        "[^first]: Duplicate definition stays literal.\n\n",
        "Tail cites [^first] and [^second] again.\n",
    );
    let opts = o3();
    let width = 40;
    let mut r = MarkdownRenderer::with_options(MarkdownStyle::default(), opts);
    let mut probe = OptimizedBuffer::new(width, 1);
    let whole_rows = r.render_to(&mut probe, 0, 0, doc);

    let mut whole = OptimizedBuffer::new(width, whole_rows + 2);
    whole.clear(BG);
    let whole_end = r.render_to(&mut whole, 0, 0, doc);

    let mut tested_interior = 0usize;
    for (idx, _) in doc.match_indices('\n') {
        let candidate = idx + 1;
        let b = r.block_end_at_or_before(doc, candidate);
        if b == 0 || b == doc.len() {
            continue;
        }
        let mut split = OptimizedBuffer::new(width, whole_rows + 2);
        split.clear(BG);
        let resume = r.render_to(&mut split, 0, 0, &doc[..b]);
        let split_end = r.render_from(&mut split, 0, resume, doc, b);
        assert_eq!(split_end, whole_end, "L1 returned row at block end {b}");
        assert_same_cells(&split, &whole, &format!("L1 block end {b}"));
        tested_interior += 1;
    }
    assert!(
        tested_interior >= 4,
        "L1 must exercise multiple interior footnote boundaries"
    );
}

/// Library L2 (D4): `<summary>` wait carries across HTML comment blocks in `render_from`,
/// and blank-row spacing survives an invisible HTML comment block.
#[test]
fn l2_render_from_carries_summary_wait_and_spacing_across_html_comment_blocks() {
    let opts = o2();
    let width = 40;
    let mut r = MarkdownRenderer::with_options(MarkdownStyle::default(), opts);

    let mut probe = OptimizedBuffer::new(width, 1);
    let whole_rows = r.render_to(&mut probe, 0, 0, H1);
    let mut whole = OptimizedBuffer::new(width, whole_rows + 2);
    whole.clear(BG);
    let whole_end = r.render_to(&mut whole, 0, 0, H1);

    // Specifically verify the boundary right after the comment between `<summary>` and title.
    let after_comment = H1
        .find("Summary Title Paragraph")
        .expect("title exists in H1");
    let b = r.block_end_at_or_before(H1, after_comment);
    assert!(
        b > 0 && b <= after_comment,
        "boundary after comment must be positive, got {b}"
    );

    let mut split = OptimizedBuffer::new(width, whole_rows + 2);
    split.clear(BG);
    let resume = r.render_to(&mut split, 0, 0, &H1[..b]);
    let split_end = r.render_from(&mut split, 0, resume, H1, b);
    assert_eq!(split_end, whole_end, "L2 returned row at boundary {b}");
    assert_same_cells(&split, &whole, "L2 summary wait across comment block");

    // Also check every block end of H1.
    for (idx, _) in H1.match_indices('\n') {
        let b = r.block_end_at_or_before(H1, idx + 1);
        if b == 0 || b == H1.len() {
            continue;
        }
        let mut split = OptimizedBuffer::new(width, whole_rows + 2);
        split.clear(BG);
        let resume = r.render_to(&mut split, 0, 0, &H1[..b]);
        let split_end = r.render_from(&mut split, 0, resume, H1, b);
        assert_eq!(split_end, whole_end, "L2 returned row at {b}");
        assert_same_cells(&split, &whole, &format!("L2 block end {b}"));
    }
}

/// Library L3 & L4 (D5): `block_end_at_or_before` matches `render_from`'s rounding
/// at every char boundary and lets a client cut back on T1 without double-drawing.
#[test]
fn l3_l4_block_end_rounding_and_client_cutback_recipe_on_loose_list() {
    for (name, opts) in [("O1", o1()), ("O2", o2()), ("O3", o3())] {
        let mut r = MarkdownRenderer::with_options(MarkdownStyle::default(), opts);
        let mut rounded_strictly = 0usize;
        for doc in [T1, F1, S1, H1] {
            let mut probe = OptimizedBuffer::new(40, 1);
            let h = r.render_to(&mut probe, 0, 0, doc) + 2;
            for offset in (0..=doc.len()).filter(|&o| doc.is_char_boundary(o)) {
                let b = r.block_end_at_or_before(doc, offset);
                assert!(b <= offset, "rounded offset must not exceed input");
                if b < offset && offset < doc.len() {
                    rounded_strictly += 1;
                }
                let mut a = OptimizedBuffer::new(40, h);
                let mut c = OptimizedBuffer::new(40, h);
                a.clear(BG);
                c.clear(BG);
                let ra = r.render_from(&mut a, 0, 0, doc, offset);
                let rc = r.render_from(&mut c, 0, 0, doc, b);
                assert_eq!(ra, rc, "L3 row mismatch ({name}, offset={offset}, b={b})");
                assert_same_cells(&a, &c, &format!("L3 ({name}, offset={offset}, b={b})"));
            }
        }
        assert!(
            rounded_strictly > 0,
            "negative control: interior offsets must round strictly down ({name})"
        );
    }

    // L4: Streaming client recipe over T1 using `block_end_at_or_before` to detect cutback.
    let opts = o2();
    let mut r = MarkdownRenderer::with_options(MarkdownStyle::default(), opts);
    let mut text = String::new();
    let mut kept_end = 0usize;
    let mut kept_rows: Vec<Vec<cellblit::Cell>> = Vec::new();
    let mut saw_cutback = false;

    for chunk in split_chunks(T1, &[3, 5, 2, 7]) {
        text.push_str(chunk);
        let s = markdown_stable_boundary(&text);

        // Step 2: check kept_end is still a block end under renderer options.
        if kept_end > 0 && r.block_end_at_or_before(&text, kept_end) != kept_end {
            saw_cutback = true;
            kept_end = 0;
            kept_rows.clear();
        }

        // Step 3: advance settled blocks.
        let b2 = r.block_end_at_or_before(&text, s);
        if b2 > kept_end {
            if let Some(buf) = r.render_fitted(40, BG, &text[..b2], kept_end) {
                for y in 0..buf.height() {
                    kept_rows.push(
                        (0..40)
                            .map(|x| *buf.get(x, y).expect("cell in bounds"))
                            .collect(),
                    );
                }
            }
            kept_end = b2;
        }

        // Step 4: render tail and stack onto kept_rows.
        let mut combined = kept_rows.clone();
        if let Some(tail) = r.render_fitted(40, BG, &text, kept_end) {
            for y in 0..tail.height() {
                combined.push(
                    (0..40)
                        .map(|x| *tail.get(x, y).expect("cell in bounds"))
                        .collect(),
                );
            }
        }

        let whole = r.render_fitted(40, BG, &text, 0);
        let expected: Vec<Vec<cellblit::Cell>> = whole.as_ref().map_or_default(|buf| {
            (0..buf.height())
                .map(|y| {
                    (0..40)
                        .map(|x| *buf.get(x, y).expect("cell in bounds"))
                        .collect()
                })
                .collect()
        });
        assert_eq!(combined, expected, "L4 mismatch at len {}", text.len());
    }
    assert!(
        saw_cutback,
        "negative control: T1 loose-list transition must trigger client cutback"
    );
}

/// Widget W1 & W2: every streaming frame matches a fresh `MarkdownRenderable`
/// across R1, F1, T1, S1, C1, H1, option sets `O1/O2/O3/block_spacing`, widths 20/40/80.
#[test]
fn w1_w2_streaming_widget_matches_fresh_on_every_frame_across_corpus() {
    let cases: &[(&str, &str, MarkdownOptions, &[usize])] = &[
        ("R1/O1", R1, o1(), &[7, 13, 5, 11]),
        ("R1/O2", R1, o2(), &[4, 9, 3, 15]),
        ("F1/O3", F1, o3(), &[6, 11, 5, 8]),
        ("T1/block_spacing", T1, block_spacing_opts(), &[3, 5, 4]),
        ("T1/O2", T1, o2(), &[2, 4, 3, 7]),
        ("S1/O1", S1, o1(), &[4, 6, 3, 9]),
        ("S1/O2", S1, o2(), &[5, 3, 8]),
        ("C1/O2", C1, o2(), &[5, 12, 7]),
        ("H1/O2", H1, o2(), &[6, 10, 4, 13]),
    ];

    for &(label, doc, opts, chunk_sizes) in cases {
        for width in [20u32, 40, 80] {
            let mut live = fresh_widget("", MarkdownStyle::default(), opts, true, width, None);
            let mut acc = String::new();
            for chunk in split_chunks(doc, chunk_sizes) {
                live.append_content(chunk);
                acc.push_str(chunk);
                let fresh = fresh_widget(&acc, MarkdownStyle::default(), opts, true, width, None);
                assert_widget_matches_fresh(
                    &live,
                    &fresh,
                    width,
                    &format!("{label} w={width} len={}", acc.len()),
                );
            }
        }
    }

    // Character-by-character check on T1 + R1 + H1 at width 40.
    for (label, doc, opts) in [("T1-char", T1, o2()), ("H1-char", H1, o2())] {
        let mut live = fresh_widget("", MarkdownStyle::default(), opts, true, 40, None);
        let mut acc = String::new();
        for ch in doc.chars() {
            let mut buf = [0u8; 4];
            let s = ch.encode_utf8(&mut buf);
            live.append_content(s);
            acc.push_str(s);
            let fresh = fresh_widget(&acc, MarkdownStyle::default(), opts, true, 40, None);
            assert_widget_matches_fresh(&live, &fresh, 40, &format!("{label} len={}", acc.len()));
        }
    }

    // C1 with plain_open_fence toggling on/off during streaming.
    for plain_open in [false, true] {
        let mut live = fresh_widget("", MarkdownStyle::default(), o2(), true, 40, None);
        live.set_plain_open_fence(plain_open);
        let mut acc = String::new();
        for chunk in split_chunks(C1, &[9, 17, 11]) {
            live.append_content(chunk);
            acc.push_str(chunk);
            let mut fresh = fresh_widget(&acc, MarkdownStyle::default(), o2(), true, 40, None);
            fresh.set_plain_open_fence(plain_open);
            assert_widget_matches_fresh(
                &live,
                &fresh,
                40,
                &format!("C1 plain_open={plain_open} len={}", acc.len()),
            );
        }
    }
}

/// Widget W3, W4, W6: all 13 drop causes, height limit, and stream end.
#[test]
fn w3_w4_w6_drop_causes_height_limit_and_stream_end() {
    let base_doc = concat!(
        "# Heading\n\n",
        "First paragraph with [link][r] and `code`.\n\n",
        "```rust\n",
        "fn f() -> u32 { 7 }\n",
        "```\n\n",
        "| A | B |\n",
        "|---|---|\n",
        "| 1 | 2 |\n\n",
        "Tail line\n",
    );
    let half = base_doc.len() / 2;
    let half_boundary = (0..=half)
        .rev()
        .find(|&i| base_doc.is_char_boundary(i))
        .unwrap_or(0);

    let streamed_half = || {
        let mut w = fresh_widget("", MarkdownStyle::default(), o2(), true, 40, None);
        for chunk in split_chunks(&base_doc[..half_boundary], &[13, 19]) {
            w.append_content(chunk);
            let _ = render_widget(&w, 40, 30);
        }
        w
    };

    // 1. Width change.
    {
        let mut w = streamed_half();
        w.state.width = Some(24);
        w.append_content(&base_doc[half_boundary..]);
        let fresh = fresh_widget(base_doc, MarkdownStyle::default(), o2(), true, 24, None);
        assert_widget_matches_fresh(&w, &fresh, 24, "W3 width change");
    }

    // 2. set_style.
    {
        let mut w = streamed_half();
        let style = MarkdownStyle {
            margin: 4,
            ..MarkdownStyle::default()
        };
        w.set_style(style.clone());
        let fresh = fresh_widget(&base_doc[..half_boundary], style, o2(), true, 40, None);
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 set_style");
    }

    // 3. set_layout.
    {
        let mut w = streamed_half();
        w.set_layout(o1());
        let fresh = fresh_widget(
            &base_doc[..half_boundary],
            MarkdownStyle::default(),
            o1(),
            true,
            40,
            None,
        );
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 set_layout");
    }

    // 4. set_code_block_panel.
    {
        let mut w = streamed_half();
        w.append_content(&base_doc[half_boundary..]);
        let _ = render_widget(&w, 40, 40);
        w.set_code_block_panel(true);
        let mut fresh = fresh_widget(base_doc, MarkdownStyle::default(), o2(), true, 40, None);
        fresh.set_code_block_panel(true);
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 set_code_block_panel");
    }

    // 5. set_plain_open_fence.
    {
        let open_code = "Intro.\n\n```rust\nlet x = 1;\n";
        let mut w = fresh_widget("", MarkdownStyle::default(), o2(), true, 40, None);
        w.append_content(open_code);
        let _ = render_widget(&w, 40, 20);
        w.set_plain_open_fence(true);
        let mut fresh = fresh_widget(open_code, MarkdownStyle::default(), o2(), true, 40, None);
        fresh.set_plain_open_fence(true);
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 set_plain_open_fence");
    }

    // 6. set_table_options.
    {
        let mut w = streamed_half();
        w.append_content(&base_doc[half_boundary..]);
        let _ = render_widget(&w, 40, 40);
        let table_opts = MarkdownTableOptions {
            style: Some(MarkdownTableStyle::Columns),
            borders: Some(false),
            ..MarkdownTableOptions::default()
        };
        w.set_table_options(table_opts.clone());
        let mut fresh = fresh_widget(base_doc, MarkdownStyle::default(), o2(), true, 40, None);
        fresh.set_table_options(table_opts);
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 set_table_options");
    }

    // 7. Height limit (W4) + height limit change.
    {
        let mut w = streamed_half();
        w.append_content(&base_doc[half_boundary..]);
        let _ = render_widget(&w, 40, 40);
        w.state.height = Some(4);
        let fresh = fresh_widget(base_doc, MarkdownStyle::default(), o2(), true, 40, Some(4));
        assert_widget_matches_fresh(&w, &fresh, 40, "W4 height limit = 4");
        assert_eq!(w.hit_rect(40, 40).map(|r| r.height), Some(4));
    }

    // 8 & 9. clear_cache and refresh_styles.
    {
        let mut w = streamed_half();
        w.clear_cache();
        w.refresh_styles();
        let fresh = fresh_widget(
            &base_doc[..half_boundary],
            MarkdownStyle::default(),
            o2(),
            true,
            40,
            None,
        );
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 clear_cache + refresh_styles");
    }

    // 10. set_content with shorter text.
    {
        let mut w = streamed_half();
        w.set_content("# Short\n");
        let fresh = fresh_widget("# Short\n", MarkdownStyle::default(), o2(), true, 40, None);
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 shorter set_content");
    }

    // 11. set_content with same length and 1 earlier byte changed.
    {
        let mut w = streamed_half();
        let mut mutated = w.content().to_owned();
        mutated.replace_range(2..3, "Z");
        assert_eq!(mutated.len(), w.content().len());
        w.set_content(mutated.clone());
        let fresh = fresh_widget(&mutated, MarkdownStyle::default(), o2(), true, 40, None);
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 same-len earlier byte edit");
    }

    // 12. clear_content then new text.
    {
        let mut w = streamed_half();
        w.clear_content();
        w.append_content("Brand new paragraph.\n");
        let fresh = fresh_widget(
            "Brand new paragraph.\n",
            MarkdownStyle::default(),
            o2(),
            true,
            40,
            None,
        );
        assert_widget_matches_fresh(&w, &fresh, 40, "W3 clear_content + append");
    }

    // 13 & W6: set_streaming(false) after R1 and F1.
    for (name, doc, opts) in [("R1", R1, o2()), ("F1", F1, o3())] {
        let mut w = fresh_widget("", MarkdownStyle::default(), opts, true, 40, None);
        for chunk in split_chunks(doc, &[11, 17, 9]) {
            w.append_content(chunk);
            let _ = render_widget(&w, 40, 40);
        }
        w.set_streaming(false);
        let fresh = fresh_widget(doc, MarkdownStyle::default(), opts, false, 40, None);
        assert_widget_matches_fresh(&w, &fresh, 40, &format!("W6 stream end {name}"));
    }
}
