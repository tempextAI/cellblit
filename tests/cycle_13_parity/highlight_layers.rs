use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::highlight::{HighlightedBuffer, SyntaxStyleRegistry, Theme, TokenKind};
use cellblit::retained::{
    CodeOptions, CodeRenderable, Renderable, RenderableOptions, SimpleHighlight,
    highlights_to_text_chunks,
};
use cellblit::style::{Style, TextAttributes};
use cellblit::text::{CaptureHighlightRun, HighlightLayerId, TextBuffer, TextBufferView};

use crate::{CYAN, CountingTokenizer, MAGENTA, YELLOW};

// ---------------------------------------------------------------------------
// 1. GH #79 (#2025): Zero re-tokenization on theme switch via lazy capture layers
// ---------------------------------------------------------------------------

#[test]
fn t1_theme_switch_updates_styles_with_zero_retokenization() {
    let tokenize_calls = Arc::new(AtomicUsize::new(0));
    let mut hb = HighlightedBuffer::new(TextBuffer::with_text("fn main() {\n    \"hello\"\n}"));
    hb.set_tokenizer(Some(Arc::new(CountingTokenizer::new(Arc::clone(
        &tokenize_calls,
    )))));

    let mut dark_theme = Theme::new("test-dark");
    dark_theme.set_style(TokenKind::Keyword, Style::fg(Rgba::RED).with_bold());
    dark_theme.set_style(TokenKind::Function, Style::fg(CYAN));
    dark_theme.set_style(TokenKind::String, Style::fg(Rgba::GREEN));
    hb.set_theme(dark_theme);
    hb.update_highlighting();

    assert_eq!(
        tokenize_calls.load(Ordering::SeqCst),
        3,
        "initial highlighting must tokenize each of the 3 lines once"
    );

    let kw_dark = hb.buffer().style_at(0);
    assert_eq!(kw_dark.fg, Some(Rgba::RED));
    assert!(kw_dark.attributes.contains(TextAttributes::BOLD));
    assert_eq!(hb.buffer().style_at(3).fg, Some(CYAN));

    // Switch theme: styles MUST update immediately AND tokenize_line count MUST NOT grow.
    let mut light_theme = Theme::new("test-light");
    light_theme.set_style(TokenKind::Keyword, Style::fg(Rgba::BLUE));
    light_theme.set_style(TokenKind::Function, Style::fg(MAGENTA));
    light_theme.set_style(TokenKind::String, Style::fg(YELLOW));
    hb.set_theme(light_theme);

    // Immediate lazy resolution even before calling update_highlighting()!
    let kw_light_immediate = hb.buffer().style_at(0);
    assert_eq!(
        kw_light_immediate.fg,
        Some(Rgba::BLUE),
        "swapping theme must resolve capture colors lazily right away"
    );
    assert!(!kw_light_immediate.attributes.contains(TextAttributes::BOLD));
    assert_eq!(hb.buffer().style_at(3).fg, Some(MAGENTA));

    // Calling update_highlighting() after a theme swap must NOT re-tokenize.
    hb.update_highlighting();
    assert_eq!(
        tokenize_calls.load(Ordering::SeqCst),
        3,
        "theme switch must perform zero re-tokenization"
    );
    assert_eq!(hb.buffer().style_at(0).fg, Some(Rgba::BLUE));

    // Negative control: editing a line DOES re-tokenize.
    hb.buffer_mut().rope_mut().insert(0, "// ");
    hb.mark_dirty(0, 1);
    hb.update_highlighting();
    assert!(
        tokenize_calls.load(Ordering::SeqCst) > 3,
        "negative control: editing text must trigger re-tokenization"
    );
}

// ---------------------------------------------------------------------------
// 2. GH #79 (#2026, #2030): Priority-0 app highlights paint beneath syntax colors
// ---------------------------------------------------------------------------

