use super::{
    CapabilityQueryState, MAX_RESPONSE_LENGTH, REQUERY_COOLDOWN, ResponseScanner, TerminalResponse,
    all_queries, query_constants,
};
use std::time::{Duration, Instant};

type QueryTestResult = Result<(), &'static str>;

#[test]
fn test_parse_da1_response_basic() -> QueryTestResult {
    // Basic DA1 response: ESC [ ? 1 ; 2 c
    let input = b"\x1b[?1;2c";
    let response = TerminalResponse::parse(input).ok_or("failed to parse DA1")?;

    assert_eq!(
        response,
        TerminalResponse::DeviceAttributes {
            primary: true,
            params: vec![1, 2],
        }
    );
    Ok(())
}

#[test]
fn test_parse_da1_response_with_sixel() -> QueryTestResult {
    // DA1 response with sixel support (param 4): ESC [ ? 62 ; 4 ; 6 c
    let input = b"\x1b[?62;4;6c";
    let response = TerminalResponse::parse(input).ok_or("failed to parse sixel DA1")?;

    assert_eq!(
        response,
        TerminalResponse::DeviceAttributes {
            primary: true,
            params: vec![62, 4, 6],
        }
    );
    assert!(response.has_sixel(), "Should detect sixel support");

    let without_sixel =
        TerminalResponse::parse(b"\x1b[?62;6c").ok_or("failed to parse non-sixel DA1")?;
    assert!(!without_sixel.has_sixel());
    assert_ne!(response.has_sixel(), without_sixel.has_sixel());
    Ok(())
}

#[test]
fn test_parse_da2_response() -> QueryTestResult {
    // DA2 response: ESC [ > 1 ; 4000 ; 20 c
    let input = b"\x1b[>1;4000;20c";
    let response = TerminalResponse::parse(input).ok_or("failed to parse DA2")?;

    assert_eq!(
        response,
        TerminalResponse::DeviceAttributes {
            primary: false,
            params: vec![1, 4000, 20],
        }
    );
    Ok(())
}

#[test]
fn test_parse_xtversion_kitty() -> QueryTestResult {
    // XTVERSION response from kitty: ESC P > | kitty(0.26.5) ST
    let input = b"\x1bP>|kitty(0.26.5)\x1b\\";
    let response = TerminalResponse::parse(input).ok_or("failed to parse kitty XTVERSION")?;

    match response {
        TerminalResponse::XtVersion { name, version } => {
            assert!(name.contains("kitty"), "Should detect kitty");
            assert!(version.contains("0.26.5") || name.contains("0.26.5"));
            Ok(())
        }
        other => Err(if matches!(other, TerminalResponse::Unknown(_)) {
            "expected XtVersion, got Unknown"
        } else {
            "expected XtVersion"
        }),
    }
}

#[test]
fn test_parse_xtversion_alacritty() -> QueryTestResult {
    // XTVERSION response from alacritty
    let input = b"\x1bP>|alacritty 0.12.0\x1b\\";
    let response = TerminalResponse::parse(input).ok_or("failed to parse alacritty XTVERSION")?;

    assert_eq!(
        response,
        TerminalResponse::XtVersion {
            name: "alacritty".to_string(),
            version: "0.12.0".to_string(),
        }
    );
    Ok(())
}

#[test]
fn test_parse_pixel_size_response() -> QueryTestResult {
    // Pixel size response: ESC [ 4 ; 900 ; 1440 t
    let input = b"\x1b[4;900;1440t";
    let response = TerminalResponse::parse(input).ok_or("failed to parse pixel size")?;

    assert_eq!(
        response,
        TerminalResponse::PixelSize {
            width: 1440,
            height: 900,
        }
    );
    Ok(())
}

#[test]
fn test_parse_kitty_keyboard_response() -> QueryTestResult {
    // Kitty keyboard response: ESC [ ? 1 u
    let input = b"\x1b[?1u";
    let response = TerminalResponse::parse(input).ok_or("failed to parse kitty keyboard")?;

    assert_eq!(response, TerminalResponse::KittyKeyboard { flags: 1 });
    Ok(())
}

