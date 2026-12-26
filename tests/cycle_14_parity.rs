//! Cycle 14 parity tests for `anomalyco/opentui` `v0.9.8+2` (`e47e2b2e..e45f43fb`):
//! - PR #2193 (`86872aff`): insert after leading zero-width text at a line start,
//!   keep line breaks before leading zero-width text, and map `cell_offset_to_string_index(0)`
//!   past leading zero-width text.
//! - PR #2196 (`141c2c94`) & PR #2198 (`42766a08`): renderer default selection colors
//!   inherited per color by `TextRenderable`, `CodeRenderable`, `TextTableRenderable`,
//!   `TextareaRenderable`, and `InputRenderable`, with live repaint on theme changes.
//! - PR #2199 (`e45f43fb`): streaming `MarkdownRenderable` list updates when a list item
//!   gains a table, nested list item, or fenced code block.

#[cfg(feature = "markdown")]
use std::sync::{Arc, Mutex};

use cellblit::EditBuffer;
#[cfg(feature = "markdown")]
use cellblit::buffer::OptimizedBuffer;
use cellblit::color::Rgba;
use cellblit::input::{MouseEventType, MouseParser};
use cellblit::retained::{
    CliRenderer, CodeOptions, CodeRenderable, InputOptions, InputRenderable, Renderable,
    RenderableOptions, TextBufferRenderable, TextRenderable, TextTableOptions, TextTableRenderable,
    TextareaOptions, TextareaRenderable,
};
#[cfg(feature = "markdown")]
use cellblit::retained::{
    LifecyclePass, MarkdownOptions, MarkdownRenderable, RenderContext, RenderableState,
};
use cellblit::style::TextAttributes;
use cellblit::terminal::Terminal;
use cellblit::text::{SelectionBehavior, TextChunk};

#[cfg(feature = "markdown")]
#[derive(Debug)]
struct StreamedMarkdownHost {
    markdown: MarkdownRenderable,
    next_content: Arc<Mutex<Option<String>>>,
}

#[cfg(feature = "markdown")]
impl Renderable for StreamedMarkdownHost {
    fn state(&self) -> &RenderableState {
        self.markdown.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.markdown.state_mut()
    }

    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, ctx: &mut RenderContext) {
        if let Ok(mut slot) = self.next_content.lock()
            && let Some(content) = slot.take()
        {
            self.markdown.set_content(content);
        }
        self.markdown.on_lifecycle_pass_with_context(pass, ctx);
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.markdown.render(buffer, delta_time);
    }
}

#[cfg(feature = "markdown")]
fn buffer_rows(buffer: &OptimizedBuffer, width: u32, height: u32) -> Vec<String> {
    (0..height)
        .map(|y| {
            let mut row = String::new();
            for x in 0..width {
                if let Some(cell) = buffer.get(x, y) {
                    if let Some(ch) = cell.content.as_char() {
                        row.push(ch);
                    } else if cell.content.is_grapheme() {
                        row.push('?');
                    }
                }
            }
            row.trim_end().to_owned()
        })
        .collect()
}

