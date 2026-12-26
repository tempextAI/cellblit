//! Cycle 23 Parity+ end-to-end verification tests.
//!
//! Covers:
//! - P23-1: Keep painted editor cursor inside a full wrapped row (`anomalyco/opentui` PR #2306).
//! - P23-2: Embedded `TerminalRenderable` host palette defaults (`anomalyco/opentui` PR #2281).
//! - P23-3: Embedded `TerminalRenderable` scrollback-anchored selection & drag edge autoscroll
//!   (`anomalyco/opentui` PR #2304).
//! - P23-4: Zero-dependency O(n) `UniversalTokenizer` lexical fallback (`anomalyco/rune` #6041).
//! - P23-5: Secure/masked `InputRenderable` + zero-leak `GpuFrameExport` (`anomalyco/rune` #6044).

use std::error::Error;
use std::time::Instant;

use cellblit::highlight::{
    HighlightedBuffer, LineState, TokenKind, Tokenizer, TokenizerRegistry, UniversalTokenizer,
    is_plain_fence_tag,
};
use cellblit::renderer::GpuExportOptions;
use cellblit::retained::{
    CodeOptions, CodeRenderable, ImePreedit, InputOptions, InputRenderable, Renderable,
    RenderableOptions, TextareaOptions, TextareaRenderable, create_headless_renderer,
};
use cellblit::style::Style;
use cellblit::text::{TextBuffer, WrapMode};
use cellblit::{CellContent, OptimizedBuffer, Rgba};

type TestResult = Result<(), Box<dyn Error>>;

/// Extract plain characters from row `y` across columns `x0..x1`.
fn row_text(buf: &OptimizedBuffer, y: u32, x0: u32, x1: u32) -> String {
    let mut out = String::new();
    for x in x0..x1 {
        if let Some(cell) = buf.get(x, y) {
            match cell.content {
                CellContent::Char(ch) => out.push(ch),
                CellContent::Empty => out.push(' '),
                CellContent::Grapheme(_) | CellContent::Continuation => {}
            }
        }
    }
    out
}