#[test]
fn test_parse_unknown_response() -> QueryTestResult {
    // Unknown sequence
    let input = b"\x1b[99z";
    let response = TerminalResponse::parse(input).ok_or("failed to parse unknown reply")?;

    assert_eq!(response, TerminalResponse::Unknown(input.to_vec()));
    assert!(!response.has_sixel());
    assert_eq!(response.terminal_name(), None);
    Ok(())
}

#[test]
fn test_query_sequences_correct() {
    // Verify query sequences are valid
    assert_eq!(query_constants::DA1, "\x1b[c");
    assert_eq!(query_constants::DA2, "\x1b[>c");
    assert_eq!(query_constants::XTVERSION, "\x1b[>0q");
    assert_eq!(query_constants::PIXEL_RESOLUTION, "\x1b[14t");
    assert_eq!(query_constants::KITTY_KEYBOARD, "\x1b[?u");
}

#[test]
fn test_all_queries_sends_all() {
    let all = all_queries();
    assert!(all.contains("\x1b[c"), "Should contain DA1");
    assert!(all.contains("\x1b[>c"), "Should contain DA2");
    assert!(all.contains("\x1b[>0q"), "Should contain XTVERSION");
    assert!(all.contains("\x1b[14t"), "Should contain pixel resolution");
    assert!(all.contains("\x1b[?u"), "Should contain kitty keyboard");
    assert!(
        all.contains("\x1b[?1;1S"),
        "Should contain the XTSMGRAPHICS color register read"
    );
    assert!(
        all.contains("\x1b[?2;1S"),
        "Should contain the XTSMGRAPHICS sixel geometry read"
    );
}

// ============================================================
// XTSMGRAPHICS graphics limits
// ============================================================

#[test]
fn test_parse_xtsmgraphics_sixel_geometry() -> QueryTestResult {
    // An encoder that sizes an image without this limit hands the terminal
    // an image it will refuse or truncate.
    let response =
        TerminalResponse::parse(b"\x1b[?2;0;800;480S").ok_or("failed to parse sixel geometry")?;
    assert_eq!(
        response,
        TerminalResponse::GraphicsAttributes {
            item: 2,
            status: 0,
            values: vec![800, 480],
        }
    );
    assert_eq!(response.sixel_max_geometry(), Some((800, 480)));
    assert_eq!(response.sixel_color_registers(), None);
    Ok(())
}

#[test]
fn test_parse_xtsmgraphics_color_registers() -> QueryTestResult {
    let response =
        TerminalResponse::parse(b"\x1b[?1;0;256S").ok_or("failed to parse color registers")?;
    assert_eq!(response.sixel_color_registers(), Some(256));
    assert_eq!(response.sixel_max_geometry(), None);
    Ok(())
}

#[test]
fn test_xtsmgraphics_failure_status_reports_no_limits() -> QueryTestResult {
    // Status 1 (unknown item) and 3 (request failed) carry no value the
    // caller may use; reading one as a limit would invent a number.
    let unknown_item =
        TerminalResponse::parse(b"\x1b[?2;1;0;0S").ok_or("failed to parse unknown item reply")?;
    assert_eq!(
        unknown_item,
        TerminalResponse::GraphicsAttributes {
            item: 2,
            status: 1,
            values: vec![0, 0],
        }
    );
    assert_eq!(unknown_item.sixel_max_geometry(), None);

    let failed = TerminalResponse::parse(b"\x1b[?1;3S").ok_or("failed to parse failed reply")?;
    assert_eq!(
        failed,
        TerminalResponse::GraphicsAttributes {
            item: 1,
            status: 3,
            values: vec![],
        }
    );
    assert_eq!(failed.sixel_color_registers(), None);
    Ok(())
}

