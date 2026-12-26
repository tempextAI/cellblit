//! Desktop notification escape sequences (OSC 9, OSC 777 and OSC 99).
//!
//! Three forms are emitted:
//!
//! - OSC 9: `ESC ] 9 ; <body> ST` — the simple single-field notification
//!   understood by iTerm2, `WezTerm`, Ghostty and kitty.
//! - OSC 777: `ESC ] 777 ; notify ; <title> ; <body> ST` — the
//!   rxvt-unicode form other terminals adopted, which carries a separate
//!   title.
//! - OSC 99: `ESC ] 99 ; i=opentui:d=0 ; <title> ST ESC ] 99 ; i=opentui:p=body ; <body> ST`
//!   — kitty's own protocol. kitty does not read OSC 777, so a titled
//!   notification reaches kitty only through this form.
//!
//! Every form is closed with ST (`ESC \`) rather than BEL, matching the
//! terminator this crate already uses for OSC 8 hyperlinks and window titles.
//!
//! Every emitter sanitizes caller-supplied text (see
//! [`sanitize_notify_text`]) and every gated emitter produces nothing at all
//! when the terminal is not known to handle notifications, so a caller cannot
//! accidentally write raw bytes to a terminal that would print them.
//!
//! Support is read from [`Capabilities::notifications`], which
//! [`Capabilities::detect`] sets for the terminals known to handle these
//! sequences. [`crate::terminal::Terminal::notify`] is the wrapper that emits
//! through a terminal's own writer.

use crate::terminal::Capabilities;
use std::io::{self, Write};

/// OSC 9 notification prefix: `ESC ] 9 ;`.
pub const NOTIFY_OSC9_PREFIX: &str = "\x1b]9;";

/// OSC 777 notification prefix: `ESC ] 777 ; notify ;`.
pub const NOTIFY_OSC777_PREFIX: &str = "\x1b]777;notify;";

/// OSC 99 notification prefix: `ESC ] 99 ;`.
pub const NOTIFY_OSC99_PREFIX: &str = "\x1b]99;";

/// String terminator (ST) closing every notification form: `ESC \`.
pub const NOTIFY_SUFFIX: &str = "\x1b\\";

/// Whether a terminal is known to accept notification sequences.
///
/// The default is [`NotifySupport::Unsupported`], matching the conservative
/// default of [`Capabilities`]: without evidence, emit nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NotifySupport {
    /// Terminal is not known to handle notifications; emitters produce nothing.
    #[default]
    Unsupported,
    /// Terminal handles OSC 9 and OSC 777 notifications.
    Supported,
}

impl NotifySupport {
    /// True when notification sequences may be written.
    #[must_use]
    pub fn is_supported(self) -> bool {
        matches!(self, NotifySupport::Supported)
    }
}

/// Decide whether notification sequences may be written to this terminal.
///
/// Reads [`Capabilities::notifications`]. A caller that knows better than
/// detection — from its own config file or probe — can set that field on the
/// capability record before calling.
#[must_use]
pub fn notify_support(caps: &Capabilities) -> NotifySupport {
    if caps.notifications {
        NotifySupport::Supported
    } else {
        NotifySupport::Unsupported
    }
}

