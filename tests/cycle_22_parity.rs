//! Cycle 22 upstream parity tests for `anomalyco/opentui` `v0.9.14..v0.9.17+19`
//! (`7a04471b..5cbcc059`):
//! - `#2268`: keep Kitty Unicode placeholder cells (`U+10EEEE`) out of
//!   translucent foreground blending and OSC 66 explicit-width wrapping.
//! - `#2266`, `#2267`, `#2283`: OSC 7577 Program Resume Protocol rev 0.6
//!   wire encoding, validation, token redaction, and `Terminal`/`Renderer`/
//!   `CliRenderer` lifecycle.
//! - `#2275`: prefer Sixel over Kitty graphics in `xterm.js` under `Auto`
//!   selection while keeping explicit `Kitty` overrides intact.
//! - `#2277`: keep WSL clipboard writes and clears off X11 (`xclip`/`xsel`)
//!   while keeping X11 available for WSL reads and native Linux writes.
//! - `#2109`: keep closing punctuation attached to preceding text/punctuation
//!   during line wrapping.
//! - `#2289`: paint captured stdout snapshot rows in the terminal's default
//!   foreground (`CellColorIntent::Default`) instead of literal white.
//! - `#2239`: report focus capability across modern terminals and expose
//!   opt-in `Renderer`/`CliRenderer` focus reporting wrappers.

use std::io;
use std::sync::{Arc, Mutex};

