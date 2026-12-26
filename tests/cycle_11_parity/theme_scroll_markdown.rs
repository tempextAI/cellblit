use std::sync::Arc;

use cellblit::buffer::{ClipRect, OptimizedBuffer};
#[cfg(feature = "markdown")]
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::highlight::Theme;
#[cfg(feature = "markdown")]
use cellblit::markdown::{MarkdownOptions as FlatMarkdownOptions, MarkdownStyle};
#[cfg(feature = "markdown")]
use cellblit::retained::{CliRenderer, MarkdownOptions, MarkdownRenderable};
use cellblit::retained::{
    CodeOptions, CodeRenderable, DiffOptions, DiffRenderable, Renderable, RenderableOptions,
    ScrollBoxOptions, ScrollBoxRenderable, ScrollbarVisibility, StickyStart, TextBufferRenderable,
    TextRenderable, TextareaOptions, TextareaRenderable,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::{EditBuffer, TextBuffer, TextBufferView, WrapMode};

use crate::cell_char;

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn t1_shared_theme_and_markdown_set_style_noop() -> TestResult {
    // Default themes share palette storage without cloning allocations.
    let a = Theme::default();
    let b = Theme::default();
    assert!(
        a.shares_palette(&b),
        "Theme::default() must share underlying palette storage"
    );

    // Negative control: mutating a clone triggers copy-on-write and detaches.
    let mut mutated = a.clone();
    mutated.set_style(
        cellblit::highlight::TokenKind::Keyword,
        Style::fg(Rgba::RED),
    );
    assert!(
        !a.shares_palette(&mutated),
        "mutating a cloned Theme must detach its palette via copy-on-write"
    );

    // One Arc<Theme> shared across Markdown, Code, Diff, and Textarea.
    let shared = Arc::new(
        Theme::dark()
            .with_foreground(Rgba::from_rgb_u8(210, 220, 230))
            .with_style(
                cellblit::highlight::TokenKind::Keyword,
                Style::fg(Rgba::from_rgb_u8(255, 80, 120)),
            ),
    );

    #[cfg(feature = "markdown")]
    {
        let mut md = MarkdownRenderable::from_content(
            "md",
            "```rust\nfn main() {}\n```",
            RenderableOptions {
                width: Some(30),
                ..Default::default()
            },
        );
        md.set_shared_theme(Arc::clone(&shared));
        assert!(md.style().code_theme.shares_palette(&shared));
        assert!(Arc::ptr_eq(&md.shared_theme(), &shared));

        // Re-applying a value-equal Arc<Theme> deduplicates storage without dirtying.
        md.state.dirty = false;
        let equal_arc = Arc::new(
            Theme::dark()
                .with_foreground(Rgba::from_rgb_u8(210, 220, 230))
                .with_style(
                    cellblit::highlight::TokenKind::Keyword,
                    Style::fg(Rgba::from_rgb_u8(255, 80, 120)),
                ),
        );
        md.set_shared_theme(Arc::clone(&equal_arc));
        assert!(!md.is_dirty());
        assert!(Arc::ptr_eq(&md.shared_theme(), &equal_arc));
    }

    let mut code = CodeRenderable::new("code", CodeOptions::default());
    code.set_shared_theme(Arc::clone(&shared));
    assert!(code.shared_theme().shares_palette(&shared));
    assert!(Arc::ptr_eq(&code.shared_theme(), &shared));

    let mut diff = DiffRenderable::new("diff", DiffOptions::default());
    diff.set_shared_theme(Arc::clone(&shared));
    assert!(diff.shared_theme().shares_palette(&shared));
    assert!(Arc::ptr_eq(&diff.shared_theme(), &shared));

    let mut textarea = TextareaRenderable::new(
        "ta",
        RenderableOptions::default(),
        TextareaOptions::default(),
    );
    textarea.set_shared_theme(Arc::clone(&shared));
    assert!(textarea.shared_theme().shares_palette(&shared));
    assert!(Arc::ptr_eq(&textarea.shared_theme(), &shared));

    // All built-in themes cache their palettes via OnceLock.
    assert!(Theme::light().shares_palette(&Theme::light()));
    assert!(Theme::high_contrast().shares_palette(&Theme::high_contrast()));
    assert!(Theme::monochrome().shares_palette(&Theme::monochrome()));
    assert!(Theme::solarized_dark().shares_palette(&Theme::solarized_dark()));
    assert!(Theme::solarized_light().shares_palette(&Theme::solarized_light()));

    #[cfg(feature = "markdown")]
    {
        const CHANGED_BODY_FG: Rgba = Rgba::from_rgb_u8(10, 200, 30);

        // MarkdownRenderable::set_style is a no-op when style is equal.
        let mut md_node = MarkdownRenderable::from_content(
            "md-noop",
            "hello world",
            RenderableOptions {
                width: Some(30),
                ..Default::default()
            },
        );
        md_node.state.dirty = false;
        let unchanged_style = md_node.style().clone();
        md_node.set_style(unchanged_style);
        assert!(
            !md_node.is_dirty(),
            "set_style with an identical MarkdownStyle must be a no-op"
        );

        // Negative control: changing a style field marks dirty and updates rendered cells.
        let mut changed = md_node.style().clone();
        changed.body = Style::fg(CHANGED_BODY_FG);
        md_node.set_style(changed);
        assert!(
            md_node.is_dirty(),
            "set_style with a changed MarkdownStyle must mark dirty"
        );
        let mut renderer = CliRenderer::new(40, 10);
        renderer.root().add(Box::new(md_node));
        let frame = renderer.render_frame_headless();
        let h_cell = (0..40)
            .filter_map(|x| frame.get(x, 0))
            .find(|c| c.content == CellContent::Char('h'))
            .ok_or("rendered 'h'")?;
        assert_eq!(h_cell.content, CellContent::Char('h'));
        assert_eq!(h_cell.fg, CHANGED_BODY_FG);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. Upstream #2185: ScrollBox sticky-follow + zero-row scroll + tab+ZW edit
// ---------------------------------------------------------------------------

#[test]
fn t2_scrollbox_sticky_toggle_and_zero_row_programmatic_scroll() {
    // Upstream #2185 three-tuple test:
    // Turning sticky on follows from where the view is: from an edge a layout
    // clamped it to, and not from an edge it left while sticky was off.
    // Calling set_sticky_scroll(true) while already on changes nothing.
    for (scrolled, off, expected) in [(true, true, 3_u32), (true, false, 2), (false, true, 2)] {
        let mut scroll = ScrollBoxRenderable::new(
            "sb",
            RenderableOptions {
                width: Some(4),
                height: Some(2),
                ..Default::default()
            },
            ScrollBoxOptions {
                content_width: 4,
                content_height: if scrolled { 6 } else { 4 },
                vertical_scrollbar: ScrollbarVisibility::Never,
                horizontal_scrollbar: ScrollbarVisibility::Never,
                sticky_scroll: true,
                ..Default::default()
            },
        );
        scroll.set_sticky_start(Some(StickyStart::Bottom));
        if scrolled {
            scroll.set_scroll_top(2);
        }
        assert_eq!(scroll.scroll_top(), 2);

        scroll.set_sticky_scroll(!off);
        scroll.set_content_size(4, if scrolled { 4 } else { 6 });
        scroll.set_sticky_scroll(true);
        scroll.set_content_size(4, if scrolled { 5 } else { 7 });

        assert_eq!(
            scroll.scroll_top(),
            expected,
            "sticky toggle mismatch for scrolled={scrolled}, off={off}"
        );
    }

    // Zero-row ScrollBox: programmatic scroll_to(0, 3) while laid out at 0 rows
    // must land at row 3 once content & viewport grow, NOT pin to the end (20).
    let mut zero = ScrollBoxRenderable::new(
        "zero",
        RenderableOptions {
            width: Some(10),
            height: Some(0),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 0,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: false,
            ..Default::default()
        },
    );
    zero.scroll_to(0, 3);
    zero.state.height = Some(10);
    zero.set_content_size(10, 30);
    assert_eq!(
        zero.scroll_top(),
        3,
        "programmatic scroll on zero-row ScrollBox must land at requested row 3, not end"
    );

    // Negative control: scroll_to(0, u32::MAX) after non-zero layout pins to bottom.
    let mut nonempty = ScrollBoxRenderable::new(
        "nonempty",
        RenderableOptions {
            width: Some(10),
            height: Some(10),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 10,
            content_height: 15,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            sticky_scroll: true,
            ..Default::default()
        },
    );
    nonempty.scroll_to(0, u32::MAX);
    assert_eq!(nonempty.scroll_top(), 5);
    nonempty.set_content_size(10, 20);
    assert_eq!(nonempty.scroll_top(), 10);
}

#[test]
fn t2_zero_width_insert_after_tab_matches_set_text() {
    // Upstream #2185 rope fuzz parity: inserting at display column `col` after
    // head ("ab", "", "\t") + zero-width marks must land at the exact same
    // character & byte position whether built via set_text or incremental insert.
    for mark in ["\u{0301}", "\u{200b}"] {
        for head in ["ab", "", "\t"] {
            for count in 0..=6_usize {
                for col in [0_usize, 2, 4] {
                    let tail = &"cdef"[..4 - head.len()];
                    let mut full = String::from(head);
                    for _ in 0..count {
                        full.push_str(mark);
                    }
                    full.push_str(tail);

                    // Build 1: set_text all at once.
                    let mut eb1 = EditBuffer::new();
                    eb1.set_text(&full);
                    eb1.set_cursor_by_display_column(0, col);
                    let pos1 = eb1.cursor().offset;
                    eb1.insert("Z");

                    // Build 2: set_text(head), move to end of head, insert rest.
                    let mut eb2 = EditBuffer::new();
                    eb2.set_text(head);
                    eb2.move_to_line_end();
                    eb2.insert(&full[head.len()..]);
                    eb2.set_cursor_by_display_column(0, col);
                    let pos2 = eb2.cursor().offset;
                    eb2.insert("Z");

                    assert_eq!(
                        eb1.text(),
                        eb2.text(),
                        "mark={mark:?} head={head:?} count={count} col={col}"
                    );
                    assert_eq!(
                        pos1, pos2,
                        "cursor offset mismatch for mark={mark:?} head={head:?} count={count} col={col}"
                    );

                    // Specifically after a tab (default tab_width=4) at col=4:
                    // Z must land AFTER all zero-width marks, right before 'c'.
                    if head == "\t" && col == 4 {
                        let expected_prefix = format!("\t{}Z", mark.repeat(count));
                        assert!(
                            eb1.text().starts_with(&expected_prefix),
                            "expected Z after zero-width chars at col 4, got {:?}",
                            eb1.text()
                        );
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Upstream #2177, #2178, #2180: Markdown prose/fence styling + held math
// ---------------------------------------------------------------------------

#[cfg(feature = "markdown")]
#[test]
fn t3_markdown_prose_and_unhighlighted_code_fence_colors() -> TestResult {
    let text_fg = Rgba::from_rgb_u8(240, 20, 20);
    let default_fg = Rgba::from_rgb_u8(20, 220, 20);
    let default_bg = Rgba::from_rgb_u8(20, 40, 200);
    let code_bg = Rgba::from_rgb_u8(30, 30, 46);

    let theme = Theme::dark().with_default_style(
        Style::fg(default_fg)
            .with_bg(default_bg)
            .with_attributes(TextAttributes::ITALIC),
    );
    let style = MarkdownStyle::from_theme_and_text(theme, text_fg, code_bg);

    for block_children in [false, true] {
        let mut renderer = CliRenderer::new(30, 12);
        let mut md = MarkdownRenderable::new(
            "md-colors",
            MarkdownOptions {
                content: "hello\n\n> quoted\n\n```\nfence\n```".to_owned(),
                style: style.clone(),
                layout: FlatMarkdownOptions {
                    block_spacing: true,
                    quote_bar: true,
                    ..Default::default()
                },
                renderable: RenderableOptions {
                    width: Some(30),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        md.set_block_children(block_children);
        renderer.root().add(Box::new(md));
        let frame = renderer.render_frame_headless();

        let find_char = |ch: char| {
            for y in 0..frame.height() {
                for x in 0..frame.width() {
                    if let Some(c) = frame.get(x, y)
                        && c.content == CellContent::Char(ch)
                    {
                        return Ok((x, y, *c));
                    }
                }
            }
            Err(format!(
                "character {ch:?} not found (block_children={block_children})"
            ))
        };

        // Prose 'h': text_fg wins over default_fg, while default_bg + ITALIC apply.
        let (_, _, h) = find_char('h')?;
        assert_eq!(
            (h.fg, h.bg, h.attributes),
            (text_fg, default_bg, TextAttributes::ITALIC),
            "prose must use text_fg over default scope bg/attrs (block_children={block_children})"
        );

        // Quoted prose 'q': inherits text_fg + default_bg + ITALIC.
        let (_, _, q) = find_char('q')?;
        assert_eq!(
            (q.fg, q.bg, q.attributes),
            (text_fg, default_bg, TextAttributes::ITALIC),
            "blockquote prose must use text_fg over default scope bg/attrs (block_children={block_children})"
        );

        // Unhighlighted code fence 'f': takes widget text_fg + code_bg, NOT default_fg/ITALIC!
        let (_, _, f_cell) = find_char('f')?;
        assert_eq!(
            (f_cell.fg, f_cell.bg, f_cell.attributes),
            (text_fg, code_bg, TextAttributes::empty()),
            "unhighlighted fence must use text_fg without default scope fg/attrs (block_children={block_children})"
        );
    }

    // Wrapped unhighlighted CodeRenderable also strips default scope fg/attrs.
    let mut wrapped_code = CodeRenderable::new(
        "wrapped-plain",
        CodeOptions {
            content: "plain_wrapped_text".to_owned(),
            filetype: None,
            theme: style.code_theme,
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(8),
                height: Some(4),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    wrapped_code.set_wrap_mode(WrapMode::Char);
    wrapped_code.set_fg(text_fg);
    wrapped_code.set_bg(code_bg);
    let mut wrapped_buf = OptimizedBuffer::new(8, 4);
    wrapped_code.render(&mut wrapped_buf, 0.0);
    let p_cell = wrapped_buf.get(0, 0).ok_or("wrapped 'p'")?;
    assert_eq!(p_cell.content, CellContent::Char('p'));
    assert_eq!(
        (p_cell.fg, p_cell.bg, p_cell.attributes),
        (text_fg, code_bg, TextAttributes::empty()),
        "wrapped unhighlighted CodeRenderable must not inherit default scope fg/attrs"
    );
    Ok(())
}

#[cfg(feature = "markdown")]
#[test]
fn t3_held_inline_math_opener_stays_plain_when_streamed() -> TestResult {
    const BODY_FG: Rgba = Rgba::from_rgb_u8(230, 230, 230);
    const MATH_FG: Rgba = Rgba::from_rgb_u8(255, 140, 66);
    let style = MarkdownStyle {
        body: Style::fg(BODY_FG),
        code: Style::fg(MATH_FG),
        ..MarkdownStyle::default()
    };
    let layout = FlatMarkdownOptions {
        math: true,
        block_spacing: true,
        ..Default::default()
    };

    // Stream "$", "|", "$", "[" one byte at a time.
    let mut streamed = MarkdownRenderable::new(
        "streamed",
        MarkdownOptions {
            content: String::new(),
            style: style.clone(),
            streaming: true,
            layout,
            renderable: RenderableOptions {
                width: Some(30),
                ..Default::default()
            },
            ..Default::default()
        },
    );

    // At "$" and "$|", the unclosed opener must draw as plain body text, never math color.
    for prefix in ["$", "|"] {
        streamed.append_content(prefix);
        let mut buf = OptimizedBuffer::new(30, 4);
        streamed.render(&mut buf, 0.0);
        let dollar = (0..30)
            .filter_map(|x| buf.get(x, 0))
            .find(|c| c.content == CellContent::Char('$'))
            .ok_or("rendered '$'")?;
        assert_eq!(dollar.content, CellContent::Char('$'));
        assert_eq!(
            dollar.fg, BODY_FG,
            "held opener before table pipe must stay plain body color"
        );
        assert_ne!(dollar.fg, MATH_FG);
    }

    // Complete "$|$[" and verify streamed output equals a fresh render cell-for-cell.
    streamed.append_content("$[");
    let mut streamed_buf = OptimizedBuffer::new(30, 4);
    streamed.render(&mut streamed_buf, 0.0);

    let fresh = MarkdownRenderable::new(
        "fresh",
        MarkdownOptions {
            content: "$|$[".to_owned(),
            style,
            streaming: false,
            layout,
            renderable: RenderableOptions {
                width: Some(30),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    let mut fresh_buf = OptimizedBuffer::new(30, 4);
    fresh.render(&mut fresh_buf, 0.0);
    assert_eq!(streamed_buf.cells(), fresh_buf.cells());
    Ok(())
}

// ---------------------------------------------------------------------------
// 4. GH #33 (#1838, #1851): Half-clipped wide glyphs + sync output Auto/On/Off
// ---------------------------------------------------------------------------

#[test]
fn t4_half_clipped_wide_glyphs_draw_as_styled_blanks_keeping_columns() -> TestResult {
    let fg = Rgba::from_rgb_u8(200, 100, 50);
    let bg = Rgba::from_rgb_u8(15, 25, 45);
    let attrs = TextAttributes::UNDERLINE;
    let style = Style::fg(fg).with_bg(bg).with_attributes(attrs);

    // (a) TextBufferView clipped by scissor on left AND right edges of wide CJK glyphs.
    // "漢A界" occupies columns: [0,1]='漢', [2]='A', [3,4]='界'.
    // Scissor x=1..4 cuts '漢' on the left (col 1 visible) and '界' on the right (col 3 visible).
    let mut tb = TextBuffer::with_text("漢A界");
    tb.set_default_style(style);
    let view = TextBufferView::new(&tb).viewport(0, 0, 10, 1);
    let mut buf = OptimizedBuffer::new(10, 1);
    buf.push_scissor(ClipRect::new(1, 0, 3, 1));
    view.render_to(&mut buf, 0, 0);
    buf.pop_scissor();

    // Col 1: right half of '漢' -> styled blank, NOT continuation, NOT '漢'.
    let c1 = buf.get(1, 0).ok_or("col 1")?;
    assert_eq!(cell_char(&buf, 1, 0), ' ');
    assert_eq!((c1.fg, c1.bg, c1.attributes), (fg, bg, attrs));
    // Col 2: 'A' stays at exact column 2 (no shift!).
    assert_eq!(cell_char(&buf, 2, 0), 'A');
    // Col 3: left half of '界' -> styled blank, NOT torn wide head!
    let c3 = buf.get(3, 0).ok_or("col 3")?;
    assert_eq!(cell_char(&buf, 3, 0), ' ');
    assert_eq!((c3.fg, c3.bg, c3.attributes), (fg, bg, attrs));

    // (b) Sideways-scrolled unwrapped TextBufferView (`scroll_x = 1` cuts '漢' in half).
    let scrolled_view = TextBufferView::new(&tb)
        .viewport(0, 0, 4, 1)
        .wrap_mode(WrapMode::None)
        .scroll(1, 0);
    let mut buf_scroll = OptimizedBuffer::new(4, 1);
    scrolled_view.render_to(&mut buf_scroll, 0, 0);
    let s0 = buf_scroll.get(0, 0).ok_or("s0")?;
    assert_eq!(cell_char(&buf_scroll, 0, 0), ' ');
    assert_eq!((s0.fg, s0.bg, s0.attributes), (fg, bg, attrs));
    assert_eq!(cell_char(&buf_scroll, 1, 0), 'A');
    assert_eq!(cell_char(&buf_scroll, 2, 0), '界');

    // (c) ScrollBoxRenderable scrolled left by 1 column (cuts '漢' in half on left).
    let mut sb = ScrollBoxRenderable::new(
        "sb-wide",
        RenderableOptions {
            width: Some(3),
            height: Some(1),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 6,
            content_height: 1,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    let mut text_node = TextRenderable::new(
        "t",
        "漢A界",
        RenderableOptions {
            fg: Some(fg),
            bg: Some(bg),
            ..Default::default()
        },
    );
    text_node.set_attributes(attrs);
    sb.add(Box::new(text_node));
    sb.set_scroll_left(1);
    let mut sb_buf = OptimizedBuffer::new(3, 1);
    sb.render_recursive(&mut sb_buf, 0.0);
    let b0 = sb_buf.get(0, 0).ok_or("b0")?;
    assert_eq!(cell_char(&sb_buf, 0, 0), ' ');
    assert_eq!((b0.fg, b0.bg, b0.attributes), (fg, bg, attrs));
    assert_eq!(cell_char(&sb_buf, 1, 0), 'A');
    let b2 = sb_buf.get(2, 0).ok_or("b2")?;
    assert_eq!(cell_char(&sb_buf, 2, 0), ' ');
    assert_eq!((b2.fg, b2.bg, b2.attributes), (fg, bg, attrs));

    // Negative control: unclipped wide glyph renders intact with continuation cell.
    let mut full_buf = OptimizedBuffer::new(10, 1);
    view.render_to(&mut full_buf, 0, 0);
    assert_eq!(cell_char(&full_buf, 0, 0), '漢');
    let cont = full_buf.get(1, 0).ok_or("cont")?;
    assert!(cont.is_continuation());
    assert_eq!(cell_char(&full_buf, 2, 0), 'A');
    Ok(())
}
