//! Cycle 25 Parity+ end-to-end verification tests.
//!
//! Covers:
//! - P25-1: Double-click and triple-click selection inside `TextTableRenderable`
//!   cells without crossing cell boundaries (`anomalyco/opentui` issue #2308).
//! - P25-2: `JetBrains` 2026.3+ `libghostty` embedded terminal detection for
//!   plain-click OSC 8 hyperlinks under mouse capture (`anomalyco/opentui` issue #2309).
//! - P25-3: `NO_COLOR` (`https://no-color.org/`) convention in capability
//!   detection, probe retention, zero-color SGR output, and explicit runtime
//!   override (`anomalyco/opentui` issue #2284).
//! - P25-4: `WrapIndent::Same` soft-wrap continuation hanging indentation across
//!   `TextBufferView`, `EditorView`, `TextRenderable`, `CodeRenderable`, and
//!   `TextareaRenderable` (`anomalyco/opentui` PR #1346).

use std::collections::HashMap;
use std::error::Error;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::input::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::retained::{
    CodeOptions, CodeRenderable, InputOptions, Renderable, RenderableOptions, TextRenderable,
    TextTableOptions, TextTableRenderable, TextareaOptions, TextareaRenderable,
    create_headless_renderer,
};
use cellblit::terminal::{Capabilities, ColorSupport, TerminalCapabilityState};
use cellblit::text::{
    EditBuffer, EditorView, SelectionBehavior, TextBuffer, TextBufferView, TextChunk, WrapIndent,
    WrapMode,
};
use cellblit::{CellContent, OptimizedBuffer, Renderer, Rgba, Style, TextAttributes};

type TestResult = Result<(), Box<dyn Error>>;

#[derive(Clone)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("writer mutex poisoned"))?
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn has_ansi_color_sgr(output: &str) -> bool {
    let bytes = output.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        if bytes[i] == 0x1b && bytes[i + 1] == b'[' {
            let start = i + 2;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b';') {
                end += 1;
            }
            if end < bytes.len() && bytes[end] == b'm' {
                let params = &output[start..end];
                for part in params.split(';') {
                    if let Ok(code) = part.parse::<u16>() {
                        let is_color = matches!(code, 30..=38 | 40..=48 | 58 | 90..=97 | 100..=107);
                        if is_color {
                            return true;
                        }
                    }
                }
            }
            i = end + 1;
        } else {
            i += 1;
        }
    }
    false
}

fn plain_chunk(text: &str) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: None,
    }
}

