use super::*;
use crate::clock::ManualClock;
use crate::input::KeyEvent;
use crate::input::{
    MouseEncoding, StdinParserContextPatch, StdinParserProtocolContext, StdinResponseProtocol,
};
use std::error::Error;
use std::time::Duration;

#[test]
fn ascii_bytes_become_keys_in_order() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(b"aB1");

    let StdinEvent::Key { raw, parsed, event } = parser.read().ok_or("no event")? else {
        return Err("first event is not a key".into());
    };
    assert_eq!(raw, [0x61]);
    assert_eq!(parsed.name, "a");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "a");
    assert!(!parsed.number);
    assert_eq!(event, Some(KeyEvent::char('a')));

    let StdinEvent::Key { raw, parsed, event } = parser.read().ok_or("no event")? else {
        return Err("second event is not a key".into());
    };
    assert_eq!(raw, [0x42]);
    assert_eq!(parsed.name, "b");
    assert!(parsed.shift);
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "B");
    assert_eq!(event, Some(KeyEvent::char('B')));

    let StdinEvent::Key { raw, parsed, event } = parser.read().ok_or("no event")? else {
        return Err("third event is not a key".into());
    };
    assert_eq!(raw, [0x31]);
    assert_eq!(parsed.name, "1");
    assert!(parsed.number);
    assert!(!parsed.shift);
    assert_eq!(parsed.sequence, "1");
    assert_eq!(event, Some(KeyEvent::char('1')));

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn control_bytes_take_upstream_names() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(&[0x03, 0x0d, 0x7f, 0x09, 0x20, 0x00]);

    let expected: [(u8, &str, bool, &str); 6] = [
        (0x03, "c", true, "\x03"),
        (0x0d, "return", false, "\r"),
        (0x7f, "backspace", false, "\x7f"),
        (0x09, "tab", false, "\t"),
        (0x20, "space", false, " "),
        (0x00, "space", true, "\0"),
    ];
    for (byte, name, ctrl, sequence) in expected {
        let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
            return Err(format!("byte {byte:#04x} is not a key").into());
        };
        assert_eq!(raw, [byte]);
        assert_eq!(parsed.name, name);
        assert_eq!(parsed.ctrl, ctrl);
        assert!(!parsed.meta);
        assert!(!parsed.shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, sequence);
    }

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn drain_delivers_every_queued_event() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(b"xy");

    let mut got = Vec::new();
    parser.drain(|e| got.push(e));

    assert_eq!(got.len(), 2);
    let StdinEvent::Key { raw, parsed, .. } = &got[0] else {
        return Err("first drained event is not a key".into());
    };
    assert_eq!(raw, &[0x78]);
    assert_eq!(parsed.name, "x");
    assert_eq!(parsed.sequence, "x");
    let StdinEvent::Key { raw, parsed, .. } = &got[1] else {
        return Err("second drained event is not a key".into());
    };
    assert_eq!(raw, &[0x79]);
    assert_eq!(parsed.name, "y");
    assert_eq!(parsed.sequence, "y");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn empty_push_does_nothing() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());

    parser.push(&[]);
    assert_eq!(parser.read(), None);

    parser.push(b"a");
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("event is not a key".into());
    };
    assert_eq!(raw, [0x61]);
    assert_eq!(parsed.name, "a");
    assert_eq!(parsed.sequence, "a");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn reset_drops_queued_events() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());

    parser.push(b"ab");
    parser.reset();
    assert_eq!(parser.read(), None);

    parser.push(b"c");
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("event is not a key".into());
    };
    assert_eq!(raw, [0x63]);
    assert_eq!(parsed.name, "c");
    assert_eq!(parsed.sequence, "c");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn utf8_split_over_pushes_is_one_key() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());

    parser.push(&[0xC3]);
    assert_eq!(parser.read(), None);

    parser.push(&[0xA9]);
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("two-byte character is not a key".into());
    };
    assert_eq!(raw, [0xC3, 0xA9]);
    assert_eq!(parsed.name, "é");
    assert_eq!(parsed.sequence, "é");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parser.read(), None);

    parser.push(&[0xF0]);
    parser.push(&[0x9F]);
    parser.push(&[0x98]);
    assert_eq!(parser.read(), None);

    parser.push(&[0x80]);
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("four-byte character is not a key".into());
    };
    assert_eq!(raw, [0xF0, 0x9F, 0x98, 0x80]);
    assert_eq!(parsed.name, "😀");
    assert_eq!(parsed.sequence, "😀");
    assert!(!parsed.meta);
    Ok(())
}

