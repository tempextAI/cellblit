//! Bounded subprocess execution with cooperative deadlines, cancellation, and
//! capped output reads (zero `unsafe`).

use super::backend::ClipboardCommandSpec;
use super::types::ClipboardCancelToken;
use std::io::{self, Read, Write};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(5);
const REAP_GRACE: Duration = Duration::from_millis(25);
const STDERR_CAP_BYTES: usize = 512;

/// Outcome of executing a bounded clipboard helper subprocess.
#[derive(Debug)]
pub enum ProcessOutcome {
    Exited {
        status: ExitStatus,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    NotFound,
    TimedOut,
    Cancelled,
    LimitExceeded,
    IoError(io::Error),
}

enum ReadThreadResult {
    Bytes(Vec<u8>),
    LimitExceeded,
    IoError(io::Error),
}

fn is_cancelled(cancel: Option<&ClipboardCancelToken>) -> bool {
    cancel.is_some_and(ClipboardCancelToken::is_cancelled)
}

fn stdout_drain_timeout(deadline: Instant, now: Instant) -> Duration {
    deadline.saturating_duration_since(now)
}

fn stderr_drain_timeout(deadline: Instant, now: Instant) -> Duration {
    deadline
        .saturating_duration_since(now)
        .min(Duration::from_millis(20))
}

fn terminate_child(child: &mut Child) {
    if let Err(err) = child.kill() {
        tracing::debug!("clipboard helper kill returned error: {err}");
    }
    let reap_deadline = Instant::now() + REAP_GRACE;
    while Instant::now() < reap_deadline {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

fn spawn_capped_reader<R: Read + Send + 'static>(
    mut reader: R,
    max_bytes: usize,
) -> mpsc::Receiver<ReadThreadResult> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => {
                    let send_result = tx.send(ReadThreadResult::Bytes(buf));
                    if send_result.is_err() {
                        tracing::debug!("clipboard reader receiver dropped before EOF");
                    }
                    return;
                }
                Ok(count) => {
                    let next_len = buf.len().saturating_add(count);
                    if next_len > max_bytes {
                        let send_result = tx.send(ReadThreadResult::LimitExceeded);
                        if send_result.is_err() {
                            tracing::debug!("clipboard reader receiver dropped on limit exceeded");
                        }
                        return;
                    }
                    buf.extend_from_slice(&chunk[..count]);
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(err) => {
                    let send_result = tx.send(ReadThreadResult::IoError(err));
                    if send_result.is_err() {
                        tracing::debug!("clipboard reader receiver dropped on io error");
                    }
                    return;
                }
            }
        }
    });
    rx
}

fn spawn_stderr_reader<R: Read + Send + 'static>(mut reader: R) -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let mut chunk = [0_u8; 256];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => {
                    let remaining = STDERR_CAP_BYTES.saturating_sub(buf.len());
                    if remaining > 0 {
                        let take = count.min(remaining);
                        buf.extend_from_slice(&chunk[..take]);
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let send_result = tx.send(buf);
        if send_result.is_err() {
            tracing::debug!("clipboard stderr receiver dropped");
        }
    });
    rx
}

