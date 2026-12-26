//! Record a PTY scenario as data, then replay it against a fresh child.
//!
//! Ported design — not code — from upstream anomalyco/opentui PR #1176, "Add
//! replayable test session recorder". Upstream captures raw stdin bytes,
//! resizes, and named checkpoints while driving one test renderer, replays the
//! recording into a fresh renderer, and exports a test skeleton from it.
//!
//! The same three parts earn their place here for a different reason. A PTY
//! scenario written by hand is a run of `send` and `wait_for` calls buried in a
//! test body: it cannot be stored, diffed, handed to a bug report, or re-run
//! against a second process. Recording it turns the scenario into a value that
//! can be, and replaying it is then the proof that the recording is complete.
//!
//! Deliberately not ported: upstream's frame and span capture. Our PTY tests
//! assert against the captured byte stream, which the target already holds, so
//! a second copy of the rendered output would be storage without a reader.

#![allow(dead_code)]

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

/// One recorded action.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "snake_case")]
pub enum Step {
    /// Block until `marker` appears in the captured stream.
    ///
    /// Waiting on output rather than on a clock is what makes a recording
    /// replayable on a loaded machine: a recorded sleep would only reproduce
    /// the timing of the machine that recorded it.
    WaitFor {
        /// The bytes to wait for, hex encoded.
        #[serde(with = "hex_bytes")]
        marker: Vec<u8>,
    },
    /// Raw stdin bytes written to the child.
    Input {
        /// The bytes written, hex encoded.
        #[serde(with = "hex_bytes")]
        bytes: Vec<u8>,
    },
    /// A terminal size change applied to the pty.
    Resize {
        /// New column count.
        cols: u16,
        /// New row count.
        rows: u16,
    },
    /// A named position in the captured stream, for replay-time assertions.
    Checkpoint {
        /// The name given at record time.
        name: String,
    },
}

/// A recorded scenario.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Session {
    /// What was driven, for the reader of a stored recording.
    pub program: String,
    /// The actions, in the order they were recorded.
    pub steps: Vec<Step>,
}

impl Session {
    /// Store the recording.
    ///
    /// # Errors
    ///
    /// Returns the `serde_json` error if the recording cannot be serialized.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Load a stored recording.
    ///
    /// # Errors
    ///
    /// Returns the `serde_json` error if the text is not a recording.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

/// A live child that a session can be recorded from or replayed into.
///
/// The trait is what keeps the recorder independent of any one PTY harness:
/// `tests/terminal_restore_pty.rs` opens its own pty with `libc::openpty` for
/// reasons that do not apply to the `portable_pty` suites, and both can be
/// driven from the same recording.
pub trait SessionTarget {
    /// Write raw bytes to the child's stdin.
    fn send_input(&mut self, bytes: &[u8]);

    /// Change the pty's window size.
    fn apply_resize(&mut self, cols: u16, rows: u16);

    /// Block until `marker` appears in the captured stream, and return its
    /// byte offset. Implementations are expected to fail the test on timeout.
    fn wait_for_marker(&mut self, marker: &[u8]) -> usize;
}

/// The stream position a scenario has reached: the end of the last marker it
/// waited for.
///
/// A checkpoint has to name that position rather than "everything captured so
/// far", or two checkpoints taken between the same pair of waits would land on
/// whatever the child happened to have written by then — which is a race, and
/// makes checkpoints useless as `from` offsets for later assertions.
#[derive(Clone, Copy, Debug, Default)]
struct Cursor(usize);

impl Cursor {
    fn advance_past(&mut self, marker_at: usize, marker: &[u8]) {
        self.0 = self.0.max(marker_at + marker.len());
    }
}

/// Drives a live target and records what it was told to do.
///
/// Every method does the real thing first and appends the step second, so a
/// recording can only describe a scenario that actually ran.
pub struct Recorder<'target, T: SessionTarget> {
    target: &'target mut T,
    session: Session,
    cursor: Cursor,
}

impl<'target, T: SessionTarget> Recorder<'target, T> {
    /// Start recording the given target.
    pub fn new(target: &'target mut T, program: impl Into<String>) -> Self {
        Self {
            target,
            session: Session {
                program: program.into(),
                steps: Vec::new(),
            },
            cursor: Cursor::default(),
        }
    }

    /// Wait for `marker`, and record the wait. Returns its byte offset.
    pub fn wait_for(&mut self, marker: &[u8]) -> usize {
        let at = self.target.wait_for_marker(marker);
        self.cursor.advance_past(at, marker);
        self.session.steps.push(Step::WaitFor {
            marker: marker.to_vec(),
        });
        at
    }

