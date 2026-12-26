//! Upstream stdin-parser conformance test suite.
//!
//! Runs every vector in `tests/fixtures/stdin_parser_conformance.json` through
//! [`StdinParser`] both as given and one byte at a time, advancing the manual
//! clock across each `null` pause step and once more after the final step.

use std::fmt::Write as _;
use std::time::Duration;

use cellblit::ManualClock;
use cellblit::input::{
    Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind, MouseEventType, ParseError, StdinEvent, StdinParser,
    StdinParserOptions, StdinParserProtocolContext,
};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_millis(20);
const FIXTURE_JSON: &str = include_str!("fixtures/stdin_parser_conformance.json");

/// Formats `text` as a JavaScript `JSON.stringify` string literal.
fn js_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 => {
                let code = u32::from(c);
                let _ = write!(out, "\\u{code:04x}");
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const fn mouse_type(kind: MouseEventType) -> &'static str {
    match kind {
        MouseEventType::Down => "down",
        MouseEventType::Up => "up",
        MouseEventType::Move => "move",
        MouseEventType::Drag => "drag",
        MouseEventType::DragEnd => "drag-end",
        MouseEventType::Drop => "drop",
        MouseEventType::Over => "over",
        MouseEventType::Out => "out",
        MouseEventType::Scroll => "scroll",
    }
}

fn event_notation(event: &StdinEvent) -> String {
    match event {
        StdinEvent::Key { parsed, .. } => {
            let mut out = format!("key({}", js_string(&parsed.name));
            let flags = [
                (parsed.ctrl, " ctrl"),
                (parsed.meta, " meta"),
                (parsed.shift, " shift"),
                (parsed.super_key == Some(true), " super"),
                (parsed.hyper == Some(true), " hyper"),
                (parsed.caps_lock == Some(true), " capslock"),
                (parsed.num_lock == Some(true), " numlock"),
                (parsed.event_type == KeyEventType::Release, " release"),
                (
                    parsed.event_type == KeyEventType::Repeat || parsed.repeated == Some(true),
                    " repeat",
                ),
            ];
            for (enabled, label) in flags {
                if enabled {
                    out.push_str(label);
                }
            }
            out.push(')');
            out
        }
        StdinEvent::Mouse { event, .. } => {
            let kind = mouse_type(event.event_type);
            let mut out = format!("mouse({kind} {},{} b{}", event.x, event.y, event.button);
            let flags = [
                (event.modifiers.shift, " shift"),
                (event.modifiers.alt, " meta"),
                (event.modifiers.ctrl, " ctrl"),
            ];
            for (enabled, label) in flags {
                if enabled {
                    out.push_str(label);
                }
            }
            out.push(')');
            out
        }
        StdinEvent::Response { sequence, .. } => {
            let latin1: String = sequence.iter().map(|&byte| char::from(byte)).collect();
            format!("response({})", js_string(&latin1))
        }
        StdinEvent::Paste { bytes, .. } => {
            format!("paste({})", js_string(&String::from_utf8_lossy(bytes)))
        }
        _ => String::from("unknown-event"),
    }
}

fn parse_step(step: &Value) -> Result<Option<Vec<u8>>, String> {
    match step {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.as_bytes().to_vec())),
        Value::Array(items) => {
            let mut bytes = Vec::with_capacity(items.len());
            for item in items {
                let raw = item
                    .as_u64()
                    .ok_or_else(|| format!("non-integer byte in step: {item}"))?;
                let byte =
                    u8::try_from(raw).map_err(|_| format!("byte out of range 0..=255: {raw}"))?;
                bytes.push(byte);
            }
            Ok(Some(bytes))
        }
        other => Err(format!("unsupported step value: {other}")),
    }
}