use cellblit::ansi::AnsiWriter;
use cellblit::cell::{Cell, CellColorIntent, CellContent, GraphemeId};
use cellblit::color::Rgba;
use cellblit::retained::{
    CliRenderer, CliRendererConfig, stdout_snapshot_commit, write_commit,
};
use cellblit::style::Style;
use cellblit::terminal::{Capabilities, ImageRenderProtocol, Terminal};
use cellblit::text::{TextBuffer, TextBufferView, WrapMode};
use cellblit::unicode::{
    allows_wrap_break_between, find_wrap_position, is_line_closing_punctuation,
};
use cellblit::{
    OptimizedBuffer, ProgramResume, ProgramResumeError, Renderer, RendererOptions,
    program_resume_clear, program_resume_report, validate_program_resume,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn take_string(&self) -> String {
        let mut guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bytes = std::mem::take(&mut *guard);
        drop(guard);
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

impl io::Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn c22_1_kitty_placeholder_fg_preserved_under_translucent_blend_and_skips_osc66() -> TestResult {
    let image_id_fg = Rgba::from_rgb_u8(0, 0, 42);
    let placeholder = "\u{10EEEE}\u{0305}\u{0305}";

    // 1. Pooled grapheme Kitty placeholder + normal glyph side-by-side under set_blended,
    //    fill_rect, and draw_buffer_region translucent overlays.
    let mut buf = OptimizedBuffer::new(4, 1);
    buf.draw_text(0, 0, placeholder, Style::fg(image_id_fg));
    buf.set(1, 0, Cell::new('\u{10EEEE}', Style::fg(image_id_fg)));
    buf.set(2, 0, Cell::new('A', Style::fg(image_id_fg)));
    buf.draw_text(3, 0, placeholder, Style::fg(image_id_fg));

    let translucent_red = Rgba::new(1.0, 0.0, 0.0, 0.5);
    let overlay_empty = Cell::clear(translucent_red);
    buf.set_blended(0, 0, overlay_empty);
    buf.set_blended(1, 0, overlay_empty);
    buf.set_blended(2, 0, overlay_empty);

    let pooled_cell = buf.get(0, 0).ok_or("missing pooled placeholder cell")?;
    let bare_cell = buf.get(1, 0).ok_or("missing bare placeholder cell")?;
    let normal_cell = buf.get(2, 0).ok_or("missing normal control cell")?;

    assert_eq!(
        pooled_cell.fg, image_id_fg,
        "translucent empty overlay via set_blended must not corrupt pooled Kitty placeholder fg (image id)"
    );
    assert_eq!(
        bare_cell.fg, image_id_fg,
        "translucent empty overlay via set_blended must not corrupt bare U+10EEEE fg"
    );
    assert_ne!(
        normal_cell.fg, image_id_fg,
        "negative control: normal glyph fg must still blend under translucent overlay"
    );

    // fill_rect translucent tint must also keep placeholder fg intact.
    buf.fill_rect(0, 0, 2, 1, translucent_red);
    assert_eq!(
        buf.get(0, 0).ok_or("missing cell 0")?.fg,
        image_id_fg,
        "translucent fill_rect must keep pooled Kitty placeholder fg intact"
    );
    assert_eq!(
        buf.get(1, 0).ok_or("missing cell 1")?.fg,
        image_id_fg,
        "translucent fill_rect must keep bare U+10EEEE fg intact"
    );

    // draw_buffer_region translucent overlay must also keep placeholder fg intact.
    let mut overlay_buf = OptimizedBuffer::new(1, 1);
    overlay_buf.set(0, 0, overlay_empty);
    buf.draw_buffer_region(3, 0, &overlay_buf, 0, 0, 1, 1, true);
    assert_eq!(
        buf.get(3, 0).ok_or("missing cell 3")?.fg,
        image_id_fg,
        "translucent draw_buffer_region must keep pooled Kitty placeholder fg intact"
    );

    // Negative control: opaque overlay replaces the placeholder cell's fg.
    let opaque_blue = Cell::clear(Rgba::from_rgb_u8(0, 0, 200));
    buf.set_blended(3, 0, opaque_blue);
    assert_ne!(
        buf.get(3, 0).ok_or("missing cell 3 after opaque")?.fg,
        image_id_fg,
        "negative control: opaque overlay must replace placeholder cell"
    );

    // 2. AnsiWriter explicit-width (OSC 66) must never wrap a Kitty placeholder,
    //    even if a grapheme carries width >= 2.
    let mut out = Vec::new();
    let mut writer = AnsiWriter::new(&mut out);
    writer.set_explicit_width(true);
    let mut pool = cellblit::GraphemePool::new();
    let base_placeholder_id = pool.alloc(placeholder);
    let wide_placeholder_id = GraphemeId::new(base_placeholder_id.pool_id(), 2);
    let placeholder_cell = Cell {
        content: CellContent::Grapheme(wide_placeholder_id),
        fg: image_id_fg,
        ..Cell::default()
    };
    writer.write_cell_with_pool(&placeholder_cell, &pool);
    writer.flush()?;
    let wire = String::from_utf8_lossy(&out);
    assert!(
        wire.contains(placeholder),
        "Kitty placeholder bytes must still be emitted"
    );
    assert!(
        !wire.contains("\x1b]66;w="),
        "Kitty placeholder must never be wrapped in OSC 66: {wire:?}"
    );

    // Negative control: a regular wide multi-codepoint grapheme still uses OSC 66.
    let mut emoji_out = Vec::new();
    let mut emoji_writer = AnsiWriter::new(&mut emoji_out);
    emoji_writer.set_explicit_width(true);
    let base_emoji_id = pool.alloc("\u{1F468}\u{200D}\u{1F4BB}");
    let emoji_id = GraphemeId::new(base_emoji_id.pool_id(), 2);
    let emoji_cell = Cell {
        content: CellContent::Grapheme(emoji_id),
        ..Cell::default()
    };
    emoji_writer.write_cell_with_pool(&emoji_cell, &pool);
    emoji_writer.flush()?;
    let emoji_wire = String::from_utf8_lossy(&emoji_out);
    assert!(
        emoji_wire.contains("\x1b]66;w=2;"),
        "negative control: normal wide grapheme must still emit OSC 66: {emoji_wire:?}"
    );
    Ok(())
}

#[test]
fn c22_2_osc_7577_program_resume_wire_validation_and_lifecycle() -> TestResult {
    let token = "secret-token-xyz";
    let report = ProgramResume {
        token,
        pid: 42,
        time: 1_700_000_000,
        argv: &["lifecycle", "--app"],
        cwd: "/tmp/work",
        clear: false,
    };

    // Debug formatting must never disclose the token.
    let debug_text = format!("{report:?}");
    assert!(
        !debug_text.contains(token),
        "Debug output must redact OSC7577_TOKEN: {debug_text}"
    );

    // Exact OSC 7577 rev 0.6 wire output and independent SHA-256 vector.
    let expected_report = "\x1b]7577;pid=42:time=1700000000:argv=bGlmZWN5Y2xl,LS1hcHA=:cwd=L3RtcC93b3Jr:mac=445e59b077f70929305c2831a4f064f487c13313f900aba18c53dcf7292775cb\x1b\\";
    let wire = program_resume_report(&report)?;
    assert_eq!(wire, expected_report);
    assert!(
        !wire.contains(token),
        "wire sequence must never contain the raw token"
    );

    let expected_clear = "\x1b]7577;pid=42:time=1700000001:clear=1:mac=205a18130629bee331365dffc7d2b51950dde62ec081c9e2cb3c103c9f467916\x1b\\";
    let clear_wire = program_resume_clear(token, 42, 1_700_000_001)?;
    assert_eq!(clear_wire, expected_clear);

    // Negative controls: protocol validation rejects every forbidden shape.
    assert_eq!(
        validate_program_resume(&ProgramResume {
            token: "",
            ..report
        }),
        Err(ProgramResumeError::EmptyToken)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume { pid: 0, ..report }),
        Err(ProgramResumeError::ZeroPid)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume { time: 0, ..report }),
        Err(ProgramResumeError::ZeroTime)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &[],
            ..report
        }),
        Err(ProgramResumeError::EmptyArgv)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &["./lifecycle"],
            ..report
        }),
        Err(ProgramResumeError::InvalidCommand)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &["-flag"],
            ..report
        }),
        Err(ProgramResumeError::InvalidCommand)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            cwd: "relative/dir",
            ..report
        }),
        Err(ProgramResumeError::RelativeCwd)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &["cmd", "bad\x1barg"],
            ..report
        }),
        Err(ProgramResumeError::ControlCharacter)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &["cmd"],
            cwd: "",
            clear: true,
            ..report
        }),
        Err(ProgramResumeError::ArgvWithClear)
    );
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &[],
            cwd: "/tmp",
            clear: true,
            ..report
        }),
        Err(ProgramResumeError::CwdWithClear)
    );
    let many: Vec<&str> = std::iter::repeat_n("a", 65).collect();
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &many,
            cwd: "",
            ..report
        }),
        Err(ProgramResumeError::TooManyArgs)
    );
    let huge = "x".repeat(1600);
    assert_eq!(
        validate_program_resume(&ProgramResume {
            argv: &["cmd", &huge],
            cwd: "",
            ..report
        }),
        Err(ProgramResumeError::SequenceTooLong)
    );

    // Terminal / Renderer / CliRenderer lifecycle.
    let sink = SharedWriter::default();
    let mut term = Terminal::new(sink.clone());
    assert!(
        !term.set_program_resume_at(
            &["lifecycle", "--app"],
            Some("/tmp/work"),
            42,
            1_700_000_000
        )?,
        "without token, set_program_resume must return Ok(false)"
    );
    assert_eq!(sink.take_string(), "");

    term.set_program_resume_token(token);
    assert!(term.set_program_resume_at(
        &["lifecycle", "--app"],
        Some("/tmp/work"),
        42,
        1_700_000_000
    )?);
    assert_eq!(sink.take_string(), expected_report);

    // Invalid command clears stored terminal record and returns InvalidInput.
    let err = term.set_program_resume_at(&["./relative"], None, 42, 1_700_000_001);
    assert!(err.is_err(), "relative command must fail validation");
    let invalid_wire = sink.take_string();
    assert!(
        invalid_wire.contains("\x1b]7577;") && invalid_wire.contains(":clear=1:"),
        "invalid report must emit OSC 7577 clear=1: {invalid_wire:?}"
    );

    // Set again, then cleanup must NOT clear OSC 7577 (survives signals/errors).
    assert!(term.set_program_resume_at(&["lifecycle"], None, 42, 1_700_000_002)?);
    let _ = sink.take_string();
    term.cleanup()?;
    let cleanup_wire = sink.take_string();
    assert!(
        !cleanup_wire.contains("\x1b]7577;"),
        "cleanup must never clear OSC 7577 automatically: {cleanup_wire:?}"
    );

    // Explicit clear emits clear=1.
    assert!(term.clear_program_resume_at(42, 1_700_000_001)?);
    assert_eq!(sink.take_string(), expected_clear);

    // Renderer & CliRenderer wrappers (terminal-backed + headless negative control).
    let r_sink = SharedWriter::default();
    let mut renderer =
        Renderer::new_with_writer(20, 4, RendererOptions::default(), Box::new(r_sink.clone()))?;
    let _ = r_sink.take_string();
    renderer.set_program_resume_token(token);
    assert!(renderer.set_program_resume(&["app", "--run"], None)?);
    let r_wire = r_sink.take_string();
    assert!(
        r_wire.starts_with("\x1b]7577;pid=") && r_wire.contains(":argv="),
        "Renderer::set_program_resume must emit OSC 7577: {r_wire:?}"
    );
    assert!(renderer.clear_program_resume()?);
    let r_clear = r_sink.take_string();
    assert!(
        r_clear.contains(":clear=1:"),
        "Renderer clear must emit clear=1"
    );

    let mut headless = CliRenderer::from_config_headless(CliRendererConfig::default());
    headless.set_program_resume_token(token);
    assert!(
        !headless.set_program_resume(&["app"], None)?,
        "headless CliRenderer must return Ok(false)"
    );
    assert!(!headless.clear_program_resume()?);
    Ok(())
}