/// P23-1 (`anomalyco/opentui` PR #2306):
/// Typing an exact full wrapped row must keep the painted cursor inside the
/// editor viewport instead of spilling onto an adjacent right border cell.
#[test]
fn p23_1_wrapped_editor_cursor_clamps_inside_full_row() -> TestResult {
    let cursor_bg = Rgba::from_rgb_u8(0x22, 0xcc, 0x88);
    let border_fg = Rgba::from_rgb_u8(0xaa, 0xaa, 0xaa);
    let border_bg = Rgba::from_rgb_u8(0x10, 0x10, 0x18);

    let mut textarea = TextareaRenderable::new(
        "wrapped-editor",
        RenderableOptions {
            left: 1,
            top: 1,
            width: Some(10),
            height: Some(3),
            ..Default::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: "0123456789".to_owned(),
                cursor_color: Some(cursor_bg),
                ..Default::default()
            },
            wrap_mode: WrapMode::Char,
            ..Default::default()
        },
    );
    textarea.focus();
    textarea.set_cursor_offset(10);

    let mut frame = OptimizedBuffer::new(14, 5);
    frame.clear(border_bg);
    // Paint a right border sentinel at column 11 (`left + width = 1 + 10 = 11`).
    frame.draw_text(11, 1, "|", Style::fg(border_fg).with_bg(border_bg));

    textarea.render(&mut frame, 0.0);

    let border_cell = frame.get(11, 1).ok_or("missing right border cell")?;
    assert_eq!(
        border_cell.bg, border_bg,
        "full wrapped row must not paint the cursor over the right border at column 11"
    );
    let clamped_cell = frame.get(10, 1).ok_or("missing last cell of wrapped row")?;
    assert_eq!(
        clamped_cell.bg, cursor_bg,
        "cursor at the end of a full 10-column wrapped row must clamp onto column 9 (buffer x=10)"
    );

    // Typing one more character wraps onto row 1 col 0 and moves the caret to row 1 col 1.
    textarea.insert("a");
    let mut frame2 = OptimizedBuffer::new(14, 5);
    frame2.clear(border_bg);
    frame2.draw_text(11, 1, "|", Style::fg(border_fg).with_bg(border_bg));
    textarea.render(&mut frame2, 0.0);

    let next_row_caret = frame2
        .get(2, 2)
        .ok_or("missing wrapped continuation caret")?;
    assert_eq!(
        next_row_caret.bg, cursor_bg,
        "after wrapping onto row 1, cursor must advance to row 1 col 1 (buffer x=2, y=2)"
    );
    assert_ne!(
        frame2.get(10, 1).ok_or("missing row 0 col 9")?.bg,
        cursor_bg,
        "row 0 col 9 must no longer hold the cursor after wrapping to row 1"
    );

    // Negative control: unwrapped mode scrolls horizontally and never paints outside width.
    let mut unwrapped = TextareaRenderable::new(
        "unwrapped-editor",
        RenderableOptions {
            left: 1,
            top: 1,
            width: Some(10),
            height: Some(2),
            ..Default::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: "0123456789abcdef".to_owned(),
                cursor_color: Some(cursor_bg),
                ..Default::default()
            },
            wrap_mode: WrapMode::None,
            ..Default::default()
        },
    );
    unwrapped.focus();
    unwrapped.set_cursor_offset(16);
    let mut frame3 = OptimizedBuffer::new(14, 4);
    frame3.clear(border_bg);
    frame3.draw_text(11, 1, "|", Style::fg(border_fg).with_bg(border_bg));
    unwrapped.render(&mut frame3, 0.0);
    assert_eq!(
        frame3
            .get(11, 1)
            .ok_or("missing unwrapped border sentinel")?
            .bg,
        border_bg,
        "negative control: unwrapped mode must also keep the caret inside the viewport"
    );

    // Direct EditorView::render_to without an outer scissor must also clamp inside width
    // rather than painting over the adjacent border cell at x = 11.
    let mut direct_view = cellblit::text::EditorView::new(
        cellblit::text::EditBuffer::with_text("0123456789"),
    );
    direct_view.set_wrap_mode(WrapMode::Char);
    direct_view.set_cursor_style(Style::bg(cursor_bg));
    direct_view.edit_buffer_mut().set_cursor_by_offset(10);
    let mut direct_frame = OptimizedBuffer::new(14, 4);
    direct_frame.clear(border_bg);
    direct_frame.draw_text(11, 1, "|", Style::fg(border_fg).with_bg(border_bg));
    direct_view.render_to(&mut direct_frame, 1, 1, 10, 2);
    assert_eq!(
        direct_frame
            .get(11, 1)
            .ok_or("missing direct border cell")?
            .bg,
        border_bg,
        "direct EditorView::render_to must not spill cursor style onto column 11"
    );
    assert_eq!(
        direct_frame
            .get(10, 1)
            .ok_or("missing direct clamped caret cell")?
            .bg,
        cursor_bg,
        "direct EditorView::render_to must clamp cursor onto last column of full wrapped row"
    );

    Ok(())
}

