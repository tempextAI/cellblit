//! Program status escape sequences (OSC 7501) and the OSC 9;4 progress form.
//!
//! A program reports what it is doing: idle, working, done, blocked on the
//! user, or failed. The Program Status Protocol, revision 0.4, carries the
//! report:
//!
//! ```text
//! ESC ] 7501 ; state=blocked:kind=permission:app=cargo:msg=<base64> ST
//! ESC ] 7501 ; ? ST                       feature query
//! ```
//!
//! A terminal that implements the protocol answers the query with `?`. From
//! revision 0.4 the reply may add `states=` and `kinds=` lists; a reply
//! without them means the base sets, which the specification fixes for every
//! revision. This crate sends only base states and kinds, so it reads any
//! such reply as support and ignores the lists. The specification is
//! <https://www.superlogical.com/rex/docs/build/program-status> (revision 0.4).
//!
//! A terminal that does not answer may still read OSC 9;4, the `ConEmu`
//! progress form (`ESC ] 9 ; 4 ; st ; pr ST`). [`osc94_for_report`] maps a
//! report onto it. OSC 9;4 shares the number 9 with the iTerm2 notification,
//! so a terminal that knows only OSC 9 shows it as a notification. Send it
//! only to a terminal known to read it.
//!
//! This module only builds bytes. [`crate::terminal::Terminal::set_status`]
//! decides which form a terminal gets, sends only changes, and limits the
//! rate per record.
//!
//! Every builder here produces a sequence that obeys the protocol's limits:
//! [`StatusReport`] and [`StatusId`] check each bound when they are built, so
//! a terminal never has to discard one of these reports.

use std::fmt;

/// Protocol revision these builders implement.
pub const PROGRAM_STATUS_REVISION: &str = "0.4";

/// OSC 7501 prefix: `ESC ] 7501 ;`.
pub const PROGRAM_STATUS_PREFIX: &str = "\x1b]7501;";

/// String terminator (ST) for OSC 7501 and OSC 9;4: `ESC \`.
pub const PROGRAM_STATUS_SUFFIX: &str = "\x1b\\";

/// Feature query, `ESC ] 7501 ; ? ST`. A terminal that implements the
/// protocol answers with the same bytes.
pub const PROGRAM_STATUS_QUERY: &str = "\x1b]7501;?\x1b\\";

/// OSC 9;4 progress prefix: `ESC ] 9 ; 4 ;`.
pub const PROGRESS_OSC94_PREFIX: &str = "\x1b]9;4;";

/// Largest `msg` after decoding, in bytes.
pub const MAX_MSG_BYTES: usize = 2048;

/// Largest `title` after decoding, in bytes.
pub const MAX_TITLE_BYTES: usize = 192;

/// Largest `app` value, in bytes.
pub const MAX_APP_BYTES: usize = 32;

/// Largest record id, in bytes.
pub const MAX_ID_BYTES: usize = 128;

/// Largest segment of a record id, in bytes.
pub const MAX_ID_SEGMENT_BYTES: usize = 32;

/// Most segments in a record id.
pub const MAX_ID_DEPTH: usize = 8;

/// What a program reports it is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProgramState {
    /// At rest, waiting for the user's next instruction. Also the state to
    /// report when the user cancels.
    Idle,
    /// Running. May carry a progress percentage.
    Working,
    /// Finished a piece of work the user has not seen yet. Survives the
    /// program's exit.
    Done,
    /// Cannot continue until the user acts. [`BlockedKind`] says how.
    Blocked,
    /// Failed and stopped. Survives the program's exit.
    Error,
}

impl ProgramState {
    /// The protocol's name for the state.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Working => "working",
            Self::Done => "done",
            Self::Blocked => "blocked",
            Self::Error => "error",
        }
    }

    /// True for `done` and `error`, the states a terminal keeps after the
    /// program exits.
    #[must_use]
    pub const fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Error)
    }

    /// True for the states that may carry `progress`.
    #[must_use]
    pub const fn takes_progress(self) -> bool {
        matches!(self, Self::Working | Self::Blocked)
    }
}

/// What a blocked program waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockedKind {
    /// Approval to do something.
    Permission,
    /// An answer the user must type.
    Question,
    /// A login, token or credential.
    Auth,
}

impl BlockedKind {
    /// The protocol's name for the kind.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Permission => "permission",
            Self::Question => "question",
            Self::Auth => "auth",
        }
    }
}

