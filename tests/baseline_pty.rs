//! PTY-backed runtime regression test for the protected baseline example.

#![cfg(feature = "pty-tests")]

use portable_pty::{Child, CommandBuilder, ExitStatus, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

/// Printed by the example once raw mode is active, under
/// `OPENTUI_SCRIPT_MARKERS`.
const READY_MARKER: &[u8] = b"SCRIPT_READY hello_terminal";

/// How long to wait for the example to report raw mode.
///
/// This is a deadlock bound, not a pacing knob: the test proceeds the moment
/// the marker arrives. It is generous because a debug build starting on a
/// machine running the rest of the suite can take seconds to get there, and
/// the old fixed 5-second window is exactly what made this test flaky.
const READY_WAIT: Duration = Duration::from_secs(30);

/// How long to wait for the example to exit once it has been told to.
const EXIT_WAIT: Duration = Duration::from_secs(10);

/// How long to wait on 'q' alone before falling back to Ctrl+C.
const QUIT_WAIT: Duration = Duration::from_secs(3);

/// What a failing run should say about the startup race this test used to hit.
const STARTUP_RACE: &str = "\
Before raw mode is active the terminal still has ISIG set, so a 0x03 sent by \
this test is delivered as SIGINT and kills the example ('Terminated by \
Interrupt: 2') instead of being read as a byte. That is the startup race of \
cellblit-2f6bsb: it appears only under load, and the same binary then \
passes in isolation. The test now waits for the example's SCRIPT_READY marker \
before sending anything, so this failure means either the marker was lost or \
the example genuinely did not reach raw mode.";

fn ensure_baseline_example_built() -> Result<(), Box<dyn std::error::Error>> {
    let status = Command::new("cargo")
        .args(["build", "--all-features", "--example", "01_hello_terminal"])
        .status()?;
    assert!(
        status.success(),
        "01_hello_terminal example failed to build"
    );
    Ok(())
}

/// Resolve the built example, honoring `CARGO_TARGET_DIR`. Hardcoding
/// `<manifest>/target` silently runs a stale binary whenever the workspace
/// redirects its target directory.
fn baseline_binary() -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
        PathBuf::from,
    );
    target_dir.join("debug/examples/01_hello_terminal")
}

/// Kill the child, reap it, and return everything the terminal received.
///
/// Every failure path goes through this: a test that leaves a child holding
/// the pty poisons the next run, and a failure message without the captured
/// output names nothing useful.
fn kill_and_collect(
    child: &mut Box<dyn Child + Send + Sync>,
    output: &Receiver<Vec<u8>>,
) -> String {
    let _ = child.kill();
    let _ = child.wait();
    let captured = output
        .recv_timeout(Duration::from_secs(2))
        .unwrap_or_default();
    String::from_utf8_lossy(&captured).into_owned()
}