/// P23-2 (`anomalyco/opentui` PR #2281):
/// Embedded `TerminalRenderable` adopts configured host default colours for
/// rendering, OSC 4/10/11/12 queries, and OSC 104/110/111/112/DECSTR/RIS
/// resets while preserving active child overrides.
#[cfg(feature = "terminal-embed")]
#[test]
fn p23_2_embedded_terminal_host_palette_defaults() -> TestResult {
    use std::cell::RefCell;
    use std::rc::Rc;

    use cellblit::retained::{TerminalDataSource, TerminalOptions, TerminalRenderable};
    use cellblit::terminal::TerminalColors;

    let replies = Rc::new(RefCell::new(Vec::<u8>::new()));
    let sink = Rc::clone(&replies);
    let mut terminal = TerminalRenderable::new(
        "host-palette-term",
        TerminalOptions {
            cols: Some(20),
            rows: Some(4),
            on_data: Some(Box::new(move |data, source| {
                if source == TerminalDataSource::Response
                    && let Ok(mut buf) = sink.try_borrow_mut()
                {
                    buf.extend_from_slice(data);
                }
            })),
            ..TerminalOptions::default()
        },
    )?;

    let take_replies = |buf: &Rc<RefCell<Vec<u8>>>| -> Result<String, Box<dyn Error>> {
        let bytes = std::mem::take(
            &mut *buf
                .try_borrow_mut()
                .map_err(|_| "replies buffer already borrowed")?,
        );
        Ok(String::from_utf8(bytes)?)
    };

    let host_fg = Rgba::from_rgb_u8(0xd8, 0xde, 0xe9);
    let host_bg = Rgba::from_rgb_u8(0x2e, 0x34, 0x40);
    let host_cursor = Rgba::from_rgb_u8(0x88, 0xc0, 0xd0);
    let host_red = Rgba::from_rgb_u8(0xbf, 0x61, 0x6a);
    let host_green = Rgba::from_rgb_u8(0xa3, 0xbe, 0x8c);

    let mut host = TerminalColors::with_palette_size(16);
    host.default_foreground = Some(host_fg);
    host.default_background = Some(host_bg);
    host.cursor_color = Some(host_cursor);
    host.palette[1] = Some(host_red);
    host.palette[2] = Some(host_green);

    // Child sets an explicit OSC 4 override on index 2 before host defaults arrive.
    let child_idx2 = Rgba::from_rgb_u8(0x11, 0x22, 0x33);
    terminal.write("\x1b]4;2;rgb:11/22/33\x1b\\");

    terminal.set_default_colors(&host);

    // Host defaults apply to unset slots, while the child's active OSC 4 override survives.
    assert_eq!(terminal.default_foreground_color(), host_fg);
    assert_eq!(terminal.default_background_color(), host_bg);
    assert_eq!(terminal.cursor_color(), Some(host_cursor));
    assert_eq!(terminal.palette_color(1), host_red);
    assert_eq!(
        terminal.palette_color(2),
        child_idx2,
        "set_default_colors must preserve an active child OSC 4 override"
    );

    // Default and indexed cells render with the host defaults.
    terminal.write("D\x1b[31mR");
    let mut frame = OptimizedBuffer::new(20, 4);
    terminal.render(&mut frame, 0.0);
    let default_cell = frame.get(0, 0).ok_or("missing default cell")?;
    let indexed_cell = frame.get(1, 0).ok_or("missing indexed cell")?;
    assert_eq!(default_cell.fg, host_fg);
    assert_eq!(default_cell.bg, host_bg);
    assert_eq!(indexed_cell.fg, host_red);

    // OSC 4/10/11/12 queries reply with host defaults (and active child override on index 2).
    terminal.write("\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]12;?\x1b\\\x1b]4;1;?\x1b\\\x1b]4;2;?\x1b\\");
    assert_eq!(
        take_replies(&replies)?,
        "\x1b]10;rgb:d8d8/dede/e9e9\x1b\\\
         \x1b]11;rgb:2e2e/3434/4040\x1b\\\
         \x1b]12;rgb:8888/c0c0/d0d0\x1b\\\
         \x1b]4;1;rgb:bfbf/6161/6a6a\x1b\\\
         \x1b]4;2;rgb:1111/2222/3333\x1b\\"
    );

    // Child overrides OSC 10/11/12, then OSC 110/111/112 restores host defaults.
    terminal
        .write("\x1b]10;rgb:01/02/03\x1b\\\x1b]11;rgb:04/05/06\x1b\\\x1b]12;rgb:07/08/09\x1b\\");
    assert_eq!(
        terminal.default_foreground_color(),
        Rgba::from_rgb_u8(0x01, 0x02, 0x03)
    );
    terminal.write("\x1b]110\x1b\\\x1b]111\x1b\\\x1b]112\x1b\\");
    assert_eq!(terminal.default_foreground_color(), host_fg);
    assert_eq!(terminal.default_background_color(), host_bg);
    assert_eq!(terminal.cursor_color(), Some(host_cursor));

    // OSC 104, DECSTR, and RIS restore host palette defaults rather than hardcoded xterm-256.
    terminal.write("\x1b]104;2\x1b\\");
    assert_eq!(terminal.palette_color(2), host_green);

    terminal.write("\x1b]4;1;rgb:aa/bb/cc\x1b\\\x1b[!p");
    assert_eq!(terminal.palette_color(1), host_red);

    terminal.write("\x1b]4;1;rgb:aa/bb/cc\x1b\\\x1bc");
    assert_eq!(terminal.palette_color(1), host_red);

    // Negative control: clear_default_colors restores built-in white/black/xterm-256 defaults.
    terminal.clear_default_colors();
    assert_eq!(terminal.default_foreground_color(), Rgba::WHITE);
    assert_eq!(terminal.default_background_color(), Rgba::BLACK);
    assert_eq!(terminal.cursor_color(), None);
    assert_eq!(terminal.palette_color(1), Rgba::from_256_color(1));
    assert_eq!(terminal.palette_color(2), Rgba::from_256_color(2));

    Ok(())
}