/// A report or id that breaks one of the protocol's rules.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum StatusError {
    /// The id is empty, too long, too deep, or has a segment outside
    /// `[A-Za-z0-9_.+-]{1,32}`.
    InvalidId,
    /// The `app` value is empty, longer than 32 bytes, or has a character
    /// outside `[A-Za-z0-9_.+-]`.
    InvalidApp,
    /// A progress value above 100.
    ProgressOutOfRange(u8),
    /// A `msg` or `title` longer than the protocol allows after control
    /// characters are removed.
    TextTooLong {
        /// `msg` or `title`.
        field: &'static str,
        /// Length in bytes.
        len: usize,
        /// Limit in bytes.
        max: usize,
    },
}

impl fmt::Display for StatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidId => f.write_str("program status id breaks the id grammar"),
            Self::InvalidApp => f.write_str("program status app name breaks the app grammar"),
            Self::ProgressOutOfRange(value) => {
                write!(f, "program status progress {value} is above 100")
            }
            Self::TextTooLong { field, len, max } => {
                write!(
                    f,
                    "program status {field} is {len} bytes; the limit is {max}"
                )
            }
        }
    }
}

impl std::error::Error for StatusError {}

/// True for a byte allowed in an id segment or an `app` value.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'+' | b'-')
}

/// The id of a child record, such as `build` or `deploy/eu-west`.
///
/// A report with no id addresses the root record; represent that as `None`.
/// `/` separates a parent from a child.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StatusId(String);

impl StatusId {
    /// Check an id against the protocol grammar:
    /// `segment ("/" segment)*`, each segment `[A-Za-z0-9_.+-]{1,32}`, at most
    /// 8 segments and 128 bytes.
    ///
    /// # Errors
    ///
    /// Returns [`StatusError::InvalidId`] when the id breaks the grammar.
    pub fn new(id: &str) -> Result<Self, StatusError> {
        let valid = !id.is_empty()
            && id.len() <= MAX_ID_BYTES
            && id.split('/').count() <= MAX_ID_DEPTH
            && id.split('/').all(|segment| {
                !segment.is_empty()
                    && segment.len() <= MAX_ID_SEGMENT_BYTES
                    && segment.bytes().all(is_name_byte)
            });
        if valid {
            Ok(Self(id.to_owned()))
        } else {
            Err(StatusError::InvalidId)
        }
    }

    /// The id as written in a report.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True when `self` is `other` or a record beneath it.
    #[must_use]
    pub fn is_within(&self, other: &Self) -> bool {
        self.0 == other.0
            || self
                .0
                .strip_prefix(other.0.as_str())
                .is_some_and(|rest| rest.starts_with('/'))
    }
}

impl fmt::Display for StatusId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One OSC 7501 report.
///
/// A report replaces its record whole: a key missing from the report is
/// missing from the record afterwards. Include `app` and `title` in every
/// report that should carry them.
///
/// ```
/// use cellblit::ansi::status::{BlockedKind, ProgramState, StatusReport};
///
/// let report = StatusReport::new(ProgramState::Blocked)
///     .with_kind(BlockedKind::Permission)
///     .with_app("cargo")?
///     .with_msg("Publish 0.16.0?")?;
/// assert_eq!(
///     report.body(),
///     "state=blocked:kind=permission:app=cargo:msg=UHVibGlzaCAwLjE2LjA/"
/// );
/// # Ok::<(), cellblit::ansi::status::StatusError>(())
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusReport {
    state: ProgramState,
    id: Option<StatusId>,
    kind: Option<BlockedKind>,
    progress: Option<u8>,
    app: Option<String>,
    title: Option<String>,
    msg: Option<String>,
}

impl StatusReport {
    /// A report for the root record with only a state.
    #[must_use]
    pub const fn new(state: ProgramState) -> Self {
        Self {
            state,
            id: None,
            kind: None,
            progress: None,
            app: None,
            title: None,
            msg: None,
        }
    }

    /// Address a child record instead of the root record.
    #[must_use]
    pub fn with_id(mut self, id: StatusId) -> Self {
        self.id = Some(id);
        self
    }

