use crate::clock::{Clock, ManualClock};
use crate::input::{
    StdinEvent, StdinParser, StdinParserContextPatch, StdinParserOptions,
    StdinParserProtocolContext, StdinResponseProtocol,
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

#[test]
fn private_reply_between_keys() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x61, 0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b, 0x34, 0x63, 0x62]);
    let out = events(&mut p);
    assert_eq!(out.len(), 3);

    for (index, byte, name) in [(0, 0x61, "a"), (2, 0x62, "b")] {
        let Some(StdinEvent::Key { raw, parsed, .. }) = out.get(index) else {
            return Err(format!("event {index} is not a key: {:?}", out.get(index)).into());
        };
        assert_eq!(raw.as_slice(), [byte]);
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert!(!parsed.shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, name);
    }
    assert_eq!(
        out.get(1),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Csi,
            sequence: vec![0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b, 0x34, 0x63],
        })
    );

    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn decrpm_reply_with_dollar() -> Result<(), Box<dyn Error>> {
    let reply = [
        0x1b, 0x5b, 0x3f, 0x32, 0x30, 0x32, 0x36, 0x3b, 0x32, 0x24, 0x79,
    ];
    let whole = vec![StdinEvent::Response {
        protocol: StdinResponseProtocol::Csi,
        sequence: reply.to_vec(),
    }];

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&reply);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, whole);

    let ctx = StdinParserProtocolContext {
        private_capability_replies_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(reply.get(..10).unwrap_or_default());
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);

    p.push(&[0x79]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, whole);
    Ok(())
}

#[test]
fn split_private_reply_flag_off_flushes_unknown() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(19));
    assert_eq!(p.read(), None);

    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b],
        }]
    );

    p.push(&[0x34, 0x63]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    let expected: [(u8, &str, bool); 2] = [(0x34, "4", true), (0x63, "c", false)];
    for (event, (byte, name, number)) in out.iter().zip(expected) {
        let StdinEvent::Key { raw, parsed, .. } = event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(raw.as_slice(), [byte]);
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert!(!parsed.shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, name);
        if number {
            assert!(parsed.number);
        }
    }
    Ok(())
}

#[test]
fn split_private_reply_flag_on_waits_and_completes() -> Result<(), Box<dyn Error>> {
    let ctx = StdinParserProtocolContext {
        private_capability_replies_active: true,
        ..StdinParserProtocolContext::default()
    };

    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.flush_timeout_at(t0 + Duration::from_secs(10));
    assert_eq!(p.read(), None);
    p.push(&[0x34, 0x63]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Csi,
            sequence: vec![0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b, 0x34, 0x63],
        }]
    );

    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.push(&[0x63]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Csi,
            sequence: vec![0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b, 0x63],
        }]
    );

    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x31]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.push(&[0x75]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Csi,
            sequence: vec![0x1b, 0x5b, 0x3f, 0x31, 0x75],
        }]
    );
    Ok(())
}

#[test]
fn deferred_private_reply_released_by_flag_off_or_stray_byte() -> Result<(), Box<dyn Error>> {
    let ctx = StdinParserProtocolContext {
        private_capability_replies_active: true,
        ..StdinParserProtocolContext::default()
    };
    let held = StdinEvent::Response {
        protocol: StdinResponseProtocol::Unknown,
        sequence: vec![0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b],
    };

    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.update_protocol_context(StdinParserContextPatch {
        private_capability_replies_active: Some(false),
        ..StdinParserContextPatch::default()
    });
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![held.clone()]);

    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.push(&[0x78]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(out.first(), Some(&held));
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.get(1) else {
        return Err(format!("second event is not a key: {:?}", out.get(1)).into());
    };
    assert_eq!(raw.as_slice(), [0x78]);
    assert_eq!(parsed.name, "x");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "x");
    Ok(())
}

#[test]
fn esc_inside_private_reply_flushes_unknown() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x3f, 0x36, 0x32, 0x1b, 0x5b, 0x41]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x3f, 0x36, 0x32],
        })
    );
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.get(1) else {
        return Err(format!("second event is not a key: {:?}", out.get(1)).into());
    };
    assert_eq!(raw.as_slice(), [0x1b, 0x5b, 0x41]);
    assert_eq!(parsed.name, "up");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b[A");
    Ok(())
}