#[test]
fn t2_priority_zero_app_highlights_paint_underneath_syntax_and_preserve_unset_fields() {
    let mut buf = TextBuffer::with_text("fn alpha() {}");
    buf.set_default_style(Style::fg(Rgba::WHITE));

    let mut reg_a = SyntaxStyleRegistry::new();
    reg_a.register("keyword", Style::fg(Rgba::BLUE).with_bold());
    reg_a.register("keyword.control", Style::fg(CYAN));
    buf.set_syntax_styles(Arc::new(reg_a));

    // Syntax capture layer at default syntax priority (1).
    buf.set_highlight_layer(
        HighlightLayerId::SYNTAX,
        1,
        vec![
            CaptureHighlightRun::new(0, 2, "keyword"),
            // Unmapped capture name ("unknown.scope") must fall through cleanly!
            CaptureHighlightRun::new(3, 8, "unknown.scope"),
        ],
    );

    // Priority-0 app highlight covers "fn alpha" with yellow background and gray foreground.
    buf.add_highlight(
        0..8,
        Style::fg(Rgba::from_rgb_u8(120, 120, 120)).with_bg(YELLOW),
        0,
    );

    // On "fn" (0..2): syntax fg (BLUE) + BOLD overrides priority-0 fg, while priority-0 bg (YELLOW)
    // shines through because syntax did not set bg!
    let fn_style = buf.style_at(0);
    assert_eq!(
        fn_style.fg,
        Some(Rgba::BLUE),
        "syntax fg must paint over priority-0 app highlight fg"
    );
    assert_eq!(
        fn_style.bg,
        Some(YELLOW),
        "priority-0 app highlight bg must show through when syntax capture sets no bg"
    );
    assert!(fn_style.attributes.contains(TextAttributes::BOLD));

    // On "alpha" (3..8): syntax capture is absent from registry -> priority-0 app highlight shows through!
    let alpha_style = buf.style_at(4);
    assert_eq!(alpha_style.fg, Some(Rgba::from_rgb_u8(120, 120, 120)));
    assert_eq!(alpha_style.bg, Some(YELLOW));

    // Swap SyntaxStyleRegistry without touching highlight layers -> colors update lazily!
    let mut reg_b = SyntaxStyleRegistry::new();
    reg_b.register("keyword", Style::fg(Rgba::GREEN));
    buf.set_syntax_styles(Arc::new(reg_b));
    let fn_swapped = buf.style_at(0);
    assert_eq!(fn_swapped.fg, Some(Rgba::GREEN));
    assert_eq!(fn_swapped.bg, Some(YELLOW));
    assert!(!fn_swapped.attributes.contains(TextAttributes::BOLD));

    // Negative control: a priority-2 app overlay DOES override syntax fg!
    buf.add_highlight(0..2, Style::fg(Rgba::BLACK).with_bg(MAGENTA), 2);
    let overlay_style = buf.style_at(0);
    assert_eq!(overlay_style.fg, Some(Rgba::BLACK));
    assert_eq!(overlay_style.bg, Some(MAGENTA));
}

// ---------------------------------------------------------------------------
// 3. GH #79 (#2030, #2036): Grapheme cluster spanning two captures never shifts columns
// ---------------------------------------------------------------------------

