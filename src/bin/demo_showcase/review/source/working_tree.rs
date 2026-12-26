use super::{
    CancellationToken, ConfinedRoot, Duration, Instant, PatchStatus, Path, READER_CHUNK, Read,
    RepoPath, ReviewSourceError, ReviewSourceLimitsV1, TypedFilePatch, TypedHunk, TypedRow,
    confine_repo_path, ensure_request_active, io, thread,
};

/// Parses NUL-delimited `git ls-files --others --exclude-standard -z` output,
/// confines each path to the root, and appends synthesized Added patches.
pub fn append_untracked(
    bytes: &[u8],
    root: &Path,
    confined_root: &ConfinedRoot,
    limits: ReviewSourceLimitsV1,
    started: Instant,
    cancellation: &CancellationToken,
    files: &mut Vec<TypedFilePatch>,
) -> Result<(), ReviewSourceError> {
    ensure_request_active(limits, started, cancellation)?;
    if bytes.is_empty() {
        return Ok(());
    }
    if !bytes.ends_with(b"\0") {
        return Err(ReviewSourceError::Parse(
            "untracked list terminator".to_owned(),
        ));
    }
    let mut source_bytes = 0_usize;
    let mut hunk_count = files.iter().map(|file| file.hunks.len()).sum::<usize>();
    let mut line_count = files
        .iter()
        .flat_map(|file| &file.hunks)
        .map(|hunk| hunk.rows.len())
        .sum::<usize>();
    for (file_count, raw) in (files.len()..).zip(bytes[..bytes.len() - 1].split(|byte| *byte == 0))
    {
        ensure_request_active(limits, started, cancellation)?;
        if file_count >= limits.max_files {
            return Err(ReviewSourceError::BoundExceeded("files"));
        }
        let text = std::str::from_utf8(raw)
            .map_err(|_| ReviewSourceError::InvalidMetadata("untracked path utf-8"))?;
        let path = RepoPath::parse(text)?;
        confine_repo_path(root, &path)?;
        let remaining = limits
            .max_bytes
            .checked_sub(source_bytes)
            .ok_or(ReviewSourceError::BoundExceeded("bytes"))?;
        let remaining_hunks = limits
            .max_hunks
            .checked_sub(hunk_count)
            .ok_or(ReviewSourceError::BoundExceeded("hunks"))?;
        let remaining_lines = limits
            .max_lines
            .checked_sub(line_count)
            .ok_or(ReviewSourceError::BoundExceeded("lines"))?;
        let mut remaining_limits = limits;
        remaining_limits.max_bytes = remaining;
        remaining_limits.max_hunks = remaining_hunks;
        remaining_limits.max_lines = remaining_lines;
        let (patch, consumed) =
            synthesize_untracked(path, confined_root, remaining_limits, started, cancellation)?;
        ensure_request_active(limits, started, cancellation)?;
        source_bytes = source_bytes
            .checked_add(consumed)
            .ok_or(ReviewSourceError::BoundExceeded("bytes"))?;
        hunk_count += patch.hunks.len();
        line_count += patch
            .hunks
            .iter()
            .map(|hunk| hunk.rows.len())
            .sum::<usize>();
        files.push(patch);
    }
    ensure_request_active(limits, started, cancellation)
}

pub fn synthesize_untracked(
    path: RepoPath,
    confined_root: &ConfinedRoot,
    limits: ReviewSourceLimitsV1,
    started: Instant,
    cancellation: &CancellationToken,
) -> Result<(TypedFilePatch, usize), ReviewSourceError> {
    if cancellation.cancelled() {
        return Err(ReviewSourceError::Cancelled);
    }
    if started.elapsed() >= limits.deadline {
        return Err(ReviewSourceError::Timeout);
    }
    let read_limit = limits
        .max_bytes
        .checked_add(1)
        .ok_or(ReviewSourceError::BoundExceeded("bytes"))?;
    let mut bytes = Vec::with_capacity(limits.max_bytes.min(READER_CHUNK));
    let mut file = confined_root.open_regular(&path)?;
    let mut buffer = [0_u8; READER_CHUNK];
    while bytes.len() < read_limit {
        if cancellation.cancelled() {
            return Err(ReviewSourceError::Cancelled);
        }
        if started.elapsed() >= limits.deadline {
            return Err(ReviewSourceError::Timeout);
        }
        let wanted = (read_limit - bytes.len()).min(buffer.len());
        match file.read(&mut buffer[..wanted]) {
            Ok(0) => break,
            Ok(count) => bytes.extend_from_slice(&buffer[..count]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(2));
            }
            Err(error) => return Err(error.into()),
        }
        if bytes.len() > limits.max_bytes {
            return Err(ReviewSourceError::BoundExceeded("bytes"));
        }
    }
    let consumed = bytes.len();
    if cancellation.cancelled() {
        return Err(ReviewSourceError::Cancelled);
    }
    if started.elapsed() >= limits.deadline {
        return Err(ReviewSourceError::Timeout);
    }
    if bytes.contains(&0) || std::str::from_utf8(&bytes).is_err() {
        return Ok((
            TypedFilePatch {
                status: PatchStatus::Added,
                old_path: None,
                new_path: Some(path),
                binary: true,
                hunks: Vec::new(),
            },
            consumed,
        ));
    }
    let (body, trailing_newline) = bytes
        .strip_suffix(b"\n")
        .map_or_else(|| (&bytes[..], false), |body| (body, true));
    let addition_count = if body.is_empty() && !trailing_newline {
        0
    } else {
        body.split(|byte| *byte == b'\n').count()
    };
    let marker_count = usize::from(!trailing_newline && !bytes.is_empty());
    let row_count = addition_count
        .checked_add(marker_count)
        .ok_or(ReviewSourceError::BoundExceeded("lines"))?;
    if row_count > limits.max_lines {
        return Err(ReviewSourceError::BoundExceeded("lines"));
    }
    if row_count > 0 && limits.max_hunks == 0 {
        return Err(ReviewSourceError::BoundExceeded("hunks"));
    }
    if cancellation.cancelled() {
        return Err(ReviewSourceError::Cancelled);
    }
    if started.elapsed() >= limits.deadline {
        return Err(ReviewSourceError::Timeout);
    }
    let mut rows: Vec<TypedRow> = if body.is_empty() && !trailing_newline {
        Vec::new()
    } else {
        // `body` is valid UTF-8 because the whole file validated above.
        let text = std::str::from_utf8(body)
            .map_err(|_| ReviewSourceError::InvalidMetadata("untracked utf-8"))?;
        text.split('\n')
            .map(|line| TypedRow::Addition(line.to_owned()))
            .collect()
    };
    if !trailing_newline && !bytes.is_empty() {
        rows.push(TypedRow::NewNoNewline);
    }
    let added = rows
        .iter()
        .filter(|row| matches!(row, TypedRow::Addition(_)))
        .count();
    let added = u64::try_from(added).map_err(|_| ReviewSourceError::BoundExceeded("lines"))?;
    let hunks = if rows.is_empty() {
        Vec::new()
    } else {
        vec![TypedHunk {
            old_start: 0,
            old_count: 0,
            new_start: 1,
            new_count: added,
            rows,
        }]
    };
    let patch = TypedFilePatch {
        status: PatchStatus::Added,
        old_path: None,
        new_path: Some(path),
        binary: false,
        hunks,
    };
    if cancellation.cancelled() {
        return Err(ReviewSourceError::Cancelled);
    }
    if started.elapsed() >= limits.deadline {
        return Err(ReviewSourceError::Timeout);
    }
    Ok((patch, consumed))
}