/// P23-3 (`anomalyco/opentui` PR #2304):
/// Embedded `TerminalRenderable` supports scrollback-anchored local selection,
/// negative-row programmatic selection, rendered selection highlight,
/// `Renderable` selection trait wiring, and 72 rows/s drag edge autoscroll.
#[cfg(feature = "terminal-embed")]
#[test]
fn p23_3_embedded_terminal_selection_and_scrollback_autoscroll() -> TestResult {
    use cellblit::input::MouseEvent;
    use cellblit::retained::{
        DEFAULT_TERMINAL_AUTO_SCROLL_SPEED, TerminalOptions, TerminalRenderable,
    };
    use cellblit::terminal::{MouseButton, MouseEventKind};

    assert!(
        (DEFAULT_TERMINAL_AUTO_SCROLL_SPEED - 72.0).abs() < f64::EPSILON,
        "default terminal autoscroll speed must match upstream 72 rows/s"
    );

    let mut terminal = TerminalRenderable::new(
        "sel-term",
        TerminalOptions {
            cols: Some(20),
            rows: Some(5),
            max_scrollback: 100,
            ..TerminalOptions::default()
        },
    )?;

    // Feed 25 numbered lines ("LINE-00" .. "LINE-24") into a 5-row terminal
    // so 20 lines sit in scrollback and rows 0..5 show LINE-20..LINE-24.
    for i in 0..25_u32 {
        let suffix = if i < 24 { "\r\n" } else { "" };
        terminal.write(format!("LINE-{i:02}{suffix}"));
    }
    assert!(
        terminal.scroll_state().total >= 25,
        "expected scrollback history of at least 20 rows"
    );

    // 1. Programmatic negative-row selection spans scrollback into live rows.
    let ok = terminal.set_selection(0, -2, 6, 0);
    assert!(
        ok,
        "negative-row selection reaching scrollback must succeed"
    );
    assert!(terminal.has_selection());
    assert_eq!(
        terminal.selected_text().as_deref(),
        Some("LINE-18\nLINE-19\nLINE-20")
    );
    // Renderable trait dispatch agrees.
    let as_renderable: &dyn Renderable = &terminal;
    assert!(as_renderable.has_selection());
    assert_eq!(
        as_renderable.selection_text().as_deref(),
        Some("LINE-18\nLINE-19\nLINE-20")
    );

    // Rendered cells reflect custom selection highlight colour.
    let sel_bg = Rgba::from_rgb_u8(0x33, 0x55, 0x99);
    let sel_fg = Rgba::from_rgb_u8(0xff, 0xff, 0xee);
    terminal.set_selection_colors(Some(sel_bg), Some(sel_fg));
    let mut frame = OptimizedBuffer::new(20, 5);
    terminal.render(&mut frame, 0.0);
    let highlighted = frame.get(0, 0).ok_or("missing selected live cell")?;
    let unselected = frame.get(0, 1).ok_or("missing unselected live cell")?;
    assert_eq!(highlighted.bg, sel_bg);
    assert_eq!(highlighted.fg, sel_fg);
    assert_ne!(unselected.bg, sel_bg);

    // 2. End-to-end drag selection via CliRenderer::dispatch_mouse starting on
    // live row 2 ("LINE-22") then autoscrolling upward into scrollback.
    terminal.clear_selection();
    assert!(!terminal.has_selection());
    assert_eq!(terminal.selected_text(), None);

    let mut renderer = create_headless_renderer(20, 5);
    renderer.root().add(Box::new(terminal));
    let _ = renderer.render_frame_headless();

    let _ = renderer.dispatch_mouse(&MouseEvent::press(6, 2, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        0,
        2,
        MouseButton::Left,
        MouseEventKind::Move,
    ));

    let term = renderer
        .root()
        .find_descendant_as_mut::<TerminalRenderable>("sel-term")
        .ok_or("missing sel-term in renderer tree")?;
    assert!(term.has_selection());
    assert_eq!(term.selected_text().as_deref(), Some("LINE-22"));

    // Negative controls: interior pointer and non-positive/non-finite dt must not scroll.
    assert_eq!(term.step_selection_autoscroll(0, 2, 0.1), 0);
    assert_eq!(term.step_selection_autoscroll(0, -1, 0.0), 0);
    assert_eq!(term.step_selection_autoscroll(0, -1, -0.5), 0);
    assert_eq!(term.step_selection_autoscroll(0, -1, f64::NAN), 0);
    assert_eq!(term.scrollback(), 0);

    // Dragging above viewport (y = -1) for 1/12 s at 72 rows/s advances 6 rows into history.
    let moved = term.step_selection_autoscroll(0, -1, 1.0 / 12.0);
    assert_eq!(
        moved, 6,
        "1/12 s at 72 rows/s must scroll 6 rows into history"
    );
    assert_eq!(term.scrollback(), 6);
    // Anchor must stay pinned to LINE-22 while focus extends up to LINE-14!
    let text = term
        .selected_text()
        .ok_or("expected selected text after autoscroll")?;
    assert!(
        text.starts_with("LINE-14\n"),
        "focus must reach top revealed scrollback row LINE-14, got: {text:?}"
    );
    assert!(
        text.ends_with("\nLINE-22"),
        "anchor must remain pinned to original pressed row LINE-22, got: {text:?}"
    );

    // Negative control: clear_selection via Renderable drops the selection cleanly.
    Renderable::clear_selection(term);
    assert!(!term.has_selection());
    assert_eq!(term.selected_text(), None);

    Ok(())
}

