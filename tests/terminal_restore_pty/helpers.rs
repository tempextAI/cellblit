#![allow(unused_imports)]
//! PTY proof that the terminal is restored on every way out of a program.
//!
//! The terminal hardening of `src/terminal/` is covered by unit tests over an
//! in-memory writer, which can only show that the right bytes are *produced*.
//! What the shell actually inherits depends on whether those bytes were
//! *flushed*, in what order, and from which code path — none of which an
//! in-memory writer can show. These tests run a real child under a real
//! pseudo-terminal and read the byte stream the terminal would have seen.
//!
//! Upstream evidence: anomalyco/opentui #904 / PR #905 (flush before cooked
//! mode), #906 / PR #907 (suspend and resume), PR #1181 / #1112 (restore on
//! panic), #1034 (probe replies must never reach the application or the
//! shell). The fixtures follow PR #1181's shape: one small child binary,
//! driven through the tty, with the exit path selected by the driver.
//!
//! The child is `examples/terminal_restore_probe.rs`. It writes progress
//! markers to unbuffered stderr and terminal control to line-buffered stdout,
//! so the position of a control sequence relative to a marker tells us whether
//! it was flushed at the time the marker was written.

#![cfg(feature = "pty-tests")]
// libc::kill is needed to deliver SIGTSTP and SIGCONT to the child. The
// signals must never be raised in this process: that would stop the test
// runner itself.
#![allow(unsafe_code)]

// The recorder lives in the shared harness, but is included directly rather
// than through `mod common;`: pulling in the whole harness would also pull in
// its own unit tests, and this binary is a set of PTY proofs, not a place to
// re-run them.
use crate::session_recorder::{Recorder, Session, SessionTarget, export_test_skeleton, replay};
use cellblit::ansi::sequences;
use cellblit::terminal::{MODIFY_OTHER_KEYS_OFF, MODIFY_OTHER_KEYS_ON, all_queries};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// How long to wait for any single marker or sequence to show up.
pub const WAIT: Duration = Duration::from_secs(10);

/// How long to wait for the child to exit once it has been told to.
pub const EXIT_WAIT: Duration = Duration::from_secs(10);

pub fn ensure_probe_built() {
    static BUILD: std::sync::Once = std::sync::Once::new();
    BUILD.call_once(|| {
        let status = Command::new("cargo")
            .args([
                "build",
                "--all-features",
                "--example",
                "terminal_restore_probe",
            ])
            .status()
            .expect("failed to build terminal_restore_probe");
        assert!(status.success(), "terminal_restore_probe failed to build");
    });
}

/// Resolve the built fixture, honoring `CARGO_TARGET_DIR`. Hardcoding
/// `<manifest>/target` silently runs a stale binary whenever the workspace
/// redirects its target directory.
pub fn probe_binary() -> PathBuf {
    let target_dir = std::env::var_os("CARGO_TARGET_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("target"),
        PathBuf::from,
    );
    target_dir.join("debug/examples/terminal_restore_probe")
}

/// Find `needle` in `haystack` at or after `from`.
pub fn find_from(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= haystack.len() || needle.is_empty() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|index| index + from)
}

/// Render captured bytes so a failure message is legible.
pub fn readable(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        match byte {
            0x1b => out.push_str("<ESC>"),
            0x07 => out.push_str("<BEL>"),
            b'\r' => out.push_str("<CR>"),
            b'\n' => out.push_str("<LF>\n"),
            0x20..=0x7e => out.push(byte as char),
            other => {
                let _ = write!(out, "<{other:02X}>");
            }
        }
    }
    out
}

