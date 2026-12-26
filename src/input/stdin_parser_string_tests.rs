use super::*;
use crate::clock::ManualClock;
use std::error::Error;
use std::time::Duration;

#[test]
fn osc_ends_at_bel_or_st() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    let body: &[u8; 23] = b"\x1b]11;rgb:ffff/0000/0000";

    let mut with_bel = body.to_vec();
    with_bel.push(0x07);
    parser.push(&with_bel);
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Osc,
            sequence: with_bel,
        })
    );
    assert_eq!(parser.read(), None);

    let mut with_st = body.to_vec();
    with_st.push(0x1B);
    parser.push(&with_st);
    assert_eq!(parser.read(), None);

    parser.push(&[0x5C]);
    with_st.push(0x5C);
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Osc,
            sequence: with_st,
        })
    );
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn esc_inside_osc_without_backslash_interrupts_string() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());
    parser.push(b"\x1b]foo\x1b[A");

    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: b"\x1b]foo".to_vec(),
        })
    );
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no key event")? else {
        return Err("interrupting sequence did not decode as key".into());
    };
    assert_eq!(raw, b"\x1b[A");
    assert_eq!(parsed.name, "up");
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn dcs_and_apc_end_only_at_st() -> Result<(), Box<dyn Error>> {
    let mut parser = StdinParser::new(StdinParserOptions::default());

    let dcs = [0x1B, 0x50, 0x31, 0x24, 0x72, 0x07, 0x1B, 0x5C];
    parser.push(&dcs);
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Dcs,
            sequence: dcs.to_vec(),
        })
    );

    let apc = [0x1B, 0x5F, 0x47, 0x69, 0x3D, 0x31, 0x07, 0x1B, 0x5C];
    parser.push(&apc);
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Apc,
            sequence: apc.to_vec(),
        })
    );
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn unfinished_osc_flushes_unknown_at_the_timeout() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0x1B, 0x5D, 0x31, 0x31]);
    clock.advance(Duration::from_millis(19));
    parser.flush_timeout();
    assert_eq!(parser.read(), None);

    clock.advance(Duration::from_millis(1));
    parser.flush_timeout();
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1B, 0x5D, 0x31, 0x31],
        })
    );

    parser.push(b"a");
    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no key after flush")? else {
        return Err("byte after flushed OSC is not a key".into());
    };
    assert_eq!(raw, [0x61]);
    assert_eq!(parsed.name, "a");
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn split_dcs_and_apc_finish_on_split_st_and_flush_on_timeout() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    // Split ST without timeout completes as DCS.
    parser.push(&[0x1B, 0x50, 0x71, 0x1B]);
    assert_eq!(parser.read(), None);
    parser.push(&[0x5C]);
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Dcs,
            sequence: vec![0x1B, 0x50, 0x71, 0x1B, 0x5C],
        })
    );

    // Unterminated APC flushes as unknown at the timeout.
    parser.push(&[0x1B, 0x5F, 0x41, 0x42]);
    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    assert_eq!(
        parser.read(),
        Some(StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1B, 0x5F, 0x41, 0x42],
        })
    );
    assert_eq!(parser.read(), None);
    Ok(())
}

#[test]
fn reset_drops_a_held_string() -> Result<(), Box<dyn Error>> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default().with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);

    parser.push(&[0x1B, 0x5D, 0x30, 0x3B]);
    clock.advance(Duration::from_millis(20));
    parser.flush_timeout();
    parser.reset();
    parser.push(b"a\x07");

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("a is not a key".into());
    };
    assert_eq!(raw, [0x61]);
    assert_eq!(parsed.name, "a");
    assert_eq!(parsed.sequence, "a");

    let StdinEvent::Key { raw, parsed, .. } = parser.read().ok_or("no event")? else {
        return Err("BEL is not a key".into());
    };
    assert_eq!(raw, [0x07]);
    assert_eq!(parsed.name, "g");
    assert!(parsed.ctrl);
    assert_eq!(parsed.sequence, "\x07");

    assert_eq!(parser.read(), None);
    Ok(())
}
