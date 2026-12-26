//! Behavioral parity tests for Cycle 4D-1 (#36, #37, #50, #61, #66, #76).

use std::error::Error;
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cellblit::ansi::AnsiWriter;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::{Cell, CellContent};
use cellblit::clock::Clock;
use cellblit::grapheme_pool::GraphemePool;
#[cfg(feature = "terminal-embed")]
use cellblit::input::{
    KeyCode, KeyEvent, KeyModifiers, ParseKeypressOptions, parse_keypress,
};
use cellblit::input::{
    StdinEvent, StdinParser, StdinParserContextPatch, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
};
use cellblit::retained::{
    Renderable, RenderableOptions, TextOptions, TextRenderable, TextareaOptions, TextareaRenderable,
};
#[cfg(feature = "terminal-embed")]
use cellblit::retained::{TerminalDataSource, TerminalOptions, TerminalRenderable};
use cellblit::style::Style;
use cellblit::terminal::{Capabilities, ResponseScanner, Terminal, TerminalResponse};
use cellblit::text::{EditBuffer, ExtmarkKind, TextBuffer, TextBufferView, WrapMode};
use cellblit::unicode::{WidthMethod, set_width_method};

type TestResult = Result<(), Box<dyn Error>>;

static WIDTH_LOCK: Mutex<()> = Mutex::new(());

fn with_global_width_method<T>(method: WidthMethod, f: impl FnOnce() -> T) -> T {
    let _guard = WIDTH_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let previous = cellblit::unicode::width_method();
    set_width_method(method);
    let result = f();
    set_width_method(previous);
    result
}

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn as_string(&self) -> String {
        let guard = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        String::from_utf8_lossy(&guard).into_owned()
    }
}