#[test]
fn baseline_example_runs_under_pty_and_exits_on_input() -> Result<(), Box<dyn std::error::Error>> {
    const MAX_PTY_READ_CHUNKS: usize = 16_384;
    const POLL_INTERVAL: Duration = Duration::from_millis(50);
    const MAX_EXIT_POLLS: usize = 250;

    ensure_baseline_example_built()?;
    let binary = baseline_binary();
    assert!(
        binary.exists(),
        "built baseline example binary missing at {}",
        binary.display()
    );

    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(std::io::Error::other)?;

    let mut command = CommandBuilder::new(binary);
    command.env("TERM", "xterm-256color");
    command.env("COLORTERM", "truecolor");
    command.env("LANG", "C.UTF-8");
    command.env("LC_ALL", "C.UTF-8");
    command.env("OPENTUI_SCRIPT_MARKERS", "1");

    let mut child = pair
        .slave
        .spawn_command(command)
        .map_err(std::io::Error::other)?;

    let mut reader = pair
        .master
        .try_clone_reader()
        .map_err(std::io::Error::other)?;
    let mut writer = pair.master.take_writer().map_err(std::io::Error::other)?;
    // Release this process's copy of the slave. While it is held the pty never
    // reports EOF, so the reader thread would never hand back what the child
    // wrote and a failing run could not print it.
    drop(pair.slave);

    let (output_tx, output_rx) = channel();
    let (ready_tx, ready_rx) = channel();
    thread::spawn(move || {
        let mut buf = [0_u8; 4096];
        let mut captured = Vec::new();
        let mut ready_sent = false;
        for _ in 0..MAX_PTY_READ_CHUNKS {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    captured.extend_from_slice(&buf[..n]);
                    if !ready_sent
                        && captured
                            .windows(READY_MARKER.len())
                            .any(|window| window == READY_MARKER)
                    {
                        let _ = ready_tx.send(());
                        ready_sent = true;
                    }
                }
            }
        }
        let _ = output_tx.send(captured);
    });

    // Wait for the example to say raw mode is active, rather than assuming it
    // is after a fixed window. Nothing may be written to the pty before this:
    // see STARTUP_RACE.
    if ready_rx.recv_timeout(READY_WAIT).is_err() {
        let output = kill_and_collect(&mut child, &output_rx);
        return Err(format!(
            "the baseline example did not report {} within {READY_WAIT:?}.\n{STARTUP_RACE}\n\
             --- captured PTY output ---\n{output}",
            String::from_utf8_lossy(READY_MARKER)
        )
        .into());
    }

    writer.write_all(b"q")?;
    writer.flush()?;

    // Ctrl+C is the fallback for a 'q' that was somehow not read. It is safe
    // to send only because readiness has been confirmed: raw mode clears ISIG,
    // so 0x03 arrives as a byte.
    let fallback_at = Instant::now() + QUIT_WAIT;
    let deadline = Instant::now() + EXIT_WAIT;
    let mut sent_ctrl_c = false;
    let mut captured_output = None;
    let mut exit_status = None;
    let (_idle_tx, idle_rx) = channel::<()>();
    for _ in 0..MAX_EXIT_POLLS {
        if let Some(status) = child.try_wait()? {
            exit_status = Some(status);
            break;
        }
        if !sent_ctrl_c && Instant::now() >= fallback_at {
            writer.write_all(&[0x03])?;
            writer.flush()?;
            sent_ctrl_c = true;
        }
        if Instant::now() >= deadline {
            break;
        }
        if captured_output.is_some() {
            let _ = idle_rx.recv_timeout(POLL_INTERVAL);
        } else if let Ok(bytes) = output_rx.recv_timeout(POLL_INTERVAL) {
            captured_output = Some(bytes);
        }
    }
    let Some(status) = exit_status else {
        let output = if let Some(bytes) = captured_output {
            let _ = child.kill();
            let _ = child.wait();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            kill_and_collect(&mut child, &output_rx)
        };
        return Err(format!(
            "the baseline example did not exit within {EXIT_WAIT:?} of scripted input \
             (ctrl+c fallback used: {sent_ctrl_c}).\n\
             --- captured PTY output ---\n{output}"
        )
        .into());
    };

    let output = match captured_output {
        Some(bytes) => bytes,
        None => output_rx.recv_timeout(Duration::from_secs(2))?,
    };
    let ready_marker_hits = output
        .windows(READY_MARKER.len())
        .filter(|window| *window == READY_MARKER)
        .count();
    assert_eq!(
        ready_marker_hits, 1,
        "baseline example must emit READY_MARKER once"
    );
    assert!(
        !output.is_empty(),
        "baseline example produced no PTY output before exiting"
    );
    assert!(
        status.success(),
        "baseline example exited unsuccessfully: {}{}\n--- captured PTY output ---\n{}",
        status,
        exit_diagnosis(&status, sent_ctrl_c),
        String::from_utf8_lossy(&output)
    );
    Ok(())
}

/// Explain an unsuccessful exit, naming the startup race when the status
/// carries its signature.
fn exit_diagnosis(status: &ExitStatus, sent_ctrl_c: bool) -> String {
    let killed_by_interrupt = status.to_string().contains("Interrupt");
    if killed_by_interrupt || sent_ctrl_c {
        format!(
            "\nThe Ctrl+C fallback was used ({sent_ctrl_c}) and the example was killed by a signal ({killed_by_interrupt}).\n{STARTUP_RACE}"
        )
    } else {
        String::new()
    }
}
