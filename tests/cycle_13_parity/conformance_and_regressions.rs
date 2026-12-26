use std::sync::Arc;

#[cfg(feature = "markdown")]
use cellblit::buffer::OptimizedBuffer;
use cellblit::color::Rgba;
use cellblit::highlight::{SyntaxStyleRegistry, Theme, TokenKind};
#[cfg(feature = "markdown")]
use cellblit::markdown::{MarkdownOptions, MarkdownRenderer, MarkdownStyle};
use cellblit::retained::diff::{DiffParseError, parse_patch, split_rows, unified_rows};
use cellblit::retained::{
    HighlightMeta, InputOptions, InputRenderable, RenderableOptions, SimpleHighlight,
    highlights_to_text_chunks, highlights_to_text_chunks_with_conceal,
};
#[cfg(feature = "markdown")]
use cellblit::retained::{MarkdownRenderable, Renderable, markdown_stable_boundary};
use cellblit::style::Style;
use cellblit::terminal::{ColorScheme, Terminal};
use cellblit::text::{CaptureHighlightRun, HighlightLayerId, TextBuffer};

#[cfg(feature = "markdown")]
use crate::row_string;
use crate::{CYAN, MAGENTA, YELLOW};

// ---------------------------------------------------------------------------
// 5. GH #74 (#2017): Conformance — theme-mode OSC 11 (MIT vectors)
// ---------------------------------------------------------------------------

#[test]
fn t5_conformance_theme_mode_osc11() {
    let cases: &[(&str, ColorScheme)] = &[
        // Pure black and white, 4-digit hex (BEL and ST)
        ("\x1b]11;rgb:0000/0000/0000\x07", ColorScheme::Dark),
        ("\x1b]11;rgb:ffff/ffff/ffff\x1b\\", ColorScheme::Light),
        // Exact threshold boundary: (128*299 + 128*587 + 128*114) = 128_000 -> Dark!
        ("\x1b]11;rgb:8080/8080/8080\x07", ColorScheme::Dark),
        // One step above 128 on any channel -> > 128_000 -> Light!
        ("\x1b]11;rgb:8181/8080/8080\x07", ColorScheme::Light),
        ("\x1b]11;rgb:8080/8181/8080\x07", ColorScheme::Light),
        ("\x1b]11;rgb:8080/8080/8181\x07", ColorScheme::Light),
        // Short XParseColor forms (1, 2, 3 hex digits)
        ("\x1b]11;rgb:0/0/0\x07", ColorScheme::Dark),
        ("\x1b]11;rgb:f/f/f\x07", ColorScheme::Light),
        ("\x1b]11;rgb:80/80/80\x07", ColorScheme::Dark),
        ("\x1b]11;rgb:81/80/80\x07", ColorScheme::Light),
        ("\x1b]11;rgb:fff/fff/fff\x1b\\", ColorScheme::Light),
    ];

    for (seq, expected) in cases {
        let mut term = Terminal::new(Vec::new());
        let passthrough = term.feed_capability_input(seq.as_bytes());
        assert!(
            passthrough.is_empty(),
            "OSC 11 reply {seq:?} must be consumed as capability input"
        );
        assert_eq!(
            term.color_scheme(),
            *expected,
            "OSC 11 vector {seq:?} expected {expected:?}"
        );
    }

    // Negative controls: malformed OSC 11 or OSC 10 foreground must leave ColorScheme::Unknown.
    for invalid in [
        "\x1b]11;rgb:zzzz/0000/0000\x07",
        "\x1b]11;rgb:ffff/ffff\x07",
        "\x1b]10;rgb:ffff/ffff/ffff\x07",
    ] {
        let mut term = Terminal::new(Vec::new());
        let _ = term.feed_capability_input(invalid.as_bytes());
        assert_eq!(
            term.color_scheme(),
            ColorScheme::Unknown,
            "negative control {invalid:?} must not set color scheme"
        );
    }
}

// ---------------------------------------------------------------------------
// 6. GH #74 (#2017): Conformance — unified & split diff parser (MIT vectors)
// ---------------------------------------------------------------------------

