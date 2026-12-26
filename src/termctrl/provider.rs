//! The socket client that answers snapshot requests.

use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::json::{self, Incoming, JsonWriter};
use super::snapshot::SemanticSnapshot;

/// The environment variable the driver sets on the program it launches.
pub const SOCKET_ENV: &str = "TERMCTRL_SEMANTIC_SOCKET";

/// The protocol version this implements.
pub const PROTOCOL_VERSION: i64 = 1;

/// The driver's cap on one message. Anything longer is a broken sender.
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;

/// The driver drops a provider that has not completed the handshake in five
/// seconds, so there is no point waiting longer than it will.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// Who is answering. The driver reports this back to whoever is driving.
#[derive(Debug, Clone)]
pub struct Application {
    /// Application name sent in the `hello` message; never empty when built
    /// with [`new`](Self::new).
    pub name: String,
    /// Application version sent in `hello`; omitted from the message when
    /// `None`, the default.
    pub version: Option<String>,
}

impl Application {
    /// A name is required by the protocol and cannot be empty.
    ///
    /// # Errors
    /// [`ErrorKind::InvalidInput`] if `name` is empty.
    pub fn new(name: impl Into<String>) -> io::Result<Self> {
        let name = name.into();
        if name.is_empty() {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "application name is required and must not be empty",
            ));
        }
        Ok(Self {
            name,
            version: None,
        })
    }

    /// Set the version reported in the `hello` message.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = Some(version.into());
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Hello sent, waiting for `ready`.
    Handshaking,
    /// Handshake complete; snapshot requests will be answered.
    Ready,
    /// The connection ended or failed. A provider stays usable in this state:
    /// the program keeps running, it simply is not being driven any more.
    Closed,
}

/// Answers `termctrl` snapshot requests over the semantic socket.
///
/// This is caller-paced like the rest of the crate: nothing runs on a
/// background thread, and [`poll`](Self::poll) does all the work. Call it once
/// per frame. The driver allows one second by default for a request and its
/// reply, so a program that renders at any normal rate has ample margin, and a
/// program that has stopped rendering has nothing to report anyway.
#[derive(Debug)]
pub struct SemanticProvider {
    stream: Option<UnixStream>,
    path: PathBuf,
    application: Application,
    state: State,
    /// Bytes read but not yet forming a complete line.
    pending: Vec<u8>,
    handshake_deadline: Instant,
}

impl SemanticProvider {
    /// Connect if the driver asked us to, otherwise report that it did not.
    ///
    /// Returns `Ok(None)` when [`SOCKET_ENV`] is unset, which is the ordinary
    /// case: the program is running normally rather than under `termctrl`.
    /// Treating that as an error would make every program handle a non-error.
    ///
    /// # Errors
    /// Propagates a connection or handshake-write failure when the variable
    /// *is* set, because then something was expected to work and did not.
    pub fn from_env(application: Application) -> io::Result<Option<Self>> {
        Self::from_socket_var(std::env::var_os(SOCKET_ENV).as_deref(), application)
    }

    /// The decision `from_env` makes, separated from reading the environment.
    ///
    /// Mutating the environment to test that decision would need `unsafe` in
    /// this edition, and this crate warns on `unsafe_code` for good reasons.
    /// Passing the value in keeps the rule under test without weakening that.
    fn from_socket_var(
        value: Option<&std::ffi::OsStr>,
        application: Application,
    ) -> io::Result<Option<Self>> {
        match value {
            None => Ok(None),
            Some(path) if path.is_empty() => Ok(None),
            Some(path) => Self::connect(Path::new(path), application).map(Some),
        }
    }

    /// Connect to an explicit socket path.
    ///
    /// # Errors
    /// If the socket cannot be reached or the hello cannot be written.
    pub fn connect(path: &Path, application: Application) -> io::Result<Self> {
        let stream = UnixStream::connect(path)?;
        stream.set_nonblocking(true)?;
        let mut provider = Self {
            stream: Some(stream),
            path: path.to_path_buf(),
            application,
            state: State::Handshaking,
            pending: Vec::new(),
            handshake_deadline: Instant::now() + HANDSHAKE_TIMEOUT,
        };
        provider.send_hello()?;
        Ok(provider)
    }

    /// Whether the handshake completed and requests will be answered.
    #[must_use]
    pub const fn is_ready(&self) -> bool {
        matches!(self.state, State::Ready)
    }

