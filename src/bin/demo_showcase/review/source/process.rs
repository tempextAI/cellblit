#[cfg(unix)]
use super::fs;
use super::{
    Arc, AtomicBool, AtomicUsize, CHILD_ENV_ALLOWLIST, CancellationToken, Child, Command,
    ConfinedRoot, Duration, ExitStatus, GIT_ENV_OVERRIDES, GIT_GLOBAL_ARGS, Instant, JoinHandle,
    Ordering, Path, PathBuf, READER_CHUNK, Read, Receiver, ReviewSourceError, ReviewSourceLimitsV1,
    Stdio, SyncSender, io, mpsc, thread,
};

/// The single sanitized Git command builder. Every Git invocation in the
/// adapter goes through this function.
pub fn sanitized_git_command(
    git_program: &Path,
    confined_root: &ConfinedRoot,
    root: &Path,
    arguments: &[&str],
) -> Result<Command, ReviewSourceError> {
    let validated_program = validate_git_program(git_program)?;
    let mut command = Command::new(validated_program);
    command
        .args(GIT_GLOBAL_ARGS)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    sanitize_git_env(&mut command);
    bind_child_root(&mut command, confined_root, root);
    isolate_child_process(&mut command);
    Ok(command)
}

#[cfg(unix)]
pub fn bind_child_root(command: &mut Command, confined_root: &ConfinedRoot, _root: &Path) {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let descriptor = confined_root.0.as_raw_fd();
    // SAFETY: the descriptor is owned by the adapter and remains live through
    // `spawn`; `pre_exec` runs after fork and before exec, where `fchdir` is an
    // async-signal-safe operation. The closure performs no allocation.
    unsafe {
        command.pre_exec(move || {
            if libc::fchdir(descriptor) == -1 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn bind_child_root(command: &mut Command, _confined_root: &ConfinedRoot, root: &Path) {
    command.current_dir(root);
}

#[cfg(unix)]
pub fn validate_git_program(program: &Path) -> Result<PathBuf, ReviewSourceError> {
    use std::os::unix::fs::MetadataExt;

    if !program.is_absolute() {
        return Err(ReviewSourceError::InvalidMetadata("git executable path"));
    }
    let resolved = program.canonicalize()?;
    let metadata = fs::metadata(&resolved)?;
    let mode = metadata.mode();
    // SAFETY: `geteuid` reads process credentials and has no pointer or
    // lifetime preconditions.
    let effective_uid = unsafe { libc::geteuid() };
    let owner_uid = metadata.uid();
    if !metadata.is_file()
        || mode & 0o111 == 0
        || mode & 0o022 != 0
        || (owner_uid != 0 && owner_uid != effective_uid)
    {
        return Err(ReviewSourceError::InvalidMetadata("git executable"));
    }
    Ok(resolved)
}

#[cfg(not(unix))]
pub const fn validate_git_program(_program: &Path) -> Result<PathBuf, ReviewSourceError> {
    Err(ReviewSourceError::UnsupportedPlatform(
        "confined process-tree source loading",
    ))
}

/// Resolves Git without consulting inherited `PATH`. The host may pass an
/// absolute path explicitly; otherwise only fixed trusted locations apply.
pub fn resolve_git_program(
    host_program: Option<&Path>,
    candidates: &[&str],
) -> Result<PathBuf, ReviewSourceError> {
    if let Some(program) = host_program {
        return validate_git_program(program);
    }
    for candidate in candidates {
        if let Ok(program) = validate_git_program(Path::new(candidate)) {
            return Ok(program);
        }
    }
    Err(ReviewSourceError::InvalidMetadata("git executable"))
}

pub fn sanitize_git_env(command: &mut Command) {
    let inherited: Vec<_> = CHILD_ENV_ALLOWLIST
        .iter()
        .filter_map(|key| std::env::var_os(key).map(|value| (*key, value)))
        .collect();
    command.env_clear();
    for (key, value) in inherited {
        command.env(key, value);
    }
    for (key, value) in GIT_ENV_OVERRIDES {
        command.env(key, value);
    }
}

#[cfg(unix)]
pub fn isolate_child_process(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Standard `CommandExt`: the child leads its own process group so a later
    // group signal cannot reach this process group.
    command.process_group(0);
}
#[cfg(not(unix))]
pub const fn isolate_child_process(_command: &mut Command) {}

#[derive(Clone, Copy)]
pub enum Stream {
    Stdout,
    Stderr,
}
pub enum ReaderEvent {
    Chunk(Stream, Vec<u8>),
    End,
    Overflow,
    Error(ReviewSourceError),
}

pub enum Collected {
    Complete { stdout: Vec<u8>, stderr: Vec<u8> },
    Fail(ReviewSourceError),
}

/// Runs a child with bounded concurrent stream readers, one shared atomic
/// combined-byte budget, a deadline, and cancellation. Timeout, overflow, and
/// in-flight cancellation all kill the child's process group and reap the
/// direct child before the readers are joined.
pub fn run_bounded(
    child: &mut Child,
    limits: ReviewSourceLimitsV1,
    cancellation: &CancellationToken,
) -> Result<Vec<u8>, ReviewSourceError> {
    let started = Instant::now();
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| ReviewSourceError::Process("stdout unavailable".to_owned()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| ReviewSourceError::Process("stderr unavailable".to_owned()))?;
    let (sender, receiver) = mpsc::sync_channel(16);
    let budget = Arc::new(AtomicUsize::new(limits.max_process_output));
    let stopped = Arc::new(AtomicBool::new(false));
    let readers = [
        spawn_reader(
            Stream::Stdout,
            stdout,
            sender.clone(),
            budget.clone(),
            stopped.clone(),
        ),
        spawn_reader(Stream::Stderr, stderr, sender, budget, stopped.clone()),
    ];
    match collect_events(&receiver, limits, cancellation, started) {
        Collected::Fail(error) => Err(stop_and_fail(child, readers, &receiver, &stopped, error)),
        Collected::Complete { stdout, stderr } => {
            match wait_for_exit(child, limits, cancellation, started) {
                Err(error) => Err(stop_and_fail(child, readers, &receiver, &stopped, error)),
                Ok(status) => {
                    join_readers(readers)?;
                    if status.success() {
                        Ok(stdout)
                    } else {
                        Err(process_failure(&stderr))
                    }
                }
            }
        }
    }
}

pub fn process_failure(stderr: &[u8]) -> ReviewSourceError {
    ReviewSourceError::Process(String::from_utf8_lossy(stderr).trim().to_owned())
}

pub fn collect_events(
    receiver: &Receiver<ReaderEvent>,
    limits: ReviewSourceLimitsV1,
    cancellation: &CancellationToken,
    started: Instant,
) -> Collected {
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut ended = 0_u8;
    loop {
        if cancellation.cancelled() {
            return Collected::Fail(ReviewSourceError::Cancelled);
        }
        if started.elapsed() >= limits.deadline {
            return Collected::Fail(ReviewSourceError::Timeout);
        }
        match receiver.recv_timeout(Duration::from_millis(2)) {
            Ok(ReaderEvent::Chunk(stream, chunk)) => match stream {
                Stream::Stdout => stdout.extend_from_slice(&chunk),
                Stream::Stderr => stderr.extend_from_slice(&chunk),
            },
            Ok(ReaderEvent::End) => {
                ended += 1;
                if ended == 2 {
                    return Collected::Complete { stdout, stderr };
                }
            }
            Ok(ReaderEvent::Overflow) => {
                return Collected::Fail(ReviewSourceError::BoundExceeded("process output"));
            }
            Ok(ReaderEvent::Error(error)) => return Collected::Fail(error),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Collected::Fail(ReviewSourceError::Process(
                    "reader channel closed".to_owned(),
                ));
            }
        }
    }
}

pub fn wait_for_exit(
    child: &mut Child,
    limits: ReviewSourceLimitsV1,
    cancellation: &CancellationToken,
    started: Instant,
) -> Result<ExitStatus, ReviewSourceError> {
    loop {
        if cancellation.cancelled() {
            return Err(ReviewSourceError::Cancelled);
        }
        if started.elapsed() >= limits.deadline {
            return Err(ReviewSourceError::Timeout);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(status);
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Stop logic for a failed run: flag the readers, kill the process group, reap
/// the direct child, drain the bounded channel until the readers terminate,
/// then join them. The original typed error is reported unless process
/// teardown itself fails.
pub fn stop_and_fail(
    child: &mut Child,
    readers: [JoinHandle<()>; 2],
    receiver: &Receiver<ReaderEvent>,
    stopped: &AtomicBool,
    error: ReviewSourceError,
) -> ReviewSourceError {
    stopped.store(true, Ordering::Release);
    let terminated = terminate_child(child);
    let drained = drain_events(receiver);
    let joined = if drained.is_ok() {
        join_readers(readers)
    } else {
        drop(readers);
        Ok(())
    };
    match (terminated, drained, joined) {
        (Err(infrastructure), _, _) | (_, Err(infrastructure), _) | (_, _, Err(infrastructure)) => {
            infrastructure
        }
        (Ok(()), Ok(()), Ok(())) => error,
    }
}

pub fn drain_events(receiver: &Receiver<ReaderEvent>) -> Result<(), ReviewSourceError> {
    let started = Instant::now();
    let mut ended = 0_u8;
    while ended < 2 && started.elapsed() < Duration::from_millis(250) {
        match receiver.recv_timeout(Duration::from_millis(5)) {
            Ok(ReaderEvent::End) => ended += 1,
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // `collect_events` may already have consumed either reader's End
            // before a failure. Disconnection proves both senders terminated;
            // `join_readers` below still reports a panicked reader.
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
        }
    }
    if ended == 2 {
        Ok(())
    } else {
        Err(ReviewSourceError::Process(
            "reader teardown deadline".to_owned(),
        ))
    }
}

#[cfg(unix)]
pub fn terminate_child(child: &mut Child) -> Result<(), ReviewSourceError> {
    if child.try_wait()?.is_some() {
        return Ok(());
    }
    match kill_process_group(child) {
        Ok(()) => {
            child.wait()?;
            Ok(())
        }
        Err(signal_error) if signal_error.raw_os_error() == Some(libc::EPERM) => {
            // macOS reports EPERM when every process in the group is already
            // an unreaped zombie; kill (ignoring InvalidInput if already
            // exited) and reap the direct child to confirm termination.
            if let Err(kill_error) = child.kill()
                && kill_error.kind() != io::ErrorKind::InvalidInput
            {
                return Err(kill_error.into());
            }
            child.wait()?;
            Ok(())
        }
        Err(signal_error) => {
            if let Err(kill_error) = child.kill()
                && kill_error.kind() != io::ErrorKind::InvalidInput
            {
                return Err(kill_error.into());
            }
            child.wait()?;
            Err(signal_error.into())
        }
    }
}
#[cfg(not(unix))]
pub fn terminate_child(child: &mut Child) -> Result<(), ReviewSourceError> {
    if let Err(error) = child.kill()
        && error.kind() != io::ErrorKind::InvalidInput
    {
        return Err(error.into());
    }
    child.wait()?;
    Ok(())
}

#[cfg(unix)]
pub fn kill_process_group(child: &Child) -> Result<(), io::Error> {
    let group = child.id() as libc::pid_t;
    // SAFETY: `killpg` only delivers a signal; it has no memory preconditions.
    // `group` is the positive pid of the caller's un-reaped `process_group(0)`
    // child, so it never selects this process's own group or a reused id.
    if unsafe { libc::killpg(group, libc::SIGKILL) } == -1 {
        // macOS reports EPERM (not ESRCH) when every group member is already
        // an unreaped zombie, so callers treat a signal failure as benign
        // exactly when the direct child is still reaped successfully afterwards.
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(libc::ESRCH) {
            return Err(error);
        }
    }
    Ok(())
}

pub fn spawn_reader(
    stream: Stream,
    reader: impl Read + Send + 'static,
    sender: SyncSender<ReaderEvent>,
    budget: Arc<AtomicUsize>,
    stopped: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = reader;
        let mut buffer = [0_u8; READER_CHUNK];
        loop {
            if stopped.load(Ordering::Acquire) {
                if sender.send(ReaderEvent::End).is_err() {
                    // The review screen stopped reading this stream.
                }
                break;
            }
            match reader.read(&mut buffer) {
                Ok(0) => {
                    if sender.send(ReaderEvent::End).is_err() {
                        // The review screen stopped reading this stream.
                    }
                    break;
                }
                Ok(count) => {
                    if !charge_budget(&budget, count) {
                        stopped.store(true, Ordering::Release);
                        if sender.send(ReaderEvent::Overflow).is_err() {
                            // The review screen stopped reading this stream.
                            break;
                        }
                        if sender.send(ReaderEvent::End).is_err() {
                            // The review screen stopped reading this stream.
                        }
                        break;
                    }
                    // Charge actual bytes before allocating the outgoing chunk.
                    let chunk = buffer[..count].to_vec();
                    if sender.send(ReaderEvent::Chunk(stream, chunk)).is_err() {
                        break;
                    }
                }
                Err(error) => {
                    stopped.store(true, Ordering::Release);
                    if sender.send(ReaderEvent::Error(error.into())).is_err() {
                        // The review screen stopped reading this stream.
                        break;
                    }
                    if sender.send(ReaderEvent::End).is_err() {
                        // The review screen stopped reading this stream.
                    }
                    break;
                }
            }
        }
    })
}

pub fn charge_budget(budget: &AtomicUsize, actual: usize) -> bool {
    loop {
        let current = budget.load(Ordering::Acquire);
        let Some(remaining) = current.checked_sub(actual) else {
            return false;
        };
        if budget
            .compare_exchange_weak(current, remaining, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return true;
        }
    }
}

pub fn join_readers(readers: [JoinHandle<()>; 2]) -> Result<(), ReviewSourceError> {
    for reader in readers {
        reader
            .join()
            .map_err(|_| ReviewSourceError::Process("reader panic".to_owned()))?;
    }
    Ok(())
}
