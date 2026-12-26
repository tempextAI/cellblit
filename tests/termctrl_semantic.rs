//! End-to-end proof of the semantic protocol, against a driver we control.
//!
//! These exercise the real socket and the real framing: a `UnixListener`
//! stands in for `termctrl`, speaking the wire format taken from the reference
//! adapter. That keeps the suite dependency-free and runnable on any machine,
//! while the protocol itself has been verified against the genuine
//! `termctrl 0.6.0` wire protocol.
//!
//! Requires the non-default `termctrl` feature.
#![cfg(all(unix, feature = "termctrl"))]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use cellblit::termctrl::{
    Application, Role, SemanticNode, SemanticProvider, SemanticSnapshot,
};

/// Long enough that a loaded machine does not fail a working exchange, short
/// enough that a broken one still reports rather than hangs the suite.
const EXCHANGE_TIMEOUT: Duration = Duration::from_secs(20);

fn socket_path(name: &str) -> PathBuf {
    let mut path = std::env::temp_dir();
    path.push(format!(
        "cellblit-semantic-{}-{}.sock",
        name,
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

/// Drive one provider through a handshake and however many requests.
///
/// Returns the hello line and each reply, so a test can assert on the exact
/// bytes that crossed the socket rather than on the provider's own view.
fn run_driver(name: &str, requests: &[i64], ready_version: i64) -> (String, Vec<String>) {
    let path = socket_path(name);
    let listener = UnixListener::bind(&path).expect("bind semantic socket");
    let ids: Vec<i64> = requests.to_vec();

    let (tx, rx) = mpsc::channel();
    let driver = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept provider");
        let mut writer = stream.try_clone().expect("clone stream");
        let mut reader = BufReader::new(stream);

        let mut hello = String::new();
        reader.read_line(&mut hello).expect("read hello");

        writeln!(
            writer,
            r#"{{"type":"ready","protocolVersion":{ready_version}}}"#
        )
        .expect("send ready");
        writer.flush().expect("flush ready");

        let mut replies = Vec::new();
        for id in ids {
            writeln!(writer, r#"{{"type":"semantic.snapshot","id":{id}}}"#).expect("send request");
            writer.flush().expect("flush request");
            let mut reply = String::new();
            if reader.read_line(&mut reply).unwrap_or(0) == 0 {
                break;
            }
            replies.push(reply.trim_end().to_string());
        }
        let _ = tx.send((hello.trim_end().to_string(), replies));
    });

    let mut provider = SemanticProvider::connect(
        &path,
        Application::new("test-app")
            .expect("name is non-empty")
            .with_version("9.9.9"),
    )
    .expect("connect to the driver");

    let deadline = Instant::now() + EXCHANGE_TIMEOUT;
    let result = loop {
        provider
            .poll(|| {
                SemanticSnapshot::new([
                    SemanticNode::new("save", Role::Button, 1)
                        .with_label("Save")
                        .focused(true),
                    SemanticNode::new("editor", Role::Textbox, 2),
                ])
            })
            .expect("poll must not fail on a healthy socket");

        if let Ok(result) = rx.try_recv() {
            break result;
        }
        assert!(
            Instant::now() < deadline,
            "driver did not finish the exchange within {EXCHANGE_TIMEOUT:?}"
        );
        thread::sleep(Duration::from_millis(5));
    };

    let _ = driver.join();
    let _ = std::fs::remove_file(&path);
    result
}

#[test]
fn the_handshake_announces_the_application_and_capability() {
    // The driver reports this back to whoever is driving, and refuses a
    // provider that does not name itself.
    let (hello, _) = run_driver("hello", &[], 1);
    assert!(hello.contains(r#""type":"hello""#), "{hello}");
    assert!(hello.contains(r#""protocolVersion":1"#), "{hello}");
    assert!(hello.contains(r#""name":"test-app""#), "{hello}");
    assert!(hello.contains(r#""version":"9.9.9""#), "{hello}");
    assert!(
        hello.contains(r#""capabilities":["semantic.snapshot"]"#),
        "{hello}"
    );
}

#[test]
fn a_request_is_answered_with_its_own_id_and_the_v1_payload() {
    // The id has to come back unchanged: the driver matches replies to
    // requests by it, and a mismatched id is an unanswered request.
    let (_, replies) = run_driver("result", &[7], 1);
    assert_eq!(replies.len(), 1, "one request, one reply");
    let reply = &replies[0];
    assert!(
        reply.starts_with(r#"{"type":"result","id":7,"value":{"#),
        "{reply}"
    );
    assert!(
        reply.contains(r#""format":"termctrl-semantic-snapshot-v1""#),
        "{reply}"
    );
    assert!(
        reply.contains(r#"{"id":"save","role":"button","label":"Save","element":1,"focused":true,"disabled":false}"#),
        "{reply}"
    );
    // A node with no label omits the key rather than sending an empty one.
    assert!(
        reply.contains(
            r#"{"id":"editor","role":"textbox","element":2,"focused":false,"disabled":false}"#
        ),
        "{reply}"
    );
}

#[test]
fn every_reply_is_one_line_because_the_framing_is_newline_delimited() {
    // A raw newline inside a label would split one message into two, and the
    // driver would reject both.
    let (_, replies) = run_driver("framing", &[1, 2, 3], 1);
    assert_eq!(replies.len(), 3);
    for reply in &replies {
        assert!(
            !reply.contains('\n'),
            "reply must be a single line: {reply}"
        );
    }
}

#[test]
fn several_requests_are_each_answered_in_order() {
    let (_, replies) = run_driver("sequence", &[10, 11, 12], 1);
    let ids: Vec<&str> = replies
        .iter()
        .map(|reply| {
            let start = reply.find(r#""id":"#).expect("id present") + 5;
            let end = start + reply[start..].find(',').expect("id ends");
            &reply[start..end]
        })
        .collect();
    assert_eq!(ids, ["10", "11", "12"]);
}

fn wait_until_closed(provider: &mut SemanticProvider, context: &str) {
    let deadline = Instant::now() + EXCHANGE_TIMEOUT;
    loop {
        let poll_result = provider.poll(SemanticSnapshot::empty);
        assert!(
            poll_result.is_ok(),
            "poll must not surface a transport error: {poll_result:?}"
        );
        if provider.is_closed() {
            return;
        }
        assert!(Instant::now() < deadline, "{context}");
        thread::yield_now();
    }
}

#[test]
fn a_version_this_does_not_speak_ends_the_connection_rather_than_guessing() {
    // Answering a protocol we do not implement would produce payloads the
    // driver cannot read, which is worse than not answering.
    let path = socket_path("version");
    let listener = UnixListener::bind(&path).expect("bind");
    let driver = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let _ = stream.set_read_timeout(Some(EXCHANGE_TIMEOUT));
        let mut writer = stream.try_clone().expect("clone");
        let mut reader = BufReader::new(stream);
        let mut hello = String::new();
        reader.read_line(&mut hello).expect("hello");
        writeln!(writer, r#"{{"type":"ready","protocolVersion":99}}"#).expect("ready");
        writer.flush().expect("flush");
        let mut trailing = String::new();
        let _ = reader.read_line(&mut trailing);
    });

    let mut provider = SemanticProvider::connect(
        &path,
        Application::new("test-app").expect("name is non-empty"),
    )
    .expect("connect");

    wait_until_closed(
        &mut provider,
        "provider should have closed on an unsupported protocol version",
    );
    assert!(provider.is_closed());
    assert!(!provider.is_ready());
    let _ = driver.join();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn the_driver_going_away_is_an_ending_not_a_failure() {
    // termctrl detaching is normal. The program must keep running: it is a
    // terminal application first and a snapshot provider second.
    let path = socket_path("hangup");
    let listener = UnixListener::bind(&path).expect("bind");
    let driver = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        drop(stream);
    });

    let mut provider = SemanticProvider::connect(
        &path,
        Application::new("test-app").expect("name is non-empty"),
    )
    .expect("connect");

    wait_until_closed(&mut provider, "provider should notice the hangup");
    assert!(provider.is_closed(), "provider must be closed after hangup");
    assert!(!provider.is_ready(), "closed provider must not be ready");
    // Polling a closed provider stays harmless, so a render loop need not
    // branch on it every frame.
    provider.poll(SemanticSnapshot::empty).expect("still fine");
    let _ = driver.join();
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_request_before_the_handshake_is_refused() {
    // A peer that skips the handshake is not speaking this protocol, and
    // answering it would leak the interface to something unidentified.
    let path = socket_path("early");
    let listener = UnixListener::bind(&path).expect("bind");
    let driver = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let _ = stream.set_read_timeout(Some(EXCHANGE_TIMEOUT));
        let mut writer = stream.try_clone().expect("clone");
        let mut reader = BufReader::new(stream);
        let mut hello = String::new();
        reader.read_line(&mut hello).expect("hello");
        writeln!(writer, r#"{{"type":"semantic.snapshot","id":1}}"#).expect("early request");
        writer.flush().expect("flush");
        let mut reply = String::new();
        let read = reader.read_line(&mut reply).unwrap_or(0);
        read == 0
    });

    let mut provider = SemanticProvider::connect(
        &path,
        Application::new("test-app").expect("name is non-empty"),
    )
    .expect("connect");

    wait_until_closed(&mut provider, "provider should refuse and close");
    assert!(provider.is_closed());
    let no_reply_sent = driver.join().unwrap_or(false);
    assert!(
        no_reply_sent,
        "no snapshot may be sent before the handshake"
    );
    let _ = std::fs::remove_file(&path);
}

#[test]
fn garbage_on_the_socket_closes_the_connection_without_panicking() {
    // The audit that preceded this module found a parser that aborted the
    // process on malformed bytes, with the terminal left in raw mode.
    let path = socket_path("garbage");
    let listener = UnixListener::bind(&path).expect("bind");
    let driver = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let _ = stream.set_read_timeout(Some(EXCHANGE_TIMEOUT));
        let mut writer: UnixStream = stream.try_clone().expect("clone");
        let mut reader = BufReader::new(stream);
        let mut hello = String::new();
        reader.read_line(&mut hello).expect("hello");
        let _ = writer.write_all(b"not json at all\n\x00\xff\xfe\n{\"type\":\n");
        let _ = writer.flush();
        let mut trailing = String::new();
        let _ = reader.read_line(&mut trailing);
    });

    let mut provider = SemanticProvider::connect(
        &path,
        Application::new("test-app").expect("name is non-empty"),
    )
    .expect("connect");

    wait_until_closed(&mut provider, "provider should close on garbage");
    assert!(
        provider.is_closed(),
        "provider must close on malformed bytes"
    );
    assert!(!provider.is_ready(), "closed provider must not be ready");
    let _ = driver.join();
    let _ = std::fs::remove_file(&path);
}