    /// Say what a blocked program waits for. Written only with
    /// [`ProgramState::Blocked`].
    #[must_use]
    pub fn with_kind(mut self, kind: BlockedKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Set a percentage from 0 to 100. Written only with
    /// [`ProgramState::Working`] and [`ProgramState::Blocked`]; without it
    /// the progress is indeterminate.
    ///
    /// # Errors
    ///
    /// Returns [`StatusError::ProgressOutOfRange`] above 100.
    pub fn with_progress(mut self, percent: u8) -> Result<Self, StatusError> {
        if percent > 100 {
            return Err(StatusError::ProgressOutOfRange(percent));
        }
        self.progress = Some(percent);
        Ok(self)
    }

    /// Name the program, for example `cargo` or `terraform`.
    ///
    /// # Errors
    ///
    /// Returns [`StatusError::InvalidApp`] when the name is empty, longer
    /// than 32 bytes, or uses a character outside `[A-Za-z0-9_.+-]`.
    pub fn with_app(mut self, app: &str) -> Result<Self, StatusError> {
        if app.is_empty() || app.len() > MAX_APP_BYTES || !app.bytes().all(is_name_byte) {
            return Err(StatusError::InvalidApp);
        }
        self.app = Some(app.to_owned());
        Ok(self)
    }

    /// Set a short label for the record.
    ///
    /// Control characters are removed first, by the same rule
    /// [`sanitize_notify_text`](super::notify::sanitize_notify_text) applies;
    /// the protocol makes a terminal refuse a report that carries one.
    ///
    /// # Errors
    ///
    /// Returns [`StatusError::TextTooLong`] past 192 bytes.
    pub fn with_title(mut self, title: &str) -> Result<Self, StatusError> {
        self.title = Some(checked_text("title", title, MAX_TITLE_BYTES)?);
        Ok(self)
    }

    /// Set one line that says what the record is doing, waiting for, or
    /// finished.
    ///
    /// Control characters are removed first, as for
    /// [`with_title`](Self::with_title).
    ///
    /// # Errors
    ///
    /// Returns [`StatusError::TextTooLong`] past 2,048 bytes.
    pub fn with_msg(mut self, msg: &str) -> Result<Self, StatusError> {
        self.msg = Some(checked_text("msg", msg, MAX_MSG_BYTES)?);
        Ok(self)
    }

    /// The reported state.
    #[must_use]
    pub const fn state(&self) -> ProgramState {
        self.state
    }

    /// The child record id, or `None` for the root record.
    #[must_use]
    pub const fn id(&self) -> Option<&StatusId> {
        self.id.as_ref()
    }

    /// The blocked kind, when the state is [`ProgramState::Blocked`].
    #[must_use]
    pub fn kind(&self) -> Option<BlockedKind> {
        self.kind.filter(|_| self.state == ProgramState::Blocked)
    }

    /// The progress, when the state takes one.
    #[must_use]
    pub fn progress(&self) -> Option<u8> {
        self.progress.filter(|_| self.state.takes_progress())
    }

    /// The program name.
    #[must_use]
    pub fn app(&self) -> Option<&str> {
        self.app.as_deref()
    }

    /// The label, after control characters were removed.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The message, after control characters were removed.
    #[must_use]
    pub fn msg(&self) -> Option<&str> {
        self.msg.as_deref()
    }

    /// The same report with another state; `kind` and `progress` stay set
    /// and are written only where the new state takes them.
    #[must_use]
    pub fn with_state(mut self, state: ProgramState) -> Self {
        self.state = state;
        self
    }

    /// The same report with the progress replaced or removed.
    ///
    /// # Errors
    ///
    /// Returns [`StatusError::ProgressOutOfRange`] above 100.
    pub fn with_progress_value(mut self, percent: Option<u8>) -> Result<Self, StatusError> {
        if let Some(value) = percent.filter(|value| *value > 100) {
            return Err(StatusError::ProgressOutOfRange(value));
        }
        self.progress = percent;
        Ok(self)
    }

    /// The pairs between `ESC ] 7501 ;` and ST, for example
    /// `state=working:progress=40`.
    #[must_use]
    pub fn body(&self) -> String {
        let mut body = String::with_capacity(64);
        body.push_str("state=");
        body.push_str(self.state.as_str());
        if let Some(id) = &self.id {
            body.push_str(":id=");
            body.push_str(id.as_str());
        }
        if let Some(kind) = self.kind() {
            body.push_str(":kind=");
            body.push_str(kind.as_str());
        }
        if let Some(progress) = self.progress() {
            body.push_str(":progress=");
            body.push_str(&progress.to_string());
        }
        if let Some(app) = &self.app {
            body.push_str(":app=");
            body.push_str(app);
        }
        if let Some(title) = &self.title {
            body.push_str(":title=");
            push_base64(&mut body, title.as_bytes());
        }
        if let Some(msg) = &self.msg {
            body.push_str(":msg=");
            push_base64(&mut body, msg.as_bytes());
        }
        body
    }
}

fn checked_text(field: &'static str, text: &str, max: usize) -> Result<String, StatusError> {
    let text = super::notify::sanitize_notify_text(text);
    if text.len() > max {
        return Err(StatusError::TextTooLong {
            field,
            len: text.len(),
            max,
        });
    }
    Ok(text)
}

/// Standard base64 with padding, which the protocol requires for `msg` and
/// `title` (and OSC 7577 `argv` and `cwd`). Written here so the crate takes no
/// dependency for 20 lines.
pub(super) fn push_base64(out: &mut String, bytes: &[u8]) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        let symbols = [(n >> 18) & 63, (n >> 12) & 63, (n >> 6) & 63, n & 63];
        for (index, symbol) in symbols.iter().enumerate() {
            if index <= chunk.len() {
                out.push(char::from(ALPHABET[*symbol as usize]));
            } else {
                out.push('=');
            }
        }
    }
}