#[test]
fn test_scanner_consumes_xtsmgraphics_reply() {
    // The reply must never reach the application, for the same reason as
    // every other probe reply (upstream #1034): after teardown the shell
    // would run it as a command.
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"a\x1b[?2;0;800;480Sb");

    assert_eq!(scanned.passthrough, b"ab");
    assert_eq!(
        scanned.responses,
        vec![TerminalResponse::GraphicsAttributes {
            item: 2,
            status: 0,
            values: vec![800, 480],
        }]
    );
}

#[test]
fn test_capabilities_updated_from_da1() -> QueryTestResult {
    let input = b"\x1b[?62;4c";
    let response = TerminalResponse::parse(input).ok_or("failed to parse DA1")?;
    assert_eq!(
        response,
        TerminalResponse::DeviceAttributes {
            primary: true,
            params: vec![62, 4],
        }
    );
    assert!(response.has_sixel());
    assert_eq!(response.terminal_name(), None);
    Ok(())
}

#[test]
fn test_terminal_name_extraction() -> QueryTestResult {
    let input = b"\x1bP>|foot 1.15.3\x1b\\";
    let response = TerminalResponse::parse(input).ok_or("failed to parse XTVERSION")?;
    assert_eq!(response.terminal_name(), Some("foot"));
    Ok(())
}

// ============================================================
// Capability query lifecycle (upstream #1034, PR #1213, PR #1228)
// ============================================================

#[test]
fn test_parse_osc_background_color_reply() -> QueryTestResult {
    // The reply that reached the shell prompt in upstream #1034.
    let response = TerminalResponse::parse(b"\x1b]11;rgb:0000/0000/0000\x07")
        .ok_or("failed to parse OSC 11")?;
    assert_eq!(
        response,
        TerminalResponse::Color {
            index: 11,
            red: 0,
            green: 0,
            blue: 0
        }
    );
    Ok(())
}

#[test]
fn test_parse_osc_foreground_color_short_channels_scale() -> QueryTestResult {
    // XParseColor short forms must mean the same color as the long form,
    // or a theme decision would flip on terminals that abbreviate.
    let short = TerminalResponse::parse(b"\x1b]10;rgb:f/f/f\x1b\\")
        .ok_or("failed to parse short OSC 10")?;
    let long = TerminalResponse::parse(b"\x1b]10;rgb:ffff/ffff/ffff\x1b\\")
        .ok_or("failed to parse long OSC 10")?;
    assert_eq!(short, long);
    assert_eq!(
        long,
        TerminalResponse::Color {
            index: 10,
            red: 0xFFFF,
            green: 0xFFFF,
            blue: 0xFFFF
        }
    );
    Ok(())
}

#[test]
fn test_parse_osc_palette_color_in_rgb_and_hex_forms() -> QueryTestResult {
    let rgb = TerminalResponse::parse(b"\x1b]4;12;rgb:1111/2222/3333\x1b\\")
        .ok_or("failed to parse rgb palette")?;
    assert_eq!(
        rgb,
        TerminalResponse::PaletteColor {
            index: 12,
            red: 0x1111,
            green: 0x2222,
            blue: 0x3333,
        }
    );

    let hex =
        TerminalResponse::parse(b"\x1b]4;255;#123456\x07").ok_or("failed to parse hex palette")?;
    assert_eq!(
        hex,
        TerminalResponse::PaletteColor {
            index: 255,
            red: 0x1212,
            green: 0x3434,
            blue: 0x5656,
        }
    );
    assert_eq!(
        TerminalResponse::parse(b"\x1b]4;256;#123456\x07"),
        Some(TerminalResponse::Unknown(
            b"\x1b]4;256;#123456\x07".to_vec()
        )),
        "palette indices above 255 must not be accepted"
    );
    Ok(())
}

#[test]
fn test_parse_default_colors_accepts_hex_reports() -> QueryTestResult {
    let response =
        TerminalResponse::parse(b"\x1b]11;#abcdef\x1b\\").ok_or("failed to parse hex OSC 11")?;
    assert_eq!(
        response,
        TerminalResponse::Color {
            index: 11,
            red: 0xABAB,
            green: 0xCDCD,
            blue: 0xEFEF,
        }
    );
    Ok(())
}