/// Open a pseudo-terminal and return its master and slave ends.
pub fn open_pty() -> (File, File) {
    let mut master_fd: libc::c_int = -1;
    let mut slave_fd: libc::c_int = -1;
    let mut winsize = libc::winsize {
        ws_row: 24,
        ws_col: 100,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: openpty writes both descriptors through the out-pointers; the
    // winsize is a fully initialized local.
    let opened = unsafe {
        libc::openpty(
            std::ptr::from_mut(&mut master_fd),
            std::ptr::from_mut(&mut slave_fd),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::from_mut(&mut winsize),
        )
    };
    assert_eq!(
        opened,
        0,
        "openpty failed: {}",
        std::io::Error::last_os_error()
    );
    // SAFETY: fcntl on a descriptor openpty just returned. The child has no
    // use for the master end.
    unsafe {
        libc::fcntl(master_fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    // SAFETY: both descriptors are owned here and are never used raw again.
    unsafe { (File::from_raw_fd(master_fd), File::from_raw_fd(slave_fd)) }
}

/// A running fixture under a pseudo-terminal.
///
/// The child gets the pty on its standard descriptors, keeps this process's
/// session, and is placed in a process group of its own.
///
/// That combination is what makes a real suspend possible. POSIX has the
/// kernel *discard* `SIGTSTP` in an orphaned process group — one where no
/// member has a parent in another group of the same session — so a child that
/// calls `setsid`, as every ready-made pty spawner does, can never actually be
/// stopped. Keeping the session and taking a fresh process group leaves the
/// child's parent (this test) in the same session but a different group, so
/// the group is not orphaned and the stop really happens. The pty is the
/// child's stdin/stdout/stderr, which is all the terminal code uses; it is
/// simply not its controlling terminal.
const MAX_CONCURRENT_PTYS: usize = 4;

struct PtyPermit;

impl PtyPermit {
    fn lock() -> &'static (Mutex<usize>, Condvar) {
        static GATE: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
        GATE.get_or_init(|| (Mutex::new(0), Condvar::new()))
    }

    fn acquire() -> Self {
        let (mutex, cv) = Self::lock();
        let mut active = mutex.lock().unwrap_or_else(PoisonError::into_inner);
        while *active >= MAX_CONCURRENT_PTYS {
            active = cv.wait(active).unwrap_or_else(PoisonError::into_inner);
        }
        *active += 1;
        drop(active);
        Self
    }
}

impl Drop for PtyPermit {
    fn drop(&mut self) {
        let (mutex, cv) = Self::lock();
        let mut active = mutex.lock().unwrap_or_else(PoisonError::into_inner);
        *active = active.saturating_sub(1);
        drop(active);
        cv.notify_one();
    }
}

pub struct ProbeSession {
    child: Child,
    writer: File,
    output: Arc<Mutex<Vec<u8>>>,
    pid: i32,
    /// Held so the pty stays open for the life of the session, and so a replay
    /// step can change the window size on it.
    master: File,
    /// Dropped last so the child and PTY descriptors close before another
    /// parallel test opens a PTY.
    _pty_permit: PtyPermit,
}

impl ProbeSession {
    pub(crate) fn start(args: &[&str]) -> Self {
        Self::start_with_env(args, &[])
    }

    /// Start the fixture with `envs` set after the harness's own variables,
    /// so a test can add to them or replace one.
    pub(crate) fn start_with_env(args: &[&str], envs: &[(&str, &str)]) -> Self {
        Self::start_with_env_removed(args, envs, &[])
    }

    /// Start the fixture with selected inherited variables removed.
    pub(crate) fn start_with_env_removed(
        args: &[&str],
        envs: &[(&str, &str)],
        removed_envs: &[&str],
    ) -> Self {
        ensure_probe_built();
        let binary = probe_binary();
        assert!(
            binary.exists(),
            "built fixture missing: {}",
            binary.display()
        );

        let pty_permit = PtyPermit::acquire();
        let (master, slave) = open_pty();

        let mut command = Command::new(binary);
        command.args(args);
        // A conservative TERM keeps capability detection deterministic: sixel
        // must start out false so the DA1 reply is what turns it on. TMUX and
        // KITTY_WINDOW_ID are removed for the same reason: either one, passed
        // down from the shell that runs the tests, shortens the query set
        // `all_queries` describes, and under tmux the DA1 reply is ignored.
        command.env("TERM", "xterm-256color");
        command.env_remove("TMUX");
        command.env_remove("KITTY_WINDOW_ID");
        command.env("COLORTERM", "truecolor");
        command.env("LANG", "C.UTF-8");
        command.env("LC_ALL", "C.UTF-8");
        for key in removed_envs {
            command.env_remove(key);
        }
        for (key, value) in envs {
            command.env(key, value);
        }
        command.stdin(Stdio::from(
            slave.try_clone().expect("failed to clone PTY slave"),
        ));
        command.stdout(Stdio::from(
            slave.try_clone().expect("failed to clone PTY slave"),
        ));
        // The last copy of the slave is handed to the child, so nothing in
        // this process keeps it open: the reader thread then sees the pty
        // close as soon as the child exits.
        command.stderr(Stdio::from(slave));
        // SAFETY: `setpgid` is async-signal-safe and is the only call made
        // between fork and exec.
        // The fixture must start the way a program started from a terminal
        // does: with the job-control signals at their default disposition.
        // A POSIX non-interactive shell sets SIGINT and SIGQUIT to SIG_IGN
        // for a backgrounded command (`nohup cargo test &`, a script's
        // `cmd &`), and SIG_IGN survives exec. `enter_raw_mode` arms its
        // SIGINT/SIGTERM restore only when both are unclaimed, so an
        // inherited SIG_IGN silently removed the restore under test and the
        // SIGTERM case timed out in every backgrounded run while passing in
        // every foreground one — the "load flake" of .
        // The library-side question is .
        //
        // SAFETY: `setpgid` and `signal` are async-signal-safe and are the
        // only calls made between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::setpgid(0, 0);
                for signum in [libc::SIGINT, libc::SIGQUIT, libc::SIGTERM] {
                    libc::signal(signum, libc::SIG_DFL);
                }
                Ok(())
            });
        }

        let child = command.spawn().expect("failed to spawn fixture under PTY");
        let pid = i32::try_from(child.id()).expect("pid does not fit in i32");

        let mut reader = master.try_clone().expect("failed to clone PTY reader");
        let writer = master.try_clone().expect("failed to clone PTY writer");

        let output = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&output);
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(read) = reader.read(&mut buf) {
                if read == 0 {
                    break;
                }
                sink.lock()
                    .expect("output mutex poisoned")
                    .extend_from_slice(&buf[..read]);
            }
        });

        Self {
            child,
            writer,
            output,
            pid,
            master,
            _pty_permit: pty_permit,
        }
    }

    pub(crate) fn captured(&self) -> Vec<u8> {
        self.output.lock().expect("output mutex poisoned").clone()
    }

    /// Change the pty's window size.
    ///
    /// The child keeps this process's session and has no controlling terminal,
    /// so the kernel delivers no `SIGWINCH` for it; the fixture does not read
    /// the size either. What this proves in a replay is that the recorded
    /// resize step is applied to the pty in order, not that the child reacts.
    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        let winsize = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: ioctl on the pty master this session owns, with a fully
        // initialized winsize.
        let result = unsafe { libc::ioctl(self.master.as_raw_fd(), libc::TIOCSWINSZ, &winsize) };
        assert_eq!(
            result,
            0,
            "failed to resize the pty: {}",
            std::io::Error::last_os_error()
        );
    }

    /// Wait until `needle` appears at or after `from`, and return its offset.
    pub(crate) fn wait_for_from(&self, needle: &[u8], from: usize) -> usize {
        let deadline = Instant::now() + WAIT;
        loop {
            let captured = self.captured();
            if let Some(index) = find_from(&captured, needle, from) {
                return index;
            }
            assert!(
                Instant::now() <= deadline,
                "timed out after {WAIT:?} waiting for {} at or after byte {from}\n--- captured terminal output ---\n{}",
                readable(needle),
                readable(&captured)
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    pub(crate) fn wait_for(&self, needle: &[u8]) -> usize {
        self.wait_for_from(needle, 0)
    }

    /// Require `needle` to be present already, and return its offset.
    pub(crate) fn expect_at_or_after(&self, needle: &[u8], from: usize, what: &str) -> usize {
        let captured = self.captured();
        find_from(&captured, needle, from).unwrap_or_else(|| {
            panic!(
                "{what}: expected {} at or after byte {from}\n--- captured terminal output ---\n{}",
                readable(needle),
                readable(&captured)
            )
        })
    }

    pub(crate) fn send(&mut self, bytes: &[u8]) {
        self.writer
            .write_all(bytes)
            .expect("failed to write to PTY");
        self.writer.flush().expect("failed to flush PTY writer");
    }

    /// Deliver a signal to the child. Never to this process: raising SIGTSTP
    /// here would stop the test runner.
    pub(crate) fn signal(&self, signal: libc::c_int) {
        // SAFETY: `kill` against a pid this process spawned and has not reaped.
        let sent = unsafe { libc::kill(self.pid, signal) };
        assert_eq!(
            sent,
            0,
            "failed to deliver signal {signal} to the fixture: {}",
            std::io::Error::last_os_error()
        );
    }

    /// The state letter `ps` reports for the child, e.g. `T` when stopped.
    pub(crate) fn process_state(&self) -> String {
        let output = Command::new("ps")
            .args(["-o", "state=", "-p", &self.pid.to_string()])
            .output()
            .expect("failed to run ps");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    pub(crate) fn wait_exit(&mut self) -> ExitStatus {
        let deadline = Instant::now() + EXIT_WAIT;
        loop {
            if let Some(status) = self.child.try_wait().expect("failed to poll fixture") {
                // Let the reader thread drain what is still in the pty buffer.
                thread::sleep(Duration::from_millis(100));
                return status;
            }
            assert!(
                Instant::now() <= deadline,
                "fixture did not exit within {EXIT_WAIT:?}\n--- captured terminal output ---\n{}",
                readable(&self.captured())
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for ProbeSession {
    fn drop(&mut self) {
        // A timed-out or failed test must not leave a stopped or running child
        // holding the pty. SIGCONT first, because a stopped process ignores
        // everything but SIGKILL and SIGCONT.
        // SAFETY: `kill` against a pid this process spawned and has not reaped.
        unsafe {
            libc::kill(self.pid, libc::SIGCONT);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Drive a probe session from a recorded session, and record one.
impl SessionTarget for ProbeSession {
    fn send_input(&mut self, bytes: &[u8]) {
        self.send(bytes);
    }

    fn apply_resize(&mut self, cols: u16, rows: u16) {
        self.resize(cols, rows);
    }

    fn wait_for_marker(&mut self, marker: &[u8]) -> usize {
        self.wait_for(marker)
    }
}

/// Assert the teardown order every restore path must follow.
///
/// Mouse tracking goes off first so that no mouse report can be emitted once
/// the application no longer owns the screen, and the alternate screen is left
/// last (upstream #904 / #906). Returns the offset of the mouse-disable.
pub fn assert_teardown_order(session: &ProbeSession, from: usize, what: &str) -> usize {
    let mouse_off = session.expect_at_or_after(sequences::MOUSE_OFF.as_bytes(), from, what);
    let modify_off = session.expect_at_or_after(MODIFY_OTHER_KEYS_OFF.as_bytes(), mouse_off, what);
    let cursor_show = session.expect_at_or_after(sequences::CURSOR_SHOW.as_bytes(), from, what);
    let alt_off = session.expect_at_or_after(sequences::ALT_SCREEN_OFF.as_bytes(), mouse_off, what);

    assert!(
        mouse_off < modify_off,
        "{what}: mouse tracking must be disabled before modifyOtherKeys"
    );
    assert!(
        mouse_off < alt_off,
        "{what}: mouse tracking must be disabled while the application still owns the screen"
    );
    assert!(
        cursor_show < alt_off,
        "{what}: the cursor must be shown before the alternate screen is left"
    );
    mouse_off
}

/// Kill the fixture with `signal` and prove the terminal came back and the
/// wait status the parent sees is the one the signal would have produced on its
/// own.
///
/// Upstream evidence: anomalyco/opentui #906. Raw mode clears `ISIG`, so a
/// `Ctrl+C` typed at a running TUI is the byte `0x03` and the application's own
/// quit path restores the terminal — that path is covered by
/// `clean_shell_after_ctrl_c`. An external `kill -INT` or `kill -TERM` never
/// reaches it. Without the handler the process dies with mouse tracking and the
/// alternate screen still on, and the shell that regains the terminal receives
/// mouse reports as text.
pub fn terminate_leaves_a_clean_stream(signal: libc::c_int) -> std::process::ExitStatus {
    let mut session = ProbeSession::start(&["--mode", "terminate"]);
    let ready = session.wait_for(b"PROBE_READY terminate");
    session.expect_at_or_after(sequences::ALT_SCREEN_ON.as_bytes(), 0, "setup");
    session.expect_at_or_after(sequences::MOUSE_ON.as_bytes(), 0, "setup");

    session.signal(signal);
    session.wait_for_from(sequences::ALT_SCREEN_OFF.as_bytes(), ready);
    assert_teardown_order(&session, ready, "terminate");

    session.wait_exit()
}

/// Read the value of a `NAME=value` marker line at or after `from`.
pub fn marker_value(captured: &[u8], name: &[u8], from: usize) -> String {
    let start = find_from(captured, name, from).unwrap_or_else(|| {
        panic!(
            "marker {} missing\n--- captured terminal output ---\n{}",
            readable(name),
            readable(captured)
        )
    }) + name.len();
    let end = find_from(captured, b"\r\n", start).unwrap_or(captured.len());
    String::from_utf8_lossy(&captured[start..end]).into_owned()
}

/// The bytes the restore path writes for a split-footer renderer's scroll
/// region: a cursor save, the region reset, and a cursor restore. A frame
/// resets its own region without the save and restore around it.
pub const SPLIT_FOOTER_REGION_RESET: &[u8] = b"\x1b7\x1b[r\x1b8";

/// Start the `suspend` fixture and suspend it with `Terminal::suspend`.
///
/// Returns the session and the offsets of the `PROBE_READY` and
/// `PROBE_SUSPENDED` markers.
pub fn explicitly_suspended() -> (ProbeSession, usize, usize) {
    let mut session = ProbeSession::start(&["--mode", "suspend"]);
    let ready = session.wait_for(b"PROBE_READY suspend");
    session.send(b"s");
    let suspended = session.wait_for_from(b"PROBE_SUSPENDED", ready);
    (session, ready, suspended)
}

/// The Kitty keyboard push with the default flags (disambiguate and alternate
/// keys).
pub const KITTY_PUSH_DEFAULT: &[u8] = b"\x1b[>5u";

/// The Kitty keyboard pop.
pub const KITTY_POP: &[u8] = b"\x1b[<u";

/// The background parameters of every cell in a `kitty-*` fixture frame. The
/// first occurrence marks the first frame's bytes.
pub const KITTY_FRAME_BACKGROUND: &[u8] = b"48;2;17;34;51";

/// Whether `bytes` hold a Kitty keyboard push, `ESC [ > digits u`.
pub fn has_kitty_push(bytes: &[u8]) -> bool {
    let mut from = 0;
    while let Some(at) = find_from(bytes, b"\x1b[>", from) {
        let rest = &bytes[at + 3..];
        let digits = rest.iter().take_while(|byte| byte.is_ascii_digit()).count();
        if rest.get(digits) == Some(&b'u') {
            return true;
        }
        from = at + 3;
    }
    false
}

/// Destroy the `kitty-*` fixture with 'q' and wait for it to exit. Returns
/// the offset of the `PROBE_DESTROY` marker and the exit status.
pub fn destroy_kitty_fixture(session: &mut ProbeSession, ready: usize) -> (usize, ExitStatus) {
    session.send(b"q");
    let destroy = session.wait_for_from(b"PROBE_DESTROY", ready);
    session.wait_for_from(b"PROBE_DESTROYED", destroy);
    (destroy, session.wait_exit())
}

/// The start of a Kitty placement of image 7 in the `surface-*` fixtures.
pub const SURFACE_PLACEMENT: &[u8] = b"a=p,i=7";

/// The offsets of every `SURFACE_PLACEMENT` in `bytes`.
pub fn surface_placements(bytes: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = find_from(bytes, SURFACE_PLACEMENT, from) {
        found.push(at);
        from = at + SURFACE_PLACEMENT.len();
    }
    found
}

/// The 1-based row and column of the cursor move, `ESC[<row>;<col>H`, that
/// ends where the Kitty command holding the byte at `at` starts.
pub fn cursor_before_command(bytes: &[u8], at: usize) -> Option<(u32, u32)> {
    let command = bytes[..at]
        .windows(3)
        .rposition(|window| window == b"\x1b_G")?;
    let before = String::from_utf8_lossy(&bytes[..command]);
    let (row, column) = before
        .rsplit_once("\x1b[")?
        .1
        .strip_suffix('H')?
        .split_once(';')?;
    Some((row.parse().ok()?, column.parse().ok()?))
}

/// The value of `key` in the Kitty command fields from `at` to the command's
/// end.
pub fn placement_field(bytes: &[u8], at: usize, key: &str) -> Option<u32> {
    let text = String::from_utf8_lossy(&bytes[at..]);
    let command = &text[..text.find('\x1b')?];
    command
        .split(',')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// The offsets of every Kitty transfer of image 7 in `bytes`: an `ESC_G`
/// command whose control data, up to the payload's `;`, has the keys `a=t`
/// and `i=7` in any order.
pub fn surface_transfers(bytes: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = find_from(bytes, b"\x1b_G", from) {
        from = at + 3;
        let rest = &bytes[from..];
        let end = rest
            .iter()
            .position(|&byte| byte == b';' || byte == 0x1b)
            .unwrap_or(rest.len());
        let control = String::from_utf8_lossy(&rest[..end]);
        let keys: Vec<&str> = control.split(',').collect();
        if keys.contains(&"a=t") && keys.contains(&"i=7") {
            found.push(at);
        }
    }
    found
}

/// The offsets of every Kitty delete of image 7 in `bytes`: an `ESC_G`
/// command whose control data, up to the payload's `;`, has the keys `a=d`
/// and `i=7` in any order.
pub fn surface_deletes(bytes: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = find_from(bytes, b"\x1b_G", from) {
        from = at + 3;
        let rest = &bytes[from..];
        let end = rest
            .iter()
            .position(|&byte| byte == b';' || byte == 0x1b)
            .unwrap_or(rest.len());
        let control = String::from_utf8_lossy(&rest[..end]);
        let keys: Vec<&str> = control.split(',').collect();
        if keys.contains(&"a=d") && keys.contains(&"i=7") {
            found.push(at);
        }
    }
    found
}

/// The pixel-size query, `CSI 14 t`.
pub const PIXEL_QUERY: &[u8] = b"\x1b[14t";

/// How many times `needle` occurs in `bytes`.
pub fn count_of(bytes: &[u8], needle: &[u8]) -> usize {
    let mut count = 0;
    let mut from = 0;
    while let Some(at) = find_from(bytes, needle, from) {
        count += 1;
        from = at + needle.len();
    }
    count
}

/// Wait for the next `name` marker at or after `from`; return its value and
/// the offset just past its line. In cooked mode the terminal turns the
/// marker's `\r\n` into `\r\r\n`, so the value is trimmed.
pub fn next_marker(session: &ProbeSession, name: &[u8], from: usize) -> (String, usize) {
    let at = session.wait_for_from(name, from);
    let value = marker_value(&session.captured(), name, at);
    (value.trim_end().to_owned(), at + name.len())
}

/// The bytes the fixture wrote from the `begin` marker after `from` to the
/// `end` marker after it, and the offset of that `end` marker.
pub fn between(session: &ProbeSession, begin: &[u8], end: &[u8], from: usize) -> (Vec<u8>, usize) {
    let start = session.wait_for_from(begin, from);
    let stop = session.wait_for_from(end, start);
    (session.captured()[start..stop].to_vec(), stop)
}
