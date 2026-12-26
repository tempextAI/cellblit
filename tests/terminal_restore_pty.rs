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
#![allow(unused_imports)]

// The recorder lives in the shared harness, but is included directly rather
// than through `mod common;`: pulling in the whole harness would also pull in
// its own unit tests, and this binary is a set of PTY proofs, not a place to
// re-run them.
#[path = "common/session_recorder.rs"]
mod session_recorder;

#[allow(unused_imports)]
use cellblit::ansi::sequences;
use cellblit::terminal::{MODIFY_OTHER_KEYS_OFF, MODIFY_OTHER_KEYS_ON, all_queries};
use session_recorder::{Recorder, Session, SessionTarget, export_test_skeleton, replay};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[path = "terminal_restore_pty/helpers.rs"]
mod helpers;
pub(crate) use helpers::*;
#[path = "terminal_restore_pty/tests_1.rs"]
mod tests_1;
#[path = "terminal_restore_pty/tests_2.rs"]
mod tests_2;
#[path = "terminal_restore_pty/tests_3.rs"]
mod tests_3;