/// PR #2193 (`86872aff`): typing at a line start with leading zero-width text inserts
/// after the zero-width prefix (matching `cell_offset_to_string_index(0)`), while
/// inserting a line break goes before it so the moved line keeps its prefix.
#[test]
fn t1_zero_width_line_start_insert_and_cell_offset() {
    // Negative control: plain ASCII line start still maps cell 0 to byte 0 and inserts before 'a'.
    let mut plain = EditBuffer::with_text("abc");
    assert_eq!(plain.cell_offset_to_string_index(0), 0);
    plain.insert("x");
    assert_eq!(plain.text(), "xabc");

    // Leading combining mark before wide char: cell 0 maps after the combining mark,
    // and sequential inserts land after each line's leading zero-width text.
    let mut buf = EditBuffer::with_text("\u{0301}界");
    assert_eq!(
        buf.cell_offset_to_string_index(0),
        "\u{0301}".len(),
        "cell 0 must map after leading zero-width combining mark"
    );
    for text in ["x", "\n\u{200d}", "y"] {
        buf.insert(text);
    }
    assert_eq!(buf.text(), "\u{0301}x\n\u{200d}y界");

    // A line holding only a zero-width combining mark still places typed text after it.
    let mut zw_only = EditBuffer::with_text("\u{0301}");
    assert_eq!(zw_only.cell_offset_to_string_index(0), "\u{0301}".len());
    zw_only.insert("a");
    assert_eq!(zw_only.text(), "\u{0301}a");

    // Enter or multi-line paste at a line start inserts BEFORE the leading zero-width text
    // so the moved line retains its combining mark, ZWJ, U+200F, or BOM.
    for sample in ["\u{200f}שלום", "\u{0301}x", "\u{feff}abc", "\u{200d}z"] {
        let mut nl = EditBuffer::with_text(sample);
        nl.set_cursor_by_offset(0);
        nl.insert("\n");
        assert_eq!(
            nl.text(),
            format!("\n{sample}"),
            "newline at line start must stay before leading zero-width text"
        );

        let mut paste = EditBuffer::with_text(sample);
        paste.set_cursor_by_offset(0);
        paste.insert("lead\n");
        assert_eq!(
            paste.text(),
            format!("lead\n{sample}"),
            "multi-line paste at line start must keep leading zero-width text on moved line"
        );
    }

    // Deleting forward from a line start still removes the leading zero-width prefix + base char.
    let mut del = EditBuffer::with_text("\u{0301}x");
    del.set_cursor_by_offset(0);
    del.delete_forward();
    assert_eq!(del.text(), "");
}

