//! Cycle 24 Parity+ end-to-end verification tests.
//!
//! Covers:
//! - P24-1: Terminate OSC 52 with BEL (`\x07`) across direct, tmux, and screen outputs
//!   (`anomalyco/opentui` PR #2263).
//! - P24-2: Keep grapheme clusters whole when `InputRenderable` cuts to `max_length`
//!   (`anomalyco/opentui` PR #2133).
//! - P24-3: Preserve shifted text and Kitty alternate/associated text in embedded
//!   `TerminalRenderable` (`anomalyco/opentui` PR #2187).
//! - P24-4: Suppress `EIO` error logging when leaving raw mode / cleaning up a hung-up
//!   terminal while preserving logging for non-hangup failures (`anomalyco/opentui` PR #2194).
//! - P24-5: Style and color box border sides separately with mixed Unicode single/double
//!   and light/heavy corner joins (`anomalyco/opentui` PR #2114 / #2115).

use std::error::Error;
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cellblit::buffer::{
    BorderSides, BorderStyle, BoxCorner, BoxSideColors, BoxSideStyles, BoxSides, box_corner_char,
};
use cellblit::retained::{
    BoxBorderStyle, BoxRenderable, BoxWidgetOptions, InputOptions, InputRenderable, Renderable,
    RenderableOptions,
};
use cellblit::terminal::{ClipboardTarget, Terminal, is_hangup_restore_error};
use cellblit::{CellContent, OptimizedBuffer, Rgba};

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

/// P24-1 (`anomalyco/opentui` PR #2263):
/// OSC 52 clipboard writes and clears terminate with BEL (`\x07`) everywhere
/// (direct, tmux passthrough, and GNU screen) so long payloads do not hang
/// Konsole/Yakuake/Deepin 256-byte token buffers.
#[test]
fn p24_1_osc52_terminates_with_bel_everywhere() -> TestResult {
    // 1. Direct terminal write (>200 UTF-8 bytes) and clear end with BEL (\x07), never ST.
    let direct_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut direct = Terminal::new(SharedWriter(Arc::clone(&direct_buf)));
    let long_payload = "A".repeat(240);
    direct.write_clipboard(ClipboardTarget::Clipboard, &long_payload)?;
    let bytes = direct_buf
        .lock()
        .map_err(|_| "direct mutex poisoned")?
        .clone();
    assert!(
        bytes.starts_with(b"\x1b]52;c;"),
        "expected OSC 52 header, got {:?}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(
        bytes.ends_with(b"\x07"),
        "direct OSC 52 must terminate with BEL (0x07), got tail {:?}",
        &bytes[bytes.len().saturating_sub(8)..]
    );
    assert!(
        !bytes.ends_with(b"\x1b\\"),
        "direct OSC 52 must not terminate with ST (ESC \\)"
    );

    // 2. tmux passthrough wraps BEL-terminated OSC 52 inside DCS tmux envelope.
    let tmux_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut tmux = Terminal::new(SharedWriter(Arc::clone(&tmux_buf)));
    tmux.capabilities_mut().tmux = true;
    tmux.write_clipboard(ClipboardTarget::Primary, "hello")?;
    let tmux_bytes = tmux_buf.lock().map_err(|_| "tmux mutex poisoned")?.clone();
    assert_eq!(
        tmux_bytes, b"\x1bPtmux;\x1b\x1b]52;p;aGVsbG8=\x07\x1b\\",
        "tmux passthrough must wrap BEL-terminated OSC 52 without extra inner ST"
    );

    // 3. GNU screen passthrough also terminates OSC 52 with BEL.
    let screen_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut screen = Terminal::new(SharedWriter(Arc::clone(&screen_buf)));
    screen.capabilities_mut().screen = true;
    screen.clear_clipboard(ClipboardTarget::Clipboard)?;
    let screen_bytes = screen_buf
        .lock()
        .map_err(|_| "screen mutex poisoned")?
        .clone();
    assert_eq!(screen_bytes, b"\x1bP\x1b]52;c;\x07\x1b\\");

    // Negative control: empty clear still ends with BEL directly.
    let clear_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let mut clear_term = Terminal::new(SharedWriter(Arc::clone(&clear_buf)));
    clear_term.clear_clipboard(ClipboardTarget::Clipboard)?;
    let clear_bytes = clear_buf
        .lock()
        .map_err(|_| "clear mutex poisoned")?
        .clone();
    assert_eq!(clear_bytes, b"\x1b]52;c;\x07");

    Ok(())
}