#[test]
fn utf8_lead_waits_past_the_input_timeout() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);
    parser.push(&[0xE2]); // First byte of ✓.

    clock.advance(Duration::from_secs(61));
    parser.flush_timeout();
    assert_eq!(parser.read(), None, "a UTF-8 lead must not time out");

    parser.push(&[0x9C, 0x93]);
    let StdinEvent::Key { raw, parsed, event } = parser.read().ok_or("no event")? else {
        return Err("completed UTF-8 character is not a key".into());
    };
    assert_eq!(raw, [0xE2, 0x9C, 0x93]);
    assert_eq!(parsed.name, "✓");
    assert_eq!(parsed.sequence, "✓");
    assert!(!parsed.meta);
    assert_eq!(event, Some(KeyEvent::char('✓')));
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn bad_continuation_emits_lead_then_rescans() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(&[0xC3, 0x41]);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("lead byte is not a key".into());
    };
    assert_eq!(raw, [0xC3]);
    assert_eq!(parsed.name, "C");
    assert!(parsed.meta);
    assert!(parsed.shift);
    assert_eq!(parsed.sequence, "\x1bC");

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("rescanned byte is not a key".into());
    };
    assert_eq!(raw, [0x41]);
    assert_eq!(parsed.name, "a");
    assert!(parsed.shift);
    assert!(!parsed.meta);
    assert_eq!(parsed.sequence, "A");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn invalid_utf8_second_bytes_end_the_wait_immediately() -> Result<(), Box<dyn Error>> {
    for bytes in [[0xE0, 0x80], [0xED, 0xA0], [0xF4, 0x90]] {
        let mut parser = StdinParser::new(StdinParserOptions::default());
        parser.push(&bytes);

        let StdinEvent::Key { raw, .. } = parser.read().ok_or("no lead event")? else {
            return Err("invalid UTF-8 lead is not a key".into());
        };
        assert_eq!(raw, [bytes[0]], "{bytes:?}");

        // The unmatched high byte keeps the parser's legacy-byte timeout
        // behavior. The valid-prefix wait ended when this byte arrived.
        assert_eq!(parser.read(), None);
    }
    Ok(())
}

#[test]
fn lone_legacy_byte_waits_then_flushes() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0xFF]);
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("legacy byte is not a key".into());
    };
    assert_eq!(raw, [0xFF]);
    assert_eq!(parsed.name, "backspace");
    assert!(parsed.meta);
    assert!(!parsed.ctrl);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b\x7f");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn legacy_byte_before_more_input_does_not_wait() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(&[0xC1, 0x62]);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("legacy byte is not a key".into());
    };
    assert_eq!(raw, [0xC1]);
    assert_eq!(parsed.name, "A");
    assert!(parsed.meta);
    assert!(parsed.shift);
    assert!(!parsed.ctrl);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1bA");

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("following byte is not a key".into());
    };
    assert_eq!(raw, [0x62]);
    assert_eq!(parsed.name, "b");
    assert!(!parsed.meta);
    assert_eq!(parsed.sequence, "b");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn utf8_continuations_wait_past_a_pause_between_each_byte() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    for byte in [0xF0, 0x9F, 0x91] {
        parser.push(&[byte]);
        clock.advance(Duration::from_secs(61));
        parser.flush_timeout();
        assert_eq!(parser.read(), None, "byte {byte:#x} must remain pending");
    }

    parser.push(&[0x8D]);
    let StdinEvent::Key { raw, parsed, event } = parser.read().ok_or("no event")? else {
        return Err("completed UTF-8 character is not a key".into());
    };
    assert_eq!(raw, [0xF0, 0x9F, 0x91, 0x8D]);
    assert_eq!(parsed.name, "👍");
    assert_eq!(parsed.sequence, "👍");
    assert!(!parsed.meta);
    assert_eq!(event, Some(KeyEvent::char('👍')));
    Ok(())
}

