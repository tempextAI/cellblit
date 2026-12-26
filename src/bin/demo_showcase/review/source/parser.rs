use super::{
    CancellationToken, Instant, PatchStatus, Path, RepoPath, ReviewSourceError,
    ReviewSourceLimitsV1, TypedFilePatch, TypedHunk, TypedRow, confine_repo_path,
    ensure_request_active,
};

/// Side of the last body row seen in a hunk; drives no-newline markers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RowSide {
    Old,
    New,
    Both,
}

pub struct PendingFile {
    pub old: Option<String>,
    pub new: Option<String>,
    pub hint: PatchStatus,
    pub binary: bool,
    pub hunks: Vec<TypedHunk>,
}

pub struct PatchParser<'a> {
    pub root: &'a Path,
    pub limits: ReviewSourceLimitsV1,
    pub files: Vec<TypedFilePatch>,
    pub pending: Option<PendingFile>,
    pub hunk: Option<TypedHunk>,
    pub last_side: Option<RowSide>,
    pub hunk_count: usize,
    pub line_count: usize,
}

pub fn parse_patch(
    bytes: &[u8],
    root: &Path,
    limits: ReviewSourceLimitsV1,
) -> Result<Vec<TypedFilePatch>, ReviewSourceError> {
    parse_patch_guarded(bytes, root, limits, None)
}

pub fn parse_patch_for_request(
    bytes: &[u8],
    root: &Path,
    limits: ReviewSourceLimitsV1,
    started: Instant,
    cancellation: &CancellationToken,
) -> Result<Vec<TypedFilePatch>, ReviewSourceError> {
    parse_patch_guarded(bytes, root, limits, Some((started, cancellation)))
}

pub fn parse_patch_guarded(
    bytes: &[u8],
    root: &Path,
    limits: ReviewSourceLimitsV1,
    guard: Option<(Instant, &CancellationToken)>,
) -> Result<Vec<TypedFilePatch>, ReviewSourceError> {
    if bytes.len() > limits.max_process_output {
        return Err(ReviewSourceError::BoundExceeded("process output"));
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ReviewSourceError::InvalidMetadata("git diff utf-8"))?;
    let mut parser = PatchParser {
        root,
        limits,
        files: Vec::new(),
        pending: None,
        hunk: None,
        last_side: None,
        hunk_count: 0,
        line_count: 0,
    };
    // Split only on Git's LF framing. `str::lines` would silently discard a
    // repository-controlled CR byte at the end of a source row.
    for line in text.split_terminator('\n') {
        if let Some((started, cancellation)) = guard {
            ensure_request_active(limits, started, cancellation)?;
        }
        parser.line(line)?;
    }
    let files = parser.finish()?;
    if let Some((started, cancellation)) = guard {
        ensure_request_active(limits, started, cancellation)?;
    }
    Ok(files)
}