#[test]
fn c22_3_xterm_js_prefers_sixel_over_kitty_in_auto_mode() -> TestResult {
    let mut xterm_js = Capabilities::default();
    xterm_js.unicode = true;
    xterm_js.sixel = true;
    xterm_js.apply_query_response("\x1bP>|xterm.js(5.5.0)\x1b\\");
    xterm_js.apply_query_response("\x1b_Gi=31;OK\x1b\\");

    assert!(xterm_js.kitty_graphics, "Kitty reply was still recorded");
    assert_eq!(
        xterm_js.image_render_protocol(),
        ImageRenderProtocol::Sixel,
        "xterm.js must prefer Sixel over Kitty graphics in auto selection"
    );

    let mut xterm_js_no_sixel = xterm_js.clone();
    xterm_js_no_sixel.sixel = false;
    assert_eq!(
        xterm_js_no_sixel.image_render_protocol(),
        ImageRenderProtocol::HalfBlock,
        "xterm.js without Sixel must fall back to HalfBlock rather than Kitty"
    );

    // Negative control: real Kitty still prefers Kitty over Sixel.
    let mut kitty = Capabilities::default();
    kitty.unicode = true;
    kitty.sixel = true;
    kitty.apply_query_response("\x1bP>|kitty(0.40.0)\x1b\\");
    kitty.apply_query_response("\x1b_Gi=31;OK\x1b\\");
    assert_eq!(
        kitty.image_render_protocol(),
        ImageRenderProtocol::Kitty,
        "negative control: real kitty must keep Kitty graphics priority"
    );

    #[cfg(feature = "image")]
    {
        use cellblit::{ImageProtocol, resolve_image_protocol};

        assert_eq!(
            resolve_image_protocol(ImageProtocol::Auto, Some(&xterm_js), true),
            ImageProtocol::Sixel,
            "Auto image protocol on xterm.js with Sixel + pixel resolution must choose Sixel"
        );
        assert_eq!(
            resolve_image_protocol(ImageProtocol::Auto, Some(&xterm_js), false),
            ImageProtocol::Blocks,
            "Auto image protocol on xterm.js without pixel resolution must choose Blocks"
        );
        assert_eq!(
            resolve_image_protocol(ImageProtocol::Kitty, Some(&xterm_js), true),
            ImageProtocol::Kitty,
            "negative control: explicit Kitty override must remain respected on xterm.js"
        );
        assert_eq!(
            resolve_image_protocol(ImageProtocol::Auto, Some(&kitty), true),
            ImageProtocol::Kitty,
            "negative control: Auto on kitty must still choose Kitty"
        );
    }
    Ok(())
}

