use crate::clock::ManualClock;
use crate::input::{
    KeyEvent, ParsedKeySource, StdinEvent, StdinParser, StdinParserOptions, StdinResponseProtocol,
};
use std::error::Error;
use std::time::Duration;

fn parser_with(max_pending: usize) -> (StdinParser, ManualClock) {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default()
        .with_max_pending_bytes(max_pending)
        .with_clock(Box::new(clock.clone()));
    (StdinParser::new(options), clock)
}

#[test]
fn paste_in_one_chunk_keeps_keys_before_and_after_in_order() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    let input = b"a\x1b[200~hello\x1b[201~x";
    assert_eq!(input.len(), 19);
    p.push(input);

    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("not the key a".into());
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
    assert_eq!(event, Some(KeyEvent::char('a')));
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Paste {
            bytes: b"hello".to_vec(),
            metadata: None,
        }
    );
    let third = p.read().ok_or("no event")?;
    assert!(
        !matches!(
            third,
            StdinEvent::Response {
                protocol: StdinResponseProtocol::Csi,
                ..
            }
        ),
        "the end marker leaked as a reply: {third:?}"
    );
    let StdinEvent::Key { raw, parsed, event } = third else {
        return Err("not the key x".into());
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
    assert_eq!(event, Some(KeyEvent::char('x')));
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn paste_end_marker_split_across_pushes() -> Result<(), Box<dyn Error>> {
    let (mut p, clock) = parser_with(65_536);
    p.push(b"\x1b[200~ab\x1b[20");
    assert_eq!(p.read(), None);

    clock.advance(Duration::from_secs(1));
    p.flush_timeout();
    assert_eq!(p.read(), None);

    p.push(b"1~c");
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Paste {
            bytes: b"ab".to_vec(),
            metadata: None,
        }
    );
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("not the key c".into());
    };
    assert_eq!(raw, b"c");
    assert_eq!(parsed.name, "c");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "c");
    assert_eq!(parsed.raw, "c");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(event, Some(KeyEvent::char('c')));
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn paste_start_marker_split_across_pushes() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    p.push(b"\x1b[20");
    assert_eq!(p.read(), None);

    p.push(b"0~xy\x1b[201~");
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Paste {
            bytes: b"xy".to_vec(),
            metadata: None,
        }
    );
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn empty_paste_is_one_event_with_no_bytes() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    p.push(b"\x1b[200~\x1b[201~");

    let first = p.read().ok_or("no event")?;
    assert_eq!(p.read(), None);
    let StdinEvent::Paste { bytes, metadata } = first else {
        return Err(format!("not a paste: {first:?}").into());
    };
    assert_eq!(bytes.len(), 0);
    assert!(bytes.is_empty(), "expected empty, got {bytes:?}");
    assert_eq!(metadata, None);
    Ok(())
}

#[test]
fn paste_body_bytes_are_not_parsed() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    p.push(b"\x1b[200~\x1b[A\x03\x1b]0;t\x07\x1b[201~");

    let first = p.read().ok_or("no event")?;
    assert_eq!(p.read(), None);
    let StdinEvent::Paste { bytes, metadata } = first else {
        return Err(format!("not a paste: {first:?}").into());
    };
    assert_eq!(bytes, b"\x1b[A\x03\x1b]0;t\x07");
    assert_eq!(bytes.len(), 10);
    assert_eq!(metadata, None);
    Ok(())
}

#[test]
fn paste_fed_one_byte_per_push() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    let input = b"\x1b[200~hi\x1b[201~";
    assert_eq!(input.len(), 14);
    for byte in input {
        p.push(std::slice::from_ref(byte));
    }
    let mut out = Vec::new();
    p.drain(|e| out.push(e));

    assert_eq!(out.len(), 1);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Paste {
            bytes: b"hi".to_vec(),
            metadata: None,
        })
    );
    assert!(!out.iter().any(|e| matches!(e, StdinEvent::Key { .. })));
    Ok(())
}

#[test]
fn paste_of_exactly_the_cap_is_delivered() -> Result<(), Box<dyn Error>> {
    assert_eq!(super::MAX_PASTE_BUFFER_SIZE, 4 * 1024 * 1024);
    let (mut p, _clock) = parser_with(65_536);
    let chunk = vec![b'E'; 1 << 20];
    p.push(b"\x1b[200~");
    for _ in 0..4 {
        p.push(&chunk);
    }
    p.push(b"\x1b[201~");

    let first = p.read().ok_or("no event")?;
    let StdinEvent::Paste { bytes, metadata } = first else {
        return Err("event 0 is not a paste".into());
    };
    assert_eq!(bytes.len(), 4 * 1024 * 1024);
    assert_eq!(metadata, None);
    assert!(bytes.iter().all(|&b| b == b'E'));
    assert!(p.read().is_none(), "an event after the paste");
    Ok(())
}