impl PatchParser<'_> {
    pub fn line(&mut self, line: &str) -> Result<(), ReviewSourceError> {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            return self.start_file(rest);
        }
        if line.starts_with("@@ ") {
            return self.extended_header(line);
        }
        if self.hunk.is_some() {
            return self.body_row(line);
        }
        if self.pending.is_none() {
            if line.is_empty() {
                return Ok(());
            }
            return Err(ReviewSourceError::Parse(
                "diff line outside file".to_owned(),
            ));
        }
        self.extended_header(line)
    }

    pub fn start_file(&mut self, rest: &str) -> Result<(), ReviewSourceError> {
        self.close_file()?;
        if self.files.len() >= self.limits.max_files {
            return Err(ReviewSourceError::BoundExceeded("files"));
        }
        self.hunk = None;
        self.last_side = None;
        let (old, new) = split_diff_git_header(rest)?;
        self.pending = Some(PendingFile {
            old,
            new,
            hint: PatchStatus::Modified,
            binary: false,
            hunks: Vec::new(),
        });
        Ok(())
    }

    pub fn close_file(&mut self) -> Result<(), ReviewSourceError> {
        self.close_hunk()?;
        if let Some(pending) = self.pending.take() {
            if self.files.len() >= self.limits.max_files {
                return Err(ReviewSourceError::BoundExceeded("files"));
            }
            let patch = finalize_pending(pending)?;
            if let Some(path) = patch.old_path.as_ref() {
                confine_repo_path(self.root, path)?;
            }
            if let Some(path) = patch.new_path.as_ref() {
                confine_repo_path(self.root, path)?;
            }
            self.files.push(patch);
        }
        Ok(())
    }

    pub fn close_hunk(&mut self) -> Result<(), ReviewSourceError> {
        if let Some(hunk) = self.hunk.take() {
            if self.hunk_count >= self.limits.max_hunks {
                return Err(ReviewSourceError::BoundExceeded("hunks"));
            }
            let pending = self
                .pending
                .as_mut()
                .ok_or_else(|| ReviewSourceError::Parse("hunk without file".to_owned()))?;
            pending.hunks.push(hunk);
            self.hunk_count += 1;
        }
        Ok(())
    }

    pub fn extended_header(&mut self, line: &str) -> Result<(), ReviewSourceError> {
        if let Some(rest) = line.strip_prefix("@@ ") {
            self.close_hunk()?;
            if self.hunk_count >= self.limits.max_hunks {
                return Err(ReviewSourceError::BoundExceeded("hunks"));
            }
            self.hunk = Some(parse_hunk(rest)?);
            self.last_side = None;
            return Ok(());
        }
        let Some(file) = self.pending.as_mut() else {
            return Err(ReviewSourceError::Parse(
                "git header outside file".to_owned(),
            ));
        };
        if line.starts_with("old mode ")
            || line.starts_with("new mode ")
            || line.starts_with("index ")
            || line.starts_with("similarity index ")
            || line.starts_with("dissimilarity index ")
        {
            return Ok(());
        }
        if line.starts_with("new file mode ") {
            file.hint = PatchStatus::Added;
            return Ok(());
        }
        if line.starts_with("deleted file mode ") {
            file.hint = PatchStatus::Deleted;
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix("rename from ") {
            file.hint = PatchStatus::Renamed;
            file.old = Some(parse_bare_path(rest)?);
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix("rename to ") {
            file.hint = PatchStatus::Renamed;
            file.new = Some(parse_bare_path(rest)?);
            return Ok(());
        }
        if line.starts_with("copy from ") || line.starts_with("copy to ") {
            return Err(ReviewSourceError::Parse(
                "copy status unsupported".to_owned(),
            ));
        }
        if let Some(rest) = line.strip_prefix("--- ") {
            file.old = parse_side_path(rest)?;
            if file.old.is_none() {
                file.hint = PatchStatus::Added;
            }
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix("+++ ") {
            file.new = parse_side_path(rest)?;
            if file.new.is_none() {
                file.hint = PatchStatus::Deleted;
            }
            return Ok(());
        }
        if line == "GIT binary patch" {
            file.binary = true;
            return Ok(());
        }
        if let Some(rest) = line.strip_prefix("Binary files ") {
            let body = rest
                .strip_suffix(" differ")
                .ok_or_else(|| ReviewSourceError::Parse("binary trailer".to_owned()))?;
            let (old_token, new_token) = body
                .split_once(" and ")
                .ok_or_else(|| ReviewSourceError::Parse("binary file pair".to_owned()))?;
            file.binary = true;
            if let Some(path) = parse_side_path(old_token)? {
                file.old = Some(path);
            }
            if let Some(path) = parse_side_path(new_token)? {
                file.new = Some(path);
            }
            return Ok(());
        }
        Err(ReviewSourceError::Parse("unknown git header".to_owned()))
    }

    pub fn body_row(&mut self, line: &str) -> Result<(), ReviewSourceError> {
        if line == "\\ No newline at end of file" {
            return self.no_newline_marker();
        }
        let (side, text) = match line.as_bytes().first() {
            Some(b' ') => (RowSide::Both, &line[1..]),
            Some(b'+') => (RowSide::New, &line[1..]),
            Some(b'-') => (RowSide::Old, &line[1..]),
            _ => return Err(ReviewSourceError::Parse("unexpected diff body".to_owned())),
        };
        let row = match side {
            RowSide::Both => TypedRow::Context(text.to_owned()),
            RowSide::New => TypedRow::Addition(text.to_owned()),
            RowSide::Old => TypedRow::Deletion(text.to_owned()),
        };
        self.push_rows([row])?;
        self.last_side = Some(side);
        Ok(())
    }

    pub fn no_newline_marker(&mut self) -> Result<(), ReviewSourceError> {
        let Some(side) = self.last_side.take() else {
            return Err(ReviewSourceError::Parse(
                "newline marker without row".to_owned(),
            ));
        };
        match side {
            RowSide::Old => self.push_rows([TypedRow::OldNoNewline])?,
            RowSide::New => self.push_rows([TypedRow::NewNoNewline])?,
            RowSide::Both => {
                self.push_rows([TypedRow::OldNoNewline, TypedRow::NewNoNewline])?;
            }
        }
        Ok(())
    }

    pub fn push_rows<const N: usize>(
        &mut self,
        rows: [TypedRow; N],
    ) -> Result<(), ReviewSourceError> {
        let next = self
            .line_count
            .checked_add(N)
            .ok_or(ReviewSourceError::BoundExceeded("lines"))?;
        if next > self.limits.max_lines {
            return Err(ReviewSourceError::BoundExceeded("lines"));
        }
        let hunk = self
            .hunk
            .as_mut()
            .ok_or_else(|| ReviewSourceError::Parse("row without hunk".to_owned()))?;
        hunk.rows.extend(rows);
        self.line_count = next;
        Ok(())
    }

    pub fn finish(mut self) -> Result<Vec<TypedFilePatch>, ReviewSourceError> {
        self.close_file()?;
        Ok(self.files)
    }
}

pub fn finalize_pending(pending: PendingFile) -> Result<TypedFilePatch, ReviewSourceError> {
    let old = pending.old.as_deref().map(RepoPath::parse).transpose()?;
    let new = pending.new.as_deref().map(RepoPath::parse).transpose()?;
    let mut status = if old.is_none() {
        PatchStatus::Added
    } else if new.is_none() {
        PatchStatus::Deleted
    } else {
        pending.hint
    };
    if pending.binary && status == PatchStatus::Modified {
        status = PatchStatus::Binary;
    }
    let (old, new) = match status {
        PatchStatus::Added => (None, new),
        PatchStatus::Deleted => (old, None),
        _ => (old, new),
    };
    let resolved = (old.is_some(), new.is_some());
    let shape_ok = match status {
        PatchStatus::Added => resolved == (false, true),
        PatchStatus::Deleted => resolved == (true, false),
        PatchStatus::Modified | PatchStatus::Renamed | PatchStatus::Binary => {
            resolved == (true, true)
        }
    };
    if !shape_ok {
        return Err(ReviewSourceError::Parse("unresolved git path".to_owned()));
    }
    let patch = TypedFilePatch {
        status,
        old_path: old,
        new_path: new,
        binary: pending.binary,
        hunks: pending.hunks,
    };
    patch.validate()?;
    Ok(patch)
}

/// Splits the tail of a `diff --git a/... b/...` header. Quoted paths are
/// decoded; ambiguous unquoted splits defer to the extended headers instead of
/// guessing, and a file that never resolves its paths is a typed parse error,
/// never a silently omitted entry.
pub fn split_diff_git_header(
    rest: &str,
) -> Result<(Option<String>, Option<String>), ReviewSourceError> {
    if rest.starts_with('"') {
        let (old_raw, tail) = take_quoted(rest)?;
        // Git separates the two quoted header paths with a single space.
        let new_raw = tail
            .strip_prefix(' ')
            .ok_or_else(|| ReviewSourceError::Parse("diff header pair".to_owned()))?;
        let new = if new_raw.starts_with('"') {
            let (value, tail) = take_quoted(new_raw)?;
            if !tail.is_empty() {
                return Err(ReviewSourceError::Parse("diff header tail".to_owned()));
            }
            value
        } else {
            new_raw.to_owned()
        };
        return Ok((
            Some(strip_diff_side(&old_raw)?.to_owned()),
            Some(strip_diff_side(&new)?.to_owned()),
        ));
    }
    let mut best: Option<(String, String)> = None;
    let mut splits = 0_usize;
    let mut search = 0_usize;
    while let Some(found) = rest[search..].find(" b/") {
        splits += 1;
        let at = search + found;
        if let (Some(old), Some(new)) = (
            rest[..at].strip_prefix("a/"),
            rest[at + 3..].strip_prefix("b/"),
        ) {
            if old == new {
                return Ok((Some(old.to_owned()), Some(new.to_owned())));
            }
            if best.is_none() {
                best = Some((old.to_owned(), new.to_owned()));
            }
        }
        search = at + 1;
    }
    if splits == 1 {
        return Ok(match best {
            Some((old, new)) => (Some(old), Some(new)),
            None => (None, None),
        });
    }
    Ok((None, None))
}

/// Decodes one C-quoted Git path (including the surrounding quotes) and
/// returns the remainder after the closing quote.
pub fn take_quoted(input: &str) -> Result<(String, &str), ReviewSourceError> {
    let bytes = input.as_bytes();
    if bytes.first() != Some(&b'"') {
        return Err(ReviewSourceError::Parse("quoted path start".to_owned()));
    }
    let mut index = 1;
    while index < bytes.len() {
        match bytes[index] {
            b'\\' => index += 2,
            b'"' => {
                let (quoted, rest) = input.split_at(index + 1);
                return Ok((dequote_git_path(quoted)?, rest));
            }
            _ => index += 1,
        }
    }
    Err(ReviewSourceError::Parse("quoted path end".to_owned()))
}

pub fn octal_digit(byte: Option<&u8>) -> Result<u8, ReviewSourceError> {
    match byte {
        Some(digit @ b'0'..=b'7') => Ok(*digit - b'0'),
        _ => Err(ReviewSourceError::Parse("octal escape".to_owned())),
    }
}

pub fn dequote_git_path(quoted: &str) -> Result<String, ReviewSourceError> {
    let bytes = quoted.as_bytes();
    if bytes.len() < 2 || bytes[0] != b'"' || bytes[bytes.len() - 1] != b'"' {
        return Err(ReviewSourceError::Parse("quoted git path".to_owned()));
    }
    let mut out: Vec<u8> = Vec::new();
    let mut index = 1;
    let last = bytes.len() - 1;
    while index < last {
        let byte = bytes[index];
        if byte != b'\\' {
            out.push(byte);
            index += 1;
            continue;
        }
        let escape = *bytes
            .get(index + 1)
            .ok_or_else(|| ReviewSourceError::Parse("git path escape".to_owned()))?;
        index += 2;
        match escape {
            b'a' => out.push(0x07),
            b'b' => out.push(0x08),
            b'f' => out.push(0x0c),
            b'n' => out.push(0x0a),
            b'r' => out.push(0x0d),
            b't' => out.push(0x09),
            b'v' => out.push(0x0b),
            b'\\' => out.push(b'\\'),
            b'"' => out.push(b'"'),
            b'0'..=b'7' => {
                let high = u16::from(escape - b'0');
                let middle = u16::from(octal_digit(bytes.get(index))?);
                let low = u16::from(octal_digit(bytes.get(index + 1))?);
                let decoded = high * 64 + middle * 8 + low;
                out.push(
                    u8::try_from(decoded)
                        .map_err(|_| ReviewSourceError::Parse("octal escape range".to_owned()))?,
                );
                index += 2;
            }
            _ => return Err(ReviewSourceError::Parse("git path escape".to_owned())),
        }
    }
    String::from_utf8(out).map_err(|_| ReviewSourceError::InvalidMetadata("git path utf-8"))
}

pub fn strip_diff_side(path: &str) -> Result<&str, ReviewSourceError> {
    path.strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .ok_or_else(|| ReviewSourceError::Parse("git path side prefix".to_owned()))
}

/// Path token from `--- `/`+++ `/binary-files positions: `/dev/null`, a plain
/// `a/...`/`b/...` path, or a C-quoted path. Git appends one disambiguating
/// tab after paths that contain spaces, so exactly one trailing tab is
/// stripped before decoding.
pub fn parse_side_path(token: &str) -> Result<Option<String>, ReviewSourceError> {
    let token = token.strip_suffix('\t').unwrap_or(token);
    if token == "/dev/null" {
        return Ok(None);
    }
    if token.starts_with('"') {
        let (path, tail) = take_quoted(token)?;
        if !tail.is_empty() {
            return Err(ReviewSourceError::Parse("path trailing bytes".to_owned()));
        }
        return Ok(Some(strip_diff_side(&path)?.to_owned()));
    }
    Ok(Some(strip_diff_side(token)?.to_owned()))
}

/// Bare path token from `rename from `/`rename to ` (no side prefix).
pub fn parse_bare_path(token: &str) -> Result<String, ReviewSourceError> {
    if token.starts_with('"') {
        let (path, tail) = take_quoted(token)?;
        if !tail.is_empty() {
            return Err(ReviewSourceError::Parse("path trailing bytes".to_owned()));
        }
        return Ok(path);
    }
    Ok(token.to_owned())
}

pub fn parse_hunk(header: &str) -> Result<TypedHunk, ReviewSourceError> {
    let (ranges, _) = header
        .split_once(" @@")
        .ok_or_else(|| ReviewSourceError::Parse("hunk".to_owned()))?;
    let mut ranges = ranges.split_whitespace();
    let old = parse_range(
        ranges
            .next()
            .ok_or_else(|| ReviewSourceError::Parse("old range".to_owned()))?,
        '-',
    )?;
    let new = parse_range(
        ranges
            .next()
            .ok_or_else(|| ReviewSourceError::Parse("new range".to_owned()))?,
        '+',
    )?;
    Ok(TypedHunk {
        old_start: old.0,
        old_count: old.1,
        new_start: new.0,
        new_count: new.1,
        rows: Vec::new(),
    })
}
pub fn parse_range(value: &str, prefix: char) -> Result<(u64, u64), ReviewSourceError> {
    let value = value
        .strip_prefix(prefix)
        .ok_or_else(|| ReviewSourceError::Parse("range prefix".to_owned()))?;
    let (start, count) = value.split_once(',').unwrap_or((value, "1"));
    Ok((
        start
            .parse()
            .map_err(|_| ReviewSourceError::Parse("range start".to_owned()))?,
        count
            .parse()
            .map_err(|_| ReviewSourceError::Parse("range count".to_owned()))?,
    ))
}
