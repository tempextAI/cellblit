use crate::clock::{Clock, ManualClock};
use crate::input::{
    MouseEncoding, MouseEventType, ParsedKeySource, RawMouseEvent, RawMouseModifiers,
    RawScrollDirection, RawScrollInfo, StdinEvent, StdinParser, StdinParserContextPatch,
    StdinParserOptions, StdinParserProtocolContext, StdinResponseProtocol,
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
fn csi_final_byte_keys() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[
        0x1b, 0x5b, 0x41, 0x1b, 0x5b, 0x5b, 0x41, 0x1b, 0x5b, 0x32, 0x24,
    ]);
    let out = events(&mut p);
    assert_eq!(out.len(), 3);

    let expected: [(&[u8], &str, bool, &str, &str); 3] = [
        (&[0x1b, 0x5b, 0x41], "up", false, "\x1b[A", "[A"),
        (&[0x1b, 0x5b, 0x5b, 0x41], "f1", false, "\x1b[[A", "[[A"),
        (&[0x1b, 0x5b, 0x32, 0x24], "insert", true, "\x1b[2$", "[2$"),
    ];
    for (event, (want_raw, name, shift, sequence, code)) in out.iter().zip(expected) {
        let StdinEvent::Key { raw, parsed, .. } = event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(raw.as_slice(), want_raw);
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert_eq!(parsed.shift, shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, sequence);
        assert_eq!(parsed.code.as_deref(), Some(code));
    }

    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn focus_in_and_out_are_csi_responses() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    for sequence in [[0x1b, 0x5b, 0x49], [0x1b, 0x5b, 0x4f]] {
        p.push(&sequence);
        let out = events(&mut p);
        assert_eq!(out.len(), 1);
        assert_eq!(
            out,
            vec![StdinEvent::Response {
                protocol: StdinResponseProtocol::Csi,
                sequence: sequence.to_vec(),
            }]
        );
    }
    Ok(())
}

#[test]
fn x10_mouse_complete_and_split() -> Result<(), Box<dyn Error>> {
    let report = [0x1b, 0x5b, 0x4d, 0x20, 0x2b, 0x26];
    let down = StdinEvent::Mouse {
        raw: report.to_vec(),
        encoding: MouseEncoding::X10,
        event: RawMouseEvent {
            event_type: MouseEventType::Down,
            button: 0,
            x: 10,
            y: 5,
            modifiers: RawMouseModifiers::default(),
            scroll: None,
        },
    };

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&report);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![down.clone()]);

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&report[..5]);
    assert_eq!(p.read(), None);
    p.push(&report[5..]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![down]);
    Ok(())
}

#[test]
fn x10_short_report_flushes_unknown_at_timeout() -> Result<(), Box<dyn Error>> {
    let short = [0x1b, 0x5b, 0x4d, 0x20, 0x2b];
    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&short);

    p.flush_timeout_at(t0 + Duration::from_millis(19));
    assert_eq!(p.read(), None);

    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: short.to_vec(),
        }]
    );

    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn sgr_mouse_one_chunk_and_reset_mouse_state() -> Result<(), Box<dyn Error>> {
    let press = b"\x1b[<0;10;5M";
    let drag_motion = b"\x1b[<32;11;5M";
    let wheel_motion = b"\x1b[<96;11;5M";
    let mouse = |raw: &[u8], event_type, x, y| StdinEvent::Mouse {
        raw: raw.to_vec(),
        encoding: MouseEncoding::Sgr,
        event: RawMouseEvent {
            event_type,
            button: 0,
            x,
            y,
            modifiers: RawMouseModifiers::default(),
            scroll: None,
        },
    };

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(press);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![mouse(press, MouseEventType::Down, 9, 4)]);
    p.push(drag_motion);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![mouse(drag_motion, MouseEventType::Drag, 10, 4)]);
    p.push(wheel_motion);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![mouse(wheel_motion, MouseEventType::Drag, 10, 4)]);

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(press);
    let _ = events(&mut p);
    p.reset_mouse_state();
    p.push(wheel_motion);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(out, vec![mouse(wheel_motion, MouseEventType::Move, 10, 4)]);
    Ok(())
}

#[test]
fn csi_interrupted_by_esc_or_timeout_is_unknown() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x31, 0x1b, 0x5b, 0x41]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31],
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

    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x31]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31],
        }]
    );
    Ok(())
}