/// P24-2 (`anomalyco/opentui` PR #2133):
/// `InputRenderable` preserves whole grapheme clusters when enforcing
/// `max_length` in constructor, `set_text`, `set_max_length`, `insert`, and
/// `commit_ime_text`.
#[test]
fn p24_2_input_max_length_preserves_grapheme_clusters() -> TestResult {
    // 1. Constructor drops a cluster that would be split rather than bisecting it.
    let flag = InputRenderable::new(
        "flag",
        RenderableOptions::default(),
        InputOptions {
            value: "a🇺🇸".to_owned(), // 3 chars: 'a' (1) + U+1F1FA U+1F1F8 (2)
            max_length: Some(2),
            ..Default::default()
        },
    );
    assert_eq!(
        flag.plain_text(),
        "a",
        "cutting a flag emoji at max_length=2 must drop the whole flag instead of keeping half"
    );

    let accent = InputRenderable::new(
        "accent",
        RenderableOptions::default(),
        InputOptions {
            value: "ae\u{0301}".to_owned(), // 'a' + ('e' + combining acute)
            max_length: Some(2),
            ..Default::default()
        },
    );
    assert_eq!(
        accent.plain_text(),
        "a",
        "cutting combining mark at max_length=2 must drop `e\\u{{0301}}` whole instead of stripping the accent"
    );

    let skin = InputRenderable::new(
        "skin",
        RenderableOptions::default(),
        InputOptions {
            value: "ab👍🏽".to_owned(), // 'a' + 'b' + thumbs-up (2 chars) = 4 chars
            max_length: Some(3),
            ..Default::default()
        },
    );
    assert_eq!(
        skin.plain_text(),
        "ab",
        "cutting skin-tone emoji at max_length=3 must not drop the modifier alone"
    );

    let family = InputRenderable::new(
        "family",
        RenderableOptions::default(),
        InputOptions {
            value: "a👨‍👩‍👧‍👦".to_owned(), // 'a' (1) + ZWJ family (7 chars)
            max_length: Some(5),
            ..Default::default()
        },
    );
    assert_eq!(
        family.plain_text(),
        "a",
        "cutting a ZWJ sequence must never leave a dangling ZWJ or partial family"
    );

    // 2. insert() and commit_ime_text() refuse to bisect an incoming cluster.
    let mut live = InputRenderable::new(
        "live",
        RenderableOptions::default(),
        InputOptions {
            value: "a".to_owned(),
            max_length: Some(2),
            ..Default::default()
        },
    );
    let inserted = live.insert("🇺🇸");
    assert_eq!(
        inserted, 0,
        "inserting a 2-char flag into 1 remaining char must accept 0 chars"
    );
    assert_eq!(live.plain_text(), "a");

    // Exact fit accepts the whole flag cluster cleanly (a=1 + 🇺🇸=4 UTF-16 code units = 5).
    live.set_max_length(Some(5));
    assert_eq!(live.insert("🇺🇸"), 2);
    assert_eq!(live.plain_text(), "a🇺🇸");

    // IME commit with 1 remaining UTF-16 unit also refuses to split a 4-unit emoji cluster.
    live.set_max_length(Some(6));
    assert_eq!(live.commit_ime_text("👍🏽"), 0);
    assert_eq!(live.plain_text(), "a🇺🇸");

    // 3. Shrinking set_max_length() drops the whole trailing cluster instead of splitting it.
    live.set_max_length(Some(2));
    assert_eq!(live.plain_text(), "a");

    // 4. set_text() also preserves whole clusters.
    live.set_text("ae\u{0301}");
    assert_eq!(live.plain_text(), "a");

    // Negative control: exact-length cluster fits completely when limit allows it.
    live.set_max_length(Some(3));
    live.set_text("ae\u{0301}");
    assert_eq!(live.plain_text(), "ae\u{0301}");

    Ok(())
}