    /// Whether the connection has ended.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        matches!(self.state, State::Closed)
    }

    /// The socket this provider was given.
    #[must_use]
    pub fn socket_path(&self) -> &Path {
        &self.path
    }

    /// Answer whatever the driver has asked for since the last call.
    ///
    /// `snapshot` is called once per request rather than once per poll, so a
    /// program that builds its snapshot expensively pays only when asked.
    ///
    /// A closed connection is not an error: the driver detaching is a normal
    /// end, and the program should carry on. Check [`is_closed`](Self::is_closed)
    /// if you want to stop maintaining snapshot state.
    ///
    /// # Errors
    /// A socket read or write that fails for a reason other than the peer
    /// going away.
    pub fn poll(&mut self, mut snapshot: impl FnMut() -> SemanticSnapshot) -> io::Result<()> {
        if self.state == State::Closed {
            return Ok(());
        }

        if self.state == State::Handshaking && Instant::now() > self.handshake_deadline {
            // The driver has given up on us by now; holding the socket open
            // only hides that from the program.
            self.close();
            return Ok(());
        }

        self.fill_from_socket()?;

        while let Some(line) = self.take_line() {
            if line.is_empty() {
                // The reference implementation treats a blank line as a broken
                // sender rather than a keepalive, and so does this.
                self.close();
                return Ok(());
            }
            match json::parse_incoming(&line) {
                Some(Incoming::Ready { protocol_version }) => {
                    if protocol_version != PROTOCOL_VERSION || self.state != State::Handshaking {
                        self.close();
                        return Ok(());
                    }
                    self.state = State::Ready;
                }
                Some(Incoming::SnapshotRequest { id }) => {
                    if self.state != State::Ready {
                        // A request before the handshake means the peer is not
                        // speaking this protocol.
                        self.close();
                        return Ok(());
                    }
                    let payload = snapshot();
                    self.send_result(id, &payload)?;
                }
                Some(Incoming::Other) => {}
                None => {
                    self.close();
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// Report that a snapshot could not be produced.
    ///
    /// Use this when the interface is mid-construction and any answer would be
    /// a lie. The driver reports the failure rather than an empty screen, which
    /// is the difference between "nothing here" and "ask again".
    ///
    /// # Errors
    /// If the reply cannot be written.
    pub fn send_error(&mut self, id: i64, code: &str, message: &str) -> io::Result<()> {
        let mut out = JsonWriter::new();
        out.begin_object();
        out.field_str("type", "error");
        out.field_i64("id", id);
        out.key("error");
        out.begin_object();
        out.field_str("code", code);
        out.field_str("message", message);
        out.end_object();
        out.end_object();
        self.write_line(&out.finish())
    }

    fn send_hello(&mut self) -> io::Result<()> {
        let mut out = JsonWriter::new();
        out.begin_object();
        out.field_str("type", "hello");
        out.field_i64("protocolVersion", PROTOCOL_VERSION);
        out.key("application");
        out.begin_object();
        out.field_str("name", &self.application.name);
        if let Some(version) = self.application.version.clone() {
            out.field_str("version", &version);
        }
        out.end_object();
        out.field_raw("capabilities", r#"["semantic.snapshot"]"#);
        out.end_object();
        self.write_line(&out.finish())
    }

    fn send_result(&mut self, id: i64, payload: &SemanticSnapshot) -> io::Result<()> {
        let mut out = JsonWriter::new();
        out.begin_object();
        out.field_str("type", "result");
        out.field_i64("id", id);
        out.key("value");
        payload.write_json(&mut out);
        out.end_object();
        self.write_line(&out.finish())
    }

    fn write_line(&mut self, line: &str) -> io::Result<()> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        let mut bytes = line.as_bytes().to_vec();
        bytes.push(b'\n');
        // The socket is non-blocking for reads; a write large enough to fill
        // the send buffer would otherwise be reported as a partial success.
        match stream.write_all(&bytes).and_then(|()| stream.flush()) {
            Ok(()) => Ok(()),
            Err(error) if is_peer_gone(&error) => {
                self.close();
                Ok(())
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                // The driver is not reading fast enough. Dropping the reply is
                // better than blocking a render loop on it; the driver's own
                // deadline will report the miss.
                self.close();
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    fn fill_from_socket(&mut self) -> io::Result<()> {
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        let mut chunk = [0_u8; 8192];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => {
                    self.close();
                    return Ok(());
                }
                Ok(read) => {
                    if self.pending.len() + read > MAX_MESSAGE_BYTES {
                        // A sender that exceeds the protocol's own limit is not
                        // one this can stay in step with.
                        self.close();
                        return Ok(());
                    }
                    self.pending.extend_from_slice(&chunk[..read]);
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => return Ok(()),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) if is_peer_gone(&error) => {
                    self.close();
                    return Ok(());
                }
                Err(error) => return Err(error),
            }
        }
    }

    fn take_line(&mut self) -> Option<Vec<u8>> {
        let newline = self.pending.iter().position(|byte| *byte == b'\n')?;
        let mut line: Vec<u8> = self.pending.drain(..=newline).collect();
        // Drop the line feed, and a carriage return before it.
        let content = line.strip_suffix(b"\n").unwrap_or(&line);
        let content = content.strip_suffix(b"\r").unwrap_or(content);
        let length = content.len();
        line.truncate(length);
        Some(line)
    }

    fn close(&mut self) {
        self.stream = None;
        self.pending.clear();
        self.state = State::Closed;
    }
}

fn is_peer_gone(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::NotConnected
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_application_name_is_required() {
        // The protocol makes it required, so rejecting it here gives a clear
        // error instead of a handshake the driver silently drops.
        assert!(Application::new("").is_err());
        assert!(Application::new("demo").is_ok());
    }
}