impl Write for SharedWriter {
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

#[derive(Clone)]
struct ManualClock(Arc<Mutex<Instant>>);

impl ManualClock {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Instant::now())))
    }

    fn advance(&self, delta: Duration) {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += delta;
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        *self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Build a single extended grapheme cluster of exact display width `cells`
/// under `WidthMethod::WcWidth` using `GB9c` Devanagari virama conjuncts.
fn devanagari_conjunct(cells: usize) -> String {
    let mut cluster = String::from("\u{0915}");
    for _ in 1..cells {
        cluster.push_str("\u{094D}\u{0915}");
    }
    cluster
}

/// #36: Clusters up to 16 cells render with head + continuations, clusters
/// wider than 16 cells render as blanks, and OSC 66 explicit-width emission
/// caps `w=` at 7 cells.
#[test]
fn wide_clusters_up_to_16_cells_and_osc66_explicit_width_cap_at_7() -> TestResult {
    with_global_width_method(WidthMethod::WcWidth, || -> TestResult {
        let mut buf = OptimizedBuffer::new(30, 3);
        let six = devanagari_conjunct(6);
        buf.draw_text(0, 0, &six, Style::NONE);
        assert!(buf.get(0, 0).is_some_and(|cell| cell.content.is_grapheme()));
        for col in 1..6 {
            assert!(
                buf.get(col, 0).is_some_and(Cell::is_continuation),
                "column {col} of 6-cell cluster must be a continuation cell"
            );
        }

        let sixteen = devanagari_conjunct(16);
        buf.draw_text(0, 1, &sixteen, Style::NONE);
        assert!(buf.get(0, 1).is_some_and(|cell| cell.content.is_grapheme()));
        for col in 1..16 {
            assert!(
                buf.get(col, 1).is_some_and(Cell::is_continuation),
                "column {col} of 16-cell cluster must be a continuation cell"
            );
        }

        let eighteen = devanagari_conjunct(18);
        buf.draw_text(0, 2, &format!("{eighteen}Z"), Style::NONE);
        assert!(
            buf.get(0, 2)
                .is_some_and(|cell| !cell.content.is_grapheme()),
            "18-cell cluster (>16) must fall back to blanks"
        );
        assert_eq!(
            buf.get(18, 2).and_then(|cell| cell.content.as_char()),
            Some('Z')
        );

        // OSC 66 explicit width: 2 cells -> w=2, 6 cells -> w=6, 8 & 10 cells -> capped at w=7.
        let mut pool = GraphemePool::new();
        let two_cell = String::from("\u{1F468}\u{1F3FB}");
        let six_cell = devanagari_conjunct(6);
        let eight_cell = devanagari_conjunct(8);
        let ten_cell = devanagari_conjunct(10);
        for (label, cluster, expected_width, expected_w) in [
            ("two-cell", two_cell.as_str(), 2_usize, '2'),
            ("six-cell", six_cell.as_str(), 6_usize, '6'),
            ("eight-cell", eight_cell.as_str(), 8_usize, '7'),
            ("ten-cell", ten_cell.as_str(), 10_usize, '7'),
        ] {
            let id = pool.alloc(cluster);
            assert_eq!(
                id.width(),
                expected_width,
                "{label} cluster width should be {expected_width}"
            );
            let cell = Cell {
                content: CellContent::Grapheme(id),
                ..Cell::default()
            };
            let mut out = Vec::new();
            {
                let mut writer = AnsiWriter::new(&mut out);
                assert!(!writer.explicit_width());
                writer.set_explicit_width(true);
                assert!(writer.explicit_width());
                writer.write_cell_with_pool(&cell, &pool);
                writer.flush()?;
            }
            let wire = String::from_utf8_lossy(&out);
            let expected_prefix = format!("\x1b]66;w={expected_w};");
            assert!(
                wire.contains(&expected_prefix) && wire.contains("\x1b\\"),
                "{label} (width={}): expected OSC 66 prefix {expected_prefix:?}, got {wire:?}",
                id.width()
            );

            // Negative control: explicit_width = false emits no OSC 66 sequence.
            let mut raw_out = Vec::new();
            {
                let mut writer = AnsiWriter::new(&mut raw_out);
                writer.write_cell_with_pool(&cell, &pool);
                writer.flush()?;
            }
            let raw_wire = String::from_utf8_lossy(&raw_out);
            assert!(
                !raw_wire.contains("\x1b]66;"),
                "explicit_width=false must not emit OSC 66, got {raw_wire:?}"
            );
        }
        Ok(())
    })
}

/// #37: Appending or inserting text across a grapheme boundary measures,
/// wraps, positions cursor, shifts extmarks, and deletes like a single load.
#[test]
fn split_grapheme_append_and_edit_match_single_load() {
    with_global_width_method(WidthMethod::Unicode, || {
        for (first, second) in [
            ("e", "\u{0301}"),
            ("\u{1F468}", "\u{200D}\u{1F469}\u{200D}\u{1F467}"),
        ] {
            let whole = format!("{first}{second}");

            let mut single = TextBuffer::with_text(&whole);
            single.set_width_method(WidthMethod::Unicode);
            let mut split = TextBuffer::new();
            split.set_width_method(WidthMethod::Unicode);
            split.append(first);
            split.append(second);

            let single_m = TextBufferView::new(&single)
                .wrap_mode(WrapMode::Char)
                .measure_for_dimensions(4, 10);
            let split_m = TextBufferView::new(&split)
                .wrap_mode(WrapMode::Char)
                .measure_for_dimensions(4, 10);
            assert_eq!(
                split_m, single_m,
                "append across grapheme boundary must match single load for {whole:?}"
            );

            let mut edit_single = EditBuffer::with_text(&whole);
            edit_single
                .buffer_mut()
                .set_width_method(WidthMethod::Unicode);
            let single_end = edit_single.buffer().len_chars();
            edit_single.set_cursor_by_offset(single_end);

            let mut edit_split = EditBuffer::new();
            edit_split
                .buffer_mut()
                .set_width_method(WidthMethod::Unicode);
            edit_split
                .buffer_mut()
                .add_extmark(0, 0, "tail", ExtmarkKind::Info, Style::NONE, 0);
            edit_split.insert(first);
            edit_split.insert(second);

            assert_eq!(edit_split.cursor().offset, edit_single.cursor().offset);
            assert_eq!(
                edit_split.get_cursor_position(),
                edit_single.get_cursor_position()
            );
            assert_eq!(edit_split.buffer().extmark_count(), 1);

            edit_split.delete_backward();
            edit_single.delete_backward();
            assert_eq!(edit_split.text(), edit_single.text());
            assert_eq!(edit_split.text(), "");
        }
    });
}

/// #50: Text height is always the wrapped line count under every height mode,
/// including after edits and for `TextareaRenderable`.
#[test]
fn text_and_textarea_measure_full_wrapped_height_unclamped() {
    let text = TextRenderable::with_options(
        "wrapped",
        TextOptions {
            content: "one two three four five".into(),
            wrap_mode: WrapMode::Word,
            renderable: RenderableOptions {
                width: Some(5),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );
    assert_eq!(text.measured_height(5), Some(5));

    let mut textarea = TextareaRenderable::new(
        "area",
        RenderableOptions {
            width: Some(4),
            height: Some(1),
            ..RenderableOptions::default()
        },
        TextareaOptions {
            wrap_mode: WrapMode::Char,
            ..TextareaOptions::default()
        },
    );
    textarea.set_text("abcdefghijkl");
    assert_eq!(textarea.measured_height(4), Some(3));
    textarea.insert("mnop");
    let mut fresh = TextareaRenderable::new(
        "fresh",
        RenderableOptions {
            width: Some(4),
            height: Some(1),
            ..RenderableOptions::default()
        },
        TextareaOptions {
            wrap_mode: WrapMode::Char,
            ..TextareaOptions::default()
        },
    );
    fresh.set_text("abcdefghijklmnop");
    assert_eq!(textarea.measured_height(4), fresh.measured_height(4));
    assert_eq!(textarea.measured_height(4), Some(4));
}

/// #61: Startup queries include DECRPM 2027, scanner consumes it, and
/// DECRPM 2027 + tmux 3.6+ XTVERSION choose `WcWidth` (mode 2027, narrow
/// ambiguous) vs `NoZwj` (non-mode-2027), never `WidthMethod::Unicode` (`width_cjk`).
#[test]
fn decrpm_2027_and_xtversion_drive_width_method() -> TestResult {
    let writer = SharedWriter::default();
    let mut term = Terminal::new(writer.clone());
    term.query_capabilities()?;
    let sent = writer.as_string();
    assert!(
        sent.contains("\x1b[?2027$p"),
        "capability probe must query DECRPM 2027, sent: {sent:?}"
    );

    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"\x1b[?2027;1$yabc");
    assert_eq!(scanned.passthrough, b"abc");
    assert_eq!(
        scanned.responses,
        vec![TerminalResponse::Decrpm {
            mode: 2027,
            value: 1,
        }]
    );

    let mut caps35 = Capabilities::default();
    caps35.tmux = true;
    caps35.apply_query_response("\x1bP>|tmux 3.5a\x1b\\");
    assert_eq!(caps35.width_method, WidthMethod::NoZwj);

    let mut caps36 = Capabilities::default();
    caps36.tmux = true;
    caps36.apply_query_response("\x1bP>|tmux 3.6\x1b\\");
    assert_eq!(caps36.width_method, WidthMethod::WcWidth);
    Ok(())
}

/// #66: Each Kitty keyboard push queries `CSI ? u`, only a reply with
/// disambiguate or report-all confirms it, and confirmed Kitty drops the
/// Escape timeout and splits raw `ESC + a` into Escape then `a`.
#[test]
fn kitty_keyboard_confirmation_drops_escape_timeout_and_splits_raw_esc() -> TestResult {
    let writer = SharedWriter::default();
    let mut term = Terminal::new(writer.clone());
    assert!(!term.kitty_keyboard_confirmed());

    term.enable_kitty_keyboard(5)?;
    assert!(writer.as_string().contains("\x1b[>5u\x1b[?u"));
    assert!(!term.kitty_keyboard_confirmed());

    // WezTerm default / tmux replying flags=0 must NOT confirm.
    assert_eq!(term.feed_capability_input(b"\x1b[?0u"), Vec::<u8>::new());
    assert!(!term.kitty_keyboard_confirmed());

    // A stale CSI ? 5 u without an active pending push must NOT confirm.
    assert_eq!(term.feed_capability_input(b"\x1b[?5u"), Vec::<u8>::new());
    assert!(!term.kitty_keyboard_confirmed());

    // Pushing new flags opens a new confirmation query; flags=1 confirms it.
    term.enable_kitty_keyboard(1)?;
    assert_eq!(term.feed_capability_input(b"\x1b[?1u"), Vec::<u8>::new());
    assert!(term.kitty_keyboard_confirmed());

    // Popping clears confirmation.
    term.disable_kitty_keyboard()?;
    assert!(!term.kitty_keyboard_confirmed());

    // StdinParser with confirmed Kitty and default expect_escape_prefix=false:
    let clock = ManualClock::new();
    let mut confirmed_ctx = StdinParserProtocolContext::default();
    confirmed_ctx.kitty_keyboard_enabled = true;
    confirmed_ctx.kitty_keyboard_confirmed = true;
    confirmed_ctx.expect_escape_prefix = false;
    let mut confirmed = StdinParser::new(
        StdinParserOptions::default()
            .with_clock(Box::new(clock))
            .with_protocol_context(confirmed_ctx),
    );

    // Lone ESC emits immediately with ZERO timeout.
    confirmed.push(b"\x1b");
    let lone = confirmed.read();
    assert!(
        matches!(lone, Some(StdinEvent::Key { ref parsed, .. }) if parsed.name == "escape"),
        "confirmed Kitty must emit lone ESC immediately, got {lone:?}"
    );

    // Raw ESC + 'a' emits Escape then 'a', NOT Alt+a.
    confirmed.push(b"\x1ba");
    let first = confirmed.read();
    let second = confirmed.read();
    assert!(
        matches!(first, Some(StdinEvent::Key { ref parsed, .. }) if parsed.name == "escape" && !parsed.meta),
        "raw ESC + a must emit Escape first, got {first:?}"
    );
    assert!(
        matches!(second, Some(StdinEvent::Key { ref parsed, .. }) if parsed.name == "a" && !parsed.meta),
        "raw ESC + a must emit plain 'a' second, got {second:?}"
    );

    // CSI sequences and Kitty Alt+a still decode cleanly.
    confirmed.push(b"\x1b[97;3u");
    let kitty_alt_a = confirmed.read();
    assert!(
        matches!(kitty_alt_a, Some(StdinEvent::Key { ref parsed, .. }) if parsed.name == "a" && parsed.meta),
        "Kitty Alt+a must still parse cleanly, got {kitty_alt_a:?}"
    );

    // Negative control 1: opt-in expect_escape_prefix keeps timeout and Alt+a grouping.
    let mut prefix_patch = StdinParserContextPatch::default();
    prefix_patch.expect_escape_prefix = Some(true);
    confirmed.update_protocol_context(prefix_patch);
    confirmed.push(b"\x1b");
    assert!(
        confirmed.read().is_none(),
        "expect_escape_prefix must hold lone ESC for timeout"
    );
    confirmed.push(b"a");
    let grouped = confirmed.read();
    assert!(
        matches!(grouped, Some(StdinEvent::Key { ref parsed, .. }) if parsed.name == "a" && parsed.meta),
        "expect_escape_prefix must group ESC + a as Alt+a, got {grouped:?}"
    );

    // Negative control 2: unconfirmed parser holds split confirmation reply across pause.
    let split_clock = ManualClock::new();
    let mut unconfirmed_ctx = StdinParserProtocolContext::default();
    unconfirmed_ctx.private_capability_replies_active = true;
    let mut unconfirmed = StdinParser::new(
        StdinParserOptions::default()
            .with_clock(Box::new(split_clock.clone()))
            .with_protocol_context(unconfirmed_ctx),
    );
    unconfirmed.push(b"\x1b[?");
    split_clock.advance(Duration::from_millis(50));
    unconfirmed.flush_timeout();
    assert!(
        unconfirmed.read().is_none(),
        "split confirmation reply must stay held across pause, not leak as text"
    );
    unconfirmed.push(b"5u");
    let reply = unconfirmed.read();
    assert!(
        matches!(
            reply,
            Some(StdinEvent::Response {
                protocol: StdinResponseProtocol::Csi,
                ref sequence,
                ..
            }) if sequence == b"\x1b[?5u"
        ),
        "completed split confirmation reply must emit as CSI response, got {reply:?}"
    );
    Ok(())
}

/// #76: Embedded terminal encodes legacy `linefeed` (Ctrl+J) and Kitty `Meta+a`
/// as Alt+a across legacy, Kitty keyboard, and `modifyOtherKeys` level 2 child
/// modes, keeping Enter, Ctrl+J, and Ctrl+M distinct.
#[cfg(feature = "terminal-embed")]
#[test]
fn embedded_terminal_encodes_linefeed_ctrl_j_and_meta_a_across_child_modes() -> TestResult {
    let raw_opts = ParseKeypressOptions::default();
    let kitty_opts = ParseKeypressOptions::default().with_kitty_keyboard(true);
    let linefeed = parse_keypress(b"\n", &raw_opts).ok_or("linefeed must parse")?;
    assert_eq!(linefeed.name, "linefeed");
    let enter = parse_keypress(b"\r", &raw_opts).ok_or("return must parse")?;
    let ctrl_m = parse_keypress(b"\x1b[109;5u", &kitty_opts).ok_or("ctrl+m must parse")?;
    let meta_a_parsed = parse_keypress(b"\x1b[97;3u", &kitty_opts).ok_or("meta+a must parse")?;
    let super_a = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::SUPER);
    let meta_a = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::META);

    let replies: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let replies_sink = Arc::clone(&replies);
    let mut child = TerminalRenderable::new(
        "term",
        TerminalOptions {
            on_data: Some(Box::new(move |bytes, source| {
                if source == TerminalDataSource::Response {
                    replies_sink
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(bytes.to_vec());
                }
            })),
            ..TerminalOptions::default()
        },
    )?;

    // 1. Legacy child mode.
    assert_eq!(child.encode_parsed_key(&linefeed), b"\n");
    assert_eq!(child.encode_parsed_key(&enter), b"\r");
    assert_eq!(child.encode_parsed_key(&ctrl_m), b"\r");
    assert_eq!(child.encode_parsed_key(&meta_a_parsed), b"\x1ba");
    assert_eq!(child.encode_key(meta_a), b"\x1ba");

    // 2. Kitty child mode (push flags=1 + query CSI ? u).
    child.write(b"\x1b[>1u\x1b[?u");
    assert_eq!(
        replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .last()
            .map(Vec::as_slice),
        Some(&b"\x1b[?1u"[..])
    );
    assert_eq!(child.encode_parsed_key(&linefeed), b"\x1b[106;5u");
    assert_eq!(child.encode_parsed_key(&enter), b"\r");
    assert_eq!(child.encode_parsed_key(&ctrl_m), b"\x1b[109;5u");
    assert_eq!(child.encode_parsed_key(&meta_a_parsed), b"\x1b[97;3u");
    assert_eq!(child.encode_key(meta_a), b"\x1b[97;3u");
    assert_eq!(child.encode_key(super_a), b"\x1b[97;9u");

    // 3. modifyOtherKeys level 2 child mode (pop Kitty, set modifyOtherKeys=2).
    child.write(b"\x1b[<u\x1b[>4;2m");
    assert_eq!(child.encode_parsed_key(&linefeed), b"\x1b[27;5;106~");
    assert_eq!(child.encode_parsed_key(&enter), b"\r");
    assert_eq!(child.encode_parsed_key(&ctrl_m), b"\x1b[27;5;109~");
    assert_eq!(child.encode_parsed_key(&meta_a_parsed), b"\x1b[27;3;97~");
    assert_eq!(child.encode_key(meta_a), b"\x1b[27;3;97~");
    assert_eq!(child.encode_key(super_a), b"\x1b[27;9;97~");
    Ok(())
}