#[test]
fn t6_conformance_diff_parser() {
    // Empty line inside a hunk (stripped trailing space) preserves numbering of following lines.
    let diff_blank_ctx = "\
--- a/sample.txt
+++ b/sample.txt
@@ -1,4 +1,4 @@
 line1

-old3
+new3
 line4
";
    let patch = parse_patch(diff_blank_ctx).expect("parse blank context diff");
    let rows = unified_rows(&patch);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0].line_number, Some(1));
    assert_eq!(rows[1].content, "");
    assert_eq!(rows[1].line_number, Some(2));
    assert_eq!(rows[2].line_number, Some(3));
    assert_eq!(rows[3].line_number, Some(3));
    assert_eq!(rows[4].content, "line4");
    assert_eq!(rows[4].line_number, Some(4));

    // Single-line hunk without `,count` + `\ No newline at end of file` + multi-file truncation.
    let multi_file = "\
--- a/first.rs
+++ b/first.rs
@@ -7 +7 @@
-old
+new
\\ No newline at end of file
--- a/second.rs
+++ b/second.rs
@@ -1,1 +1,1 @@
-ignored
+ignored2
";
    let parsed_multi = parse_patch(multi_file).expect("parse multi-file diff");
    assert_eq!(parsed_multi.old_file.as_deref(), Some("a/first.rs"));
    assert_eq!(parsed_multi.hunks.len(), 1);
    let (left, right) = split_rows(&parsed_multi);
    assert_eq!(left.len(), 1);
    assert_eq!(right.len(), 1);
    assert_eq!(left[0].content, "old");
    assert_eq!(left[0].line_number, Some(7));
    assert_eq!(right[0].content, "new");
    assert_eq!(right[0].line_number, Some(7));

    // Negative controls: no hunks and malformed hunk header.
    assert_eq!(
        parse_patch("just plain text\n"),
        Err(DiffParseError::NoHunks)
    );
    assert!(matches!(
        parse_patch("@@ -abc +1 @@\n-x\n"),
        Err(DiffParseError::MalformedHunkHeader(_))
    ));
}

// ---------------------------------------------------------------------------
// 7. GH #74 (#2017): Conformance — InputRenderable max_length (MIT vectors + Rust char-count note)
// ---------------------------------------------------------------------------

#[test]
fn t7_conformance_input_max_length() {
    // `InputOptions::max_length` counts UTF-16 code units, matching upstream
    // `input-max-length.conformance.json` (issue #529): BMP scalars count 1,
    // astral emoji such as `😀` count 2, and a cut never splits a cluster.
    let mut input = InputRenderable::new(
        "max-len",
        RenderableOptions {
            width: Some(20),
            height: Some(1),
            ..Default::default()
        },
        InputOptions {
            max_length: Some(4),
            ..Default::default()
        },
    );

    // ASCII clamping on paste/insert.
    assert_eq!(input.insert("abcdef"), 4);
    assert_eq!(input.plain_text(), "abcd");
    assert_eq!(input.insert("z"), 0);

    // Multibyte UTF-8 & astral emoji clamping counts UTF-16 code units (a=1, é=1, 😀=2 -> 4).
    input.set_text("aé😀🚀ignored");
    assert_eq!(input.plain_text(), "aé😀");
    assert_eq!(input.plain_text().encode_utf16().count(), 4);

    // Shrinking max_length drops the trailing astral emoji cleanly and resets cursor to start
    // (upstream Input.ts:238-244).
    input.set_max_length(Some(3));
    assert_eq!(input.plain_text(), "aé");
    assert_eq!(input.cursor_offset(), 0);

    // Negative control: clearing max_length allows unrestricted growth at end of line.
    input.set_max_length(None);
    input.goto_line_end();
    assert_eq!(input.insert("12345"), 5);
    assert_eq!(input.plain_text(), "aé12345");
}

// ---------------------------------------------------------------------------
// 8. GH #74 (#2017): Clean-room Markdown structural whitespace conformance
//    (zero CC-BY-SA-4.0 fixtures; verifies CommonMark ASCII-only structural whitespace)
// ---------------------------------------------------------------------------