/// PR #2199 (`e45f43fb`): streaming Markdown list updates where a list item turns into
/// a table, gains a nested item, or hosts a fenced code block render identically to a
/// fresh render without missing ordinals or panics.
#[cfg(feature = "markdown")]
#[test]
fn t2_markdown_streaming_list_with_table_nested_and_fence() {
    let width = 50;
    let height = 16;

    let scenarios: &[(&str, &[&str])] = &[
        (
            "list item gaining a table as next item arrives",
            &[
                "1. intro\n",
                "1. intro\n\n   | h |\n   | - |\n",
                "1. intro\n\n   | h |\n   | - |\n   | v |\n2. next",
            ],
        ),
        (
            "list with nested item arriving",
            &["1. first\n", "1. first\n   - nested\n2. second"],
        ),
        (
            "list item with fenced code block and following item",
            &[
                "1. step\n   ```rs\n   fn f() {}\n",
                "1. step\n   ```rs\n   fn f() {}\n   ```\n2. after",
            ],
        ),
    ];

    for (label, steps) in scenarios {
        let next_content = Arc::new(Mutex::new(None));
        let mut renderer = CliRenderer::new(width, height);
        let mut md = MarkdownRenderable::new(
            "stream-md",
            MarkdownOptions {
                content: String::new(),
                streaming: true,
                renderable: RenderableOptions {
                    width: Some(width),
                    height: Some(height),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        md.set_block_children(true);
        renderer.root().add(Box::new(StreamedMarkdownHost {
            markdown: md,
            next_content: Arc::clone(&next_content),
        }));

        let mut streamed_rows = Vec::new();
        for step in *steps {
            if let Ok(mut slot) = next_content.lock() {
                *slot = Some((*step).to_owned());
            }
            let frame = renderer.render_frame_headless();
            streamed_rows = buffer_rows(frame, width, height);
        }

        let final_content = steps.last().copied().unwrap_or("");
        let mut fresh_renderer = CliRenderer::new(width, height);
        let mut fresh_md = MarkdownRenderable::new(
            "fresh-md",
            MarkdownOptions {
                content: final_content.to_owned(),
                streaming: true,
                renderable: RenderableOptions {
                    width: Some(width),
                    height: Some(height),
                    ..RenderableOptions::default()
                },
                ..MarkdownOptions::default()
            },
        );
        fresh_md.set_block_children(true);
        fresh_renderer.root().add(Box::new(fresh_md));
        let fresh_frame = fresh_renderer.render_frame_headless();
        let fresh_rows = buffer_rows(fresh_frame, width, height);

        assert_eq!(
            streamed_rows, fresh_rows,
            "streamed markdown must match fresh render for scenario: {label}"
        );
        let joined = streamed_rows.join("\n");
        assert!(
            joined.contains("1.") && joined.contains("2."),
            "both list ordinals must render in scenario {label}: got:\n{joined}"
        );
    }
}

/// PR #2196 (`141c2c94`) & PR #2198 (`42766a08`): renderer default selection colors
/// style `TextRenderable`, `CodeRenderable`, `TextTableRenderable`, `TextareaRenderable`,
/// and `InputRenderable` when widgets leave their own colors unset, invert when cleared,
/// and repaint existing selections under clean-frame reuse and band repaint.
#[test]
fn t3_renderer_default_selection_colors_across_renderables() -> Result<(), String> {
    let mut renderer = CliRenderer::new(40, 12);
    assert_eq!(renderer.selection_bg(), None);
    assert_eq!(renderer.selection_fg(), None);
    assert_eq!(renderer.selection_colors(), (None, None));
    renderer.set_reuse_clean_frames(true);
    renderer.set_band_repaint(true);

    // Row 0: TextRenderable with no explicit selection colors.
    let text = TextRenderable::new(
        "txt",
        "hello world",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
    );
    let text_handle = text.handle();
    renderer.root().add(Box::new(text));

    // Row 1: CodeRenderable with no line numbers and no explicit selection colors.
    let mut code = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "let v = 1;".to_owned(),
            filetype: Some("rs".to_owned()),
            show_line_numbers: false,
            renderable: RenderableOptions {
                left: 0,
                top: 1,
                width: Some(20),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    TextBufferRenderable::set_selectable(&mut code, true);
    renderer.root().add(Box::new(code));

    // Row 2: TextTableRenderable (borderless) with no explicit selection colors.
    let mut table_opts = TextTableOptions::default();
    table_opts.content = vec![vec![Some(vec![TextChunk {
        text: "cell".to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: None,
    }])]];
    table_opts.show_borders = false;
    table_opts.border = false;
    table_opts.outer_border = Some(false);
    let mut table = TextTableRenderable::new(table_opts);
    table.set_position(0, 2);
    table.set_width(Some(20));
    table.set_height(Some(1));
    renderer.root().add(Box::new(table));

    // Row 3: TextareaRenderable with active programmatic selection and no widget selection color.
    let mut textarea = TextareaRenderable::new(
        "ta",
        RenderableOptions {
            left: 0,
            top: 3,
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: "textarea".to_owned(),
                ..InputOptions::default()
            },
            ..TextareaOptions::default()
        },
    );
    textarea.set_selection(0, 4);
    renderer.root().add(Box::new(textarea));

    // Row 4: InputRenderable with active programmatic selection and no widget selection color.
    let mut input = InputRenderable::new(
        "inp",
        RenderableOptions {
            left: 0,
            top: 4,
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        InputOptions {
            value: "inputval".to_owned(),
            ..InputOptions::default()
        },
    );
    input.set_selection(0, 5);
    renderer.root().add(Box::new(input));

    // Initial render builds hit rects; drag-select across rows 0..=2.
    let _ = renderer.render_frame_headless();
    renderer.start_selection(text_handle, 0, 0, SelectionBehavior::Cell);
    renderer.update_selection(3, 2);

    // Negative control: with no renderer selection_bg, text/code/table draw inverted.
    let inverted = renderer.render_frame_headless();
    for row in 0..=2 {
        let cell = inverted
            .get(1, row)
            .ok_or_else(|| format!("expected cell at (1, {row})"))?;
        assert!(
            cell.attributes.contains(TextAttributes::INVERSE),
            "row {row} must invert when neither widget nor renderer sets selection_bg"
        );
    }

    // Apply renderer default selection colors: existing selections repaint immediately.
    let bg1 = Rgba::from_rgb_u8(0x23, 0x34, 0x4b);
    let fg1 = Rgba::from_rgb_u8(0xf0, 0xf1, 0xf2);
    renderer.set_selection_colors(Some(bg1), Some(fg1));
    assert_eq!(renderer.selection_bg(), Some(bg1));
    assert_eq!(renderer.selection_fg(), Some(fg1));
    assert_eq!(renderer.selection_colors(), (Some(bg1), Some(fg1)));

    let colored = renderer.render_frame_headless();
    for row in 0..=4 {
        let cell = colored
            .get(1, row)
            .ok_or_else(|| format!("expected cell at (1, {row})"))?;
        assert_eq!(
            cell.bg, bg1,
            "row {row} must inherit renderer default selection_bg"
        );
        assert_eq!(
            cell.fg, fg1,
            "row {row} must inherit renderer default selection_fg"
        );
        assert!(
            !cell.attributes.contains(TextAttributes::INVERSE),
            "row {row} must not invert when selection_bg is set"
        );
    }

    // Theme switch: updating renderer selection colors repaints clean-frame/band-repaint selections.
    let bg2 = Rgba::from_rgb_u8(0xd3, 0xdd, 0xf8);
    let fg2 = Rgba::from_rgb_u8(0x10, 0x10, 0x10);
    renderer.set_selection_colors(Some(bg2), Some(fg2));
    let recolored = renderer.render_frame_headless();
    for row in 0..=4 {
        let cell = recolored
            .get(1, row)
            .ok_or_else(|| format!("expected cell at (1, {row})"))?;
        assert_eq!(
            cell.bg, bg2,
            "row {row} must update to new renderer selection_bg on theme switch"
        );
        assert_eq!(
            cell.fg, fg2,
            "row {row} must update to new renderer selection_fg on theme switch"
        );
    }

    // Clearing renderer defaults back to (None, None) restores inversion on text/code/table.
    renderer.set_selection_colors(None, None);
    let restored = renderer.render_frame_headless();
    for row in 0..=2 {
        let cell = restored
            .get(1, row)
            .ok_or_else(|| format!("expected cell at (1, {row})"))?;
        assert!(
            cell.attributes.contains(TextAttributes::INVERSE),
            "row {row} must return to inverted cells after clearing renderer selection colors"
        );
    }
    Ok(())
}

/// PR #2198 (`42766a08`): widget-level `selection_bg` and `selection_fg` win per color
/// over renderer defaults without mutating widget getters.
#[test]
fn t4_renderer_selection_colors_per_color_override() -> Result<(), String> {
    let mut renderer = CliRenderer::new(30, 6);
    let def_bg = Rgba::from_rgb_u8(0x11, 0x22, 0x33);
    let def_fg = Rgba::from_rgb_u8(0xee, 0xdd, 0xcc);
    let own_bg = Rgba::from_rgb_u8(0xaa, 0x10, 0x20);
    let own_fg = Rgba::from_rgb_u8(0x05, 0xfa, 0x50);
    renderer.set_selection_colors(Some(def_bg), Some(def_fg));

    // Row 0: TextRenderable with own bg only -> own bg + renderer fg.
    let mut text_own_bg = TextRenderable::new(
        "t-bg",
        "abcdef",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(10),
            height: Some(1),
            ..RenderableOptions::default()
        },
    );
    text_own_bg.set_selection_colors(Some(own_bg), None);
    let t0_handle = text_own_bg.handle();
    renderer.root().add(Box::new(text_own_bg));

    // Row 1: CodeRenderable with own fg only -> renderer bg + own fg.
    let mut code_own_fg = CodeRenderable::new(
        "c-fg",
        CodeOptions {
            content: "abcdef".to_owned(),
            filetype: None,
            show_line_numbers: false,
            renderable: RenderableOptions {
                left: 0,
                top: 1,
                width: Some(10),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    TextBufferRenderable::set_selectable(&mut code_own_fg, true);
    TextBufferRenderable::set_selection_fg(&mut code_own_fg, Some(own_fg));
    assert_eq!(TextBufferRenderable::selection_bg(&code_own_fg), None);
    assert_eq!(
        TextBufferRenderable::selection_fg(&code_own_fg),
        Some(own_fg)
    );
    renderer.root().add(Box::new(code_own_fg));

    let _ = renderer.render_frame_headless();
    renderer.start_selection(t0_handle, 0, 0, SelectionBehavior::Cell);
    renderer.update_selection(4, 1);

    let frame = renderer.render_frame_headless();
    let c0 = frame.get(1, 0).ok_or("expected row 0 cell")?;
    assert_eq!(c0.bg, own_bg, "widget selection_bg must win over default");
    assert_eq!(
        c0.fg, def_fg,
        "unset widget selection_fg must fall back to renderer default"
    );

    let c1 = frame.get(1, 1).ok_or("expected row 1 cell")?;
    assert_eq!(
        c1.bg, def_bg,
        "unset widget selection_bg must fall back to renderer default"
    );
    assert_eq!(c1.fg, own_fg, "widget selection_fg must win over default");
    Ok(())
}

/// PR #2200 (`234ae0cc`, `v0.9.9`): `ConEmu` sends every SGR release as button 3 (`ESC[<3;x;ym`)
/// and drops two bytes after a query batch ending in ST (`ESC \`).
/// - SGR button-3 release clears the lowest held button and reports its button number so
///   subsequent motion is `Move`, not stuck `Drag`.
/// - Every `ProbeTarget` startup query batch ends with a CSI sequence (`ESC [`), never `ESC \`.
#[test]
fn t5_conemu_sgr_button3_release_and_csi_terminated_queries() -> Result<(), String> {
    let mut parser = MouseParser::new();

    // Negative control: normal SGR press + matching release clears held state.
    let down = parser
        .parse_mouse_event(b"\x1b[<0;5;3M")
        .ok_or("expected normal left press")?;
    assert_eq!(down.event_type, MouseEventType::Down);
    assert_eq!(down.button, 0);
    let up = parser
        .parse_mouse_event(b"\x1b[<0;5;3m")
        .ok_or("expected normal left release")?;
    assert_eq!(up.event_type, MouseEventType::Up);
    assert_eq!(up.button, 0);

    // ConEmu sequence: middle press (button 1) then SGR button-3 release, then plain motion.
    let mid_down = parser
        .parse_mouse_event(b"\x1b[<1;5;1M")
        .ok_or("expected middle press")?;
    assert_eq!(mid_down.event_type, MouseEventType::Down);
    assert_eq!(mid_down.button, 1);

    let conemu_up = parser
        .parse_mouse_event(b"\x1b[<3;5;1m")
        .ok_or("expected ConEmu button-3 release")?;
    assert_eq!(conemu_up.event_type, MouseEventType::Up);
    assert_eq!(
        conemu_up.button, 1,
        "ConEmu SGR button-3 release must report and release the lowest held button"
    );

    // After release, plain motion must report Move (not stuck Drag).
    let after_move = parser
        .parse_mouse_event(b"\x1b[<32;6;1M")
        .ok_or("expected post-release motion")?;
    assert_eq!(
        after_move.event_type,
        MouseEventType::Move,
        "held button state must be cleared after ConEmu button-3 release"
    );

    // Startup capability query batch sent by Terminal::query_capabilities must end with a CSI
    // sequence (`ESC [`), never APC/DCS ST (`ESC \`), even when truecolor/OSC52 queries run.
    let mut written = Vec::<u8>::new();
    {
        let mut term = Terminal::new(&mut written);
        term.query_capabilities()
            .map_err(|err| format!("query_capabilities failed: {err}"))?;
    }
    let queries = String::from_utf8(written)
        .map_err(|err| format!("query_capabilities wrote non-UTF8: {err}"))?;
    assert!(
        !queries.ends_with("\x1b\\"),
        "startup query batch must not end with APC/DCS ST (`ESC \\`): {queries:?}"
    );
    let last_esc = queries
        .rfind('\x1b')
        .ok_or("startup query batch missing ESC")?;
    assert_eq!(
        queries.as_bytes().get(last_esc + 1).copied(),
        Some(b'['),
        "startup query batch must end with a CSI sequence: {queries:?}"
    );
    Ok(())
}