    /// Send raw bytes, and record them.
    pub fn send(&mut self, bytes: &[u8]) {
        self.target.send_input(bytes);
        self.session.steps.push(Step::Input {
            bytes: bytes.to_vec(),
        });
    }

    /// Resize the pty, and record the new size.
    pub fn resize(&mut self, cols: u16, rows: u16) {
        self.target.apply_resize(cols, rows);
        self.session.steps.push(Step::Resize { cols, rows });
    }

    /// Name the position the scenario has reached. Returns its byte offset.
    pub fn checkpoint(&mut self, name: &str) -> usize {
        self.session.steps.push(Step::Checkpoint {
            name: name.to_string(),
        });
        self.cursor.0
    }

    /// Finish recording.
    pub fn finish(self) -> Session {
        self.session
    }
}

/// Where each checkpoint landed in the replayed child's output.
#[derive(Clone, Debug, Default)]
pub struct Replay {
    checkpoints: Vec<(String, usize)>,
}

impl Replay {
    /// Byte offset a named checkpoint reached during the replay.
    ///
    /// # Panics
    ///
    /// Panics when the recording has no such checkpoint, which is a mistake in
    /// the test rather than a property of the child.
    pub fn checkpoint(&self, name: &str) -> usize {
        let Some((_, at)) = self
            .checkpoints
            .iter()
            .find(|(recorded, _)| recorded == name)
        else {
            let known: Vec<&str> = self
                .checkpoints
                .iter()
                .map(|(recorded, _)| recorded.as_str())
                .collect();
            panic!("no checkpoint named {name:?} in the replay; recorded: {known:?}")
        };
        *at
    }

    /// Every checkpoint, in the order it was reached.
    pub fn checkpoints(&self) -> &[(String, usize)] {
        &self.checkpoints
    }
}

/// Replay a recorded session into a target.
///
/// The target must already be started; the session describes what to do to it,
/// not how to launch it, because a replay is normally run against a child
/// configured differently from the recorded one.
pub fn replay<T: SessionTarget>(session: &Session, target: &mut T) -> Replay {
    let mut result = Replay::default();
    let mut cursor = Cursor::default();
    for step in &session.steps {
        match step {
            Step::WaitFor { marker } => {
                let at = target.wait_for_marker(marker);
                cursor.advance_past(at, marker);
            }
            Step::Input { bytes } => target.send_input(bytes),
            Step::Resize { cols, rows } => target.apply_resize(*cols, *rows),
            Step::Checkpoint { name } => result.checkpoints.push((name.clone(), cursor.0)),
        }
    }
    result
}

/// Render a recording as the body of a Rust test.
///
/// The output is a starting point a person edits, not something to write to
/// disk and compile: it carries the recorded steps and leaves the assertions
/// to whoever files the bug.
pub fn export_test_skeleton(session: &Session, test_name: &str) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "// Replay of: {}", session.program);
    let _ = writeln!(out, "#[test]");
    let _ = writeln!(out, "fn {test_name}() {{");
    let _ = writeln!(out, "    let mut session = /* start the child */;");
    for step in &session.steps {
        let line = match step {
            Step::WaitFor { marker } => {
                format!("    session.wait_for({});", byte_literal(marker))
            }
            Step::Input { bytes } => format!("    session.send({});", byte_literal(bytes)),
            Step::Resize { cols, rows } => format!("    session.resize({cols}, {rows});"),
            Step::Checkpoint { name } => {
                format!("    let {name} = session.checkpoint(\"{name}\");")
            }
        };
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out, "    // assert against the captured stream here");
    let _ = writeln!(out, "}}");
    out
}

/// Render bytes as a Rust byte-string literal.
fn byte_literal(bytes: &[u8]) -> String {
    let mut out = String::from("b\"");
    for &byte in bytes {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(byte as char),
            other => {
                let _ = write!(out, "\\x{other:02x}");
            }
        }
    }
    out.push('"');
    out
}

/// Hex encoding for recorded byte runs.
///
/// Recorded input is control bytes as often as it is printable text, so the
/// stored form has to be readable without a decoder ring — an array of decimal
/// numbers is not.
mod hex_bytes {
    use serde::{Deserialize, Deserializer, Serializer};
    use std::fmt::Write as _;

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            let _ = write!(out, "{byte:02x}");
        }
        serializer.serialize_str(&out)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        use serde::de::Error as _;
        let text = String::deserialize(deserializer)?;
        let raw = text.as_bytes();
        if raw.len() % 2 != 0 {
            return Err(D::Error::custom("hex byte run has an odd length"));
        }
        raw.chunks(2)
            .map(|pair| {
                let pair = std::str::from_utf8(pair).map_err(D::Error::custom)?;
                u8::from_str_radix(pair, 16).map_err(D::Error::custom)
            })
            .collect()
    }
}
