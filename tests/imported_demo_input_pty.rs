//! PTY-backed parity tests for imported interactive demos.

#![cfg(feature = "pty-tests")]

use portable_pty::{CommandBuilder, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

const INPUT_READY_MARKER: &[u8] = b"SCRIPT_READY input";

// These are ceilings, not sleeps: every wait below returns the moment the thing
// it is waiting for happens, so a generous limit costs nothing on an idle
// machine. Five seconds encoded an assumption about machine speed that this
// repository's own build does not always leave true — the suite failed here
// under load while the examples themselves were working, which cost real time
// to diagnose. Prefer a slow pass to a fast lie.
const READY_TIMEOUT: Duration = Duration::from_mins(1);
const EXIT_TIMEOUT: Duration = Duration::from_mins(1);
// Draining what the child wrote is what makes a failure diagnosable; too short
// a limit here prints an empty capture and reads as "the child said nothing".
const OUTPUT_DRAIN_TIMEOUT: Duration = Duration::from_secs(15);

fn ensure_examples_built() {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let status = Command::new("cargo")
            .args([
                "build",
                "--all-features",
                "--example",
                "07_input",
                "--example",
                "editor",
            ])
            .status()
            .expect("failed to build interactive examples");
        assert!(status.success(), "interactive examples failed to build");
    });
}

/// Resolve a built example binary, honoring `CARGO_TARGET_DIR`. Hardcoding
/// `<manifest>/target` runs stale binaries whenever the workspace redirects
/// its target directory.
fn example_binary(binary_name: &str) -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
        PathBuf::from,
    );
    target_dir.join(format!("debug/examples/{binary_name}"))
}

fn run_scripted_example_steps(
    binary_name: &str,
    inputs: &[&[u8]],
    timeout: Duration,
) -> (String, portable_pty::ExitStatus) {
    run_scripted_example_steps_with_env(binary_name, inputs, timeout, &[])
}

fn run_scripted_example_steps_with_env(
    binary_name: &str,
    inputs: &[&[u8]],
    timeout: Duration,
    extra_env: &[(&str, &str)],
) -> (String, portable_pty::ExitStatus) {
    ensure_examples_built();
    let binary = example_binary(binary_name);
    assert!(
        binary.exists(),
        "built example binary missing: {}",
        binary.display()
    );

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("failed to open PTY");

    let mut command = CommandBuilder::new(binary);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("LANG", "C.UTF-8");
    command.env("LC_ALL", "C.UTF-8");
    command.env("OPENTUI_SCRIPT_MARKERS", "1");
    for (name, value) in extra_env {
        command.env(name, value);
    }

    let mut child = pair
        .slave
        .spawn_command(command)
        .expect("failed to spawn PTY command");
    let mut reader = pair
        .master
        .try_clone_reader()
        .expect("failed to clone PTY reader");
    let mut writer = pair.master.take_writer().expect("failed to get PTY writer");
    // Release this process's copy of the slave, the same as `baseline_pty.rs`.
    // While it is held the pty never reports EOF on Linux, so the reader thread
    // stays blocked in `read` after the child exits and never sends what it
    // collected — which is the timeout these four tests hit the first time CI
    // ever ran them. macOS ends the read regardless, so the omission was
    // invisible locally.
    drop(pair.slave);

    let (output_tx, output_rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = [0_u8; 4096];
        let mut captured = Vec::new();
        let mut ready_sent = false;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    captured.extend_from_slice(&buf[..n]);
                    if !ready_sent
                        && captured
                            .windows(INPUT_READY_MARKER.len())
                            .any(|window| window == INPUT_READY_MARKER)
                    {
                        let _ = ready_tx.send(());
                        ready_sent = true;
                    }
                }
                Err(_) => break,
            }
        }
        let _ = output_tx.send(captured);
    });

    if !inputs.is_empty() && ready_rx.recv_timeout(READY_TIMEOUT).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        let output = output_rx
            .recv_timeout(OUTPUT_DRAIN_TIMEOUT)
            .unwrap_or_default();
        panic!(
            "input example did not report readiness; output: {}",
            String::from_utf8_lossy(&output)
        );
    }
    for input in inputs {
        writer.write_all(input).expect("failed to send PTY script");
        writer.flush().expect("failed to flush PTY script");
        thread::sleep(Duration::from_millis(120));
    }

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait().expect("failed to poll child") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let output = output_rx
                .recv_timeout(OUTPUT_DRAIN_TIMEOUT)
                .unwrap_or_default();
            panic!(
                "example did not exit after scripted input; output: {}",
                String::from_utf8_lossy(&output)
            );
        }
        thread::sleep(Duration::from_millis(50));
    };

    let output = output_rx
        .recv_timeout(OUTPUT_DRAIN_TIMEOUT)
        .expect("failed to collect PTY output");
    (String::from_utf8_lossy(&output).into_owned(), status)
}

