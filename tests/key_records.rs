//! Key and paste records dispatched to the renderer's key listeners.
//!
//! `dispatch_key_record` and `dispatch_paste_record` run the same listeners as
//! `dispatch_key` and `dispatch_paste`, and a listener also reads the parsed
//! key or the paste bytes. The old methods give no record.

use std::sync::mpsc::channel;

use cellblit::input::{
    KeyEvent, ParseKeypressOptions, PasteKind, PasteMetadata, PasteRecord, parse_keypress,
};
use cellblit::retained::{CliRenderer, KeyDispatch};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn key_record_listener_reads_parsed_key_and_key_event() -> TestResult {
    let parsed = parse_keypress(b"q", &ParseKeypressOptions::default()).ok_or("no key")?;
    let (sender, seen) = channel();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.on_key_input(move |event| {
        let _ = sender.send((
            event.parsed_key().map(|key| key.name.clone()),
            event.key().copied(),
            event.paste_record().is_some(),
        ));
    });

    let result = renderer.dispatch_key_record(KeyEvent::char('q'), parsed);

    let (name, key, has_paste_record) = seen.try_recv()?;
    assert_eq!(name.as_deref(), Some("q"));
    assert_eq!(key, Some(KeyEvent::char('q')));
    assert!(!has_paste_record);
    assert_eq!(
        result,
        KeyDispatch {
            default_prevented: false,
            propagation_stopped: false,
        }
    );
    Ok(())
}

#[test]
fn key_record_prevent_default_keeps_later_listeners_running() -> TestResult {
    let parsed = parse_keypress(b"q", &ParseKeypressOptions::default()).ok_or("no key")?;
    let (first, seen) = channel();
    let second = first.clone();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.on_key_input(move |event| {
        event.prevent_default();
        let _ = first.send((1_u8, event.default_prevented()));
    });
    renderer.on_key_input(move |event| {
        let _ = second.send((2_u8, event.default_prevented()));
    });

    let result = renderer.dispatch_key_record(KeyEvent::char('q'), parsed);

    let runs: Vec<(u8, bool)> = seen.try_iter().collect();
    assert_eq!(runs, vec![(1, true), (2, true)]);
    assert!(result.default_prevented);
    assert!(!result.propagation_stopped);
    Ok(())
}

#[test]
fn key_record_stop_propagation_ends_the_run() -> TestResult {
    let parsed = parse_keypress(b"q", &ParseKeypressOptions::default()).ok_or("no key")?;
    let (first, seen) = channel();
    let second = first.clone();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.on_key_input(move |event| {
        event.stop_propagation();
        let _ = first.send(1_u8);
    });
    renderer.on_key_input(move |_| {
        let _ = second.send(2_u8);
    });

    let result = renderer.dispatch_key_record(KeyEvent::char('q'), parsed);

    let runs: Vec<u8> = seen.try_iter().collect();
    assert_eq!(runs, vec![1]);
    assert!(result.propagation_stopped);
    assert!(!result.default_prevented);
    Ok(())
}

#[test]
fn paste_record_listener_reads_bytes_and_text() -> TestResult {
    let record = PasteRecord::from_bytes(
        b"abc".to_vec(),
        Some(PasteMetadata::new().with_kind(PasteKind::Text)),
    )?;
    let (sender, seen) = channel();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.on_key_input(move |event| {
        let _ = sender.send((
            event.paste_record().map(|paste| paste.bytes.len()),
            event
                .paste_record()
                .and_then(|paste| paste.metadata.as_ref())
                .and_then(|metadata| metadata.kind),
            event.paste().map(|paste| paste.content().to_owned()),
            event.parsed_key().is_some(),
        ));
    });

    let result = renderer.dispatch_paste_record(record);

    let (byte_count, kind, text, has_parsed_key) = seen.try_recv()?;
    assert_eq!(byte_count, Some(3));
    assert_eq!(kind, Some(PasteKind::Text));
    assert_eq!(text.as_deref(), Some("abc"));
    assert!(!has_parsed_key);
    assert_eq!(result, KeyDispatch::default());
    Ok(())
}

#[test]
fn dispatch_key_gives_listener_no_record() -> TestResult {
    let (sender, seen) = channel();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.on_key_input(move |event| {
        let _ = sender.send((
            event.parsed_key().is_some(),
            event.paste_record().is_some(),
            event.key().copied(),
        ));
    });

    let result = renderer.dispatch_key(KeyEvent::char('q'));

    let (has_parsed_key, has_paste_record, key) = seen.try_recv()?;
    assert!(!has_parsed_key);
    assert!(!has_paste_record);
    assert_eq!(key, Some(KeyEvent::char('q')));
    assert_eq!(result, KeyDispatch::default());
    Ok(())
}

//  a CSI past 256 bytes reaches the renderer's input
// buffer, which drops it; the keys after it reach the key listener, in the
// same read and in the next one.
#[test]
fn renderer_key_listener_gets_keys_after_an_overlong_csi() -> TestResult {
    let (sender, seen) = channel();
    let mut renderer = CliRenderer::new(10, 10);
    renderer.on_key_input(move |event| {
        let _ = sender.send(event.key().copied());
    });
    let mut bytes = b"\x1b[".to_vec();
    bytes.extend(std::iter::repeat_n(b'1', 300));
    bytes.extend_from_slice(b"ma");

    renderer.feed_input(&bytes);
    renderer.feed_input(b"b");

    let keys: Vec<_> = seen.try_iter().collect();
    assert_eq!(
        keys,
        vec![Some(KeyEvent::char('a')), Some(KeyEvent::char('b'))]
    );
    Ok(())
}
