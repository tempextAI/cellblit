use super::{
    CancellationToken, DOMAIN, Instant, InvocationId, Path, PathBuf, ReloadCandidate, RepoPath,
    ReviewArtifactV1, ReviewComparisonV1, ReviewRevisionV1, ReviewSourceError,
    ReviewSourceLimitsV1, TypedFilePatch, TypedHunk, fs, io, sha256,
};

pub fn ensure_request_active(
    limits: ReviewSourceLimitsV1,
    started: Instant,
    cancellation: &CancellationToken,
) -> Result<(), ReviewSourceError> {
    if cancellation.cancelled() {
        return Err(ReviewSourceError::Cancelled);
    }
    if started.elapsed() >= limits.deadline {
        return Err(ReviewSourceError::Timeout);
    }
    Ok(())
}

pub fn remaining_limits(
    mut limits: ReviewSourceLimitsV1,
    started: Instant,
) -> Result<ReviewSourceLimitsV1, ReviewSourceError> {
    limits.deadline = limits
        .deadline
        .checked_sub(started.elapsed())
        .ok_or(ReviewSourceError::Timeout)?;
    if limits.deadline.is_zero() {
        return Err(ReviewSourceError::Timeout);
    }
    Ok(limits)
}

/// Validates a reload candidate against the current artifact (or the initial
/// empty state) and returns the artifact for the caller to swap in. Every
/// rejection leaves the caller's current artifact untouched.
pub fn accept_reload(
    current: Option<&ReviewArtifactV1>,
    expected_invocation: InvocationId,
    candidate: &ReloadCandidate,
    limits: ReviewSourceLimitsV1,
) -> Result<ReviewArtifactV1, ReviewSourceError> {
    if candidate.invocation_id() != expected_invocation {
        return Err(ReviewSourceError::StaleInvocation);
    }
    let expected_now = current.map_or(0, ReviewArtifactV1::source_revision);
    if candidate.expected_source_revision() != expected_now {
        return Err(ReviewSourceError::StaleRevision);
    }
    let next = expected_now
        .checked_add(1)
        .ok_or(ReviewSourceError::InvalidMetadata("source revision"))?;
    if candidate.artifact().source_revision() != next {
        return Err(ReviewSourceError::StaleRevision);
    }
    let validated = make_artifact(
        candidate.artifact().comparison().clone(),
        candidate.artifact().files().to_vec(),
        candidate.artifact().source_revision(),
        limits,
    )?;
    if validated.artifact_sha256() != candidate.artifact().artifact_sha256() {
        return Err(ReviewSourceError::DigestMismatch);
    }
    Ok(validated)
}

pub fn make_artifact(
    comparison: ReviewComparisonV1,
    mut files: Vec<TypedFilePatch>,
    source_revision: u64,
    limits: ReviewSourceLimitsV1,
) -> Result<ReviewArtifactV1, ReviewSourceError> {
    limits.validate()?;
    let base_ok = matches!(&comparison.base, ReviewRevisionV1::GitObject(value)
        if validate_object_id(value, 40).is_ok() || validate_object_id(value, 64).is_ok());
    if source_revision == 0
        || !base_ok
        || !matches!(comparison.target, ReviewRevisionV1::WorkingTree)
    {
        return Err(ReviewSourceError::InvalidMetadata("comparison"));
    }
    files.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    if files
        .windows(2)
        .any(|pair| pair[0].sort_key() == pair[1].sort_key())
    {
        return Err(ReviewSourceError::InvalidMetadata("duplicate file"));
    }
    if files.len() > limits.max_files {
        return Err(ReviewSourceError::BoundExceeded("files"));
    }
    let mut lines = 0_usize;
    let mut hunks = 0_usize;
    for file in &files {
        file.validate()?;
        hunks = hunks
            .checked_add(file.hunks.len())
            .ok_or(ReviewSourceError::BoundExceeded("hunks"))?;
        for hunk in &file.hunks {
            lines = lines
                .checked_add(hunk.rows.len())
                .ok_or(ReviewSourceError::BoundExceeded("lines"))?;
        }
    }
    if hunks > limits.max_hunks {
        return Err(ReviewSourceError::BoundExceeded("hunks"));
    }
    if lines > limits.max_lines {
        return Err(ReviewSourceError::BoundExceeded("lines"));
    }
    let bytes = canonical_bytes(&comparison, &files, limits.max_bytes)?;
    Ok(ReviewArtifactV1 {
        artifact_sha256: sha256(&bytes),
        comparison,
        files,
        source_revision,
    })
}

/// Lowercase full object identity length for a Git object format name.
pub fn object_hex_len(format: &str) -> Result<usize, ReviewSourceError> {
    match format {
        "sha1" => Ok(40),
        "sha256" => Ok(64),
        other => Err(ReviewSourceError::UnsupportedObjectFormat(other.to_owned())),
    }
}

/// Accepts only lowercase hexadecimal identities of the exact expected length.
pub fn validate_object_id(value: &str, expected_len: usize) -> Result<(), ReviewSourceError> {
    let valid = value.len() == expected_len
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'));
    if valid {
        Ok(())
    } else {
        Err(ReviewSourceError::InvalidMetadata("object identity"))
    }
}

pub fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(HEX[usize::from(byte >> 4)]));
        output.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    output
}

pub fn git_text_line<'a>(
    bytes: &'a [u8],
    invalid: &'static str,
) -> Result<&'a str, ReviewSourceError> {
    let line = bytes
        .strip_suffix(b"\n")
        .ok_or(ReviewSourceError::InvalidMetadata(invalid))?;
    if line.contains(&b'\n') || line.contains(&b'\r') {
        return Err(ReviewSourceError::InvalidMetadata(invalid));
    }
    std::str::from_utf8(line).map_err(|_| ReviewSourceError::InvalidMetadata(invalid))
}