#[test]
fn cursor_reports_and_modified_f3_respect_cpr_context() -> Result<(), Box<dyn Error>> {
    // With no CPR pending in legacy mode, `CSI 1;5 R` is Ctrl+F3 (issue 196)
    // while row-12 `CSI 12;40 R` remains a cursor position report.
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[
        0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x52, 0x1b, 0x5b, 0x31, 0x32, 0x3b, 0x34, 0x30, 0x52,
    ]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.first() else {
        return Err(format!("first event is not Ctrl+F3: {:?}", out.first()).into());
    };
    assert_eq!(raw.as_slice(), [0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x52]);
    assert_eq!(parsed.name, "f3");
    assert!(parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert_eq!(
        out.get(1),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Cpr,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b, 0x34, 0x30, 0x52],
        })
    );

    // While a CPR query is pending, both `CSI 1;5 R` and `CSI 12;40 R` are CPR replies.
    let cpr_ctx = StdinParserProtocolContext {
        startup_cursor_cpr_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, _t0) = parser(cpr_ctx, true);
    p.push(&[
        0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x52, 0x1b, 0x5b, 0x31, 0x32, 0x3b, 0x34, 0x30, 0x52,
    ]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out,
        vec![
            StdinEvent::Response {
                protocol: StdinResponseProtocol::Cpr,
                sequence: vec![0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x52],
            },
            StdinEvent::Response {
                protocol: StdinResponseProtocol::Cpr,
                sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b, 0x34, 0x30, 0x52],
            },
        ]
    );
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn ctrl_up_is_key_with_ctrl() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x41]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.first() else {
        return Err(format!("not a key: {out:?}").into());
    };
    assert_eq!(raw.as_slice(), [0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x41]);
    assert_eq!(parsed.name, "up");
    assert!(parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b[1;5A");
    assert_eq!(parsed.code.as_deref(), Some("[A"));
    Ok(())
}

#[test]
fn tilde_ctrl_f3_is_key() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x31, 0x33, 0x3b, 0x35, 0x7e]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.first() else {
        return Err(format!("not a key: {out:?}").into());
    };
    assert_eq!(raw.as_slice(), [0x1b, 0x5b, 0x31, 0x33, 0x3b, 0x35, 0x7e]);
    assert_eq!(parsed.name, "f3");
    assert!(parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b[13;5~");
    assert_eq!(parsed.code.as_deref(), Some("[13~"));
    Ok(())
}

#[test]
fn split_parametric_flushes_unknown_with_flags_off() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x31, 0x32, 0x3b]);
    assert_eq!(p.read(), None);

    p.flush_timeout_at(t0 + Duration::from_millis(19));
    assert_eq!(p.read(), None);

    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b],
        }]
    );
    assert_eq!(p.read(), None);

    p.push(&[0x34, 0x30, 0x52]);
    let out = events(&mut p);
    assert_eq!(out.len(), 3);
    let expected: [(u8, &str, bool, &str, bool); 3] = [
        (0x34, "4", false, "4", true),
        (0x30, "0", false, "0", true),
        (0x52, "r", true, "R", false),
    ];
    for (event, (byte, name, shift, sequence, number)) in out.iter().zip(expected) {
        let StdinEvent::Key { raw, parsed, .. } = event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(raw.as_slice(), [byte]);
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert_eq!(parsed.shift, shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, sequence);
        if number {
            assert!(parsed.number);
        }
    }
    Ok(())
}

#[test]
fn esc_inside_parametric_flushes_unknown() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x31, 0x32, 0x3b, 0x1b, 0x5b, 0x41]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b],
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

#[test]
fn kitty_u_form_follows_use_kitty_keyboard() -> Result<(), Box<dyn Error>> {
    let unit = [0x1b, 0x5b, 0x39, 0x37, 0x3b, 0x35, 0x75];

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&unit);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.first() else {
        return Err(format!("not a key: {out:?}").into());
    };
    assert_eq!(raw.as_slice(), unit);
    assert_eq!(parsed.name, "a");
    assert!(parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "a");
    assert_eq!(parsed.source, ParsedKeySource::Kitty);

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), false);
    p.push(&unit);
    let out = events(&mut p);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Csi,
            sequence: unit.to_vec(),
        }]
    );
    Ok(())
}