/// P24-3 (`anomalyco/opentui` PR #2187):
/// Embedded `TerminalRenderable` preserves shifted text in Kitty disambiguate
/// mode (`flags = 1`) and emits shifted alternate + associated text in full
/// Kitty mode (`CSI 112:80;2;80u`), while keeping `Ctrl+Shift` text-free.
#[cfg(feature = "terminal-embed")]
#[test]
fn p24_3_embedded_terminal_preserves_shifted_kitty_text() -> TestResult {
    use cellblit::input::{
        KeyCode, KeyEvent, KeyModifiers, ParseKeypressOptions, parse_keypress,
    };
    use cellblit::retained::{TerminalOptions, TerminalRenderable};

    let mut term = TerminalRenderable::new(
        "kitty-shift-term",
        TerminalOptions {
            cols: Some(20),
            rows: Some(4),
            ..TerminalOptions::default()
        },
    )?;

    // 1. Kitty disambiguate only (`CSI > 1 u`): shifted printable keys send literal shifted text.
    term.write("\x1b[>1u");

    let parsed_shift_p =
        parse_keypress(b"P", &ParseKeypressOptions::default()).ok_or("failed to parse Shift+P")?;
    assert_eq!(
        term.encode_parsed_key(&parsed_shift_p),
        b"P",
        "ParsedKey Shift+P in Kitty disambiguate mode must send literal `P`, not `p` or `CSI 112;2u`"
    );

    let kitty_opts = ParseKeypressOptions::default().with_kitty_keyboard(true);
    let parsed_shift_bang = parse_keypress(b"\x1b[49:33;2u", &kitty_opts)
        .ok_or("failed to parse Kitty Shift+1 (`!`)")?;
    assert_eq!(
        term.encode_parsed_key(&parsed_shift_bang),
        b"!",
        "ParsedKey Shift+1 (`!`) in Kitty disambiguate mode must send literal `!`"
    );

    let shift_space = KeyEvent::new(KeyCode::Char(' '), KeyModifiers::SHIFT);
    assert_eq!(
        term.encode_key(shift_space),
        b" ",
        "Shift+Space in Kitty disambiguate mode must send literal space"
    );

    // 2. Full Kitty mode: disambiguate(1) | alternates(4) | report_all(8) | report_text(16) = 29.
    term.write("\x1b[=29;1u");

    assert_eq!(
        term.encode_key(KeyEvent::new(KeyCode::Char('P'), KeyModifiers::SHIFT)),
        b"\x1b[112:80;2;80u",
        "Shift+P with report_all+alternates+text must emit CSI 112:80;2;80u"
    );
    assert_eq!(
        term.encode_parsed_key(&parsed_shift_p),
        b"\x1b[112:80;2;80u",
        "ParsedKey Shift+P with report_all+alternates+text must emit CSI 112:80;2;80u"
    );
    assert_eq!(
        term.encode_parsed_key(&parsed_shift_bang),
        b"\x1b[49:33;2;33u",
        "ParsedKey Shift+1 (`!`) with report_all+alternates+text must emit CSI 49:33;2;33u"
    );

    // Negative control: Ctrl+Shift+P has a non-shift modifier, so it omits associated text.
    assert_eq!(
        term.encode_key(KeyEvent::new(
            KeyCode::Char('P'),
            KeyModifiers::CTRL | KeyModifiers::SHIFT,
        )),
        b"\x1b[112:80;6u",
        "negative control: Ctrl+Shift+P must keep modifier 6 and omit associated text"
    );

    Ok(())
}

struct ErrorLogCounter {
    count: Arc<AtomicUsize>,
}