fn parse_context(value: Option<&Value>) -> Result<StdinParserProtocolContext, String> {
    let mut context = StdinParserProtocolContext::default();
    let Some(obj) = value.filter(|v| v.is_object()) else {
        return Ok(context);
    };
    if let Some(kitty) = obj.get("kitty").and_then(Value::as_bool) {
        context.kitty_keyboard_enabled = kitty;
    }
    if let Some(pending) = obj.get("pending").and_then(Value::as_array) {
        for query in pending {
            match query.as_str() {
                Some("cpr") => {
                    context.explicit_width_cpr_active = true;
                    context.startup_cursor_cpr_active = true;
                    context.private_capability_replies_active = true;
                }
                Some("pixel") => {
                    context.pixel_resolution_query_active = true;
                }
                other => {
                    return Err(format!("unknown pending query in context: {other:?}"));
                }
            }
        }
    }
    Ok(context)
}

fn run_steps(steps: &[Option<Vec<u8>>], context: StdinParserProtocolContext) -> Vec<String> {
    let clock = ManualClock::new();
    let options = StdinParserOptions::default()
        .with_timeout(TIMEOUT)
        .with_protocol_context(context)
        .with_clock(Box::new(clock.clone()));
    let mut parser = StdinParser::new(options);
    let mut events = Vec::new();
    for step in steps.iter().chain(std::iter::once(&None)) {
        match step {
            None => {
                clock.advance(TIMEOUT);
                parser.flush_timeout();
            }
            Some(bytes) => parser.push(bytes),
        }
        parser.drain(|event| events.push(event_notation(&event)));
    }
    events
}

struct ConformanceRow {
    name: String,
    steps: Vec<Option<Vec<u8>>>,
    expected: Vec<String>,
    context: StdinParserProtocolContext,
}

fn check_row(row: &ConformanceRow) -> Result<(), String> {
    let whole = run_steps(&row.steps, row.context);
    let bytewise: Vec<Option<Vec<u8>>> = row
        .steps
        .iter()
        .flat_map(|step| {
            step.as_ref().map_or_else(
                || vec![None],
                |bytes| bytes.iter().map(|&byte| Some(vec![byte])).collect(),
            )
        })
        .collect();
    let split = run_steps(&bytewise, row.context);

    if whole != row.expected || split != row.expected {
        return Err(format!(
            "conformance mismatch for {:?}\n  expected: {:?}\n  one read: {whole:?}\n  bytewise: {split:?}",
            row.name, row.expected
        ));
    }
    Ok(())
}

fn parse_row(index: usize, row_value: &Value) -> Result<ConformanceRow, String> {
    let row = row_value
        .as_array()
        .ok_or_else(|| format!("row {index} is not a JSON array"))?;
    let name = row
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| format!("row {index} missing name"))?
        .to_owned();
    let raw_steps = row
        .get(1)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("row {index} ({name}) missing steps array"))?;
    let mut steps = Vec::with_capacity(raw_steps.len());
    for step in raw_steps {
        steps.push(parse_step(step)?);
    }
    let raw_expected = row
        .get(2)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("row {index} ({name}) missing expected array"))?;
    let mut expected = Vec::with_capacity(raw_expected.len());
    for item in raw_expected {
        let entry = item
            .as_str()
            .ok_or_else(|| format!("row {index} ({name}) has non-string expected item: {item}"))?;
        expected.push(entry.to_owned());
    }
    let context = parse_context(row.get(4))?;
    Ok(ConformanceRow {
        name,
        steps,
        expected,
        context,
    })
}

#[test]
fn stdin_parser_passes_all_upstream_conformance_rows() -> Result<(), String> {
    let doc: Value = serde_json::from_str(FIXTURE_JSON)
        .map_err(|err| format!("failed to parse conformance fixture JSON: {err}"))?;
    let rows = doc
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| String::from("conformance fixture missing top-level rows array"))?;
    check_rows(rows)
}

fn check_rows(rows: &[Value]) -> Result<(), String> {
    const EXPECTED_ROWS: usize = 663;
    if rows.len() != EXPECTED_ROWS {
        return Err(format!(
            "conformance fixture expected exactly {EXPECTED_ROWS} rows, found {}",
            rows.len()
        ));
    }

    let mut failures = Vec::new();
    for (index, row_value) in rows.iter().enumerate() {
        let row = parse_row(index, row_value)?;
        if let Err(err) = check_row(&row) {
            failures.push(format!("#{index} {err}"));
        }
    }

    if !failures.is_empty() {
        return Err(format!(
            "{} of {} conformance rows failed:\n{}",
            failures.len(),
            rows.len(),
            failures.join("\n")
        ));
    }
    Ok(())
}