/// Build one OSC 7501 report: `ESC ] 7501 ; <pairs> ST`.
#[must_use]
pub fn program_status_report(report: &StatusReport) -> String {
    format!(
        "{PROGRAM_STATUS_PREFIX}{}{PROGRAM_STATUS_SUFFIX}",
        report.body()
    )
}

/// Build an OSC 7501 `clear`. It removes the addressed record and every
/// record beneath it; with `None` it removes every record on the terminal.
#[must_use]
pub fn program_status_clear(id: Option<&StatusId>) -> String {
    id.map_or_else(
        || format!("{PROGRAM_STATUS_PREFIX}state=clear{PROGRAM_STATUS_SUFFIX}"),
        |id| format!("{PROGRAM_STATUS_PREFIX}state=clear:id={id}{PROGRAM_STATUS_SUFFIX}"),
    )
}

/// One OSC 9;4 progress state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProgressOsc94 {
    /// `0`: remove the progress mark.
    Remove,
    /// `1;N`: normal progress at N percent.
    Normal(u8),
    /// `2;N`: failed at N percent.
    Error(u8),
    /// `3`: busy with no percentage.
    Indeterminate,
    /// `4;N`: paused or waiting at N percent.
    Paused(u8),
}

/// Build one OSC 9;4 sequence: `ESC ] 9 ; 4 ; st ; pr ST`.
///
/// The percentage is capped at 100. `Remove` and `Indeterminate` write `0`
/// as the percentage.
#[must_use]
pub fn progress_osc94(progress: ProgressOsc94) -> String {
    let (state, percent) = match progress {
        ProgressOsc94::Remove => (0, 0),
        ProgressOsc94::Normal(percent) => (1, percent),
        ProgressOsc94::Error(percent) => (2, percent),
        ProgressOsc94::Indeterminate => (3, 0),
        ProgressOsc94::Paused(percent) => (4, percent),
    };
    format!(
        "{PROGRESS_OSC94_PREFIX}{state};{}{PROGRAM_STATUS_SUFFIX}",
        percent.min(100)
    )
}

/// The OSC 9;4 state that stands for a report on a terminal without OSC
/// 7501.
///
/// | Report | OSC 9;4 |
/// |---|---|
/// | `working` with progress N | `1;N` |
/// | `working` without progress | `3` |
/// | `blocked` | `4;N`, N the progress or 0 |
/// | `error` | `2;N`, N the last progress or 0 |
/// | `idle`, `done` | `0` |
#[must_use]
pub fn osc94_for_report(report: &StatusReport) -> ProgressOsc94 {
    match report.state() {
        ProgramState::Working => report
            .progress()
            .map_or(ProgressOsc94::Indeterminate, ProgressOsc94::Normal),
        ProgramState::Blocked => ProgressOsc94::Paused(report.progress().unwrap_or(0)),
        ProgramState::Error => ProgressOsc94::Error(report.progress.unwrap_or(0)),
        ProgramState::Idle | ProgramState::Done => ProgressOsc94::Remove,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_id_rejects_invalid_value() {
        assert_eq!(StatusId::new("bad id"), Err(StatusError::InvalidId));
    }

    #[test]
    fn progress_rejects_out_of_range_value() {
        assert_eq!(
            StatusReport::new(ProgramState::Working).with_progress(101),
            Err(StatusError::ProgressOutOfRange(101))
        );
    }

    #[test]
    fn app_rejects_invalid_value() {
        assert_eq!(
            StatusReport::new(ProgramState::Working).with_app("bad app"),
            Err(StatusError::InvalidApp)
        );
    }

    #[test]
    fn title_rejects_oversized_value() {
        assert_eq!(
            StatusReport::new(ProgramState::Working).with_title(&"x".repeat(MAX_TITLE_BYTES + 1)),
            Err(StatusError::TextTooLong {
                field: "title",
                len: MAX_TITLE_BYTES + 1,
                max: MAX_TITLE_BYTES,
            })
        );
    }

    #[test]
    fn message_rejects_oversized_value() {
        assert_eq!(
            StatusReport::new(ProgramState::Working).with_msg(&"x".repeat(MAX_MSG_BYTES + 1)),
            Err(StatusError::TextTooLong {
                field: "msg",
                len: MAX_MSG_BYTES + 1,
                max: MAX_MSG_BYTES,
            })
        );
    }

    #[test]
    fn optional_progress_rejects_out_of_range_value() {
        assert_eq!(
            StatusReport::new(ProgramState::Working).with_progress_value(Some(101)),
            Err(StatusError::ProgressOutOfRange(101))
        );
    }
}