#[cfg(feature = "host-clipboard")]
#[test]
fn c22_4_wsl_clipboard_writes_and_clears_avoid_x11() -> TestResult {
    use cellblit::{
        ClipboardSelection, resolve_linux_backend_order, resolve_linux_write_backend_order,
    };

    let wsl_clipboard_writes = resolve_linux_write_backend_order(
        Some("wayland-0"),
        Some(":0"),
        true,
        ClipboardSelection::Clipboard,
    );
    assert_eq!(wsl_clipboard_writes, vec!["wl-clipboard", "wsl"]);
    assert!(
        !wsl_clipboard_writes.contains(&"xclip") && !wsl_clipboard_writes.contains(&"xsel"),
        "WSL clipboard writes must never fall back to X11 (microsoft/wslg#1519)"
    );

    let wsl_primary_writes = resolve_linux_write_backend_order(
        Some("wayland-0"),
        Some(":0"),
        true,
        ClipboardSelection::Primary,
    );
    assert_eq!(wsl_primary_writes, vec!["wl-clipboard"]);

    let wsl_x11_only_writes =
        resolve_linux_write_backend_order(None, Some(":0"), true, ClipboardSelection::Primary);
    assert!(
        wsl_x11_only_writes.is_empty(),
        "WSL primary write with only DISPLAY must stay off X11"
    );

    // Negative controls: WSL reads still allow X11, and non-WSL Linux writes still allow X11.
    let wsl_reads = resolve_linux_backend_order(
        Some("wayland-0"),
        Some(":0"),
        true,
        ClipboardSelection::Clipboard,
    );
    assert!(
        wsl_reads.contains(&"xclip") && wsl_reads.contains(&"xsel"),
        "negative control: WSL reads may still use X11"
    );

    let linux_writes = resolve_linux_write_backend_order(
        Some("wayland-0"),
        Some(":0"),
        false,
        ClipboardSelection::Clipboard,
    );
    assert_eq!(linux_writes, vec!["wl-clipboard", "xclip", "xsel"]);
    Ok(())
}