#[test]
fn t3_grapheme_cluster_spanning_two_captures_never_shifts_later_columns() {
    // Case A: TextBuffer + TextBufferView with combining mark ("e\u{0301}X") and ZWJ emoji ("👨‍👩‍👧‍👦X").
    let combining_text = "e\u{0301}X";
    let zwj_text = "👨\u{200d}👩X";
    let text = format!("{combining_text}\n{zwj_text}");

    let mut buf = TextBuffer::with_text(&text);
    let mut reg = SyntaxStyleRegistry::new();
    reg.register("keyword", Style::fg(Rgba::RED));
    reg.register("string", Style::fg(Rgba::GREEN));
    buf.set_syntax_styles(Arc::new(reg));

    let line2_start = combining_text.len() + 1;
    // Split RIGHT in the middle of both grapheme clusters:
    // - 'e' (0..1) = keyword, '\u{0301}X' (1..4) = string
    // - '👨' (line2_start..line2_start+4) = keyword, '\u{200d}👩X' = string
    buf.set_highlight_layer(
        HighlightLayerId::SYNTAX,
        1,
        vec![
            CaptureHighlightRun::new(0, 1, "keyword"),
            CaptureHighlightRun::new(1, 4, "string"),
            CaptureHighlightRun::new(line2_start, line2_start + 4, "keyword"),
            CaptureHighlightRun::new(line2_start + 4, text.len(), "string"),
        ],
    );

    let view = TextBufferView::new(&buf).viewport(0, 0, 10, 2);
    let mut out = OptimizedBuffer::new(10, 2);
    view.render_to(&mut out, 0, 0);

    // Row 0: "e\u{0301}" at col 0 (RED), 'X' at col 1 (GREEN) — ZERO column shift!
    let c0 = out.get(0, 0).expect("row0 col0");
    assert_eq!(c0.fg, Rgba::RED);
    assert_eq!(out.cell_text(0, 0, None).as_deref(), Some("e\u{0301}"));
    let c1 = out.get(1, 0).expect("row0 col1");
    assert_eq!(c1.content, CellContent::Char('X'));
    assert_eq!(c1.fg, Rgba::GREEN);

    // Row 1: "👨\u{200d}👩" at cols 0..2 (RED), 'X' at col 2 (GREEN) — ZERO column shift!
    let z0 = out.get(0, 1).expect("row1 col0");
    assert_eq!(z0.fg, Rgba::RED);
    assert_eq!(out.cell_text(0, 1, None).as_deref(), Some("👨\u{200d}👩"));
    let z2 = out.get(2, 1).expect("row1 col2");
    assert_eq!(
        z2.content,
        CellContent::Char('X'),
        "ZWJ grapheme split across two captures must NOT shift 'X' past column 2"
    );
    assert_eq!(z2.fg, Rgba::GREEN);

    // Case B: highlights_to_text_chunks + CodeRenderable with highlights splitting a ZWJ emoji
    // and combining mark must keep each grapheme cluster intact and unshifted!
    let mut theme = Theme::new("chunk-test");
    theme.set_style(TokenKind::Keyword, Style::fg(Rgba::RED));
    theme.set_style(TokenKind::String, Style::fg(Rgba::GREEN));

    let chunks = highlights_to_text_chunks(
        zwj_text,
        &[
            SimpleHighlight::new(0, 4, "keyword"),
            SimpleHighlight::new(4, zwj_text.len(), "string"),
        ],
        &theme,
        None,
        None,
    );
    assert_eq!(
        chunks.len(),
        2,
        "ZWJ cluster split by highlights must coalesce into 2 intact chunks, got {chunks:?}"
    );
    assert_eq!(chunks[0].text, "👨\u{200d}👩");
    assert_eq!(chunks[0].fg, Some(Rgba::RED));
    assert_eq!(chunks[1].text, "X");
    assert_eq!(chunks[1].fg, Some(Rgba::GREEN));

    // Render through CodeRenderable with on_highlight splitting the grapheme.
    let mut code = CodeRenderable::new(
        "code-grapheme",
        CodeOptions {
            content: zwj_text.to_owned(),
            filetype: Some("rust".to_owned()),
            theme,
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(1),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    code.set_on_highlight(Some(Box::new(|_, _| {
        Some(vec![
            SimpleHighlight::new(0, 4, "keyword"),
            SimpleHighlight::new(4, 12, "string"),
        ])
    })));
    code.set_on_chunks(Some(Box::new(|_, _| None)));
    let mut code_buf = OptimizedBuffer::new(10, 1);
    code.render(&mut code_buf, 0.0);
    assert_eq!(
        code_buf.get(2, 0).expect("code col2").content,
        CellContent::Char('X'),
        "CodeRenderable chunk path must render 'X' at column 2 with zero shift"
    );
}

// ---------------------------------------------------------------------------
// 4. GH #79 (#2091): Bounded / reclaimable capture group table across >3,000 swaps
// ---------------------------------------------------------------------------

#[test]
fn t4_capture_group_table_reclaims_slots_past_3000_replacements() {
    let mut buf = TextBuffer::with_text("let value = 42;");
    for iter in 0..3_500_usize {
        let cap_name = format!("theme_{iter}.keyword");
        let mut reg = SyntaxStyleRegistry::new();
        let color = Rgba::from_rgb_u8((iter % 250) as u8 + 1, 100, 200);
        reg.register(cap_name.clone(), Style::fg(color));
        buf.set_syntax_styles(Arc::new(reg));
        buf.set_highlight_layer(
            HighlightLayerId::SYNTAX,
            1,
            vec![CaptureHighlightRun::new(0, 3, cap_name)],
        );
        assert_eq!(buf.style_at(0).fg, Some(color));
    }

    assert_eq!(
        buf.capture_group_table_len(),
        1,
        "only the 1 currently live capture name should be active"
    );
    assert!(
        buf.capture_group_table_capacity() <= 8,
        "dropped capture slots must be reclaimed instead of leaking across 3,500 swaps (cap={})",
        buf.capture_group_table_capacity()
    );

    // Clearing the layer drops live count to 0 and reverts style to default.
    assert!(buf.clear_highlight_layer(HighlightLayerId::SYNTAX));
    assert_eq!(buf.capture_group_table_len(), 0);
    assert_eq!(buf.style_at(0), Style::NONE);
}