#[test]
fn test_parse_color_scheme_notification() -> QueryTestResult {
    let dark = TerminalResponse::parse(b"\x1b[?997;1n").ok_or("failed to parse dark notice")?;
    assert_eq!(dark, TerminalResponse::ColorSchemeChange { dark: true });
    let light = TerminalResponse::parse(b"\x1b[?997;2n").ok_or("failed to parse light notice")?;
    assert_eq!(light, TerminalResponse::ColorSchemeChange { dark: false });
    Ok(())
}

#[test]
fn test_scanner_consumes_probe_replies_and_keeps_user_input() {
    // Upstream #1034: with the reply mixed into the same read as typing,
    // the reply must be removed and only the keystrokes handed on.
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"a\x1b]11;rgb:0000/0000/0000\x07b\x1b[4;900;1440tc");

    assert_eq!(
        scanned.passthrough, b"abc",
        "only the typed characters may reach the application"
    );
    assert_eq!(scanned.responses.len(), 2);
    assert!(matches!(
        scanned.responses[0],
        TerminalResponse::Color { index: 11, .. }
    ));
    assert!(matches!(
        scanned.responses[1],
        TerminalResponse::PixelSize { .. }
    ));
}

#[test]
fn test_scanner_consumes_reply_split_across_reads() {
    // A reply arriving in two reads must not have its first half leak as
    // text (that is how `924t` reached the shell in #1034).
    let mut scanner = ResponseScanner::new();
    let first = scanner.feed(b"\x1b[4;900;14");
    assert!(
        first.passthrough.is_empty(),
        "half a reply must not be passed through"
    );
    assert!(
        first.responses.is_empty(),
        "expected empty, got {:?}",
        first.responses
    );

    let second = scanner.feed(b"40t");
    assert!(
        second.passthrough.is_empty(),
        "expected empty, got {:?}",
        second.passthrough
    );
    assert_eq!(
        second.responses,
        vec![TerminalResponse::PixelSize {
            width: 1440,
            height: 900
        }]
    );
}

#[test]
fn test_scanner_passes_key_and_mouse_input_through() {
    // Key and mouse reports share the CSI introducer with probe replies.
    // Swallowing them would make the application deaf, so they are only
    // separated by their terminator and private marker.
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"\x1b[A\x1b[<0;10;20M\x1b[106;5u\x1b[200~hi\x1b[201~");

    assert!(
        scanned.responses.is_empty(),
        "no application input may be taken as a probe reply"
    );
    assert_eq!(
        scanned.passthrough,
        b"\x1b[A\x1b[<0;10;20M\x1b[106;5u\x1b[200~hi\x1b[201~"
    );
}

#[test]
fn test_scanner_consumes_reply_arriving_before_any_query_is_recorded() {
    // Replies can land before the reader attaches (upstream #1034 runs the
    // probe at startup). The scanner has no "expecting" state, so an early
    // reply is consumed exactly like an on-time one.
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"\x1b[?62;4;6c");
    assert!(
        scanned.passthrough.is_empty(),
        "expected empty, got {:?}",
        scanned.passthrough
    );
    assert_eq!(scanned.responses.len(), 1);
}

#[test]
fn test_scanner_consumes_duplicate_replies() {
    // Terminals under a multiplexer can echo the same reply twice; both
    // must be consumed, not just the first.
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"\x1b[?1u\x1b[?1u");
    assert!(
        scanned.passthrough.is_empty(),
        "expected empty, got {:?}",
        scanned.passthrough
    );
    assert_eq!(scanned.responses.len(), 2);
}

#[test]
fn test_scanner_releases_lone_escape_on_timeout() {
    // A bare ESC keypress must not be held forever waiting for a
    // terminator that will never come.
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"\x1b");
    assert!(
        scanned.passthrough.is_empty(),
        "expected empty, got {:?}",
        scanned.passthrough
    );
    assert!(scanner.has_pending());
    assert_eq!(scanner.take_pending(), b"\x1b");
    assert!(!scanner.has_pending());
}