#[test]
fn split_sgr_report_waits_past_timeout() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x30]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.flush_timeout_at(t0 + Duration::from_secs(10));
    assert_eq!(p.read(), None);

    p.push(&[0x3b, 0x35, 0x4d]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Mouse {
            raw: vec![0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x30, 0x3b, 0x35, 0x4d],
            encoding: MouseEncoding::Sgr,
            event: RawMouseEvent {
                event_type: MouseEventType::Down,
                button: 0,
                x: 9,
                y: 4,
                modifiers: RawMouseModifiers::default(),
                scroll: None,
            },
        }]
    );
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn deferred_sgr_then_plain_byte_flushes_unknown() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x30]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);

    p.push(&[0x78]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x30],
        })
    );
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
fn esc_ends_sgr_unit_live_or_deferred() -> Result<(), Box<dyn Error>> {
    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x1b, 0x5b, 0x42]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31],
        })
    );
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.get(1) else {
        return Err(format!("second event is not a key: {:?}", out.get(1)).into());
    };
    assert_eq!(raw.as_slice(), [0x1b, 0x5b, 0x42]);
    assert_eq!(parsed.name, "down");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "\x1b[B");

    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x30]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.push(&[0x1b, 0x5b, 0x41]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x3c, 0x30, 0x3b, 0x31, 0x30],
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

#[test]
fn sgr_press_release_scroll_in_one_push() -> Result<(), Box<dyn Error>> {
    let press = b"\x1b[<0;10;5M";
    let release = b"\x1b[<0;10;5m";
    let scroll = b"\x1b[<64;3;4M";
    let mouse = |raw: &[u8], event_type, x, y, scroll| StdinEvent::Mouse {
        raw: raw.to_vec(),
        encoding: MouseEncoding::Sgr,
        event: RawMouseEvent {
            event_type,
            button: 0,
            x,
            y,
            modifiers: RawMouseModifiers::default(),
            scroll,
        },
    };

    let (mut p, _clock, _t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&[press.as_slice(), release, scroll].concat());
    let out = events(&mut p);
    assert_eq!(out.len(), 3);
    assert_eq!(
        out,
        vec![
            mouse(press, MouseEventType::Down, 9, 4, None),
            mouse(release, MouseEventType::Up, 9, 4, None),
            mouse(
                scroll,
                MouseEventType::Scroll,
                2,
                3,
                Some(RawScrollInfo {
                    direction: RawScrollDirection::Up,
                    delta: 1,
                }),
            ),
        ]
    );
    Ok(())
}

#[test]
fn startup_cpr_flag_defers_split_report() -> Result<(), Box<dyn Error>> {
    let ctx = StdinParserProtocolContext {
        startup_cursor_cpr_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x31, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.flush_timeout_at(t0 + Duration::from_secs(10));
    assert_eq!(p.read(), None);

    p.push(&[0x34, 0x30, 0x52]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Cpr,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b, 0x34, 0x30, 0x52],
        }]
    );
    assert_eq!(p.read(), None);
    Ok(())
}

#[test]
fn explicit_width_flag_defers_only_first_param_one() -> Result<(), Box<dyn Error>> {
    let ctx = StdinParserProtocolContext {
        explicit_width_cpr_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x31, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b],
        }]
    );

    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x31, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.push(&[0x35, 0x52]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Cpr,
            sequence: vec![0x1b, 0x5b, 0x31, 0x3b, 0x35, 0x52],
        }]
    );
    Ok(())
}

#[test]
fn turning_flag_off_releases_deferred_report() -> Result<(), Box<dyn Error>> {
    let ctx = StdinParserProtocolContext {
        startup_cursor_cpr_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x31, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);

    p.update_protocol_context(StdinParserContextPatch {
        startup_cursor_cpr_active: Some(false),
        ..StdinParserContextPatch::default()
    });
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b],
        }]
    );
    assert_eq!(p.read(), None);

    p.push(&[0x34, 0x30, 0x52]);
    let out = events(&mut p);
    assert_eq!(out.len(), 3);
    let expected: [(u8, &str, bool, &str, bool); 3] = [
        (0x34, "4", false, "4", true),
        (0x30, "0", false, "0", true),
        (0x52, "r", true, "R", false),
    ];
    for (event, (byte, name, shift, sequence, number)) in out.iter().zip(expected) {
        let StdinEvent::Key { raw, parsed, .. } = event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(raw.as_slice(), [byte]);
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert_eq!(parsed.shift, shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, sequence);
        if number {
            assert!(parsed.number);
        }
    }
    Ok(())
}