impl tracing::Subscriber for ErrorLogCounter {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::ERROR
    }

    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if *event.metadata().level() == tracing::Level::ERROR {
            self.count.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn enter(&self, _span: &tracing::span::Id) {}
    fn exit(&self, _span: &tracing::span::Id) {}
}

struct FailingWriter(i32);

impl Write for FailingWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(self.0))
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(self.0))
    }
}

/// P24-4 (`anomalyco/opentui` PR #2194):
/// Leaving raw mode / cleaning up a hung-up terminal (`EIO`) must not log
/// spurious `tracing::error!` entries on drop, while non-`EIO` errors still log.
#[test]
fn p24_4_hung_up_terminal_eio_does_not_log_on_drop() -> TestResult {
    #[cfg(unix)]
    {
        let eio = io::Error::from_raw_os_error(libc::EIO);
        let ebadf = io::Error::from_raw_os_error(libc::EBADF);
        assert!(
            is_hangup_restore_error(&eio),
            "Unix EIO must be recognized as a terminal hangup restore error"
        );
        assert!(
            !is_hangup_restore_error(&ebadf),
            "negative control: EBADF must NOT be treated as a benign hangup"
        );

        let eio_errors = Arc::new(AtomicUsize::new(0));
        tracing::subscriber::with_default(
            ErrorLogCounter {
                count: Arc::clone(&eio_errors),
            },
            || {
                let term = Terminal::new(FailingWriter(libc::EIO));
                drop(term);
            },
        );
        assert_eq!(
            eio_errors.load(Ordering::Relaxed),
            0,
            "dropping a terminal on a hung-up PTY (EIO) must not emit error logs"
        );

        // Negative control: a non-EIO failure during drop must still emit an error log.
        let other_errors = Arc::new(AtomicUsize::new(0));
        tracing::subscriber::with_default(
            ErrorLogCounter {
                count: Arc::clone(&other_errors),
            },
            || {
                let term = Terminal::new(FailingWriter(libc::EBADF));
                drop(term);
            },
        );
        assert!(
            other_errors.load(Ordering::Relaxed) >= 1,
            "negative control: non-EIO drop failure must still log an error"
        );
    }

    #[cfg(not(unix))]
    {
        let other = io::Error::other("non-hangup");
        assert!(!is_hangup_restore_error(&other));
    }

    Ok(())
}