#[cfg(unix)]
pub fn git_output_path(bytes: &[u8]) -> Result<PathBuf, ReviewSourceError> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let path = bytes
        .strip_suffix(b"\n")
        .ok_or(ReviewSourceError::InvalidMetadata("toplevel terminator"))?;
    Ok(PathBuf::from(OsString::from_vec(path.to_vec())))
}

#[cfg(not(unix))]
pub fn git_output_path(bytes: &[u8]) -> Result<PathBuf, ReviewSourceError> {
    let path = git_text_line(bytes, "toplevel utf-8")?;
    Ok(PathBuf::from(path))
}

pub fn canonical_bytes(
    comparison: &ReviewComparisonV1,
    files: &[TypedFilePatch],
    max_bytes: usize,
) -> Result<Vec<u8>, ReviewSourceError> {
    let mut sorted = files.to_vec();
    sorted.sort_by(|left, right| left.sort_key().cmp(&right.sort_key()));
    let mut wire = Wire::new(max_bytes)?;
    wire.field(
        1,
        match &comparison.base {
            ReviewRevisionV1::GitObject(value) => value.as_bytes(),
            ReviewRevisionV1::WorkingTree => {
                return Err(ReviewSourceError::InvalidMetadata("base"));
            }
        },
    )?;
    wire.field(2, b"WorkingTree")?;
    wire.field(3, &count_bytes(sorted.len()).to_be_bytes())?;
    for file in &sorted {
        append_file_fields(&mut wire, file)?;
    }
    Ok(wire.finish())
}

pub fn append_file_fields(wire: &mut Wire, file: &TypedFilePatch) -> Result<(), ReviewSourceError> {
    wire.field(10, &[file.status.byte()])?;
    match &file.old_path {
        Some(path) => wire.field(12, path.bytes())?,
        None => wire.field(11, b"")?,
    }
    match &file.new_path {
        Some(path) => wire.field(14, path.bytes())?,
        None => wire.field(13, b"")?,
    }
    wire.field(15, &[u8::from(file.binary)])?;
    wire.field(16, &count_bytes(file.hunks.len()).to_be_bytes())?;
    for hunk in &file.hunks {
        append_hunk_fields(wire, hunk)?;
    }
    Ok(())
}

pub fn append_hunk_fields(wire: &mut Wire, hunk: &TypedHunk) -> Result<(), ReviewSourceError> {
    wire.field(20, &hunk.old_start.to_be_bytes())?;
    wire.field(21, &hunk.old_count.to_be_bytes())?;
    wire.field(22, &hunk.new_start.to_be_bytes())?;
    wire.field(23, &hunk.new_count.to_be_bytes())?;
    wire.field(24, &count_bytes(hunk.rows.len()).to_be_bytes())?;
    for row in &hunk.rows {
        wire.field(30, &[row.byte()])?;
        wire.field(31, row.text().as_bytes())?;
    }
    Ok(())
}

pub struct Wire {
    bytes: Vec<u8>,
    max_bytes: usize,
}
impl Wire {
    pub fn new(max_bytes: usize) -> Result<Self, ReviewSourceError> {
        if DOMAIN.len() > max_bytes {
            return Err(ReviewSourceError::BoundExceeded("bytes"));
        }
        Ok(Self {
            bytes: DOMAIN.to_vec(),
            max_bytes,
        })
    }
    fn field(&mut self, tag: u8, value: &[u8]) -> Result<(), ReviewSourceError> {
        let next = self
            .bytes
            .len()
            .checked_add(9)
            .and_then(|header_end| header_end.checked_add(value.len()))
            .ok_or(ReviewSourceError::BoundExceeded("bytes"))?;
        if next > self.max_bytes {
            return Err(ReviewSourceError::BoundExceeded("bytes"));
        }
        self.bytes.push(tag);
        self.bytes
            .extend_from_slice(&count_bytes(value.len()).to_be_bytes());
        self.bytes.extend_from_slice(value);
        Ok(())
    }
    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

pub const fn count_bytes(value: usize) -> u64 {
    value as u64
}

pub fn has_symlink_component(path: &Path) -> Result<bool, ReviewSourceError> {
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => return Ok(true),
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(false)
}

/// Rejects symlink components anywhere under the root and any canonical
/// resolution that leaves the joined path.
pub fn confine_repo_path(root: &Path, relative: &RepoPath) -> Result<(), ReviewSourceError> {
    let joined = root.join(relative.as_str());
    let relative_part = joined
        .strip_prefix(root)
        .map_err(|_| ReviewSourceError::Escape(joined.clone()))?;
    let mut current = root.to_path_buf();
    for component in relative_part.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(ReviewSourceError::SymlinkRejected(current));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    match joined.canonicalize() {
        Ok(resolved) if canonical_matches_joined(root, &resolved, &joined) => Ok(()),
        Ok(_) => Err(ReviewSourceError::Escape(joined)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn canonical_matches_joined(root: &Path, resolved: &Path, joined: &Path) -> bool {
    if resolved == joined {
        return true;
    }
    #[cfg(target_os = "macos")]
    {
        use unicode_normalization::UnicodeNormalization;
        // Journaled HFS+ returns NFD paths from `canonicalize()` while callers pass NFC.
        // Every component under `root` has already been verified non-symlink above; verify
        // containment under `root` and exact NFC-normalized path equality.
        if resolved.starts_with(root)
            && let (Some(resolved_str), Some(joined_str)) = (resolved.to_str(), joined.to_str())
        {
            return resolved_str.nfc().eq(joined_str.nfc());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = root;
    false
}