#[test]
fn deferred_report_needs_a_digit_before_the_final_byte() -> Result<(), Box<dyn Error>> {
    let ctx = StdinParserProtocolContext {
        startup_cursor_cpr_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&[0x1b, 0x5b, 0x31, 0x32, 0x3b]);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);

    p.push(&[0x52]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    assert_eq!(
        out.first(),
        Some(&StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: vec![0x1b, 0x5b, 0x31, 0x32, 0x3b],
        })
    );
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.get(1) else {
        return Err(format!("second event is not a key: {:?}", out.get(1)).into());
    };
    assert_eq!(raw.as_slice(), [0x52]);
    assert_eq!(parsed.name, "r");
    assert!(!parsed.ctrl);
    assert!(!parsed.meta);
    assert!(parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "R");
    Ok(())
}

#[test]
fn kitty_flag_defers_split_kitty_key() -> Result<(), Box<dyn Error>> {
    let first = [0x1b, 0x5b, 0x39, 0x37, 0x3a, 0x36, 0x35, 0x3b];
    let ctx = StdinParserProtocolContext {
        kitty_keyboard_enabled: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&first);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    p.push(&[0x35, 0x75]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    let Some(StdinEvent::Key { raw, parsed, .. }) = out.first() else {
        return Err(format!("not a key: {out:?}").into());
    };
    assert_eq!(
        raw.as_slice(),
        [0x1b, 0x5b, 0x39, 0x37, 0x3a, 0x36, 0x35, 0x3b, 0x35, 0x75]
    );
    assert_eq!(parsed.name, "a");
    assert!(parsed.ctrl);
    assert!(!parsed.meta);
    assert!(!parsed.shift);
    assert!(!parsed.option);
    assert_eq!(parsed.sequence, "a");
    assert_eq!(parsed.source, ParsedKeySource::Kitty);

    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&first);
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: first.to_vec(),
        }]
    );
    p.push(&[0x35, 0x75]);
    let out = events(&mut p);
    assert_eq!(out.len(), 2);
    let expected: [(u8, &str, &str, bool); 2] = [(0x35, "5", "5", true), (0x75, "u", "u", false)];
    for (event, (byte, name, sequence, number)) in out.iter().zip(expected) {
        let StdinEvent::Key { raw, parsed, .. } = event else {
            return Err(format!("{name}: not a key: {event:?}").into());
        };
        assert_eq!(raw.as_slice(), [byte]);
        assert_eq!(parsed.name, name);
        assert!(!parsed.ctrl);
        assert!(!parsed.meta);
        assert!(!parsed.shift);
        assert!(!parsed.option);
        assert_eq!(parsed.sequence, sequence);
        if number {
            assert!(parsed.number);
        }
    }
    Ok(())
}

#[test]
fn pixel_resolution_flag_defers_and_reports_pending() -> Result<(), Box<dyn Error>> {
    let first = [0x1b, 0x5b, 0x34, 0x3b, 0x31, 0x30, 0x30, 0x3b];
    let ctx = StdinParserProtocolContext {
        pixel_resolution_query_active: true,
        ..StdinParserProtocolContext::default()
    };
    let (mut p, _clock, t0) = parser(ctx, true);
    p.push(&first);
    assert!(p.has_pending_pixel_resolution_response());
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    assert_eq!(p.read(), None);
    assert!(p.has_pending_pixel_resolution_response());
    p.push(&[0x32, 0x30, 0x30, 0x74]);
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Csi,
            sequence: vec![
                0x1b, 0x5b, 0x34, 0x3b, 0x31, 0x30, 0x30, 0x3b, 0x32, 0x30, 0x30, 0x74,
            ],
        }]
    );
    assert!(!p.has_pending_pixel_resolution_response());

    let (mut p, _clock, t0) = parser(StdinParserProtocolContext::default(), true);
    p.push(&first);
    assert!(!p.has_pending_pixel_resolution_response());
    p.flush_timeout_at(t0 + Duration::from_millis(20));
    let out = events(&mut p);
    assert_eq!(out.len(), 1);
    assert_eq!(
        out,
        vec![StdinEvent::Response {
            protocol: StdinResponseProtocol::Unknown,
            sequence: first.to_vec(),
        }]
    );
    Ok(())
}