/// P24-5 (`anomalyco/opentui` PR #2114 / #2115):
/// `BoxRenderable` and `box_corner_char` support per-side border styles and
/// per-side border colours with Unicode mixed single/double and light/heavy
/// corner joins, while custom glyphs still take precedence.
#[test]
fn p24_5_per_side_box_border_styles_and_colors() -> TestResult {
    // 1. Mixed Unicode corner table covers single/double and light/heavy joins.
    assert_eq!(
        box_corner_char(BoxCorner::TopLeft, BorderStyle::Double, BorderStyle::Single),
        '╒'
    );
    assert_eq!(
        box_corner_char(BoxCorner::TopLeft, BorderStyle::Single, BorderStyle::Double),
        '╓'
    );
    assert_eq!(
        box_corner_char(
            BoxCorner::TopRight,
            BorderStyle::Double,
            BorderStyle::Single
        ),
        '╕'
    );
    assert_eq!(
        box_corner_char(
            BoxCorner::TopRight,
            BorderStyle::Single,
            BorderStyle::Double
        ),
        '╖'
    );
    assert_eq!(
        box_corner_char(
            BoxCorner::BottomLeft,
            BorderStyle::Heavy,
            BorderStyle::Single
        ),
        '┕'
    );
    assert_eq!(
        box_corner_char(
            BoxCorner::BottomLeft,
            BorderStyle::Single,
            BorderStyle::Heavy
        ),
        '┖'
    );
    assert_eq!(
        box_corner_char(
            BoxCorner::BottomRight,
            BorderStyle::Heavy,
            BorderStyle::Rounded
        ),
        '┙'
    );
    assert_eq!(
        box_corner_char(
            BoxCorner::BottomRight,
            BorderStyle::Single,
            BorderStyle::Heavy
        ),
        '┚'
    );

    // 2. BoxRenderable renders double top + heavy left + single right/bottom with distinct colours.
    let base_color = Rgba::from_rgb_u8(0x88, 0x88, 0x88);
    let top_color = Rgba::from_rgb_u8(0xff, 0x44, 0x44);
    let left_color = Rgba::from_rgb_u8(0x44, 0xdd, 0x88);
    let bottom_color = Rgba::from_rgb_u8(0x44, 0x88, 0xff);

    let mut panel = BoxRenderable::new(
        "mixed-panel",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(6),
            height: Some(4),
            ..Default::default()
        },
        BoxWidgetOptions::default()
            .with_border_style(BoxBorderStyle::Single)
            .with_border_color(base_color),
    );
    panel.set_border_side_styles(
        BoxSideStyles::new()
            .with_top(BorderStyle::Double)
            .with_left(BorderStyle::Heavy),
    );
    panel.set_border_side_colors(
        BoxSideColors::new()
            .with_top(top_color)
            .with_left(left_color)
            .with_bottom(bottom_color),
    );
    assert_eq!(
        panel.border_style_for(BorderSides::Top),
        Some(BorderStyle::Double)
    );
    assert_eq!(panel.border_color_for(BorderSides::Left), Some(left_color));
    assert_eq!(panel.border_color_for(BorderSides::Right), None);

    let mut frame = OptimizedBuffer::new(6, 4);
    panel.render(&mut frame, 0.0);

    // Top-right joins Double horizontal + Single vertical -> '╕' in top_color.
    let tr = frame.get(5, 0).ok_or("missing top-right")?;
    assert_eq!(tr.content, CellContent::Char('╕'));
    assert_eq!(tr.fg, top_color);

    // Top horizontal edge uses Double '═' in top_color.
    let top_mid = frame.get(2, 0).ok_or("missing top edge")?;
    assert_eq!(top_mid.content, CellContent::Char('═'));
    assert_eq!(top_mid.fg, top_color);

    // Top-left joins Double horizontal + Heavy vertical -> horizontal wins ('╔') in top_color.
    let tl = frame.get(0, 0).ok_or("missing top-left")?;
    assert_eq!(tl.content, CellContent::Char('╔'));
    assert_eq!(tl.fg, top_color);

    // Left vertical edge uses Heavy '┃' in left_color.
    let left_mid = frame.get(0, 1).ok_or("missing left edge")?;
    assert_eq!(left_mid.content, CellContent::Char('┃'));
    assert_eq!(left_mid.fg, left_color);

    // Right vertical edge inherits Single '│' in base_color.
    let right_mid = frame.get(5, 1).ok_or("missing right edge")?;
    assert_eq!(right_mid.content, CellContent::Char('│'));
    assert_eq!(right_mid.fg, base_color);

    // Bottom-left joins Single horizontal + Heavy vertical -> '┖' in bottom_color.
    let bl = frame.get(0, 3).ok_or("missing bottom-left")?;
    assert_eq!(bl.content, CellContent::Char('┖'));
    assert_eq!(bl.fg, bottom_color);

    // Bottom-right joins Single + Single -> '┘' in bottom_color.
    let br = frame.get(5, 3).ok_or("missing bottom-right")?;
    assert_eq!(br.content, CellContent::Char('┘'));
    assert_eq!(br.fg, bottom_color);

    // Negative control: clearing overrides restores uniform base border style and colour.
    panel.set_border_side_styles(BoxSideStyles::new());
    panel.set_border_side_colors(BoxSideColors::new());
    panel.set_border_sides(BoxSides::default());
    let mut reset_frame = OptimizedBuffer::new(6, 4);
    panel.render(&mut reset_frame, 0.0);
    assert_eq!(
        reset_frame
            .get(5, 0)
            .ok_or("missing reset top-right")?
            .content,
        CellContent::Char('┐')
    );
    assert_eq!(
        reset_frame.get(5, 0).ok_or("missing reset top-right")?.fg,
        base_color
    );

    Ok(())
}