#[test]
fn c22_5_closing_punctuation_stays_attached_when_wrapping() -> TestResult {
    assert!(is_line_closing_punctuation(','));
    assert!(is_line_closing_punctuation(')'));
    assert!(is_line_closing_punctuation('。'));
    assert!(is_line_closing_punctuation('”'));
    assert!(
        !is_line_closing_punctuation('a'),
        "negative control: letters are not closing punctuation"
    );
    assert!(
        !is_line_closing_punctuation('-'),
        "negative control: ASCII hyphen is not closing punctuation"
    );
    assert!(
        !is_line_closing_punctuation('\u{00AD}'),
        "negative control: soft hyphen is not closing punctuation"
    );

    // Upstream PR #2109 exact case: `Hello (new World), ww` at width 17 must not leave `,` on line 2.
    let sample = "Hello (new World), ww";
    let pos = find_wrap_position(sample, 17, 4).ok_or("expected wrap position")?;
    let tail = sample[pos..].trim_start();
    assert!(
        !tail.starts_with(','),
        "continuation must not start with closing punctuation ',': split at {pos} -> tail={tail:?}"
    );

    // CJK closing punctuation followed by another closing punctuation must not break between them.
    assert!(
        !allows_wrap_break_between("）", ","),
        "must not break between '）' and ','"
    );
    assert!(
        !allows_wrap_break_between("」", "。"),
        "must not break between '」' and '。'"
    );
    assert!(
        allows_wrap_break_between("）", "次"),
        "negative control: break after closing punctuation before normal CJK char stays allowed"
    );

    // TextBufferView word wrap keeps ',' attached to `」` instead of starting line 2 with `,`.
    let buffer = TextBuffer::with_text("「世界」, テスト");
    let view = TextBufferView::new(&buffer)
        .wrap_mode(WrapMode::Word)
        .wrap_width(6);
    let mut tv_buf = OptimizedBuffer::new(6, 4);
    view.render_to(&mut tv_buf, 0, 0);
    let mut tv_row1 = String::new();
    for x in 0..6 {
        if let Some(cell) = tv_buf.get(x, 1)
            && let CellContent::Char(ch) = cell.content
        {
            tv_row1.push(ch);
        }
    }
    assert!(
        !tv_row1.trim_start().starts_with(','),
        "TextBufferView continuation row must not start with ',': tv_row1={tv_row1:?}"
    );

    #[cfg(feature = "markdown")]
    {
        use cellblit::markdown::{MarkdownRenderer, MarkdownStyle};

        let mut md_buf = OptimizedBuffer::new(17, 4);
        let mut renderer = MarkdownRenderer::new(MarkdownStyle::default());
        let _ = renderer.render_to(&mut md_buf, 0, 0, "Hello (new World), ww");
        let mut row1 = String::new();
        for x in 0..17 {
            if let Some(cell) = md_buf.get(x, 1)
                && let CellContent::Char(ch) = cell.content
            {
                row1.push(ch);
            }
        }
        assert!(
            !row1.trim_start().starts_with(','),
            "Markdown continuation row must not start with ',': row1={row1:?}"
        );
    }
    Ok(())
}

