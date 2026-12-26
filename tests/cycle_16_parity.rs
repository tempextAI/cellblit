//! Cycle 16 upstream parity tests for `anomalyco/opentui` `4cd002ef..a35cae34` (2026-11-26):
//! - PR `#2207` (`c0a8fb7b`) & PR `#2214` (`a35cae34`): Kitty CSI u keys (and pending CPR /
//!   pixel-size replies) cut by a timeout before their first `;` stay waiting and complete,
//!   while cut bracketed-paste starts keep their held-prefix behavior.
//! - PR `#2208` (`22e9f7c3`): custom code-block renderers are shown once (never duplicated)
//!   across list and markdown style/option refreshes.
//! - PR `#2210` (`c66d65fd`): Markdown blockquotes draw empty quotes at least one row tall
//!   with their quote bar, draw quoted fenced code and tables in text color rather than quote
//!   color, and draw list markers with list style attributes alone (taking base background
//!   without inheriting quote or `default` scope italic/bold).

use std::time::Duration;
#[cfg(feature = "markdown")]
use std::{cell::Cell, rc::Rc};

use cellblit::clock::{Clock, ManualClock};
use cellblit::input::{
    ParsedKeySource, StdinEvent, StdinParser, StdinParserContextPatch, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
};
#[cfg(feature = "markdown")]
use cellblit::markdown::{
    MarkdownOptions as FlatMarkdownOptions, MarkdownRenderer, MarkdownStyle, TaskMarkers,
};
#[cfg(feature = "markdown")]
use cellblit::retained::{
    CliRenderer, LifecyclePass, MarkdownOptions, MarkdownRenderNode, MarkdownRenderable,
    MarkdownTableOptions, MarkdownTableStyle, MarkdownTokenKind, RenderContext, Renderable,
    RenderableOptions, RenderableState, TextRenderable,
};
#[cfg(feature = "markdown")]
use cellblit::style::{Style, TextAttributes};
#[cfg(feature = "markdown")]
use cellblit::{buffer::OptimizedBuffer, cell::CellContent, color::Rgba, highlight::Theme};

fn make_stdin_parser(
    ctx: StdinParserProtocolContext,
    use_kitty_keyboard: bool,
) -> (StdinParser, ManualClock) {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default()
        .with_clock(Box::new(clock.clone()))
        .with_protocol_context(ctx)
        .with_use_kitty_keyboard(use_kitty_keyboard);
    (StdinParser::new(options), clock)
}

fn drain_stdin(parser: &mut StdinParser) -> Vec<StdinEvent> {
    let mut out = Vec::new();
    parser.drain(|ev| out.push(ev));
    out
}

fn assert_response(event: &StdinEvent, want_protocol: StdinResponseProtocol, want_seq: &[u8]) {
    assert!(
        matches!(
            event,
            StdinEvent::Response {
                protocol,
                sequence,
                ..
            } if *protocol == want_protocol && sequence.as_slice() == want_seq
        ),
        "expected Response({want_protocol:?}, {want_seq:?}), got {event:?}"
    );
}

#[cfg(feature = "markdown")]
fn buffer_rows(buffer: &OptimizedBuffer, width: u32, height: u32) -> Vec<String> {
    (0..height)
        .map(|y| {
            let mut row = String::new();
            for x in 0..width {
                if let Some(cell) = buffer.get(x, y)
                    && let Some(ch) = cell.content.as_char()
                {
                    row.push(ch);
                }
            }
            row.trim_end().to_owned()
        })
        .collect()
}