/// P25-1 (`anomalyco/opentui` issue #2308):
/// Double-clicking a `TextTableRenderable` cell selects the word under the
/// pointer and triple-clicking selects the full clicked cell line, scoped
/// strictly to that cell while preserving single-click clearing and multi-cell
/// drags.
#[test]
fn p25_1_text_table_double_and_triple_click_selection() -> TestResult {
    let mut table_opts = TextTableOptions::default();
    table_opts.renderable = RenderableOptions {
        id: Some("p25-table".into()),
        left: 0,
        top: 0,
        width: Some(40),
        height: Some(6),
        ..Default::default()
    };
    table_opts.content = vec![
        vec![
            Some(vec![plain_chunk("alpha beta gamma")]),
            Some(vec![plain_chunk("delta epsilon")]),
        ],
        vec![
            Some(vec![plain_chunk("second row")]),
            Some(vec![plain_chunk("fourth cell")]),
        ],
    ];
    let table = TextTableRenderable::new(table_opts);

    let mut renderer = create_headless_renderer(44, 10);
    let _handle = renderer.root().add(Box::new(table));
    renderer.render_frame()?;

    // Row 0 has top border (`┌`), row 1 has cell `(0, 0)` text `"alpha beta gamma"` starting at col 1:
    // col 1..=5 = "alpha", col 6 = ' ', col 7..=10 = "beta".
    let beta_x = 8u32;
    let row0_y = 1u32;

    // 1. Negative control: a single stationary click selects nothing.
    let _ = renderer.dispatch_mouse(&MouseEvent::press(beta_x, row0_y, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::release(beta_x, row0_y, MouseButton::Left));
    assert!(
        renderer.selected_text().unwrap_or_default().is_empty(),
        "negative control: single stationary click inside a table cell must not select text"
    );

    // 2. Second click in place (double-click) selects the word `"beta"` within cell (0, 0).
    let _ = renderer.dispatch_mouse(&MouseEvent::press(beta_x, row0_y, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::release(beta_x, row0_y, MouseButton::Left));
    assert_eq!(
        renderer.selected_text().as_deref(),
        Some("beta"),
        "double-click on `beta` in table cell (0, 0) must select `beta`"
    );

    // 3. Third click in place (triple-click) selects the full line of cell (0, 0),
    // never crossing into cell (0, 1) (`delta epsilon`).
    let _ = renderer.dispatch_mouse(&MouseEvent::press(beta_x, row0_y, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::release(beta_x, row0_y, MouseButton::Left));
    assert_eq!(
        renderer.selected_text().as_deref(),
        Some("alpha beta gamma"),
        "triple-click in table cell (0, 0) must select the full cell text without crossing columns"
    );

    // 4. Multi-cell drag from cell (0, 0) into cell (0, 1) still spans both cells.
    renderer.clear_selection();
    let _ = renderer.dispatch_mouse(&MouseEvent::press(2, row0_y, MouseButton::Left));
    let _ = renderer.dispatch_mouse(&MouseEvent::new(
        26,
        row0_y,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    let _ = renderer.dispatch_mouse(&MouseEvent::release(26, row0_y, MouseButton::Left));
    let dragged = renderer.selected_text().unwrap_or_default();
    assert!(
        dragged.contains("alpha beta gamma") && dragged.contains("delta"),
        "multi-cell drag must still select across cells, got {dragged:?}"
    );

    Ok(())
}

/// P25-2 (`anomalyco/opentui` issue #2309):
/// Detect `JetBrains` 2026.3+ `libghostty` (`TERMINAL_EMULATOR=JetBrains-JediTerm`
/// plus `XTVERSION` `ghostty ...`) and expose `plain_click_hyperlinks` so apps
/// avoid opening duplicate browser tabs on plain click under mouse capture.
#[test]
fn p25_2_jetbrains_libghostty_plain_click_hyperlink_detection() -> TestResult {
    // 1. JetBrains 2026.3+ libghostty terminal: TERMINAL_EMULATOR=JetBrains-JediTerm + XTVERSION ghostty.
    let jb_env: HashMap<&str, &str> = HashMap::from([
        ("TERM", "xterm-256color"),
        ("TERMINAL_EMULATOR", "JetBrains-JediTerm"),
    ]);
    let mut jb_caps = Capabilities::detect_from_env(|key| jb_env.get(key).map(|v| (*v).to_owned()));
    assert!(
        jb_caps.jetbrains_jediterm,
        "TERMINAL_EMULATOR=JetBrains-JediTerm must set jetbrains_jediterm"
    );
    assert!(
        !jb_caps.plain_click_hyperlinks,
        "plain_click_hyperlinks must stay false until libghostty XTVERSION arrives"
    );

    jb_caps.apply_query_response("\x1bP>|ghostty 1.4.0\x1b\\");
    assert!(jb_caps.hyperlinks);
    assert!(
        jb_caps.plain_click_hyperlinks,
        "JetBrains-JediTerm + XTVERSION ghostty must set plain_click_hyperlinks"
    );
    assert_eq!(
        jb_caps.capability_state("plain_click_hyperlinks"),
        TerminalCapabilityState::Supported
    );
    assert!(jb_caps.to_terminal_capabilities().plain_click_hyperlinks);

    // 2. Negative control: standalone Ghostty 1.4.0 must NOT set plain_click_hyperlinks.
    let ghostty_env: HashMap<&str, &str> =
        HashMap::from([("TERM", "xterm-ghostty"), ("TERM_PROGRAM", "ghostty")]);
    let mut ghostty_caps =
        Capabilities::detect_from_env(|key| ghostty_env.get(key).map(|v| (*v).to_owned()));
    ghostty_caps.apply_query_response("\x1bP>|ghostty 1.4.0\x1b\\");
    assert!(ghostty_caps.hyperlinks);
    assert!(!ghostty_caps.jetbrains_jediterm);
    assert!(
        !ghostty_caps.plain_click_hyperlinks,
        "negative control: standalone Ghostty must not set plain_click_hyperlinks"
    );

    // 3. Negative control: classic JediTerm with non-ghostty XTVERSION stays false.
    let mut classic_jb =
        Capabilities::detect_from_env(|key| jb_env.get(key).map(|v| (*v).to_owned()));
    classic_jb.apply_query_response("\x1bP>|jediterm 2.0\x1b\\");
    assert!(classic_jb.jetbrains_jediterm);
    assert!(
        !classic_jb.plain_click_hyperlinks,
        "negative control: non-ghostty JediTerm must not set plain_click_hyperlinks"
    );

    Ok(())
}

/// P25-3 (`anomalyco/opentui` issue #2284):
/// Respect the `NO_COLOR` (`https://no-color.org/`) convention during detection
/// and capability replies, emit zero SGR colour sequences while retaining text
/// attributes, and support explicit app overrides.
#[test]
fn p25_3_no_color_env_convention_and_override() -> TestResult {
    // 1. Non-empty NO_COLOR disables color detection even with COLORTERM=truecolor.
    let no_color_env: HashMap<&str, &str> = HashMap::from([
        ("NO_COLOR", "1"),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
    ]);
    let mut caps =
        Capabilities::detect_from_env(|key| no_color_env.get(key).map(|v| (*v).to_owned()));
    assert!(caps.no_color, "NO_COLOR=1 must set capabilities.no_color");
    assert_eq!(
        caps.color,
        ColorSupport::None,
        "NO_COLOR=1 must resolve ColorSupport::None"
    );

    // Terminal XTVERSION and XTGETTCAP RGB replies must NOT re-enable color under NO_COLOR.
    caps.apply_query_response("\x1bP>|ghostty 1.4.0\x1b\\");
    caps.apply_query_response("\x1bP1+r524742=38\x1b\\");
    assert_eq!(
        caps.color,
        ColorSupport::None,
        "XTVERSION and RGB probe replies must not override NO_COLOR"
    );

    // 2. Negative control: empty NO_COLOR="" is ignored per https://no-color.org/.
    let empty_no_color_env: HashMap<&str, &str> = HashMap::from([
        ("NO_COLOR", ""),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
    ]);
    let empty_caps =
        Capabilities::detect_from_env(|key| empty_no_color_env.get(key).map(|v| (*v).to_owned()));
    assert!(
        !empty_caps.no_color,
        "negative control: empty NO_COLOR=\"\" must not enable no_color"
    );
    assert_eq!(empty_caps.color, ColorSupport::TrueColor);

    // 3. Renderer under ColorSupport::None emits zero color SGR sequences while keeping bold/reverse.
    let bytes = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut renderer =
        Renderer::new_unmanaged_with_writer(24, 3, Box::new(SharedWriter(Arc::clone(&bytes))))?;
    renderer.set_color_support(ColorSupport::None);
    assert_eq!(renderer.color_support(), ColorSupport::None);

    let styled = Style {
        fg: Some(Rgba::from_rgb_u8(0xff, 0x33, 0x44)),
        bg: Some(Rgba::from_rgb_u8(0x11, 0x22, 0x33)),
        attributes: TextAttributes::BOLD | TextAttributes::INVERSE,
    };
    renderer.buffer().draw_text(0, 0, "NO COLOR OK", styled);
    renderer.present()?;

    let no_color_out =
        String::from_utf8_lossy(&bytes.lock().map_err(|_| "writer mutex poisoned")?.clone())
            .into_owned();
    assert!(
        no_color_out.contains("NO COLOR OK"),
        "rendered text must appear under ColorSupport::None"
    );
    assert!(
        !has_ansi_color_sgr(&no_color_out),
        "ColorSupport::None must emit zero SGR color codes, got {no_color_out:?}"
    );
    assert!(
        no_color_out.contains("\x1b[1") && no_color_out.contains("7m"),
        "ColorSupport::None must preserve bold and reverse attributes, got {no_color_out:?}"
    );

    // 4. Negative control: explicit set_color_support(TrueColor) overrides no-color and emits 38;2.
    bytes.lock().map_err(|_| "writer mutex poisoned")?.clear();
    renderer.set_color_support(ColorSupport::TrueColor);
    assert_eq!(renderer.color_support(), ColorSupport::TrueColor);
    renderer.buffer().draw_text(0, 0, "COLOR BACK!", styled);
    renderer.present()?;

    let color_out =
        String::from_utf8_lossy(&bytes.lock().map_err(|_| "writer mutex poisoned")?.clone())
            .into_owned();
    assert!(
        color_out.contains("\x1b[38;2;255;51;68m"),
        "explicit TrueColor override must emit 24-bit foreground SGR, got {color_out:?}"
    );

    Ok(())
}

/// P25-4 (`anomalyco/opentui` PR #1346):
/// `WrapIndent::Same` indents soft-wrapped continuations to match the logical
/// line's leading indentation across `TextBufferView`, `EditorView`,
/// `TextRenderable`, `CodeRenderable`, and `TextareaRenderable`, keeping paint,
/// selection hit-testing, and visual cursor movement consistent.
#[test]
fn p25_4_wrap_indent_same_for_soft_wrap_continuations() -> TestResult {
    let sample = "    alpha beta gamma";

    // 1. TextBufferView paint + hit-testing with WrapIndent::Same at wrap width 12.
    let buf = TextBuffer::with_text(sample);
    let view = TextBufferView::new(&buf)
        .viewport(0, 0, 12, 4)
        .wrap_mode(WrapMode::Word)
        .wrap_indent(WrapIndent::Same);
    assert_eq!(view.get_wrap_indent(), WrapIndent::Same);
    assert_eq!(view.virtual_line_count(), 3);

    let mut frame = OptimizedBuffer::new(12, 4);
    view.render_to(&mut frame, 0, 0);
    // Row 0: "    alpha" -> 'a' at col 4
    assert_eq!(
        frame.get(4, 0).map(|c| c.content),
        Some(CellContent::Char('a'))
    );
    // Row 1 (continuation): 4-col indent pad, 'b' of "beta" at col 4
    assert_eq!(
        frame.get(4, 1).map(|c| c.content),
        Some(CellContent::Char('b'))
    );
    // Row 2 (continuation): 4-col indent pad, 'g' of "gamma" at col 4
    assert_eq!(
        frame.get(4, 2).map(|c| c.content),
        Some(CellContent::Char('g'))
    );

    // Clicking inside the continuation indent pad (col 1, row 1) resolves to 'b' (offset 10).
    let beta_offset = sample.find("beta").ok_or("missing beta")?;
    assert_eq!(
        view.local_selection_offset(1, 1),
        Some(beta_offset),
        "clicking inside continuation pad must resolve to start of continuation content"
    );
    assert_eq!(
        view.local_selection_offset(5, 1),
        Some(beta_offset + 1),
        "clicking past continuation pad must map offset relative to pad_cols"
    );

    // 2. EditorView visual cursor, click mapping, and visual up/down navigation.
    let mut edit = EditBuffer::new();
    edit.set_text(sample);
    edit.set_cursor_by_offset(beta_offset);
    let mut editor = EditorView::new(edit);
    editor.set_wrap_mode(WrapMode::Word);
    editor.set_wrap_indent(WrapIndent::Same);
    assert_eq!(editor.wrap_indent(), WrapIndent::Same);

    let vc = editor.visual_cursor(12, 4);
    assert_eq!(
        (vc.visual_row, vc.visual_col),
        (1, 4),
        "visual_cursor at continuation start must report painted column 4"
    );
    assert_eq!(
        editor.offset_at_cell(1, 1, 12, 4),
        Some(beta_offset),
        "EditorView::offset_at_cell in continuation pad must land at continuation start"
    );

    // Down from col 0 on row 0 lands at continuation content start ('b'), Up returns to col 0.
    editor.edit_buffer_mut().set_cursor_by_offset(0);
    editor.move_down_visual(12, 4);
    assert_eq!(
        editor.edit_buffer().cursor().offset,
        beta_offset,
        "Down from col 0 onto indented continuation must land at continuation content start"
    );
    editor.move_up_visual(12, 4);
    assert_eq!(
        editor.edit_buffer().cursor().offset,
        0,
        "Up from continuation back to row 0 must restore goal column 0"
    );

    // Down from painted col 5 ('l' in "    alpha") lands at painted col 5 ('e' in "    beta").
    editor.edit_buffer_mut().set_cursor_by_offset(5);
    editor.move_down_visual(12, 4);
    assert_eq!(
        editor.edit_buffer().cursor().offset,
        beta_offset + 1,
        "Down from painted col 5 must stay aligned at painted col 5 on indented continuation"
    );

    // 3. Retained renderables: TextRenderable, TextareaRenderable, and CodeRenderable.
    let mut text_node = TextRenderable::new(
        "indent-text",
        sample,
        RenderableOptions {
            width: Some(12),
            height: Some(4),
            ..Default::default()
        },
    );
    text_node.set_wrap_mode(WrapMode::Word);
    text_node.set_wrap_indent(WrapIndent::Same);
    assert_eq!(text_node.wrap_indent(), WrapIndent::Same);
    let mut text_frame = OptimizedBuffer::new(12, 4);
    text_node.render(&mut text_frame, 0.0);
    assert_eq!(
        text_frame.get(4, 1).map(|c| c.content),
        Some(CellContent::Char('b'))
    );

    let mut textarea = TextareaRenderable::new(
        "indent-ta",
        RenderableOptions {
            width: Some(12),
            height: Some(4),
            ..Default::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: sample.to_owned(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    textarea.set_wrap_mode(WrapMode::Word);
    textarea.set_wrap_indent(WrapIndent::Same);
    assert_eq!(textarea.wrap_indent(), WrapIndent::Same);
    let mut ta_frame = OptimizedBuffer::new(12, 4);
    textarea.render(&mut ta_frame, 0.0);
    assert_eq!(
        ta_frame.get(4, 1).map(|c| c.content),
        Some(CellContent::Char('b'))
    );

    let code_opts = CodeOptions {
        content: sample.to_owned(),
        show_line_numbers: false,
        ..CodeOptions::default()
    };
    let mut code = CodeRenderable::new("indent-code", code_opts);
    code.state.width = Some(12);
    code.state.height = Some(4);
    code.set_wrap_mode(WrapMode::Word);
    code.set_wrap_indent(WrapIndent::Same);
    assert_eq!(code.wrap_indent(), WrapIndent::Same);
    let mut code_frame = OptimizedBuffer::new(12, 4);
    code.render(&mut code_frame, 0.0);
    assert_eq!(
        code_frame.get(4, 1).map(|c| c.content),
        Some(CellContent::Char('b'))
    );

    // 4. Negative controls: WrapIndent::None starts continuation at col 0, and
    // over-indented lines (indent >= wrap_width) fall back to 0 pad without looping.
    let plain_view = TextBufferView::new(&buf)
        .viewport(0, 0, 12, 4)
        .wrap_mode(WrapMode::Word);
    let mut plain_frame = OptimizedBuffer::new(12, 4);
    plain_view.render_to(&mut plain_frame, 0, 0);
    assert_eq!(
        plain_frame.get(0, 1).map(|c| c.content),
        Some(CellContent::Char('b')),
        "negative control: WrapIndent::None must draw continuation at column 0"
    );

    let over_buf = TextBuffer::with_text("          wideword");
    let over_view = TextBufferView::new(&over_buf)
        .viewport(0, 0, 10, 4)
        .wrap_mode(WrapMode::Word)
        .wrap_indent(WrapIndent::Same);
    let mut over_frame = OptimizedBuffer::new(10, 4);
    over_view.render_to(&mut over_frame, 0, 0);
    assert_eq!(over_view.virtual_line_count(), 2);
    assert_eq!(
        over_frame.get(0, 1).map(|c| c.content),
        Some(CellContent::Char('w')),
        "negative control: indent >= wrap_width must fall back to 0 continuation pad"
    );

    // Confirm SelectionBehavior import is exercised explicitly for table cell contracts.
    assert_ne!(SelectionBehavior::Word, SelectionBehavior::Cell);

    Ok(())
}