#[test]
fn c22_6_captured_stdout_paints_in_default_terminal_foreground() -> TestResult {
    let commit = stdout_snapshot_commit("hello", true, 80);
    for x in 0..5 {
        let cell = commit.snapshot.get(x, 0).ok_or("missing snapshot cell")?;
        assert_eq!(
            cell.fg_intent,
            CellColorIntent::Default,
            "captured stdout cell {x} must use default terminal foreground, not literal white"
        );
    }

    let mut out = Vec::new();
    let mut writer = AnsiWriter::new(&mut out);
    let _ = write_commit(&mut writer, &commit, 0, 80);
    writer.flush()?;
    let wire = String::from_utf8_lossy(&out);
    assert!(
        wire.contains("hello"),
        "captured stdout text must be written"
    );
    assert!(
        !wire.contains("38;2;255;255;255"),
        "captured stdout must not paint literal white on light terminals: {wire:?}"
    );

    // Negative control: an explicit white cell still emits RGB white.
    let mut white_out = Vec::new();
    let mut white_writer = AnsiWriter::new(&mut white_out);
    white_writer.write_cell(&Cell::new('h', Style::fg(Rgba::WHITE)));
    white_writer.flush()?;
    let white_wire = String::from_utf8_lossy(&white_out);
    assert!(
        white_wire.contains("38;2;255;255;255"),
        "negative control: explicit Rgba::WHITE cell must still emit 38;2;255;255;255"
    );
    Ok(())
}

#[test]
fn c22_7_focus_reporting_capability_and_opt_in_renderer_wrappers() -> TestResult {
    // Default stays conservative; DECRPM 1004 reply turns focus on and denial does not strip it.
    let mut caps = Capabilities::default();
    assert!(
        !caps.focus,
        "negative control: Capabilities::default() stays conservative"
    );
    caps.apply_query_response("\x1b[?1004;2$y");
    assert!(caps.focus, "DECRPM 1004 enabled/reset must set caps.focus");
    caps.apply_query_response("\x1b[?1004;0$y");
    assert!(
        caps.focus,
        "unanswered DECRPM 1004 must not clear caps.focus (Konsole/Zellij/mosh)"
    );

    // Renderer opt-in focus reporting wrappers emit DECSET/DECRST 1004 idempotently.
    let sink = SharedWriter::default();
    let mut renderer =
        Renderer::new_with_writer(20, 4, RendererOptions::default(), Box::new(sink.clone()))?;
    assert!(!renderer.focus_reporting_enabled());
    let _ = sink.take_string();

    renderer.enable_focus_reporting()?;
    assert!(renderer.focus_reporting_enabled());
    renderer.enable_focus_reporting()?;
    let enable_wire = sink.take_string();
    assert_eq!(
        enable_wire.matches("\x1b[?1004h").count(),
        1,
        "enable_focus_reporting must emit DECSET 1004 once: {enable_wire:?}"
    );

    renderer.disable_focus_reporting()?;
    assert!(!renderer.focus_reporting_enabled());
    let disable_wire = sink.take_string();
    assert_eq!(
        disable_wire.matches("\x1b[?1004l").count(),
        1,
        "disable_focus_reporting must emit DECRST 1004 once: {disable_wire:?}"
    );

    // Headless CliRenderer negative control succeeds without enabling focus reporting.
    let mut headless = CliRenderer::from_config_headless(CliRendererConfig::default());
    headless.enable_focus_reporting()?;
    assert!(!headless.focus_reporting_enabled());
    headless.disable_focus_reporting()?;
    Ok(())
}