/// P23-4 (`anomalyco/rune` #6041 Parity+):
/// Zero-dependency O(n) `UniversalTokenizer` (`auto`) highlights multi-language
/// syntax, excludes plain-text fence tags, handles adversarial 100 KB lines in
/// linear time, and integrates opt-in with `MarkdownRenderer` and `CodeRenderable`.
#[test]
fn p23_4_universal_lexical_syntax_fallback() -> TestResult {
    let universal = UniversalTokenizer::new();
    assert_eq!(universal.name(), "auto");

    // 1. Multi-language snippet (Zig + C preprocessor + SQL + Rust-style nested comment + raw string).
    let sample = "\
#include <stdio.h>
@import(\"std\");
/* outer /* nested */ still comment */
const MAX_LIMIT: usize = 0xFF;
pub fn compute<'a>(items: &['a]) -> MyResult {
    -- SQL comment
    SELECT count(id) FROM users WHERE tag IN ('hello', 'world') AND score >= 3.14e-2;
    let raw = r#\"line1
line2\"#;
    #[derive(Debug)]
    return true;
}";
    let tokens = universal.tokenize(sample);
    let kinds_for = |needle: &str| -> Vec<TokenKind> {
        let Some(pos) = sample.find(needle) else {
            return Vec::new();
        };
        let end = pos + needle.len();
        tokens
            .iter()
            .filter(|t| t.start == pos && t.end == end)
            .map(|t| t.kind)
            .collect()
    };

    assert!(
        kinds_for("#include").contains(&TokenKind::Macro)
            || kinds_for("#include").contains(&TokenKind::Attribute),
        "preprocessor directive must be highlighted"
    );
    assert!(kinds_for("@import").contains(&TokenKind::Attribute));
    assert!(kinds_for("/* outer /* nested */ still comment */").contains(&TokenKind::CommentBlock));
    assert!(kinds_for("MAX_LIMIT").contains(&TokenKind::Constant));
    assert!(kinds_for("0xFF").contains(&TokenKind::Number));
    assert!(kinds_for("pub").contains(&TokenKind::KeywordModifier));
    assert!(kinds_for("fn").contains(&TokenKind::Keyword));
    assert!(kinds_for("compute").contains(&TokenKind::Function));
    assert!(kinds_for("'a").contains(&TokenKind::Lifetime));
    assert!(kinds_for("MyResult").contains(&TokenKind::Type));
    assert!(kinds_for("-- SQL comment").contains(&TokenKind::Comment));
    assert!(kinds_for("SELECT").contains(&TokenKind::KeywordControl));
    assert!(kinds_for("'hello'").contains(&TokenKind::String));
    assert!(kinds_for("'world'").contains(&TokenKind::String));
    assert!(kinds_for("3.14e-2").contains(&TokenKind::Number));
    assert!(kinds_for("#[derive(Debug)]").contains(&TokenKind::Attribute));
    assert!(kinds_for("return").contains(&TokenKind::KeywordControl));
    assert!(kinds_for("true").contains(&TokenKind::Boolean));

    // Multiline raw string carries LineState::InRawString(1) across lines.
    let (_t1, st1) = universal.tokenize_line("let raw = r#\"open", LineState::Normal);
    assert_eq!(st1, LineState::InRawString(1));
    let (t2, st2) = universal.tokenize_line("closed\"#;", st1);
    assert_eq!(st2, LineState::Normal);
    assert!(
        t2.iter()
            .any(|t| t.kind == TokenKind::String && t.start == 0 && t.end == 8),
        "closing raw string span must cover `closed\"#`"
    );

    // 2. Linear-time O(n) adversarial check: 100 KB of pathological unclosed quotes & attributes.
    let pathological_quotes = "'a ".repeat(35_000);
    let pathological_attrs = "#[".repeat(50_000);
    let started = Instant::now();
    let _ = universal.tokenize_line(&pathological_quotes, LineState::Normal);
    let _ = universal.tokenize_line(&pathological_attrs, LineState::Normal);
    assert!(
        started.elapsed().as_millis() < 250,
        "100 KB pathological lines must tokenize in linear time, took {:?}",
        started.elapsed()
    );

    // 3. Plain-fence exclusion + registry routing.
    for plain in [
        "txt",
        "text",
        "plain",
        "plaintext",
        "log",
        "adoc",
        "rst",
        "math",
        "mermaid",
    ] {
        assert!(
            is_plain_fence_tag(plain),
            "plain tag {plain:?} must be excluded from auto highlighting"
        );
    }
    assert!(!is_plain_fence_tag("zig"));
    assert!(!is_plain_fence_tag("sql"));

    let registry = TokenizerRegistry::with_builtins();
    assert_eq!(
        registry.for_fence_info_or_auto("rs").map(Tokenizer::name),
        Some("Rust"),
        "known languages keep their dedicated tokenizer"
    );
    assert_eq!(
        registry
            .for_fence_info_or_auto("console")
            .map(Tokenizer::name),
        Some("ShellSession"),
        "console keeps its dedicated ShellSession tokenizer"
    );
    assert_eq!(
        registry.for_fence_info_or_auto("zig").map(Tokenizer::name),
        Some("auto"),
        "unrecognized code language must fall back to universal `auto`"
    );
    // Negative controls: plain tags, empty info, and legacy `for_fence_info("cobol")` stay None.
    assert!(registry.for_fence_info_or_auto("txt").is_none());
    assert!(registry.for_fence_info_or_auto("plain").is_none());
    assert!(registry.for_fence_info_or_auto("log").is_none());
    assert!(registry.for_fence_info_or_auto("").is_none());
    assert!(registry.for_fence_info("cobol").is_none());

    // HighlightedBuffer::highlight_fence_or_auto wires up `auto` and populates tokens.
    let mut hb = HighlightedBuffer::new(TextBuffer::with_text("pub fn main() -> u32 { 42 }"));
    assert!(hb.highlight_fence_or_auto(&registry, "zig"));
    assert_ne!(hb.tokens_for_line(0), []);

    // CodeRenderable opt-in universal fallback (default false preserves legacy plain unknown).
    let mut code = CodeRenderable::new(
        "zig-code",
        CodeOptions {
            content: "pub fn main() -> u32 { return 42; }".to_owned(),
            filetype: Some("zig".to_owned()),
            renderable: RenderableOptions {
                width: Some(40),
                height: Some(2),
                ..Default::default()
            },
            ..CodeOptions::default()
        },
    );
    assert!(!code.universal_fallback());
    assert!(
        !code.has_tokenizer(),
        "negative control: default CodeRenderable keeps unknown filetypes plain"
    );
    code.set_universal_fallback(true);
    assert!(code.universal_fallback());
    assert!(code.has_tokenizer());
    assert_ne!(
        code.highlights(),
        [],
        "enabling universal fallback must immediately tokenize unrecognized code"
    );

    // MarkdownRenderer opt-in universal fallback.
    #[cfg(feature = "markdown")]
    {
        use cellblit::markdown::{MarkdownRenderer, MarkdownStyle};

        let style = MarkdownStyle::default();
        let md = "```zig\npub fn main() { return 42; }\n```\n";
        let plain_fg = style.code_block.fg;

        // Negative control: default MarkdownRenderer keeps unrecognized fence plain.
        let mut default_buf = OptimizedBuffer::new(60, 4);
        let mut default_md = MarkdownRenderer::new(style.clone());
        assert!(!default_md.universal_code_fallback());
        default_md.render_to(&mut default_buf, 0, 0, md);
        let default_colors: Vec<_> = (2..30)
            .filter_map(|x| default_buf.get(x, 0).map(|c| c.fg))
            .collect();
        assert!(
            default_colors.iter().all(|fg| Some(*fg) == plain_fg),
            "negative control: default MarkdownRenderer must keep ```zig plain"
        );

        // With opt-in universal fallback enabled, ```zig receives token colors.
        let mut auto_buf = OptimizedBuffer::new(60, 4);
        let mut auto_md = MarkdownRenderer::new(style).with_universal_code_fallback(true);
        assert!(auto_md.universal_code_fallback());
        auto_md.render_to(&mut auto_buf, 0, 0, md);
        let has_token_color = (2..30)
            .filter_map(|x| auto_buf.get(x, 0).map(|c| c.fg))
            .any(|fg| Some(fg) != plain_fg);
        assert!(
            has_token_color,
            "with_universal_code_fallback(true) must highlight ```zig tokens"
        );

        // Negative control: ```txt stays plain even when universal fallback is enabled.
        let mut txt_buf = OptimizedBuffer::new(60, 4);
        auto_md.render_to(
            &mut txt_buf,
            0,
            0,
            "```txt\npub fn main() { return 42; }\n```\n",
        );
        let txt_all_plain = (2..30)
            .filter_map(|x| txt_buf.get(x, 0).map(|c| c.fg))
            .all(|fg| Some(fg) == plain_fg);
        assert!(
            txt_all_plain,
            "plain fence ```txt must stay unhighlighted even with universal fallback enabled"
        );
    }

    Ok(())
}