#[cfg(feature = "markdown")]
#[test]
fn t8_conformance_markdown_clean_room_structural_whitespace() {
    let mut md_renderer = MarkdownRenderer::with_options(
        MarkdownStyle::default(),
        MarkdownOptions {
            block_spacing: true,
            ..Default::default()
        },
    );

    // 1. NBSP (\u{00a0}) and em-space (\u{2003}) MUST NOT count as CommonMark blank lines
    // in `markdown_stable_boundary`!
    let nbsp_between = "para1\n\u{00a0}\npara2";
    assert_eq!(
        markdown_stable_boundary(nbsp_between),
        0,
        "NBSP line is NOT a CommonMark blank line and must not close para1"
    );
    let emspace_between = "para1\n\u{2003}\npara2";
    assert_eq!(
        markdown_stable_boundary(emspace_between),
        0,
        "em-space line is NOT a CommonMark blank line and must not close para1"
    );
    // Negative control: true ASCII space/tab blank line DOES advance the stable boundary!
    let ascii_blank = "para1\n \t \npara2";
    assert!(
        markdown_stable_boundary(ascii_blank) > 0,
        "ASCII space/tab blank line MUST advance stable boundary"
    );

    // 2. NBSP inside/before thematic break (`-\u{00a0}-\u{00a0}-` or `\u{00a0}---`)
    // must render as literal paragraph text, NOT a horizontal rule (`─`).
    for non_hr in ["-\u{00a0}-\u{00a0}-", "\u{00a0}---", "\u{2003}***"] {
        let mut buf = OptimizedBuffer::new(20, 4);
        md_renderer.render_to(&mut buf, 0, 0, non_hr);
        let row0 = row_string(&buf, 0, 20);
        assert!(
            !row0.contains('─'),
            "non-ASCII space HR candidate {non_hr:?} must NOT render as a horizontal rule, got {row0:?}"
        );
    }
    // Negative control: ASCII spaces between `- - -` DO render a horizontal rule!
    let mut hr_buf = OptimizedBuffer::new(20, 4);
    md_renderer.render_to(&mut hr_buf, 0, 0, "- - -");
    assert!(
        row_string(&hr_buf, 0, 20).contains('─'),
        "negative control: ASCII '- - -' must render as a horizontal rule"
    );

    // 3. NBSP before `#`, `-`, `>`, or ``` must NOT open heading/list/blockquote/code fence!
    let mut heading_buf = OptimizedBuffer::new(24, 4);
    md_renderer.render_to(&mut heading_buf, 0, 0, "\u{00a0}# NotHeading");
    assert!(
        row_string(&heading_buf, 0, 24).contains('#'),
        "NBSP before '#' must keep '#' as literal paragraph text"
    );

    let mut list_buf = OptimizedBuffer::new(24, 4);
    md_renderer.render_to(&mut list_buf, 0, 0, "\u{00a0}- NotList");
    assert!(
        row_string(&list_buf, 0, 24).contains('-'),
        "NBSP before '-' must keep '-' as literal paragraph text (not bullet)"
    );

    let mut quote_buf = OptimizedBuffer::new(24, 4);
    md_renderer.render_to(&mut quote_buf, 0, 0, "\u{00a0}> NotQuote");
    assert!(
        row_string(&quote_buf, 0, 24).contains('>'),
        "NBSP before '>' must keep '>' as literal paragraph text"
    );

    let mut fence_buf = OptimizedBuffer::new(24, 4);
    md_renderer.render_to(&mut fence_buf, 0, 0, "\u{00a0}```rust\ncode\n```");
    assert!(
        row_string(&fence_buf, 0, 24).contains("rust"),
        "NBSP before '```' must NOT open a fenced code block"
    );

    // Negative control: ASCII leading space before `# Heading` DOES parse as heading (consumes `#`).
    let mut real_heading_buf = OptimizedBuffer::new(24, 4);
    md_renderer.render_to(&mut real_heading_buf, 0, 0, " # RealHeading");
    let rh = row_string(&real_heading_buf, 0, 24);
    assert!(
        rh.contains("RealHeading") && !rh.contains('#'),
        "negative control: ASCII space before '#' must parse as heading, got {rh:?}"
    );
}

// ---------------------------------------------------------------------------
// 9. Cycle 13 verifier regression tests (Findings #1-#10)
// ---------------------------------------------------------------------------