#[test]
fn probe_replies_never_become_key_events() {
    // Upstream anomalyco/opentui #1034: a terminal answers the capability
    // probes on stdin, and an application that hands those bytes straight to
    // its parser types the reply into itself — `\x1b[?62;4c` arriving as the
    // keystrokes `[?62;4c`. The example routes reads through
    // `Renderer::filter_input`, so the reply must contribute no event while
    // the keystrokes around it survive intact.
    let (output, status) =
        run_scripted_example_steps("07_input", &[b"x", b"\x1b[?62;4c", b"q"], EXIT_TIMEOUT);
    assert!(
        status.success(),
        "07_input exited unsuccessfully: {status:?}"
    );
    assert!(
        output.contains("events=key=Char('x'),key=Char('q')"),
        "the DA1 reply must contribute no event; output: {output}"
    );
    for residue in ["key=Char('c')", "key=Char('?')", "key=Char('6')"] {
        assert!(
            !output.contains(residue),
            "reply byte leaked into the event stream as {residue}; output: {output}"
        );
    }
}

#[test]
fn input_example_handles_key_event_and_exits_cleanly() {
    let (output, status) = run_scripted_example_steps("07_input", &[b"x", b"q"], EXIT_TIMEOUT);
    assert!(
        status.success(),
        "07_input exited unsuccessfully: {status:?}"
    );
    assert!(
        output.contains("SCRIPT_RESULT input"),
        "missing scripted input result in output: {output}"
    );
    assert!(
        output.contains("Key: Char('q')"),
        "quit marker missing from output: {output}"
    );
    assert!(
        output.contains("key=Char('x')"),
        "typed key marker missing from output: {output}"
    );
}

#[test]
fn input_example_records_raw_stdin_when_logging_enabled() -> Result<(), Box<dyn std::error::Error>>
{
    // OTUI_STDIN_LOG truncates an existing private log, then captures raw input.
    let dir = tempfile::tempdir()?;
    let log_path = dir.path().join("stdin.bin");
    cellblit::input::StdinLog::create(&log_path)?.record(b"stale data");

    let (_, status) = run_scripted_example_steps_with_env(
        "07_input",
        &[b"x", b"q"],
        EXIT_TIMEOUT,
        &[(
            "OTUI_STDIN_LOG",
            log_path.to_str().ok_or("non-UTF-8 log path")?,
        )],
    );
    assert!(
        status.success(),
        "07_input exited unsuccessfully: {status:?}"
    );

    let recorded = std::fs::read(&log_path)?;
    assert_eq!(
        recorded, b"xq",
        "stdin log must hold exactly the scripted bytes"
    );
    Ok(())
}

#[test]
fn editor_example_supports_insert_move_and_quit() {
    let (output, status) = run_scripted_example_steps("editor", &[], EXIT_TIMEOUT);
    assert!(status.success(), "editor exited unsuccessfully: {status:?}");
    assert!(
        output.contains("SCRIPT_RESULT editor"),
        "missing scripted editor result in output: {output}"
    );
    assert!(
        output.contains("inserted=a"),
        "insert marker missing from output: {output}"
    );
    assert!(
        output.contains("moved=true"),
        "move marker missing from output: {output}"
    );
    assert!(
        output.contains("quit=true"),
        "quit marker missing from output: {output}"
    );
}