#[test]
fn paste_one_byte_past_the_cap_reports_once_and_drops_the_body() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    let chunk = vec![b'X'; 1 << 20];
    p.push(b"\x1b[200~");
    for _ in 0..4 {
        p.push(&chunk);
    }
    p.push(b"X");
    p.push(b"\x1b[201~z");
    let mut out = Vec::new();
    p.drain(|e| out.push(e));

    assert_eq!(out.len(), 2);
    assert!(
        matches!(out.first(), Some(StdinEvent::PasteOverflow)),
        "event 0 is not PasteOverflow"
    );
    let Some(StdinEvent::Key { raw, parsed, event }) = out.get(1) else {
        return Err("event 1 is not a key".into());
    };
    assert_eq!(raw, b"z");
    assert_eq!(parsed.name, "z");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "z");
    assert_eq!(parsed.raw, "z");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(*event, Some(KeyEvent::char('z')));
    assert!(!out.iter().any(|e| matches!(e, StdinEvent::Paste { .. })));
    Ok(())
}

#[test]
fn dropped_paste_still_finds_a_split_end_marker() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    let chunk = vec![b'X'; 1 << 20];
    p.push(b"\x1b[200~");
    for _ in 0..4 {
        p.push(&chunk);
    }
    p.push(b"X");
    p.push(b"\x1b[20");
    p.push(b"1~z");
    let mut out = Vec::new();
    p.drain(|e| out.push(e));

    assert_eq!(out.len(), 2);
    assert!(
        matches!(out.first(), Some(StdinEvent::PasteOverflow)),
        "event 0 is not PasteOverflow"
    );
    let Some(StdinEvent::Key { raw, parsed, event }) = out.get(1) else {
        return Err("event 1 is not a key".into());
    };
    assert_eq!(raw, b"z");
    assert_eq!(parsed.name, "z");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "z");
    assert_eq!(parsed.raw, "z");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(*event, Some(KeyEvent::char('z')));
    Ok(())
}

#[test]
fn paste_after_an_overflowed_paste_is_normal() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(65_536);
    let chunk = vec![b'X'; 1 << 20];
    p.push(b"\x1b[200~");
    for _ in 0..4 {
        p.push(&chunk);
    }
    p.push(b"X");
    p.push(b"\x1b[201~z");
    let mut out = Vec::new();
    p.drain(|e| out.push(e));

    assert_eq!(out.len(), 2);
    assert!(
        matches!(out.first(), Some(StdinEvent::PasteOverflow)),
        "event 0 is not PasteOverflow"
    );
    let Some(StdinEvent::Key { raw, parsed, event }) = out.get(1) else {
        return Err("event 1 is not a key".into());
    };
    assert_eq!(raw, b"z");
    assert_eq!(parsed.name, "z");
    assert_eq!(*event, Some(KeyEvent::char('z')));

    p.push(b"\x1b[200~ok\x1b[201~");
    assert_eq!(
        p.read().ok_or("no event")?,
        StdinEvent::Paste {
            bytes: b"ok".to_vec(),
            metadata: None,
        }
    );
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn pending_bound_holds_exactly_the_maximum() -> Result<(), Box<dyn Error>> {
    let (mut p, clock) = parser_with(300);
    let mut input = b"\x1b[".to_vec();
    input.extend_from_slice(&[b'1'; 298]);
    assert_eq!(input.len(), 300);
    p.push(&input);
    assert_eq!(p.read(), None);

    clock.advance(Duration::from_millis(20));
    p.flush_timeout();
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 300);
    assert_eq!(sequence.get(..2), Some(&b"\x1b["[..]));
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn pending_bound_flushes_one_past_and_a_csi_tail_stays_input() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(300);
    let mut input = b"\x1b[".to_vec();
    input.extend_from_slice(&[b'1'; 299]);
    assert_eq!(input.len(), 301);
    p.push(&input);
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 301);
    assert_eq!(p.read(), None);

    p.push(b"1a");
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("not the key 1".into());
    };
    assert_eq!(raw, b"1");
    assert_eq!(parsed.name, "1");
    assert!(parsed.number);
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "1");
    assert_eq!(parsed.raw, "1");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(event, Some(KeyEvent::char('1')));
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("not the key a".into());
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
    assert_eq!(event, Some(KeyEvent::char('a')));
    Ok(())
}