#[test]
fn test_scanner_bounds_an_unterminated_sequence() {
    // A terminal that opens an OSC and never closes it must not grow the
    // buffer without bound. Giving the bytes back is not an option: they
    // came from the terminal, so they are not user input.
    let mut scanner = ResponseScanner::new();
    let mut oversized = b"\x1b]11;".to_vec();
    oversized.resize(MAX_RESPONSE_LENGTH + 64, b'0');
    let scanned = scanner.feed(&oversized);

    assert!(
        scanned.passthrough.is_empty(),
        "an oversized reply must be dropped, not handed to the application"
    );
    assert_eq!(scanned.responses, vec![TerminalResponse::SequenceTooLong]);
}

#[test]
fn test_oversized_osc_reply_produces_no_key_events() {
    // The property that matters: however the scanner disposes of a reply
    // too long to hold, none of it may reach the application as input.
    // With the scanner giving up at 4 KB while the parser accepted 64 KB,
    // an OSC 52 clipboard report — a base64 copy of the selection, which
    // routinely runs past 4 KB — was handed back, and the input parser
    // read `ESC ]` as Alt+`]` and every base64 byte as a Char event.
    let mut reply = b"\x1b]52;c;".to_vec();
    reply.resize(MAX_RESPONSE_LENGTH * 2, b'A');
    reply.push(0x07);

    let mut scanner = ResponseScanner::new();
    let mut passthrough = Vec::new();
    let mut responses = Vec::new();
    for chunk in reply.chunks(1024) {
        let scanned = scanner.feed(chunk);
        passthrough.extend_from_slice(&scanned.passthrough);
        responses.extend(scanned.responses);
    }

    assert!(
        passthrough.is_empty(),
        "no byte of a terminal reply may reach the application"
    );
    assert_eq!(responses, vec![TerminalResponse::SequenceTooLong]);
    assert!(
        !scanner.has_pending(),
        "the reply ended, so nothing is still held or dropped"
    );

    let mut parser = crate::input::InputParser::new();
    assert!(
        parser.parse(&passthrough).is_err(),
        "an oversized reply must produce no key event"
    );
}

#[test]
fn test_scanner_keeps_a_reply_larger_than_the_old_hold_limit() {
    // The reconciliation itself: a reply between the old 4 KB hold limit
    // and the 64 KB parser cap is a legitimate reply, and must be
    // recognized as one rather than released as keystrokes.
    let mut reply = b"\x1b]52;c;".to_vec();
    reply.resize(8 * 1024, b'A');
    reply.push(0x07);

    let mut scanner = ResponseScanner::new();
    let mut passthrough = Vec::new();
    let mut responses = Vec::new();
    for chunk in reply.chunks(512) {
        let scanned = scanner.feed(chunk);
        passthrough.extend_from_slice(&scanned.passthrough);
        responses.extend(scanned.responses);
    }

    assert!(
        passthrough.is_empty(),
        "an 8 KB reply must not reach the application"
    );
    assert_eq!(responses.len(), 1, "the reply is one response, not none");
    assert!(matches!(responses[0], TerminalResponse::Unknown(_)));
    assert!(!scanner.has_pending());
}

#[test]
fn test_scanner_resumes_after_dropping_an_oversized_reply() {
    // The rest of a dropped reply arrives in later reads without an ESC in
    // front of it. It must keep being dropped until its terminator, or the
    // same bytes leak as text one read later; typing after the terminator
    // must still get through.
    let mut scanner = ResponseScanner::new();
    let mut oversized = b"\x1b]52;c;".to_vec();
    oversized.resize(MAX_RESPONSE_LENGTH + 1, b'A');

    let first = scanner.feed(&oversized);
    assert!(
        first.passthrough.is_empty(),
        "expected empty, got {:?}",
        first.passthrough
    );
    assert_eq!(first.responses, vec![TerminalResponse::SequenceTooLong]);

    let second = scanner.feed(b"AAAA\x1b\\hi");
    assert!(
        second.responses.is_empty(),
        "expected empty, got {:?}",
        second.responses
    );
    assert_eq!(
        second.passthrough, b"hi",
        "only what the user typed after the reply may reach the application"
    );
}