#[test]
fn conformance_matcher_rejects_corrupted_expectation() -> Result<(), String> {
    let doc: Value = serde_json::from_str(FIXTURE_JSON)
        .map_err(|err| format!("failed to parse conformance fixture JSON: {err}"))?;
    let rows = doc
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| String::from("conformance fixture missing top-level rows array"))?;
    let (first, without_first) = rows
        .split_first()
        .ok_or_else(|| String::from("conformance fixture has no rows"))?;
    let mut row = parse_row(0, first)?;

    // Baseline check: unmodified row passes.
    check_row(&row)?;

    if check_rows(without_first).is_ok() {
        return Err("negative control failed: accepted a missing parser row".to_owned());
    }

    // Negative control 1: intentionally corrupted expected event sequence must fail.
    row.expected.push(String::from("key(\"corrupted\")"));
    match check_row(&row) {
        Ok(()) => {
            return Err(String::from(
                "negative control failed: corrupted expected sequence unexpectedly matched",
            ));
        }
        Err(msg) => {
            if !msg.contains("conformance mismatch") {
                return Err(format!("unexpected error message: {msg}"));
            }
        }
    }

    // Negative control 2: unknown pending query must fail context parsing.
    let bad_ctx: Value = serde_json::from_str(r#"{"pending":["bogus-query"]}"#)
        .map_err(|err| format!("failed to construct negative-control context: {err}"))?;
    if parse_context(Some(&bad_ctx)).is_ok() {
        return Err(String::from(
            "negative control failed: bogus pending query was accepted",
        ));
    }
    Ok(())
}

/// Drives `bytes` plus a timeout flush through `InputBuffer::feed_with_unrecognized`
/// both as a single read and one byte at a time, asserting identical results.
fn run_input_buffer_with_unrecognized(bytes: &[u8]) -> Result<(Vec<Event>, Vec<Vec<u8>>), String> {
    let mut whole_buf = InputBuffer::new();
    let mut whole_parser = InputParser::new();
    let (mut whole_events, mut whole_unrec) =
        whole_buf.feed_with_unrecognized(bytes, &mut whole_parser);
    let (ev, u) = whole_buf.feed_with_unrecognized(&[], &mut whole_parser);
    whole_events.extend(ev);
    whole_unrec.extend(u);

    let mut split_buf = InputBuffer::new();
    let mut split_parser = InputParser::new();
    let mut split_events = Vec::new();
    let mut split_unrec = Vec::new();
    for &byte in bytes {
        let (ev, u) = split_buf.feed_with_unrecognized(&[byte], &mut split_parser);
        split_events.extend(ev);
        split_unrec.extend(u);
    }
    let (ev, u) = split_buf.feed_with_unrecognized(&[], &mut split_parser);
    split_events.extend(ev);
    split_unrec.extend(u);

    if whole_events != split_events || whole_unrec != split_unrec {
        return Err(format!(
            "InputBuffer chunk mismatch for {bytes:?}\n  whole: ({whole_events:?}, {whole_unrec:?})\n  split: ({split_events:?}, {split_unrec:?})"
        ));
    }
    Ok((whole_events, whole_unrec))
}