/// P23-5 (`anomalyco/rune` #6044 Parity+ Security):
/// Secure/masked `InputRenderable` masks on-screen cells and IME preedit,
/// blocks selection/copy even while revealed, and strips revealed plaintext
/// from redacted `GpuFrameExport` snapshots.
#[test]
fn p23_5_secure_input_masking_and_zero_leak_export() -> TestResult {
    let secret = "demo-passphrase-9876";
    let mut input = InputRenderable::new_secure(
        "api-key",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(30),
            height: Some(1),
            ..Default::default()
        },
        InputOptions {
            value: secret.to_owned(),
            ..Default::default()
        },
    );
    assert!(input.is_secure());
    assert!(!input.is_revealed());
    assert_eq!(input.mask_char(), InputRenderable::DEFAULT_MASK_CHAR);
    assert_eq!(input.plain_text(), secret);

    let bullets: String =
        std::iter::repeat_n(InputRenderable::DEFAULT_MASK_CHAR, secret.len()).collect();
    assert_eq!(input.display_value(), bullets);
    assert_eq!(input.redacted_display_value(), bullets);

    // 1. Hidden render draws only bullets (zero plaintext bytes in buffer).
    let mut buf = OptimizedBuffer::new(30, 1);
    input.render(&mut buf, 0.0);
    let rendered = row_text(&buf, 0, 0, secret.len() as u32);
    assert_eq!(rendered, bullets);
    assert!(!rendered.contains("demo-"));
    assert!(!rendered.contains("passphrase"));

    // Custom mask char works immediately.
    input.set_mask_char('*');
    let mut star_buf = OptimizedBuffer::new(30, 1);
    input.render(&mut star_buf, 0.0);
    assert_eq!(
        row_text(&star_buf, 0, 0, secret.len() as u32),
        "*".repeat(secret.len())
    );
    input.set_mask_char(InputRenderable::DEFAULT_MASK_CHAR);

    // Active IME preedit is also masked when hidden.
    input.focus();
    input.set_ime_preedit(ImePreedit::new("XYZ"));
    let mut ime_buf = OptimizedBuffer::new(30, 1);
    input.render(&mut ime_buf, 0.0);
    let ime_row = row_text(&ime_buf, 0, 0, 30);
    assert!(
        !ime_row.contains("XYZ") && !ime_row.contains("demo-"),
        "hidden secure input must mask active IME preedit too, got: {ime_row:?}"
    );
    input.cancel_ime_preedit();

    // 2. Selection & copy are ALWAYS blocked when secure — even after set_selection & set_revealed(true).
    input.set_selection(0, 10);
    assert_eq!(input.selected_text(), None);
    assert_eq!(input.selection_text(), None);
    assert!(!input.selectable());
    assert!(!input.should_start_selection(0, 0));

    input.set_revealed(true);
    assert!(input.is_revealed());
    assert_eq!(input.display_value(), secret);
    assert_eq!(
        input.redacted_display_value(),
        bullets,
        "redacted_display_value must stay masked even when revealed"
    );
    assert_eq!(
        input.selected_text(),
        None,
        "revealed secure input must still refuse selected_text copy"
    );
    assert_eq!(
        input.selection_text(),
        None,
        "revealed secure input must still refuse Renderable::selection_text copy"
    );
    assert!(!input.should_start_selection(0, 0));

    // Direct render_redacted paints bullets even while revealed.
    let mut redacted_direct = OptimizedBuffer::new(30, 1);
    input.render_redacted(&mut redacted_direct, 0.0);
    assert_eq!(
        row_text(&redacted_direct, 0, 0, secret.len() as u32),
        bullets
    );

    // 3. CliRenderer::render_frame_export with redact_secure_inputs(true) leaks ZERO plaintext
    // even when the secure input is revealed on screen.
    let mut renderer = create_headless_renderer(40, 4);
    let normal = InputRenderable::new(
        "plain-user",
        RenderableOptions {
            left: 0,
            top: 2,
            width: Some(20),
            height: Some(1),
            ..Default::default()
        },
        InputOptions {
            value: "alice".to_owned(),
            ..Default::default()
        },
    );
    renderer.root().add(Box::new(input));
    renderer.root().add(Box::new(normal));

    // Unredacted live export sees revealed text and normal input text.
    let live_export = renderer.render_frame_export(GpuExportOptions::full())?;
    let live_text: String = live_export
        .text_runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert!(
        live_text.contains(secret),
        "live unredacted export reflects on-screen revealed state, got: {live_text:?}"
    );
    assert!(live_text.contains("alice"));

    // Redacted export strips ALL plaintext from the revealed secure input while keeping normal text!
    let redacted_export =
        renderer.render_frame_export(GpuExportOptions::full().with_redact_secure_inputs(true))?;
    let redacted_text: String = redacted_export
        .text_runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert!(
        !redacted_text.contains("demo-")
            && !redacted_text.contains("passphrase")
            && !redacted_text.contains("9876"),
        "redacted GpuFrameExport must never leak revealed secret bytes, got: {redacted_text:?}"
    );
    assert!(
        redacted_text.contains(&bullets),
        "redacted GpuFrameExport must render masked bullets for secure input, got: {redacted_text:?}"
    );
    // Negative control: ordinary non-secure input still exports plaintext and supports selection.
    assert!(
        redacted_text.contains("alice"),
        "negative control: non-secure input must keep plaintext in redacted export"
    );
    let plain_node = renderer
        .root()
        .find_descendant_as_mut::<InputRenderable>("plain-user")
        .ok_or("missing plain-user input")?;
    plain_node.set_selection(0, 5);
    assert_eq!(plain_node.selected_text().as_deref(), Some("alice"));

    // 4. Buffered parent + clean-frame reuse must never leak a cached revealed secret.
    let mut buffered_renderer = create_headless_renderer(40, 4);
    buffered_renderer.set_reuse_clean_frames(true);
    let mut container = cellblit::retained::BoxRenderable::new(
        "buffered-box",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(32),
            height: Some(2),
            ..Default::default()
        },
        cellblit::retained::BoxWidgetOptions::default(),
    );
    container.set_buffered(true);
    let mut revealed_child = InputRenderable::new_secure(
        "buffered-secret",
        RenderableOptions {
            left: 1,
            top: 0,
            width: Some(25),
            height: Some(1),
            ..Default::default()
        },
        InputOptions {
            value: secret.to_owned(),
            ..Default::default()
        },
    );
    revealed_child.set_revealed(true);
    container.add(Box::new(revealed_child));
    buffered_renderer.root().add(Box::new(container));

    // Warm the buffered offscreen cache and clean-frame snapshot with revealed live render.
    let warm_live = buffered_renderer.render_frame_export(GpuExportOptions::full())?;
    let warm_text: String = warm_live
        .text_runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert!(warm_text.contains(secret));

    // Clean-frame redacted export must bypass both caches and emit only bullets.
    let buffered_redacted = buffered_renderer
        .render_frame_export(GpuExportOptions::full().with_redact_secure_inputs(true))?;
    let buffered_redacted_text: String = buffered_redacted
        .text_runs
        .iter()
        .map(|run| run.text.as_str())
        .collect();
    assert!(
        !buffered_redacted_text.contains("demo-") && !buffered_redacted_text.contains("passphrase"),
        "buffered + clean-frame redacted export must never leak cached secret, got: {buffered_redacted_text:?}"
    );
    assert!(buffered_redacted_text.contains(&bullets));

    Ok(())
}