#[test]
fn test_timeout_ends_an_oversized_drop() {
    // A terminal that never terminates an oversized reply would otherwise
    // leave the scanner eating keystrokes forever. A read timeout says the
    // terminal stopped sending, so the drop ends there — but the dropped
    // bytes are still never handed back.
    let mut scanner = ResponseScanner::new();
    let mut oversized = b"\x1b]52;c;".to_vec();
    oversized.resize(MAX_RESPONSE_LENGTH + 1, b'A');
    scanner.feed(&oversized);

    assert!(scanner.has_pending(), "the drop is still running");
    assert!(
        scanner.take_pending().is_empty(),
        "dropped reply bytes are never handed back"
    );
    assert!(!scanner.has_pending());
    assert_eq!(
        scanner.feed(b"hi").passthrough,
        b"hi",
        "a timeout must not leave the scanner deaf to typing"
    );
}

#[test]
fn test_scanner_returns_an_oversized_csi_to_the_application() {
    // Only OSC and DCS are known to come from the terminal. A CSI that
    // long is malformed either way, and no probe reply comes near it, so
    // it goes back rather than being swallowed — the scanner must not make
    // the application deaf to input it cannot explain.
    let mut scanner = ResponseScanner::new();
    let mut oversized = b"\x1b[".to_vec();
    oversized.resize(MAX_RESPONSE_LENGTH + 64, b'1');
    let scanned = scanner.feed(&oversized);

    assert!(
        scanned.responses.is_empty(),
        "expected empty, got {:?}",
        scanned.responses
    );
    assert_eq!(scanned.passthrough.len(), oversized.len());
}

#[test]
fn test_parse_caps_an_oversized_reply() {
    // `TerminalResponse::parse` is public. Without a cap a 100 MB OSC is
    // copied whole into `Unknown` only to be called unrecognized.
    let mut huge = b"\x1b]11;rgb:".to_vec();
    huge.resize(MAX_RESPONSE_LENGTH + 1, b'0');
    assert_eq!(
        TerminalResponse::parse(&huge),
        Some(TerminalResponse::SequenceTooLong)
    );

    // Input that is not a reply at all stays unrecognized, whatever its
    // length; the cap must not turn plain text into a reported reply.
    let long_text = vec![b'a'; MAX_RESPONSE_LENGTH + 1];
    assert_eq!(TerminalResponse::parse(&long_text), None);
}

#[test]
fn test_late_reply_is_still_honored() {
    // PR #1213: dropping a reply that missed its window breaks runtime
    // theme switching on WezTerm-class terminals, which can answer OSC 11
    // about a second after the query.
    let mut state = CapabilityQueryState::new();
    let start = Instant::now();
    state.record_query_at(start);

    let scanned = state.feed(b"\x1b]11;rgb:1a1a/1b1b/1c1c\x07");
    assert_eq!(
        scanned.responses.len(),
        1,
        "a reply is honored regardless of how long the query has been outstanding"
    );
    assert!(
        scanned.passthrough.is_empty(),
        "expected empty, got {:?}",
        scanned.passthrough
    );
}

#[test]
fn test_requery_is_bounded_by_a_cooldown() -> QueryTestResult {
    // PR #1228: a terminal whose reply provokes the next notification
    // would otherwise drive an unbounded query loop.
    let mut state = CapabilityQueryState::new();
    let start = Instant::now();

    assert!(
        state.may_query_at(start),
        "the first query is always allowed"
    );
    state.record_query_at(start);

    assert!(!state.may_query_at(start + Duration::from_millis(250)));
    let just_before = REQUERY_COOLDOWN
        .checked_sub(Duration::from_millis(1))
        .ok_or("cooldown exceeds one millisecond")?;
    let blocked = state.may_query_at(start + just_before);
    let allowed = state.may_query_at(start + REQUERY_COOLDOWN);
    assert!(!blocked);
    assert!(allowed);
    assert_ne!(blocked, allowed);
    Ok(())
}