#[test]
fn pending_bound_never_applies_to_plain_keys_or_a_paste_body() -> Result<(), Box<dyn Error>> {
    let (mut p, clock) = parser_with(300);
    p.push(&[b'a'; 1000]);
    let mut out = Vec::new();
    p.drain(|e| out.push(e));
    assert_eq!(out.len(), 1000);
    for key in &out {
        let StdinEvent::Key { raw, parsed, event } = key else {
            return Err(format!("not a key: {key:?}").into());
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
        assert_eq!(*event, Some(KeyEvent::char('a')));
    }

    p.push(b"\x1b[200~");
    p.push(&[b'x'; 1000]);
    assert_eq!(p.read(), None);
    clock.advance(Duration::from_millis(20));
    p.flush_timeout();
    assert_eq!(p.read(), None);

    p.push(b"\x1b[201~");
    let StdinEvent::Paste { bytes, .. } = p.read().ok_or("no event")? else {
        return Err("not a paste".into());
    };
    assert_eq!(bytes.len(), 1000);
    assert!(bytes.iter().all(|&b| b == b'x'));
    Ok(())
}

#[test]
fn oversized_osc_tail_is_dropped_through_bel() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(300);
    let mut input = b"\x1b]".to_vec();
    input.extend_from_slice(&[b'x'; 299]);
    assert_eq!(input.len(), 301);
    p.push(&input);
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 301);
    assert_eq!(sequence.get(..2), Some(&b"\x1b]"[..]));

    p.push(b"yyyy\x07ab");
    let mut out = Vec::new();
    p.drain(|e| out.push(e));
    assert_eq!(out.len(), 2);
    for (key, name) in out.iter().zip(["a", "b"]) {
        let StdinEvent::Key { raw, parsed, event } = key else {
            return Err(format!("not the key {name}: {key:?}").into());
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
        assert_eq!(*event, name.chars().next().map(KeyEvent::char));
    }
    Ok(())
}

#[test]
fn oversized_dcs_tail_ends_only_at_st() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock) = parser_with(300);
    let mut input = b"\x1bP".to_vec();
    input.extend_from_slice(&[b'x'; 298]);
    input.push(0x1b);
    assert_eq!(input.len(), 301);
    p.push(&input);
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("phase 1: not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 301);
    p.push(b"\\z");
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("not the key z".into());
    };
    assert_eq!(raw, b"z");
    assert_eq!(parsed.name, "z");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "z");
    assert_eq!(parsed.raw, "z");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(event, Some(KeyEvent::char('z')));

    let mut input = b"\x1bP".to_vec();
    input.extend_from_slice(&[b'x'; 299]);
    assert_eq!(input.len(), 301);
    p.push(&input);
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("phase 2: not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 301);
    p.push(b"q\x07r\x1b");
    assert_eq!(p.read(), None);
    p.push(b"\\k");
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("not the key k".into());
    };
    assert_eq!(raw, b"k");
    assert_eq!(parsed.name, "k");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "k");
    assert_eq!(parsed.raw, "k");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(event, Some(KeyEvent::char('k')));
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn oversized_apc_tail_ends_at_st_not_c1_or_at_a_timeout() -> Result<(), Box<dyn Error>> {
    let (mut p, clock) = parser_with(300);
    let mut input = b"\x1b_".to_vec();
    input.extend_from_slice(&[b'x'; 299]);
    assert_eq!(input.len(), 301);

    p.push(&input);
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("phase 1: not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 301);
    // BEL does not end an APC, and 0x9C is not a terminator: it is also a
    // UTF-8 byte, so it must not end the drop and let the rest become keys.
    p.push(b"\x07q\x9cw");
    assert_eq!(p.read(), None);
    p.push(b"\x1b\\w");
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("phase 1: not the key w".into());
    };
    assert_eq!(raw, b"w");
    assert_eq!(parsed.name, "w");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "w");
    assert_eq!(parsed.raw, "w");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(event, Some(KeyEvent::char('w')));
    assert_eq!(p.read(), None);

    p.push(&input);
    let StdinEvent::Response { protocol, sequence } = p.read().ok_or("no event")? else {
        return Err("phase 2: not a reply".into());
    };
    assert_eq!(protocol, StdinResponseProtocol::Unknown);
    assert_eq!(sequence.len(), 301);
    p.push(b"q");
    assert_eq!(p.read(), None);
    clock.advance(Duration::from_millis(20));
    p.flush_timeout();
    assert_eq!(p.read(), None);
    p.push(b"w");
    let StdinEvent::Key { raw, parsed, event } = p.read().ok_or("no event")? else {
        return Err("phase 2: not the key w".into());
    };
    assert_eq!(raw, b"w");
    assert_eq!(parsed.name, "w");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "w");
    assert_eq!(parsed.raw, "w");
    assert_eq!(parsed.source, ParsedKeySource::Raw);
    assert_eq!(event, Some(KeyEvent::char('w')));
    Ok(())
}
