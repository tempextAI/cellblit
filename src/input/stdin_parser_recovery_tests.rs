use crate::clock::{Clock, ManualClock};
use crate::input::{
    MouseEncoding, MouseEventType, ParsedKeySource, RawMouseEvent, RawMouseModifiers, StdinEvent,
    StdinParser, StdinParserOptions, StdinParserProtocolContext, StdinResponseProtocol,
};
use std::error::Error;
use std::time::{Duration, Instant};

fn parser(
    ctx: StdinParserProtocolContext,
    use_kitty_keyboard: bool,
) -> (StdinParser, ManualClock, Instant) {
    let clock = ManualClock::new();
    let t0 = clock.now();
    let options = StdinParserOptions::default()
        .with_clock(Box::new(clock.clone()))
        .with_protocol_context(ctx)
        .with_use_kitty_keyboard(use_kitty_keyboard);
    (StdinParser::new(options), clock, t0)
}

fn events(p: &mut StdinParser) -> Vec<StdinEvent> {
    let mut out = Vec::new();
    p.drain(|e| out.push(e));
    out
}

// Push a lone ESC, move the clock 20 ms, flush, and read the Escape key.
fn flushed_escape(p: &mut StdinParser, clock: &ManualClock) -> Result<StdinEvent, Box<dyn Error>> {
    p.push(&[0x1b]);
    clock.advance(Duration::from_millis(20));
    p.flush_timeout();
    p.read().ok_or_else(|| "no event".into())
}

#[test]
fn flushed_escape_then_sgr_continuation_is_mouse() -> Result<(), Box<dyn Error>> {
    let (mut p, clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    let StdinEvent::Key { raw, parsed, .. } = flushed_escape(&mut p, &clock)? else {
        return Err("flushed ESC is not a key".into());
    };
    assert_eq!(raw, [0x1b]);
    assert_eq!(parsed.name, "escape");
    assert!(!parsed.meta);
    assert_eq!(parsed.sequence, "\x1b");

    let continuation = b"[<0;10;5M";
    assert_eq!(continuation.len(), 9);
    p.push(continuation);
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Mouse {
            raw: b"\x1b[<0;10;5M".to_vec(),
            encoding: MouseEncoding::Sgr,
            event: RawMouseEvent {
                event_type: MouseEventType::Down,
                button: 0,
                x: 9,
                y: 4,
                modifiers: RawMouseModifiers::default(),
                scroll: None,
            },
        }
    );
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn flushed_escape_then_x10_continuation_is_mouse() -> Result<(), Box<dyn Error>> {
    let (mut p, clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    flushed_escape(&mut p, &clock)?;

    p.push(&[0x5b, 0x4d, 0x20, 0x2b, 0x26]);
    let StdinEvent::Mouse {
        raw,
        encoding,
        event,
    } = p.read().ok_or("no event")?
    else {
        return Err("continuation is not a mouse report".into());
    };
    assert_eq!(raw, [0x1b, 0x5b, 0x4d, 0x20, 0x2b, 0x26]);
    assert_eq!(encoding, MouseEncoding::X10);
    assert_eq!(event.event_type, MouseEventType::Down);
    assert_eq!(event.button, 0);
    assert_eq!(event.x, 10);
    assert_eq!(event.y, 5);
    assert_eq!(event.modifiers, RawMouseModifiers::default());
    assert_eq!(event.scroll, None);
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn flushed_escape_then_bracket_and_letter_are_two_keys() -> Result<(), Box<dyn Error>> {
    let (mut p, clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    flushed_escape(&mut p, &clock)?;

    p.push(b"[a");
    for name in ["[", "a"] {
        let event = p.read().ok_or("no event")?;
        let StdinEvent::Key { raw, parsed, .. } = &event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(raw, name.as_bytes());
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert!(!parsed.shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, name);
        assert_eq!(parsed.raw, name);
        assert_eq!(parsed.source, ParsedKeySource::Raw);
    }
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn flushed_escape_then_lone_bracket_waits_for_the_timeout() -> Result<(), Box<dyn Error>> {
    let (mut p, clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    flushed_escape(&mut p, &clock)?;

    p.push(b"[");
    assert_eq!(p.read(), None);

    clock.advance(Duration::from_millis(19));
    p.flush_timeout();
    assert_eq!(p.read(), None);

    clock.advance(Duration::from_millis(1));
    p.flush_timeout();
    let StdinEvent::Key { raw, parsed, .. } = p.read().ok_or("no event")? else {
        return Err("[ is not a key".into());
    };
    assert_eq!(raw, b"[");
    assert_eq!(parsed.name, "[");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "[");
    assert_eq!(parsed.raw, "[");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn recovery_flag_is_cleared_by_any_other_byte() -> Result<(), Box<dyn Error>> {
    let (mut p, clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    flushed_escape(&mut p, &clock)?;

    p.push(b"a");
    let StdinEvent::Key { raw, parsed, .. } = p.read().ok_or("no event")? else {
        return Err("a is not a key".into());
    };
    assert_eq!(raw, b"a");
    assert_eq!(parsed.name, "a");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "a");
    assert_eq!(parsed.raw, "a");
    assert_eq!(parsed.source, ParsedKeySource::Raw);

    p.push(b"[<0;10;5M");
    let out = events(&mut p);
    assert_eq!(out.len(), 9);
    let names = ["[", "<", "0", ";", "1", "0", ";", "5", "m"];
    for (event, name) in out.iter().zip(names) {
        let StdinEvent::Key { parsed, .. } = event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(parsed.name, name);
        assert_eq!(parsed.number, name.as_bytes()[0].is_ascii_digit());
        assert_eq!(parsed.shift, name == "m");
    }
    Ok(())
}

#[test]
fn malformed_continuation_stays_an_opaque_response() -> Result<(), Box<dyn Error>> {
    let (mut p, clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    flushed_escape(&mut p, &clock)?;

    p.push(b"[<0;10M");
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: b"[<0;10M".to_vec(),
        }
    );
    assert_eq!(p.read(), None);

    flushed_escape(&mut p, &clock)?;
    p.push(b"[<0;x");
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: b"[<0;".to_vec(),
        }
    );
    let StdinEvent::Key { raw, parsed, .. } = p.read().ok_or("no event")? else {
        return Err("x is not a key".into());
    };
    assert_eq!(raw, b"x");
    assert_eq!(parsed.name, "x");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "x");
    assert_eq!(parsed.raw, "x");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(p.read(), None);
    Ok(())
}