#[test]
fn test_replies_after_teardown_never_reach_the_shell() {
    // Upstream #1034's worst symptom: a reply that arrives once the
    // application has stopped reading is executed by the shell
    // (`zsh: command not found: 924t`). Draining through the scanner
    // during teardown is what keeps that from happening.
    let mut state = CapabilityQueryState::new();
    let scanned = state.feed(b"\x1b[4;900;1440t\x1b]10;rgb:ffff/ffff/ffff\x07");

    assert!(
        scanned.passthrough.is_empty(),
        "nothing from a probe reply may survive the drain"
    );
    assert_eq!(scanned.responses.len(), 2);
}

//  byte 0x9C inside an OSC reply is UTF-8 text
// (U+00DC is C3 9C), not ST. The reply ends at `ESC \`, so none of it
// reaches the application.
#[test]
fn scanner_keeps_an_osc_reply_whole_when_its_text_holds_0x9c() {
    let mut scanner = ResponseScanner::new();

    let scanned = scanner.feed(b"\x1b]l\xc3\x9cx\x1b\\k");

    assert_eq!(scanned.passthrough, b"k");
}

// 8ta6cm Q2: the drop of an oversized reply does not end at 0x9C either.
#[test]
fn scanner_drop_of_an_oversized_reply_does_not_end_at_0x9c() {
    let mut scanner = ResponseScanner::new();
    let mut oversized = b"\x1b]52;c;".to_vec();
    oversized.resize(MAX_RESPONSE_LENGTH + 1, b'A');
    scanner.feed(&oversized);

    let second = scanner.feed(b"\xc3\x9cy\x1b\\k");

    assert_eq!(second.passthrough, b"k");
}

#[test]
fn test_parse_osc_7501_pane_visibility_st_and_bel() -> QueryTestResult {
    let hidden_st = TerminalResponse::parse(b"\x1b]7501;visible=0\x1b\\")
        .ok_or("failed to parse ST-terminated visible=0")?;
    let visible_st = TerminalResponse::parse(b"\x1b]7501;visible=1\x1b\\")
        .ok_or("failed to parse ST-terminated visible=1")?;
    let hidden_bel = TerminalResponse::parse(b"\x1b]7501;visible=0\x07")
        .ok_or("failed to parse BEL-terminated visible=0")?;
    let visible_bel = TerminalResponse::parse(b"\x1b]7501;visible=1\x07")
        .ok_or("failed to parse BEL-terminated visible=1")?;

    assert_eq!(
        hidden_st,
        TerminalResponse::PaneVisibility { visible: false }
    );
    assert_eq!(
        visible_st,
        TerminalResponse::PaneVisibility { visible: true }
    );
    assert_eq!(
        hidden_bel,
        TerminalResponse::PaneVisibility { visible: false }
    );
    assert_eq!(
        visible_bel,
        TerminalResponse::PaneVisibility { visible: true }
    );
    assert_ne!(hidden_st, visible_st);

    // Negative controls: a different OSC number or an unterminated sequence
    // must not parse as a pane visibility report.
    let wrong_osc = b"\x1b]7500;visible=0\x1b\\";
    assert_eq!(
        TerminalResponse::parse(wrong_osc),
        Some(TerminalResponse::Unknown(wrong_osc.to_vec()))
    );
    let unterminated = b"\x1b]7501;visible=1";
    assert_eq!(
        TerminalResponse::parse(unterminated),
        Some(TerminalResponse::Unknown(unterminated.to_vec()))
    );
    Ok(())
}