#[test]
fn zero_timeout_falls_back_to_20_ms() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default()
        .with_timeout(Duration::ZERO)
        .with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);
    parser.push(&[0xC1]);

    clock.advance(Duration::from_millis(19));
    parser.flush_timeout();
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(1));
    parser.flush_timeout();
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("flushed legacy byte is not a key".into());
    };
    assert_eq!(raw, [0xC1]);
    assert_eq!(parsed.name, "A");
    assert!(parsed.meta);
    assert!(parsed.shift);

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn reset_drops_pending_bytes() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0xC3]);
    parser.reset();
    parser.push(b"a");
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("event is not a key".into());
    };
    assert_eq!(raw, [0x61]);
    assert_eq!(parsed.name, "a");
    assert_eq!(parsed.sequence, "a");

    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    assert_eq!(parser.read(), None);
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn lone_esc_flushes_at_20_ms() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0x1B]);
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(19));
    parser.flush_timeout();
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(1));
    parser.flush_timeout();
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("flushed ESC is not a key".into());
    };
    assert_eq!(raw, [0x1B]);
    assert_eq!(parsed.name, "escape");
    assert!(!parsed.meta);
    assert!(!parsed.ctrl);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn esc_esc_flushes_as_meta_escape() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0x1B, 0x1B]);
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("flushed ESC ESC is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x1B]);
    assert_eq!(parsed.name, "escape");
    assert!(parsed.meta);
    assert!(!parsed.ctrl);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b\x1b");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn esc_plus_byte_is_one_meta_key() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(&[0x1B, 0x78, 0x1B, 0x46, 0x1B, 0x42, 0x1B, 0x01, 0x1B, 0x41]);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("ESC x is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x78]);
    assert_eq!(parsed.name, "x");
    assert!(parsed.meta);
    assert!(!parsed.option);
    assert!(!parsed.shift);
    assert!(!parsed.ctrl);
    assert_eq!(parsed.sequence, "\x1bx");

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("ESC F is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x46]);
    assert_eq!(parsed.name, "right");
    assert!(parsed.meta);
    assert!(!parsed.shift);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("ESC B is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x42]);
    assert_eq!(parsed.name, "left");
    assert!(parsed.meta);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("ESC ^A is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x01]);
    assert_eq!(parsed.name, "a");
    assert!(parsed.meta);
    assert!(parsed.ctrl);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("ESC A is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x41]);
    assert_eq!(parsed.name, "A");
    assert!(parsed.meta);
    assert!(parsed.shift);

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn ss3_keys_and_keypad() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(&[0x1B, 0x4F, 0x50, 0x1B, 0x4F, 0x70]);

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("SS3 P is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x4F, 0x50]);
    assert_eq!(parsed.name, "f1");
    assert_eq!(parsed.code.as_deref(), Some("OP"));
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.super_key, Some(false));
    assert_eq!(parsed.hyper, Some(false));
    assert_eq!(parsed.sequence, "\x1bOP");

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("SS3 p is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x4F, 0x70]);
    assert_eq!(parsed.name, "0");
    assert!(parsed.number);
    assert_eq!(parsed.code.as_deref(), Some("Op"));
    assert_eq!(parsed.sequence, "0");
    assert_eq!(parsed.raw, "\x1bOp");

    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn ss3_cut_by_esc_or_timeout_is_a_response() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0x1B, 0x4F, 0x1B, 0x4F, 0x41]);
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1B, 0x4F],
        })
    );
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("SS3 A is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0x4F, 0x41]);
    assert_eq!(parsed.name, "up");
    assert_eq!(parsed.code.as_deref(), Some("OA"));
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert_eq!(parsed.sequence, "\x1bOA");
    assert_eq!(parser.read(), None);

    parser.push(&[0x1B, 0x4F]);
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1B, 0x4F],
        })
    );
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn esc_then_utf8_character_is_one_meta_key() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0x1B, 0xC3, 0xA9]);
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("ESC plus UTF-8 character is not a key".into());
    };
    assert_eq!(raw, [0x1B, 0xC3, 0xA9]);
    assert_eq!(parsed.name, "é");
    assert!(!parsed.ctrl);
    assert!(parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1bé");
    assert_eq!(parser.read(), None);

    // Invalid continuation after ESC + UTF-8 lead emits Escape and rescans.
    parser.push(&[0x1B, 0xC3, b'a']);
    let StdinEvent::Key { parsed: first, .. } = parser.read().ok_or("no escape event")? else {
        return Err("first event is not Escape".into());
    };
    assert_eq!(first.name, "escape");
    assert!(!first.meta);
    let StdinEvent::Key { parsed: second, .. } = parser.read().ok_or("no lead event")? else {
        return Err("second event is not a key".into());
    };
    assert_eq!(second.name, "C");
    assert!(second.meta);
    assert!(second.shift);
    let StdinEvent::Key { parsed: third, .. } = parser.read().ok_or("no trailing key")? else {
        return Err("third event is not a key".into());
    };
    assert_eq!(third.name, "a");
    assert!(!third.meta);

    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    assert_eq!(parser.read(), None);
    Ok(())
}