#[test]
fn t9_verifier_regressions_layers_priority_clear_and_markdown_whitespace() {
    // A. Priority-1 legacy highlight paints ABOVE HighlightLayerId::SYNTAX (v0.30.0 compat),
    // while priority-0 paints BENEATH; run-local priority orders runs inside a layer
    // WITHOUT escaping its layer priority; specificity breaks ties within equal priority.
    let mut buf = TextBuffer::with_text("fn alpha beta gamma");
    let mut reg = SyntaxStyleRegistry::new();
    reg.register("keyword", Style::fg(Rgba::BLUE));
    reg.register("keyword.control", Style::fg(CYAN));
    reg.register("string", Style::fg(Rgba::GREEN));
    reg.register("comment", Style::fg(Rgba::RED));
    buf.set_syntax_styles(Arc::new(reg));

    // APP layer (layer_priority = 0) has a run with run_priority = 9 (must NOT beat SYNTAX layer_priority = 1!).
    buf.set_highlight_layer(
        HighlightLayerId::APP,
        0,
        vec![CaptureHighlightRun::new(0, 2, "comment").with_priority(9)],
    );
    // SYNTAX layer (layer_priority = 1):
    // - 0..2: "keyword" (run_priority 0) vs "keyword.control" (run_priority 0) -> specificity wins (CYAN).
    // - 3..8: "keyword" (run_priority 0) vs "string" (run_priority 1) -> run_priority wins (GREEN).
    buf.set_highlight_layer(
        HighlightLayerId::SYNTAX,
        1,
        vec![
            CaptureHighlightRun::new(0, 2, "keyword"),
            CaptureHighlightRun::new(0, 2, "keyword.control"),
            CaptureHighlightRun::new(3, 8, "keyword").with_priority(0),
            CaptureHighlightRun::new(3, 8, "string").with_priority(1),
            CaptureHighlightRun::new(9, 13, "keyword"),
        ],
    );
    assert_eq!(
        buf.style_at(0).fg,
        Some(CYAN),
        "APP run_priority=9 must not escape layer_priority=0, and keyword.control beats keyword"
    );
    assert_eq!(
        buf.style_at(4).fg,
        Some(Rgba::GREEN),
        "run_priority=1 must beat run_priority=0 inside SYNTAX layer"
    );

    // Priority-1 legacy highlight on "beta" (9..13) MUST paint ABOVE SYNTAX!
    buf.add_highlight_by_char_range(9, 13, Style::fg(MAGENTA), 1, Some(77));
    assert_eq!(
        buf.style_at(10).fg,
        Some(MAGENTA),
        "priority-1 legacy highlight must paint above SYNTAX for v0.30.0 compatibility"
    );

    // Legacy staircase consistency: priority-2 segment added BEFORE priority-1 segment
    // on "gamma" (14..19) keeps priority-2 style even with capture layers active elsewhere.
    buf.add_highlight(14..19, Style::fg(Rgba::RED), 2);
    buf.add_highlight(14..19, Style::fg(Rgba::BLUE).with_bg(YELLOW), 1);
    let gamma_style = buf.style_at(15);
    assert_eq!(gamma_style.fg, Some(Rgba::RED));
    assert_eq!(
        gamma_style.bg, None,
        "staircase-dropped priority-1 legacy segment must not leak bg when capture layers are active"
    );

    // B. Refcount sharing across two layers + highlight_count() + clear_highlights() + set_text()
    let mut shared = TextBuffer::with_text("let x = 1;");
    shared.set_highlight_layer(
        HighlightLayerId::APP,
        0,
        vec![CaptureHighlightRun::new(0, 3, "keyword")],
    );
    shared.set_highlight_layer(
        HighlightLayerId::SYNTAX,
        1,
        vec![CaptureHighlightRun::new(0, 3, "keyword")],
    );
    assert_eq!(shared.capture_group_table_len(), 1);
    assert_eq!(shared.highlight_count(), 2);
    assert!(shared.clear_highlight_layer(HighlightLayerId::APP));
    assert_eq!(
        shared.capture_group_table_len(),
        1,
        "clearing one layer must keep shared capture name live for the remaining layer"
    );
    assert_eq!(shared.highlight_count(), 1);
    shared.clear_highlights();
    assert_eq!(shared.highlight_count(), 0);
    assert_eq!(shared.capture_group_table_len(), 0);
    assert!(!shared.has_highlight_layers());

    // set_text with identical bytes must clear active highlight layers and bump revision.
    shared.set_highlight_layer(
        HighlightLayerId::SYNTAX,
        1,
        vec![CaptureHighlightRun::new(0, 3, "keyword")],
    );
    let rev_before = shared.revision();
    shared.set_text("let x = 1;");
    assert!(shared.revision() > rev_before);
    assert!(!shared.has_highlight_layers());

    // C. Theme parent-scope fallback + language override + set_theme after set_syntax_styles
    let mut lang_theme = Theme::new("lang-fallback");
    lang_theme.set_style(TokenKind::Keyword, Style::fg(Rgba::BLUE));
    lang_theme.set_language_style("counting-rust", TokenKind::Function, Style::fg(YELLOW));

    let mut lang_buf = TextBuffer::with_text("if call()");
    // Attach an older SyntaxStyleRegistry first; set_capture_theme after it must take precedence!
    let mut old_reg = SyntaxStyleRegistry::new();
    old_reg.register("keyword", Style::fg(Rgba::RED));
    lang_buf.set_syntax_styles(Arc::new(old_reg));
    lang_buf.set_capture_theme(Arc::new(lang_theme), Some("counting-rust".to_owned()));
    lang_buf.set_highlight_layer(
        HighlightLayerId::SYNTAX,
        1,
        vec![
            // "keyword.control" maps to KeywordControl (unset in theme) -> must fall back to Keyword (BLUE)!
            CaptureHighlightRun::new(0, 2, "keyword.control"),
            // "entity.name.function" uses counting-rust language override (YELLOW)!
            CaptureHighlightRun::new(3, 7, TokenKind::Function.scope_name()),
        ],
    );
    assert_eq!(
        lang_buf.style_at(0).fg,
        Some(Rgba::BLUE),
        "unset TokenKind::KeywordControl must fall back to parent TokenKind::Keyword"
    );
    assert_eq!(
        lang_buf.style_at(4).fg,
        Some(YELLOW),
        "language-specific theme override must resolve lazily"
    );

    // D. code_chunks: source_ranges after grapheme snapping, conceal space-skip guard on "# \u{0301}Title",
    // CRLF preservation inside non-ASCII text, and ASCII negative control.
    let mut chunk_theme = Theme::new("chunk-edge");
    chunk_theme.set_style(TokenKind::Keyword, Style::fg(Rgba::RED));
    chunk_theme.set_style(TokenKind::String, Style::fg(Rgba::GREEN));

    let zwj = "👨\u{200d}👩X";
    let mut ranges = Vec::new();
    let snapped = highlights_to_text_chunks(
        zwj,
        &[
            SimpleHighlight::new(0, 4, "keyword"),
            SimpleHighlight::new(4, zwj.len(), "string"),
        ],
        &chunk_theme,
        None,
        Some(&mut ranges),
    );
    assert_eq!(snapped.len(), 2);
    assert_eq!(ranges, vec![0..11, 11..12]);

    // Negative control: adjacent ASCII highlights stay 2 separate chunks.
    let ascii_chunks = highlights_to_text_chunks(
        "ab",
        &[
            SimpleHighlight::new(0, 1, "keyword"),
            SimpleHighlight::new(1, 2, "string"),
        ],
        &chunk_theme,
        None,
        None,
    );
    assert_eq!(ascii_chunks.len(), 2);
    assert_eq!(ascii_chunks[0].text, "a");
    assert_eq!(ascii_chunks[1].text, "b");

    // CRLF inside non-ASCII text is not snapped across `\r` and `\n`.
    let crlf_text = "é\r\nX";
    let crlf_chunks = highlights_to_text_chunks(
        crlf_text,
        &[SimpleHighlight::new(0, 3, "keyword")], // covers "é\r"
        &chunk_theme,
        None,
        None,
    );
    assert_eq!(crlf_chunks[0].text, "é\r");
    assert_eq!(crlf_chunks[1].text, "\nX");

    // Conceal space-skip must not tear `" \u{0301}"` into an orphaned combining mark.
    let conceal_input = "# \u{0301}Title";
    let mut conceal_hl = SimpleHighlight::new(0, 1, "conceal");
    conceal_hl.meta = Some(HighlightMeta {
        conceal: Some(String::new()),
        ..Default::default()
    });
    let concealed = highlights_to_text_chunks_with_conceal(
        conceal_input,
        &[conceal_hl],
        &chunk_theme,
        None,
        true,
        None,
    );
    assert_eq!(concealed.len(), 1);
    assert_eq!(concealed[0].text, " \u{0301}Title");

    #[cfg(feature = "markdown")]
    {
        // E. GH #74: Exercise source_gap_rows (upstream_block_layout), fence_runs_open, and plain_at_tail.
        let mut upstream_md = MarkdownRenderer::with_options(
            MarkdownStyle::default(),
            MarkdownOptions {
                upstream_block_layout: true,
                soft_break_as_space: true,
                ..Default::default()
            },
        );
        // An ASCII-space blank line between `# H1` and `second` feeds `"   \n"` into
        // `source_gap_rows`, producing a blank gap row (3 total rows). An NBSP line is
        // non-blank content and starts the paragraph immediately (2 total rows).
        let mut gap_ascii = OptimizedBuffer::new(20, 6);
        let rows_ascii = upstream_md.render_to(&mut gap_ascii, 0, 0, "# H1\n   \nsecond");
        let mut gap_nbsp = OptimizedBuffer::new(20, 6);
        let rows_nbsp = upstream_md.render_to(&mut gap_nbsp, 0, 0, "# H1\n\u{00a0}\nsecond");
        assert_eq!(
            rows_ascii, 3,
            "ASCII blank line in gap produces a blank row"
        );
        assert_eq!(
            rows_nbsp, 2,
            "NBSP line must not produce a blank gap row in upstream_block_layout"
        );

        // fence_runs_open (MarkdownRenderer::with_plain_open_fence) + plain_at_tail (MarkdownRenderable):
        // An unclosed fence at the tail draws `"fn"` in plain code_block fg (no syntax color);
        // once closed (or followed by non-ASCII content such as NBSP), it highlights `"fn"` as a Rust keyword.
        let md_style = MarkdownStyle::default();
        let plain_code_fg = md_style.code_block.fg;
        let open_fence_ascii_tail = "```rust\nfn main() {}\n   ";
        let closed_fence_nbsp_tail = "```rust\nfn main() {}\n```\n\u{00a0}";

        let mut plain_md = MarkdownRenderer::new(md_style.clone()).with_plain_open_fence(true);
        let mut buf_open = OptimizedBuffer::new(30, 5);
        plain_md.render_to(&mut buf_open, 0, 0, open_fence_ascii_tail);
        let mut buf_closed = OptimizedBuffer::new(30, 5);
        plain_md.render_to(&mut buf_closed, 0, 0, closed_fence_nbsp_tail);

        let find_fn_fg = |buf: &OptimizedBuffer| -> Option<Rgba> {
            for y in 0..buf.height() {
                let row = row_string(buf, y, buf.width());
                if let Some(x) = row.find("fn main") {
                    return buf.get(x as u32, y).map(|c| c.fg);
                }
            }
            None
        };
        let open_fg = find_fn_fg(&buf_open).expect("open fence draws 'fn main'");
        let closed_fg = find_fn_fg(&buf_closed).expect("closed fence draws 'fn main'");
        assert_eq!(
            Some(open_fg),
            plain_code_fg,
            "open fence at tail must draw plain code_block fg"
        );
        assert_ne!(
            open_fg, closed_fg,
            "closed fence followed by NBSP must syntax-highlight 'fn' differently from plain open fence"
        );

        let mut retained_md = MarkdownRenderable::new(
            "md-tail",
            cellblit::retained::MarkdownOptions {
                content: open_fence_ascii_tail.to_owned(),
                style: md_style,
                renderable: RenderableOptions {
                    width: Some(30),
                    height: Some(5),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        retained_md.set_plain_open_fence(true);
        let mut retained_open = OptimizedBuffer::new(30, 5);
        retained_md.render(&mut retained_open, 0.0);
        let ret_open_fg = find_fn_fg(&retained_open).expect("retained open fence draws 'fn main'");
        assert_eq!(Some(ret_open_fg), plain_code_fg);

        retained_md.set_content(closed_fence_nbsp_tail);
        let mut retained_closed = OptimizedBuffer::new(30, 5);
        retained_md.render(&mut retained_closed, 0.0);
        let ret_closed_fg =
            find_fn_fg(&retained_closed).expect("retained closed fence draws 'fn main'");
        assert_ne!(
            ret_open_fg, ret_closed_fg,
            "retained MarkdownRenderable with closed fence + NBSP tail must syntax-highlight 'fn'"
        );
    }
}