#[test]
fn test_scanner_pane_visibility_and_program_status_coexist() -> QueryTestResult {
    // Program Status feature queries (`?`) and GenTerm pane visibility
    // reports (`visible=0` / `visible=1`) share OSC 7501 and must coexist
    // without leaking reply bytes into application input.
    let mut scanner = ResponseScanner::new();
    let first_stream = b"a\x1b]7501;?\x1b\\b\x1b]7501;visible=0\x1b\\c\x1b]7501;visible=1\x07d";
    let first_scanned = scanner.feed(first_stream);

    assert_eq!(
        first_scanned.passthrough, b"abcd",
        "only typed characters may reach the application"
    );
    assert_eq!(
        first_scanned.responses,
        vec![
            TerminalResponse::ProgramStatusSupport,
            TerminalResponse::PaneVisibility { visible: false },
            TerminalResponse::PaneVisibility { visible: true },
        ]
    );

    let second_stream = b"e\x1b]7501;?:states=working\x1b\\f\x1b]7501;visible=0\x07g";
    let second_scanned = scanner.feed(second_stream);

    assert_eq!(
        second_scanned.passthrough, b"efg",
        "only typed characters may reach the application"
    );
    assert_eq!(
        second_scanned.responses,
        vec![
            TerminalResponse::ProgramStatusSupport,
            TerminalResponse::PaneVisibility { visible: false },
        ]
    );

    // Split across two reads: no bytes may leak before the terminator arrives.
    let part_one = scanner.feed(b"\x1b]7501;vis");
    assert_eq!(part_one.passthrough, [] as [u8; 0]);
    assert_eq!(part_one.responses, [] as [TerminalResponse; 0]);
    assert!(scanner.has_pending());

    let part_two = scanner.feed(b"ible=1\x1b\\");
    assert_eq!(part_two.passthrough, [] as [u8; 0]);
    assert_eq!(
        part_two.responses,
        vec![TerminalResponse::PaneVisibility { visible: true }]
    );
    assert!(!scanner.has_pending());

    // Direct parse of OSC 7501 `?` continues returning ProgramStatusSupport.
    let status_st = TerminalResponse::parse(b"\x1b]7501;?\x1b\\")
        .ok_or("failed to parse ST-terminated OSC 7501 ?")?;
    let status_bel = TerminalResponse::parse(b"\x1b]7501;?\x07")
        .ok_or("failed to parse BEL-terminated OSC 7501 ?")?;
    assert_eq!(status_st, TerminalResponse::ProgramStatusSupport);
    assert_eq!(status_bel, TerminalResponse::ProgramStatusSupport);
    assert_ne!(
        status_st,
        TerminalResponse::PaneVisibility { visible: true }
    );
    Ok(())
}

#[test]
fn test_parse_osc_7501_pane_visibility_rejects_malformed_payloads() {
    let malformed_cases: &[&[u8]] = &[
        b"\x1b]7501;visible=2\x1b\\",
        b"\x1b]7501;visible=\x1b\\",
        b"\x1b]7501;visible=0;extra\x1b\\",
        b"\x1b]7501;visible=1;foo\x07",
        b"\x1b]7501;visible=true\x1b\\",
        b"\x1b]7501;visible=0\x07extra",
    ];

    for &input in malformed_cases {
        let expected = TerminalResponse::Unknown(input.to_vec());
        assert_eq!(TerminalResponse::parse(input), Some(expected));
        assert!(!matches!(
            TerminalResponse::parse(input),
            Some(TerminalResponse::PaneVisibility { .. })
        ));
    }

    // Through ResponseScanner, malformed OSC 7501 replies are still consumed
    // so they never leak as keystrokes, and they emit Unknown rather than
    // PaneVisibility.
    let scanner_cases: &[&[u8]] = &[
        b"\x1b]7501;visible=2\x1b\\",
        b"\x1b]7501;visible=\x1b\\",
        b"\x1b]7501;visible=0;extra\x1b\\",
        b"\x1b]7501;visible=1;foo\x07",
        b"\x1b]7501;visible=true\x1b\\",
    ];
    for &input in scanner_cases {
        let mut scanner = ResponseScanner::new();
        let mut chunk = Vec::with_capacity(input.len() + 2);
        chunk.push(b'k');
        chunk.extend_from_slice(input);
        chunk.push(b'm');

        let scanned = scanner.feed(&chunk);
        assert_eq!(scanned.passthrough, b"km");
        assert_eq!(
            scanned.responses,
            vec![TerminalResponse::Unknown(input.to_vec())]
        );
    }
}