#[test]
fn issue_1623_rows_verified_across_stdin_parser_and_input_parser() -> Result<(), String> {
    let doc: Value = serde_json::from_str(FIXTURE_JSON)
        .map_err(|err| format!("failed to parse conformance fixture JSON: {err}"))?;
    let rows = doc
        .get("rows")
        .and_then(Value::as_array)
        .ok_or_else(|| String::from("conformance fixture missing top-level rows array"))?;

    // Every #1623 row tracked by  (1-based rows 4, 6, 7,
    // 8, 12, 21-32) passes on StdinParser both whole and byte-by-byte.
    let thjo7v_rows: [usize; 17] = [
        4, 6, 7, 8, 12, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32,
    ];
    for one_based in thjo7v_rows {
        let index = one_based - 1;
        let row_val = rows
            .get(index)
            .ok_or_else(|| format!("missing fixture row #{one_based}"))?;
        let row = parse_row(index, row_val)?;
        check_row(&row)?;
    }

    // Direct InputParser + InputBuffer::feed_with_unrecognized verification:
    // 1) Rows 4, 6, 7, 8, 12, 31, 32 expose opaque replies alongside events.
    let (events_4, unrec_4) = run_input_buffer_with_unrecognized(b"\x1b\x1b[?1u")?;
    assert_eq!(events_4, vec![Event::from(KeyEvent::key(KeyCode::Esc))]);
    assert_eq!(unrec_4, vec![b"\x1b[?1u".to_vec()]);

    let (events_6, unrec_6) =
        run_input_buffer_with_unrecognized(b"\x1b\x1b]11;rgb:0000/0000/0000\x07")?;
    assert_eq!(events_6, vec![Event::from(KeyEvent::key(KeyCode::Esc))]);
    assert_eq!(unrec_6, vec![b"\x1b]11;rgb:0000/0000/0000\x07".to_vec()]);

    let (events_7, unrec_7) = run_input_buffer_with_unrecognized(b"\x1b\x1b[12;1R")?;
    assert_eq!(events_7, vec![Event::from(KeyEvent::key(KeyCode::Esc))]);
    assert_eq!(unrec_7, vec![b"\x1b[12;1R".to_vec()]);

    let (events_8, unrec_8) = run_input_buffer_with_unrecognized(b"\x1b\x1b[?62;22c")?;
    assert_eq!(events_8, vec![Event::from(KeyEvent::key(KeyCode::Esc))]);
    assert_eq!(unrec_8, vec![b"\x1b[?62;22c".to_vec()]);

    let (events_12, unrec_12) =
        run_input_buffer_with_unrecognized(b"\x1b\x1b[<0;1;1M\x1b\x1b[?1u")?;
    assert_eq!(
        events_12,
        vec![
            Event::from(KeyEvent::key(KeyCode::Esc)),
            Event::Mouse(MouseEvent::press(0, 0, MouseButton::Left)),
            Event::from(KeyEvent::key(KeyCode::Esc)),
        ]
    );
    assert_eq!(unrec_12, vec![b"\x1b[?1u".to_vec()]);

    let (events_31, unrec_31) = run_input_buffer_with_unrecognized(b"\x1b[<0M")?;
    assert_eq!(events_31.len(), 0);
    assert_eq!(unrec_31, vec![b"\x1b[<0M".to_vec()]);

    let (events_32, unrec_32) = run_input_buffer_with_unrecognized(b"\x1b[h")?;
    assert_eq!(events_32.len(), 0);
    assert_eq!(unrec_32, vec![b"\x1b[h".to_vec()]);

    // 2) Rows 22-24: Alt + non-ASCII UTF-8 matches StdinParser on InputParser.
    for (bytes, ch) in [
        ("\x1bé".as_bytes(), 'é'),
        ("\x1bж".as_bytes(), 'ж'),
        ("\x1b中".as_bytes(), '中'),
    ] {
        let (events, unrec) = run_input_buffer_with_unrecognized(bytes)?;
        assert_eq!(
            events,
            vec![Event::from(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::ALT
            ))]
        );
        assert_eq!(unrec.len(), 0);
    }

    // 3) Row 21 disposition: StdinParser decodes 8-bit Meta (0xC0 -> Alt+@),
    // while InputParser intentionally rejects non-UTF-8 high bytes as InvalidUtf8
    // and continues cleanly with the following ASCII key.
    let meta_stdin = run_steps(
        &[Some(vec![0xc0, b'A'])],
        StdinParserProtocolContext::default(),
    );
    assert_eq!(meta_stdin, vec!["key(\"@\" meta)", "key(\"a\" shift)"]);
    let mut strict_parser = InputParser::new();
    assert_eq!(
        strict_parser.parse(&[0xc0, b'A']),
        Err(ParseError::InvalidUtf8)
    );
    let (events_21, unrec_21) = run_input_buffer_with_unrecognized(&[0xc0, b'A'])?;
    assert_eq!(events_21, vec![Event::from(KeyEvent::char('A'))]);
    assert_eq!(unrec_21.len(), 0);

    // 4) Rows 25-27: SGR wheel releases are unrecognized responses, not Release.
    let (events_25, unrec_25) = run_input_buffer_with_unrecognized(b"\x1b[<64;11;6m")?;
    assert_eq!(events_25.len(), 0);
    assert_eq!(unrec_25, vec![b"\x1b[<64;11;6m".to_vec()]);
    let (events_26, unrec_26) = run_input_buffer_with_unrecognized(b"\x1b[<65;11;6m")?;
    assert_eq!(events_26.len(), 0);
    assert_eq!(unrec_26, vec![b"\x1b[<65;11;6m".to_vec()]);
    let (events_27, unrec_27) = run_input_buffer_with_unrecognized(
        b"\x1b[<0;1;1M\x1b[<32;4;1M\x1b[<64;4;1M\x1b[<64;4;1m\x1b[<32;9;1M",
    )?;
    assert_eq!(events_27.len(), 4);
    assert_eq!(
        events_27.get(2),
        Some(&Event::Mouse(MouseEvent::new(
            3,
            0,
            MouseButton::None,
            MouseEventKind::ScrollUp
        )))
    );
    assert_eq!(unrec_27, vec![b"\x1b[<64;4;1m".to_vec()]);

    // 5) Rows 28-30: X10 byte 0 -> (223, 223), cut-short X10, and cut-short OSC.
    let (events_28, unrec_28) = run_input_buffer_with_unrecognized(&[27, 91, 77, 32, 0, 0])?;
    assert_eq!(
        events_28,
        vec![Event::Mouse(MouseEvent::press(223, 223, MouseButton::Left))]
    );
    assert_eq!(unrec_28.len(), 0);

    let (events_29, unrec_29) = run_input_buffer_with_unrecognized(b"\x1b[M \x1b[A")?;
    assert_eq!(events_29, vec![Event::from(KeyEvent::key(KeyCode::Up))]);
    assert_eq!(unrec_29, vec![b"\x1b[M ".to_vec()]);

    let (events_30, unrec_30) = run_input_buffer_with_unrecognized(b"\x1b]foo\x1b[A")?;
    assert_eq!(events_30, vec![Event::from(KeyEvent::key(KeyCode::Up))]);
    assert_eq!(unrec_30, vec![b"\x1b]foo".to_vec()]);

    // Short (< 6 bytes) X10 without an interrupting ESC stays Incomplete on
    // InputParser and flushes as a response on StdinParser after timeout.
    assert_eq!(
        InputParser::new().parse(b"\x1b[M !"),
        Err(ParseError::Incomplete)
    );
    let short_x10_stdin = run_steps(
        &[Some(b"\x1b[M !".to_vec())],
        StdinParserProtocolContext::default(),
    );
    assert_eq!(short_x10_stdin, vec!["response(\"\\u001b[M !\")"]);

    // Negative controls: `InputBuffer::feed` still returns only events (drops
    // opaque replies), and an invalid X10 control coordinate byte (0x01) is
    // rejected as UnrecognizedSequence rather than wrapping.
    let mut compat_buf = InputBuffer::new();
    let mut compat_parser = InputParser::new();
    assert_eq!(
        compat_buf.feed(b"\x1b]11;rgb:0000/0000/0000\x07z", &mut compat_parser),
        vec![Event::from(KeyEvent::char('z'))]
    );
    assert_eq!(
        InputParser::new().parse(&[27, 91, 77, 32, 1, 33]),
        Err(ParseError::UnrecognizedSequence(vec![
            27, 91, 77, 32, 1, 33
        ]))
    );
    Ok(())
}