/// Replace control characters in notification text with single spaces.
///
/// Every character for which [`char::is_control`] holds becomes `' '`, covering:
///
/// - C0 controls (U+0000-U+001F), including ESC (0x1B) and BEL (0x07),
/// - DEL (U+007F),
/// - C1 controls (U+0080-U+009F), including CSI (U+009B), ST (U+009C), and
///   OSC (U+009D).
///
/// Printable text, including CJK, emoji, and non-ASCII UTF-8, is preserved
/// verbatim.
#[must_use]
pub fn sanitize_notify_text(text: &str) -> String {
    text.chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

/// Sanitize a single OSC 777 field by replacing control characters and `;`
/// delimiters with single spaces so field boundaries cannot shift.
#[must_use]
fn sanitize_osc777_field(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_control() || ch == ';' {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

/// Build an OSC 9 notification: `ESC ] 9 ; <body> ST`.
///
/// The body is sanitized by [`sanitize_notify_text`]. When the sanitized body
/// begins with an ASCII digit (`0`-`9`), a leading space is prepended so
/// terminals do not interpret it as a ConEmu OSC 9 subcommand (progress, cwd,
/// tab title, or macro). This builder is not gated; prefer
/// [`notify_osc9_if_supported`] or [`write_notify_osc9`] when writing to a
/// terminal.
#[must_use]
pub fn notify_osc9(body: &str) -> String {
    let body = sanitize_notify_text(body);
    if body.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        format!("{NOTIFY_OSC9_PREFIX} {body}{NOTIFY_SUFFIX}")
    } else {
        format!("{NOTIFY_OSC9_PREFIX}{body}{NOTIFY_SUFFIX}")
    }
}

/// Build an OSC 777 notification: `ESC ] 777 ; notify ; <title> ; <body> ST`.
///
/// Control characters and semicolons in title and body become single spaces.
/// This builder is not gated; prefer [`notify_osc777_if_supported`] or
/// [`write_notify_osc777`] when writing to a terminal.
#[must_use]
pub fn notify_osc777(title: &str, body: &str) -> String {
    let title = sanitize_osc777_field(title);
    let body = sanitize_osc777_field(body);
    format!("{NOTIFY_OSC777_PREFIX}{title};{body}{NOTIFY_SUFFIX}")
}

/// Build an OSC 777 notification with an optional title.
///
/// When `title` is `Some(t)`, writes `ESC ] 777 ; notify ; <t> ; <body> ST`.
/// When `title` is `None`, writes `ESC ] 777 ; notify ; <body> ; ST`, matching
/// upstream OpenTUI's layout for untitled OSC 777 notifications.
#[must_use]
pub fn notify_osc777_optional(title: Option<&str>, body: &str) -> String {
    title.map_or_else(
        || {
            let body = sanitize_osc777_field(body);
            format!("{NOTIFY_OSC777_PREFIX}{body};{NOTIFY_SUFFIX}")
        },
        |t| notify_osc777(t, body),
    )
}

/// Build a kitty OSC 99 notification.
///
/// With an empty `title`, one sequence carries `body` as the title:
/// `ESC ] 99 ; ; <body> ST`. Otherwise two sequences under the id `opentui`
/// carry the title, then the body; the first sets `d=0`, so kitty shows
/// nothing until the second arrives. Text is sanitized by
/// [`sanitize_notify_text`]. This builder is not gated.
#[must_use]
pub fn notify_osc99(title: &str, body: &str) -> String {
    let title = sanitize_notify_text(title);
    let body = sanitize_notify_text(body);
    if title.is_empty() {
        format!("{NOTIFY_OSC99_PREFIX};{body}{NOTIFY_SUFFIX}")
    } else {
        format!(
            "{NOTIFY_OSC99_PREFIX}i=opentui:d=0;{title}{NOTIFY_SUFFIX}\
             {NOTIFY_OSC99_PREFIX}i=opentui:p=body;{body}{NOTIFY_SUFFIX}"
        )
    }
}

/// Write a kitty OSC 99 notification to a writer.
///
/// Writes nothing when `support` is [`NotifySupport::Unsupported`].
///
/// # Errors
///
/// Returns any error the writer reports.
pub fn write_notify_osc99(
    w: &mut impl Write,
    support: NotifySupport,
    title: &str,
    body: &str,
) -> io::Result<()> {
    if support.is_supported() {
        w.write_all(notify_osc99(title, body).as_bytes())
    } else {
        Ok(())
    }
}

/// Build an OSC 9 notification, or `None` when the terminal is unsupported.
#[must_use]
pub fn notify_osc9_if_supported(support: NotifySupport, body: &str) -> Option<String> {
    support.is_supported().then(|| notify_osc9(body))
}

/// Build an OSC 777 notification, or `None` when the terminal is unsupported.
#[must_use]
pub fn notify_osc777_if_supported(
    support: NotifySupport,
    title: &str,
    body: &str,
) -> Option<String> {
    support.is_supported().then(|| notify_osc777(title, body))
}

/// Write an OSC 9 notification to a writer.
///
/// Writes nothing when `support` is [`NotifySupport::Unsupported`].
///
/// # Errors
///
/// Returns any error the writer reports.
pub fn write_notify_osc9(w: &mut impl Write, support: NotifySupport, body: &str) -> io::Result<()> {
    notify_osc9_if_supported(support, body).map_or(Ok(()), |seq| w.write_all(seq.as_bytes()))
}

/// Write an OSC 777 notification to a writer.
///
/// Writes nothing when `support` is [`NotifySupport::Unsupported`].
///
/// # Errors
///
/// Returns any error the writer reports.
pub fn write_notify_osc777(
    w: &mut impl Write,
    support: NotifySupport,
    title: &str,
    body: &str,
) -> io::Result<()> {
    notify_osc777_if_supported(support, title, body)
        .map_or(Ok(()), |seq| w.write_all(seq.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Injection sample shared with `examples/65_terminal_title.rs`: an ESC
    /// that would start a clear-screen sequence and a BEL that would close an
    /// OSC string early.
    const UNSAFE_TEXT: &str = "Evil\x1b[2JTitle\x07Injected";

    /// Count of raw ESC bytes, used to prove no extra sequence was introduced.
    fn esc_count(s: &str) -> usize {
        s.bytes().filter(|&b| b == 0x1B).count()
    }

    #[test]
    fn test_notify_constants() {
        assert_eq!(NOTIFY_OSC9_PREFIX, "\x1b]9;");
        assert_eq!(NOTIFY_OSC777_PREFIX, "\x1b]777;notify;");
        assert_eq!(NOTIFY_SUFFIX, "\x1b\\", "notifications close with ST");
    }

    #[test]
    fn test_osc9_exact_bytes() {
        assert_eq!(
            notify_osc9("Build finished"),
            "\x1b]9;Build finished\x1b\\",
            "OSC 9 is ESC ] 9 ; body ST"
        );
    }

    #[test]
    fn test_osc777_exact_bytes() {
        assert_eq!(
            notify_osc777("Build", "finished in 3.2s"),
            "\x1b]777;notify;Build;finished in 3.2s\x1b\\",
            "OSC 777 is ESC ] 777 ; notify ; title ; body ST"
        );
    }

    #[test]
    fn test_sanitize_strips_c0_controls() {
        // Every C0 control, ESC and BEL among them, becomes a single space.
        for byte in 0x00u8..=0x1F {
            let text = format!("a{}b", byte as char);
            assert_eq!(
                sanitize_notify_text(&text),
                "a b",
                "C0 control 0x{byte:02x} should become a space"
            );
        }
        assert_eq!(
            sanitize_notify_text("a\x7fb"),
            "a b",
            "DEL should become a space"
        );
    }

    #[test]
    fn test_sanitize_strips_c1_controls() {
        // C1 controls are single-character equivalents of ESC-introduced
        // sequences: CSI, ST and OSC. Each becomes a single space.
        assert_eq!(
            sanitize_notify_text("a\u{009B}2Jb"),
            "a 2Jb",
            "CSI becomes space"
        );
        assert_eq!(
            sanitize_notify_text("a\u{009C}b"),
            "a b",
            "ST becomes space"
        );
        assert_eq!(
            sanitize_notify_text("a\u{009D}0;xb"),
            "a 0;xb",
            "OSC becomes space"
        );
    }

    #[test]
    fn test_osc9_injection_cannot_break_out() {
        let seq = notify_osc9(UNSAFE_TEXT);

        assert_eq!(
            seq, "\x1b]9;Evil [2JTitle Injected\x1b\\",
            "control characters become spaces, printable text stays"
        );
        assert_eq!(
            esc_count(&seq),
            2,
            "only the OSC introducer and the ST terminator carry ESC"
        );
    }

    #[test]
    fn test_osc777_injection_cannot_break_out() {
        // Body tries to close the sequence with ST and open a title sequence.
        let seq = notify_osc777(UNSAFE_TEXT, "done\x1b\\\x1b]0;pwned\x07");

        // Controls and semicolons become spaces so no ST, OSC, or field split
        // survives inside the payload.
        assert_eq!(
            seq, "\x1b]777;notify;Evil [2JTitle Injected;done \\ ]0 pwned \x1b\\",
            "no ST, OSC introducer, or semicolon survives inside the payload"
        );
        assert_eq!(
            esc_count(&seq),
            2,
            "only the OSC introducer and the ST terminator carry ESC"
        );
        assert!(
            !seq[NOTIFY_OSC777_PREFIX.len()..seq.len() - NOTIFY_SUFFIX.len()].contains('\x07'),
            "BEL would terminate the OSC string early in BEL-accepting terminals"
        );
    }

    /// A capability record for a terminal that handles notifications.
    fn supporting_caps() -> Capabilities {
        Capabilities {
            notifications: true,
            ..Capabilities::default()
        }
    }

    #[test]
    fn test_notify_support_gate_from_capabilities() {
        assert_eq!(
            notify_support(&Capabilities::default()),
            NotifySupport::Unsupported,
            "no evidence means no notifications"
        );
        assert_eq!(
            notify_support(&supporting_caps()),
            NotifySupport::Supported,
            "the detected capability flag is what opens the gate"
        );
        assert_eq!(
            NotifySupport::default(),
            NotifySupport::Unsupported,
            "the conservative default must not emit"
        );
    }

    #[test]
    fn test_unsupported_terminal_gets_no_bytes() -> io::Result<()> {
        let support = notify_support(&Capabilities::default());

        assert!(notify_osc9_if_supported(support, "hello").is_none());
        assert!(notify_osc777_if_supported(support, "hi", "hello").is_none());

        let mut out = Vec::new();
        write_notify_osc9(&mut out, support, "hello")?;
        write_notify_osc777(&mut out, support, "hi", "hello")?;
        assert!(
            out.is_empty(),
            "an unsupporting terminal must receive zero bytes, not a printable fallback"
        );
        Ok(())
    }

    #[test]
    fn test_supported_terminal_gets_bytes() -> io::Result<()> {
        let support = notify_support(&supporting_caps());

        let mut out = Vec::new();
        write_notify_osc9(&mut out, support, "hello")?;
        assert_eq!(out, b"\x1b]9;hello\x1b\\");

        let mut out = Vec::new();
        write_notify_osc777(&mut out, support, "hi", "hello")?;
        assert_eq!(out, b"\x1b]777;notify;hi;hello\x1b\\");
        Ok(())
    }

    #[test]
    fn test_empty_title_and_body() {
        // Empty fields still produce a well-formed, terminated sequence.
        assert_eq!(notify_osc9(""), "\x1b]9;\x1b\\");
        assert_eq!(notify_osc777("", ""), "\x1b]777;notify;;\x1b\\");
        assert_eq!(notify_osc777("Title", ""), "\x1b]777;notify;Title;\x1b\\");

        // Text that is nothing but control characters becomes spaces.
        assert_eq!(notify_osc9("\x1b\x07"), "\x1b]9;  \x1b\\");
    }

    #[test]
    fn test_unicode_title_and_body_preserved() {
        // CJK and emoji must survive byte-for-byte; only controls become spaces.
        assert_eq!(notify_osc9("ビルド完了 🎉"), "\x1b]9;ビルド完了 🎉\x1b\\");
        assert_eq!(
            notify_osc777("构建", "完成 ✅ in 3.2s"),
            "\x1b]777;notify;构建;完成 ✅ in 3.2s\x1b\\"
        );

        // Mixed control characters and Unicode: the Unicode stays put.
        assert_eq!(
            notify_osc777("日本語\x1b[2J", "テスト\x07"),
            "\x1b]777;notify;日本語 [2J;テスト \x1b\\"
        );
    }

    #[test]
    fn upstream_pr1998_controls_become_spaces_leading_digit_and_osc777_layout() {
        // Controls (C0, DEL, C1) become single spaces; UTF-8 stays intact.
        assert_eq!(sanitize_notify_text("a\x00b\x1bc\x1fd\x7fe"), "a b c d e");
        assert_eq!(sanitize_notify_text("done\u{009c}\u{009b}21t"), "done  21t");
        assert_eq!(sanitize_notify_text("€ Łódź\u{00a0}"), "€ Łódź\u{00a0}");

        // OSC 9 guards a leading ASCII digit with a single space so terminals
        // never read it as a ConEmu subcommand; non-digit text gets no prefix space.
        assert_eq!(notify_osc9("4;1;50"), "\x1b]9; 4;1;50\x1b\\");
        assert_eq!(notify_osc9("9;/tmp/demo"), "\x1b]9; 9;/tmp/demo\x1b\\");
        assert_eq!(
            notify_osc9("5 tests passed"),
            "\x1b]9; 5 tests passed\x1b\\"
        );
        assert_eq!(notify_osc9("0"), "\x1b]9; 0\x1b\\");
        assert_eq!(
            notify_osc9("x\u{009d}9;/tmp\u{009c}"),
            "\x1b]9;x 9;/tmp \x1b\\"
        );
        // Negative control: text starting with a letter gets no leading space.
        assert_eq!(notify_osc9("Build finished"), "\x1b]9;Build finished\x1b\\");

        // OSC 777 replaces controls and semicolons with spaces, and None title
        // differs from Some("") title per upstream PR #1998.
        assert_eq!(
            notify_osc777("Ti;tle", "Bo;dy\n"),
            "\x1b]777;notify;Ti tle;Bo dy \x1b\\"
        );
        assert_eq!(
            notify_osc777_optional(None, "a\x00b\x1bc\x1fd\x7fe"),
            "\x1b]777;notify;a b c d e;\x1b\\"
        );
        assert_eq!(
            notify_osc777_optional(Some(""), "Body"),
            "\x1b]777;notify;;Body\x1b\\"
        );
        assert_eq!(
            notify_osc777("ci\u{009c}", "done\u{009c}\u{009b}21t"),
            "\x1b]777;notify;ci ;done  21t\x1b\\"
        );
        assert_eq!(
            notify_osc777("\u{0080}\u{009f}", "€ Łódź\u{00a0}"),
            "\x1b]777;notify;  ;€ Łódź\u{00a0}\x1b\\"
        );
    }
}