/// Run an external clipboard command with strict deadline enforcement,
/// cooperative cancellation, and bounded stdout reads.
///
/// When `read_stdout` is `false` (write/clear operations), `stdout` and `stderr`
/// are bound to `Stdio::null()` so forked selection daemons such as `wl-copy`
/// or `xclip` do not inherit open pipes and hang the caller.
pub fn run_command(
    spec: &ClipboardCommandSpec,
    stdin_bytes: Option<&[u8]>,
    read_stdout: bool,
    max_stdout_bytes: usize,
    timeout: Duration,
    cancel: Option<&ClipboardCancelToken>,
) -> ProcessOutcome {
    if is_cancelled(cancel) {
        return ProcessOutcome::Cancelled;
    }

    let mut command = Command::new(&spec.program);
    command.args(&spec.args);
    for (key, value) in &spec.env {
        command.env(key, value);
    }
    command.stdin(if stdin_bytes.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    if read_stdout {
        command.stdout(Stdio::piped());
        command.stderr(Stdio::piped());
    } else {
        command.stdout(Stdio::null());
        command.stderr(Stdio::null());
    }

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return ProcessOutcome::NotFound,
        Err(err) => return ProcessOutcome::IoError(err),
    };

    if let Some(payload) = stdin_bytes {
        if let Some(mut stdin) = child.stdin.take() {
            let owned = payload.to_vec();
            std::thread::spawn(move || {
                if let Err(err) = stdin.write_all(&owned) {
                    if err.kind() != io::ErrorKind::BrokenPipe {
                        tracing::debug!("clipboard helper stdin write error: {err}");
                    }
                }
                if let Err(err) = stdin.flush() {
                    if err.kind() != io::ErrorKind::BrokenPipe {
                        tracing::debug!("clipboard helper stdin flush error: {err}");
                    }
                }
            });
        }
    }

    let stdout_rx = if read_stdout {
        child
            .stdout
            .take()
            .map(|stdout| spawn_capped_reader(stdout, max_stdout_bytes))
    } else {
        None
    };
    let stderr_rx = if read_stdout {
        child.stderr.take().map(spawn_stderr_reader)
    } else {
        None
    };

    let deadline = Instant::now() + timeout;
    let mut cached_stdout: Option<ReadThreadResult> = None;

    loop {
        if is_cancelled(cancel) {
            terminate_child(&mut child);
            return ProcessOutcome::Cancelled;
        }

        if let Some(rx) = &stdout_rx {
            if cached_stdout.is_none() {
                match rx.try_recv() {
                    Ok(ReadThreadResult::LimitExceeded) => {
                        terminate_child(&mut child);
                        return ProcessOutcome::LimitExceeded;
                    }
                    Ok(result) => cached_stdout = Some(result),
                    Err(mpsc::TryRecvError::Empty | mpsc::TryRecvError::Disconnected) => {}
                }
            }
        }

        match child.try_wait() {
            Ok(Some(status)) => {
                let drain_wait = stdout_drain_timeout(deadline, Instant::now());
                let stdout = match (cached_stdout.take(), stdout_rx) {
                    (Some(ReadThreadResult::Bytes(bytes)), _) => bytes,
                    (Some(ReadThreadResult::LimitExceeded), _) => {
                        return ProcessOutcome::LimitExceeded;
                    }
                    (Some(ReadThreadResult::IoError(err)), _) => {
                        return ProcessOutcome::IoError(err);
                    }
                    (None, Some(rx)) => match rx.recv_timeout(drain_wait) {
                        Ok(ReadThreadResult::Bytes(bytes)) => bytes,
                        Ok(ReadThreadResult::LimitExceeded) => {
                            return ProcessOutcome::LimitExceeded;
                        }
                        Ok(ReadThreadResult::IoError(err)) => {
                            return ProcessOutcome::IoError(err);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => return ProcessOutcome::TimedOut,
                        Err(mpsc::RecvTimeoutError::Disconnected) => Vec::new(),
                    },
                    (None, None) => Vec::new(),
                };
                let stderr_wait = stderr_drain_timeout(deadline, Instant::now());
                let stderr = stderr_rx
                    .and_then(|rx| rx.recv_timeout(stderr_wait).ok())
                    .unwrap_or_default();
                return ProcessOutcome::Exited {
                    status,
                    stdout,
                    stderr,
                };
            }
            Ok(None) => {}
            Err(err) => {
                terminate_child(&mut child);
                return ProcessOutcome::IoError(err);
            }
        }

        let now = Instant::now();
        if now >= deadline {
            terminate_child(&mut child);
            return ProcessOutcome::TimedOut;
        }

        let sleep_for = deadline.saturating_duration_since(now).min(POLL_INTERVAL);
        std::thread::sleep(sleep_for);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_exit_drain_never_exceeds_caller_deadline() {
        let now = Instant::now();
        let expired = now;
        assert_eq!(stdout_drain_timeout(expired, now), Duration::ZERO);
        assert_eq!(stderr_drain_timeout(expired, now), Duration::ZERO);

        let short_remaining = now + Duration::from_millis(7);
        assert_eq!(
            stdout_drain_timeout(short_remaining, now),
            Duration::from_millis(7)
        );
        assert_eq!(
            stderr_drain_timeout(short_remaining, now),
            Duration::from_millis(7)
        );

        let ample_remaining = now + Duration::from_millis(200);
        assert_eq!(
            stdout_drain_timeout(ample_remaining, now),
            Duration::from_millis(200)
        );
        assert_eq!(
            stderr_drain_timeout(ample_remaining, now),
            Duration::from_millis(20)
        );
    }
}