/// PR `#2207` (`c0a8fb7b`) & PR `#2214` (`a35cae34`):
/// Kitty keys cut by a timeout before their first `;` (including bare `ESC [`
/// followed by a digit and more in the same read, or a cut `ESC [2` followed
/// by `7u`) complete as keys; paste-start prefixes followed only by the rest
/// of `200~` without payload stay typed, and pending CPR / pixel-size replies
/// cut before `;` also complete.
#[test]
fn t1_kitty_key_and_reply_cut_before_first_semicolon() {
    let mut kitty_ctx = StdinParserProtocolContext::default();
    kitty_ctx.kitty_keyboard_enabled = true;

    // 1. Shift+A cut before its first `;`: `ESC [97`, 20ms pause, `;2u`.
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[97");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(
            p.read(),
            None,
            "Kitty prefix ESC [97 must stay deferred across timeout"
        );
        p.push(b";2u");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1, "expected single Shift+A key, got {out:?}");
        match &out[0] {
            StdinEvent::Key { parsed, .. } => {
                assert_eq!(parsed.name, "a");
                assert!(parsed.shift);
                assert_eq!(parsed.source, ParsedKeySource::Kitty);
            }
            other => panic!("expected Kitty Shift+A key, got {other:?}"),
        }
    }

    // 2. Unmodified Kitty key cut before `u`: `ESC [97`, pause, `u`.
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[97");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(p.read(), None);
        p.push(b"u");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1, "expected single Kitty 'a' key, got {out:?}");
        match &out[0] {
            StdinEvent::Key { parsed, .. } => {
                assert_eq!(parsed.name, "a");
                assert!(!parsed.shift);
                assert_eq!(parsed.source, ParsedKeySource::Kitty);
            }
            other => panic!("expected Kitty 'a' key, got {other:?}"),
        }
    }

    // 3. Kitty alternate-key first field cut before `;`: `ESC [97:65`, pause, `;6:1u`.
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[97:65");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(p.read(), None);
        p.push(b";6:1u");
        let out = drain_stdin(&mut p);
        assert_eq!(
            out.len(),
            1,
            "expected single Ctrl+Shift+A key, got {out:?}"
        );
        match &out[0] {
            StdinEvent::Key { parsed, .. } => {
                assert_eq!(parsed.name, "a");
                assert!(parsed.ctrl && parsed.shift);
                assert_eq!(parsed.source, ParsedKeySource::Kitty);
            }
            other => panic!("expected Kitty Ctrl+Shift+A key, got {other:?}"),
        }
    }

    // 4. Bare `ESC [` followed by a digit and more in the same read: `ESC [`, pause, `9u` -> Tab.
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(p.read(), None);
        p.push(b"9u");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1, "expected single Tab key, got {out:?}");
        match &out[0] {
            StdinEvent::Key { parsed, .. } => {
                assert_eq!(parsed.name, "tab");
                assert_eq!(parsed.source, ParsedKeySource::Kitty);
            }
            other => panic!("expected Kitty Tab key, got {other:?}"),
        }
    }

    // 5. Cut paste-start prefix `ESC [2` continuing as Kitty Escape (`7u` -> `ESC [27u`).
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[2");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(p.read(), None);
        p.push(b"7u");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1, "expected single Escape key, got {out:?}");
        match &out[0] {
            StdinEvent::Key { parsed, .. } => {
                assert_eq!(parsed.name, "escape");
                assert_eq!(parsed.source, ParsedKeySource::Kitty);
            }
            other => panic!("expected Kitty Escape key, got {other:?}"),
        }
    }

    // 6. Negative controls in Kitty mode:
    //    - bare `ESC [` + pause + lone `9` flushes `ESC [` and types `9`.
    //    - cut paste start `ESC [20` + pause + `0~` (no payload) flushes `ESC [20` and types `0`, `~`.
    //    - cut paste start `ESC [2` + pause + `0` flushes `ESC [2` and types `0`.
    //    - cut paste start `ESC [20` + pause + `0~hi\x1b[201~` still starts paste `hi`.
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        p.push(b"9");
        let out = drain_stdin(&mut p);
        assert_eq!(
            out.len(),
            2,
            "bare ESC [ + lone 9 must flush + type: {out:?}"
        );
        assert_response(&out[0], StdinResponseProtocol::Unknown, b"\x1b[");
        assert!(matches!(&out[1], StdinEvent::Key { parsed, .. } if parsed.name == "9"));
    }
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[20");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        p.push(b"0~");
        let out = drain_stdin(&mut p);
        assert_eq!(
            out.len(),
            3,
            "cut paste start ESC [20 + bare 0~ must flush + type: {out:?}"
        );
        assert_response(&out[0], StdinResponseProtocol::Unknown, b"\x1b[20");
        assert!(matches!(&out[1], StdinEvent::Key { parsed, .. } if parsed.name == "0"));
        assert!(matches!(&out[2], StdinEvent::Key { parsed, .. } if parsed.sequence == "~"));
    }
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[2");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        p.push(b"0");
        let out = drain_stdin(&mut p);
        assert_eq!(
            out.len(),
            2,
            "cut paste start ESC [2 + bare 0 must flush + type: {out:?}"
        );
        assert_response(&out[0], StdinResponseProtocol::Unknown, b"\x1b[2");
        assert!(matches!(&out[1], StdinEvent::Key { parsed, .. } if parsed.name == "0"));
    }
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[20");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        p.push(b"0~hi\x1b[201~");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1);
        assert!(matches!(&out[0], StdinEvent::Paste { bytes, .. } if bytes == b"hi"));
    }

    // 7. Negative control: with Kitty mode OFF and no reply pending, `ESC [97` flushes on timeout.
    {
        let (mut p, clock) = make_stdin_parser(StdinParserProtocolContext::default(), true);
        let t0 = clock.now();
        p.push(b"\x1b[97");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1);
        assert_response(&out[0], StdinResponseProtocol::Unknown, b"\x1b[97");
    }

    // 8. Turning kitty_keyboard_enabled off releases a deferred pre-semicolon Kitty prefix.
    {
        let (mut p, clock) = make_stdin_parser(kitty_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[97");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(p.read(), None);
        let mut patch = StdinParserContextPatch::default();
        patch.kitty_keyboard_enabled = Some(false);
        p.update_protocol_context(patch);
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1);
        assert_response(&out[0], StdinResponseProtocol::Unknown, b"\x1b[97");
    }

    // 9. CPR and pixel-size replies cut before their first `;` complete when pending.
    {
        let mut cpr_ctx = StdinParserProtocolContext::default();
        cpr_ctx.startup_cursor_cpr_active = true;
        let (mut p, clock) = make_stdin_parser(cpr_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[12");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(
            p.read(),
            None,
            "pending CPR prefix ESC [12 must stay deferred"
        );
        p.push(b";5R");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1);
        assert_response(&out[0], StdinResponseProtocol::Cpr, b"\x1b[12;5R");

        // Negative control: `ESC [12` + `R` without `;` is not a valid CPR.
        let (mut p, clock) = make_stdin_parser(cpr_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[12");
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        p.push(b"R");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 2);
        assert_response(&out[0], StdinResponseProtocol::Unknown, b"\x1b[12");
        assert!(
            matches!(&out[1], StdinEvent::Key { parsed, .. } if parsed.name == "r" && parsed.shift)
        );
    }
    {
        let mut px_ctx = StdinParserProtocolContext::default();
        px_ctx.pixel_resolution_query_active = true;
        let (mut p, clock) = make_stdin_parser(px_ctx, true);
        let t0 = clock.now();
        p.push(b"\x1b[4");
        assert!(p.has_pending_pixel_resolution_response());
        p.flush_timeout_at(t0 + Duration::from_millis(20));
        assert_eq!(
            p.read(),
            None,
            "pending pixel prefix ESC [4 must stay deferred"
        );
        p.push(b";10;20t");
        let out = drain_stdin(&mut p);
        assert_eq!(out.len(), 1);
        assert_response(&out[0], StdinResponseProtocol::Csi, b"\x1b[4;10;20t");
    }
}

#[cfg(feature = "markdown")]
#[derive(Debug)]
struct RestyleHost {
    markdown: MarkdownRenderable,
    trigger: Rc<Cell<bool>>,
    style2: MarkdownStyle,
    child_count_after: Rc<Cell<usize>>,
}

#[cfg(feature = "markdown")]
impl Renderable for RestyleHost {
    fn state(&self) -> &RenderableState {
        self.markdown.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.markdown.state_mut()
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        if self.trigger.replace(false) {
            self.markdown.set_style(self.style2.clone());
            self.markdown.set_conceal(false);
            self.markdown.set_table_options(MarkdownTableOptions {
                style: Some(MarkdownTableStyle::Columns),
                ..MarkdownTableOptions::default()
            });
            self.markdown.set_streaming(true);
            self.markdown.set_streaming(false);
            self.markdown.refresh_styles();
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
        self.child_count_after.set(self.markdown.children().len());
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render(buffer, delta_time);
    }
}

/// PR `#2208` (`22e9f7c3`):
/// A custom `render_node` hook that takes over code blocks (creating a fresh
/// widget on every call) must display each code block exactly once when a
/// document containing lists and code blocks restyles (`set_style`,
/// `set_conceal`, `set_table_options`, `set_streaming`, `refresh_styles`).
#[cfg(feature = "markdown")]
#[test]
fn t2_markdown_code_renderer_not_duplicated_on_restyle() {
    let fg1 = Rgba::from_rgb_u8(64, 128, 192);
    let fg2 = Rgba::from_rgb_u8(192, 128, 64);

    let style1 = MarkdownStyle {
        body: Style::fg(fg1),
        margin: 0,
        ..MarkdownStyle::default()
    };
    let style2 = MarkdownStyle {
        body: Style::fg(fg2),
        margin: 0,
        ..MarkdownStyle::default()
    };

    let doc = "- item one\n\n  ```rust\n  let inner = 1;\n  ```\n\n```rust\nlet outer = 2;\n```";

    let build_count = Rc::new(Cell::new(0usize));
    let build_count_cb = Rc::clone(&build_count);
    let hook = MarkdownRenderNode::new(move |token, _ctx| {
        if token.kind == MarkdownTokenKind::Code {
            build_count_cb.set(build_count_cb.get() + 1);
            Some(Box::new(TextRenderable::new(
                "custom-code",
                format!("CUSTOM:{}", token.text.trim()),
                RenderableOptions {
                    height: Some(1),
                    ..RenderableOptions::default()
                },
            )))
        } else {
            None
        }
    });

    let mut cli = CliRenderer::new(40, 12);
    let trigger = Rc::new(Cell::new(false));
    let child_count_after = Rc::new(Cell::new(0usize));
    let md = MarkdownRenderable::new(
        "md-restyle",
        MarkdownOptions {
            content: doc.to_owned(),
            style: style1,
            render_node: Some(hook),
            layout: FlatMarkdownOptions {
                block_spacing: true,
                ..FlatMarkdownOptions::default()
            },
            renderable: RenderableOptions {
                width: Some(40),
                height: Some(12),
                ..RenderableOptions::default()
            },
            ..MarkdownOptions::default()
        },
    );
    cli.root().add(Box::new(RestyleHost {
        markdown: md,
        trigger: Rc::clone(&trigger),
        style2,
        child_count_after: Rc::clone(&child_count_after),
    }));

    let f1 = cli.render_frame_headless();
    let rows1 = buffer_rows(f1, 40, 12);
    let custom_hits_1 = rows1
        .iter()
        .filter(|r| r.contains("CUSTOM:let outer = 2;"))
        .count();
    assert_eq!(
        custom_hits_1, 1,
        "initial render must show custom code once:\n{rows1:#?}"
    );

    trigger.set(true);
    let f2 = cli.render_frame_headless();
    let rows2 = buffer_rows(f2, 40, 12);
    let custom_hits_2 = rows2
        .iter()
        .filter(|r| r.contains("CUSTOM:let outer = 2;"))
        .count();
    assert_eq!(
        custom_hits_2, 1,
        "restyle must not duplicate custom code block:\n{rows2:#?}"
    );
    assert!(
        rows2.iter().any(|r| r.contains("item one")),
        "list item must remain visible after restyle:\n{rows2:#?}"
    );
    assert_eq!(
        child_count_after.get(),
        1,
        "hosted child count must remain 1 (no orphan duplicates)"
    );
    assert!(
        build_count.get() >= 2,
        "negative control: restyle must actually re-invoke custom code renderer"
    );
}

/// PR `#2210` (`c66d65fd`):
/// 1. Empty blockquotes (`>` and `> >`) draw their quote bar(s) and are at least one row tall.
/// 2. Tables and fenced code blocks inside a blockquote take the text color, not the quote color,
///    and bordered quoted tables draw quote bars on every row including top and bottom borders.
/// 3. List markers (inside and outside blockquotes) take the `default` scope's background through
///    the base style and keep the list style's attributes alone (never inheriting quote or
///    `default` scope italic/bold).
#[cfg(feature = "markdown")]
#[test]
fn t3_markdown_quotes_code_table_empty_and_list_markers() -> Result<(), String> {
    let text_fg = Rgba::from_rgb_u8(240, 20, 20);
    let default_fg = Rgba::from_rgb_u8(20, 220, 20);
    let default_bg = Rgba::from_rgb_u8(20, 40, 200);
    let quote_fg = Rgba::from_rgb_u8(150, 150, 180);
    let code_bg = Rgba::from_rgb_u8(30, 30, 46);
    let list_fg = Rgba::from_rgb_u8(255, 85, 255);

    // 1. Empty blockquote `>`, nested `> >`, and tight-list empty quote `- >` draw their bar(s).
    {
        let style = MarkdownStyle {
            margin: 0,
            ..MarkdownStyle::default()
        };
        let opts = FlatMarkdownOptions {
            quote_bar: true,
            upstream_block_layout: true,
            ..FlatMarkdownOptions::default()
        };

        let mut buf = OptimizedBuffer::new(20, 6);
        let mut r = MarkdownRenderer::with_options(style.clone(), opts);
        let rows = r.render_to(&mut buf, 0, 0, ">");
        assert_eq!(rows, 1, "empty blockquote `>` must be at least 1 row tall");
        assert_eq!(
            buf.get(0, 0).map(|c| c.content),
            Some(CellContent::Char('│')),
            "empty blockquote `>` must draw its quote bar"
        );

        let mut nested = OptimizedBuffer::new(20, 6);
        let mut r2 = MarkdownRenderer::with_options(style.clone(), opts);
        let nested_rows = r2.render_to(&mut nested, 0, 0, "> >");
        assert_eq!(
            nested_rows, 1,
            "nested empty blockquote `> >` must be 1 row tall"
        );
        assert_eq!(
            nested.get(0, 0).map(|c| c.content),
            Some(CellContent::Char('│'))
        );
        assert_eq!(
            nested.get(2, 0).map(|c| c.content),
            Some(CellContent::Char('│'))
        );

        let mut list_quote = OptimizedBuffer::new(20, 6);
        let mut r_list = MarkdownRenderer::with_options(style.clone(), opts);
        let list_rows = r_list.render_to(&mut list_quote, 0, 0, "- >");
        assert_eq!(list_rows, 1, "tight-list empty quote `- >` must be 1 row");
        assert_eq!(
            list_quote.get(0, 0).map(|c| c.content),
            Some(CellContent::Char('-'))
        );
        assert_eq!(
            list_quote.get(2, 0).map(|c| c.content),
            Some(CellContent::Char('│'))
        );

        // Negative control: non-empty blockquote stays 1 row tall (no spurious extra bar row).
        let mut non_empty = OptimizedBuffer::new(20, 6);
        let mut r3 = MarkdownRenderer::with_options(style, opts);
        let non_empty_rows = r3.render_to(&mut non_empty, 0, 0, "> hello");
        assert_eq!(
            non_empty_rows, 1,
            "non-empty single-line quote must stay 1 row tall"
        );
    }

    // 2. Table directly inside a blockquote uses `style.body` (text color), NOT `style.blockquote`,
    //    and draws quote bars on every row including top/bottom borders.
    {
        let style = MarkdownStyle {
            body: Style::fg(text_fg),
            blockquote: Style::fg(quote_fg).with_italic(),
            margin: 0,
            ..MarkdownStyle::default()
        };
        let opts = FlatMarkdownOptions {
            quote_bar: true,
            upstream_block_layout: true,
            table_outer_border: true,
            ..FlatMarkdownOptions::default()
        };
        let mut buf = OptimizedBuffer::new(24, 10);
        let mut r = MarkdownRenderer::with_options(style, opts);
        let rows = r.render_to(&mut buf, 0, 0, "> | H |\n> |---|\n> | V |");
        assert!(
            rows >= 5,
            "bordered quoted table must span at least 5 rows, got {rows}"
        );
        for y in 0..rows {
            assert_eq!(
                buf.get(0, y).map(|c| c.content),
                Some(CellContent::Char('│')),
                "row {y} of bordered table inside blockquote must draw its quote bar"
            );
        }
        let mut found_h = None;
        let mut found_v = None;
        for y in 0..rows {
            for x in 0..24 {
                if let Some(cell) = buf.get(x, y) {
                    if cell.content == CellContent::Char('H') {
                        found_h = Some(*cell);
                    } else if cell.content == CellContent::Char('V') {
                        found_v = Some(*cell);
                    }
                }
            }
        }
        let h = found_h.ok_or_else(|| "table header 'H' did not render".to_owned())?;
        let v = found_v.ok_or_else(|| "table cell 'V' did not render".to_owned())?;
        assert_eq!(
            (h.fg, h.attributes),
            (text_fg, TextAttributes::empty()),
            "quoted table header must take text color without quote italic"
        );
        assert_eq!(
            (v.fg, v.attributes),
            (text_fg, TextAttributes::empty()),
            "quoted table body cell must take text color without quote italic"
        );
    }

    // 3. Fenced code in a quote + list markers (outside and inside a quote) under
    //    `MarkdownStyle::from_theme_and_text` where `default` scope has BLUE bg + ITALIC:
    //    - quoted fence takes `text_fg` + `code_bg` with empty attributes
    //    - list markers (bullet, ordered, task) take `default_bg` and `list_fg` with
    //      ONLY `list_bullet.attributes` (no ITALIC from `default` scope or `blockquote`).
    {
        let theme = Theme::dark().with_default_style(
            Style::fg(default_fg)
                .with_bg(default_bg)
                .with_attributes(TextAttributes::ITALIC),
        );
        let mut style = MarkdownStyle::from_theme_and_text(theme, text_fg, code_bg);
        style.list_bullet = Style {
            fg: Some(list_fg),
            bg: style.list_bullet.bg,
            attributes: TextAttributes::empty(),
        };
        style.margin = 0;

        let opts = FlatMarkdownOptions {
            quote_bar: true,
            block_spacing: true,
            upstream_block_layout: true,
            ..FlatMarkdownOptions::default()
        };
        let md = "hello\n\n> quoted\n>\n> ```\n> fence\n> ```\n\n- m\n\n> - q\n> - [x] d";
        let mut buf = OptimizedBuffer::new(30, 16);
        let mut r =
            MarkdownRenderer::with_options(style, opts).with_task_markers(TaskMarkers::default());
        let rows = r.render_to(&mut buf, 0, 0, md);
        assert!(rows > 6);

        let find_char = |ch: char| -> Result<(u32, u32, cellblit::cell::Cell), String> {
            for y in 0..rows {
                for x in 0..30 {
                    if let Some(cell) = buf.get(x, y)
                        && cell.content == CellContent::Char(ch)
                    {
                        return Ok((x, y, *cell));
                    }
                }
            }
            Err(format!(
                "char {ch:?} not found in:\n{:#?}",
                buffer_rows(&buf, 30, rows)
            ))
        };

        // Quoted fence 'f' uses text_fg + code_bg, no italic.
        let (_, _, f_cell) = find_char('f')?;
        assert_eq!(
            (f_cell.fg, f_cell.bg, f_cell.attributes),
            (text_fg, code_bg, TextAttributes::empty()),
            "fenced code inside blockquote must take text color and no italic"
        );

        // Top-level list marker '-' before 'm': takes default_bg (BLUE), list_fg, NO ITALIC!
        let (mx, my, _) = find_char('m')?;
        let dash = buf
            .get(mx - 2, my)
            .ok_or_else(|| "list marker before 'm' missing".to_owned())?;
        assert_eq!(dash.content, CellContent::Char('-'));
        assert_eq!(
            (dash.fg, dash.bg, dash.attributes),
            (list_fg, default_bg, TextAttributes::empty()),
            "top-level list marker must take base bg and list attributes alone (no default italic)"
        );

        // Quoted list marker '-' before 'q': takes default_bg (BLUE), list_fg, NO ITALIC!
        let (qlx, qly) = (0..rows)
            .find_map(|y| {
                (2..30).find_map(|x| {
                    let c = buf.get(x, y)?;
                    let prev = buf.get(x - 2, y)?;
                    (c.content == CellContent::Char('q') && prev.content == CellContent::Char('-'))
                        .then_some((x, y))
                })
            })
            .ok_or_else(|| "quoted list item 'q' did not render".to_owned())?;
        let qdash = buf
            .get(qlx - 2, qly)
            .ok_or_else(|| "quoted list marker missing".to_owned())?;
        assert_eq!(qdash.content, CellContent::Char('-'));
        assert_eq!(
            (qdash.fg, qdash.bg, qdash.attributes),
            (list_fg, default_bg, TextAttributes::empty()),
            "quoted list marker must take base bg and list attributes alone (no quote/default italic)"
        );

        // Quoted task marker '☑' before 'd': takes default_bg (BLUE), list_fg, NO ITALIC!
        let (_, _, task_cell) = find_char('☑')?;
        assert_eq!(
            (task_cell.fg, task_cell.bg, task_cell.attributes),
            (list_fg, default_bg, TextAttributes::empty()),
            "task list marker must take base bg and list attributes alone"
        );
    }

    Ok(())
}