// Records (part 3 piece 1).

#[test]
fn options_default_matches_upstream() -> Result<(), Box<dyn Error>> {
    let o = StdinParserOptions::default();

    assert_eq!(o.timeout, Duration::from_millis(20));
    assert_eq!(o.max_pending_bytes, 65_536);
    assert!(o.use_kitty_keyboard);
    assert_eq!(o.protocol_context, StdinParserProtocolContext::default());
    let c = o.protocol_context;
    assert!(!c.kitty_keyboard_enabled);
    assert!(!c.private_capability_replies_active);
    assert!(!c.pixel_resolution_query_active);
    assert!(!c.explicit_width_cpr_active);
    assert!(!c.startup_cursor_cpr_active);
    Ok(())
}

#[test]
fn context_patch_sets_only_named_flags() -> Result<(), Box<dyn Error>> {
    let mut c = StdinParserProtocolContext::default();

    let a = StdinParserContextPatch {
        kitty_keyboard_enabled: Some(true),
        startup_cursor_cpr_active: Some(true),
        ..StdinParserContextPatch::default()
    };
    c.apply(a);
    assert!(c.kitty_keyboard_enabled);
    assert!(c.startup_cursor_cpr_active);
    assert!(!c.private_capability_replies_active);
    assert!(!c.pixel_resolution_query_active);
    assert!(!c.explicit_width_cpr_active);

    let b = StdinParserContextPatch {
        kitty_keyboard_enabled: Some(false),
        ..StdinParserContextPatch::default()
    };
    c.apply(b);
    assert!(!c.kitty_keyboard_enabled);
    assert!(c.startup_cursor_cpr_active);

    c.apply(StdinParserContextPatch::default());
    assert_eq!(
        c,
        StdinParserProtocolContext {
            startup_cursor_cpr_active: true,
            ..StdinParserProtocolContext::default()
        }
    );
    Ok(())
}

#[test]
fn protocol_and_encoding_names_match_upstream() -> Result<(), Box<dyn Error>> {
    assert_eq!(StdinResponseProtocol::Csi.as_str(), "csi");
    assert_eq!(StdinResponseProtocol::Cpr.as_str(), "cpr");
    assert_eq!(StdinResponseProtocol::Osc.as_str(), "osc");
    assert_eq!(StdinResponseProtocol::Dcs.as_str(), "dcs");
    assert_eq!(StdinResponseProtocol::Apc.as_str(), "apc");
    assert_eq!(StdinResponseProtocol::Unknown.as_str(), "unknown");
    assert_eq!(MouseEncoding::Sgr.as_str(), "sgr");
    assert_eq!(MouseEncoding::X10.as_str(), "x10");
    Ok(())
}
