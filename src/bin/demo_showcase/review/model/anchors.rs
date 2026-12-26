use super::super::source::{RepoPath, TypedFilePatch, TypedHunk, TypedRow};
use super::{ANCHOR_SCHEME, ModelError, display_path, repo_path, validate_artifact_identity};

// ---------------------------------------------------------------------------
// Percent codec for anchor paths.
//
// Unreserved bytes (RFC 3986) stay literal; every other byte is `%XX` with
// uppercase hexadecimal digits. Because `:` is never unreserved and is always
// encoded, `:` is a safe anchor delimiter.
// ---------------------------------------------------------------------------

const fn is_unreserved(byte: u8) -> bool {
    matches!(
        byte,
        b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~'
    )
}

fn hex_digit(nibble: u8) -> char {
    if nibble < 10 {
        char::from(b'0' + nibble)
    } else {
        char::from(b'A' + nibble - 10)
    }
}

fn percent_encode_path(path: &str) -> String {
    let mut encoded = String::new();
    for byte in path.as_bytes() {
        if is_unreserved(*byte) {
            encoded.push(char::from(*byte));
        } else {
            encoded.push('%');
            encoded.push(hex_digit(*byte >> 4));
            encoded.push(hex_digit(*byte & 0x0F));
        }
    }
    encoded
}

const fn hex_digit_upper(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'A'..=b'F')
}

const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn percent_decode_path(encoded: &str) -> Result<String, ModelError> {
    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let high = bytes.get(index + 1).copied();
            let low = bytes.get(index + 2).copied();
            match (high, low) {
                (Some(high), Some(low)) if hex_digit_upper(high) && hex_digit_upper(low) => {
                    let value = hex_value(high).unwrap_or_default() * 16
                        + hex_value(low).unwrap_or_default();
                    if is_unreserved(value) {
                        return Err(ModelError::EncodedUnreserved);
                    }
                    decoded.push(value);
                    index += 3;
                }
                _ => return Err(ModelError::InvalidSpelling),
            }
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(decoded).map_err(|_| ModelError::InvalidSpelling)
}

pub fn canonical_number(value: &str) -> Result<u64, ModelError> {
    if value.is_empty() || value.len() > 1 && value.starts_with('0') {
        return Err(ModelError::InvalidSpelling);
    }
    value
        .parse::<u64>()
        .map_err(|_| ModelError::InvalidSpelling)
}

// ---------------------------------------------------------------------------
// Canonical anchors.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnchorSide {
    Old,
    New,
}

impl AnchorSide {
    pub const fn word(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }

    pub fn parse(word: &str) -> Result<Self, ModelError> {
        match word {
            "old" => Ok(Self::Old),
            "new" => Ok(Self::New),
            _ => Err(ModelError::InvalidSpelling),
        }
    }
}

/// Permanent line anchor: `prs1:l:<artifact>:<encoded-path>:<side>:<line>`.
/// `old` is the base side and `new` is the target side. The spelling is
/// canonical; parsing rejects every alternate form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineAnchor {
    artifact: String,
    path: RepoPath,
    side: AnchorSide,
    line: u64,
    spelling: String,
}

impl LineAnchor {
    pub fn build(
        artifact: &str,
        path: &RepoPath,
        side: AnchorSide,
        line: u64,
    ) -> Result<Self, ModelError> {
        validate_artifact_identity(artifact)?;
        if line == 0 {
            return Err(ModelError::InvalidAnchor);
        }
        let spelling = format!(
            "{ANCHOR_SCHEME}:l:{artifact}:{}:{}:{}",
            percent_encode_path(path.as_str()),
            side.word(),
            line
        );
        Ok(Self {
            artifact: artifact.to_owned(),
            path: path.clone(),
            side,
            line,
            spelling,
        })
    }

    pub fn parse(input: &str) -> Result<Self, ModelError> {
        let parts: Vec<&str> = input.split(':').collect();
        if parts.len() != 6 || parts[0] != ANCHOR_SCHEME || parts[1] != "l" {
            return Err(ModelError::InvalidSpelling);
        }
        validate_artifact_identity(parts[2])?;
        let decoded = percent_decode_path(parts[3])?;
        let path = repo_path(&decoded)?;
        let side = AnchorSide::parse(parts[4])?;
        let line = canonical_number(parts[5])?;
        if line == 0 {
            return Err(ModelError::InvalidAnchor);
        }
        let spelling = format!(
            "{ANCHOR_SCHEME}:l:{}:{}:{}:{}",
            parts[2],
            percent_encode_path(path.as_str()),
            side.word(),
            line
        );
        if spelling != input {
            return Err(ModelError::InvalidSpelling);
        }
        Ok(Self {
            artifact: parts[2].to_owned(),
            path,
            side,
            line,
            spelling,
        })
    }

    pub fn spelling(&self) -> &str {
        &self.spelling
    }

    pub const fn side(&self) -> AnchorSide {
        self.side
    }

    pub const fn line(&self) -> u64 {
        self.line
    }

    /// Validates orientation and actual typed rows against the changed files.
    /// Declared hunk counts never create an anchorable line by themselves.
    pub fn validate(&self, files: &[TypedFilePatch]) -> Result<(), ModelError> {
        let matching = files.iter().filter(|file| match self.side {
            AnchorSide::Old => file.old_path.as_ref() == Some(&self.path),
            AnchorSide::New => file.new_path.as_ref() == Some(&self.path),
        });
        for file in matching {
            let on_side = file
                .hunks
                .iter()
                .any(|hunk| hunk_has_line(hunk, self.side, self.line));
            if on_side {
                return Ok(());
            }
        }
        Err(ModelError::InvalidAnchor)
    }
}

fn hunk_has_line(hunk: &TypedHunk, side: AnchorSide, wanted: u64) -> bool {
    let mut old = hunk.old_start;
    let mut new = hunk.new_start;
    for row in &hunk.rows {
        let current = match (side, row) {
            (AnchorSide::Old, TypedRow::Context(_) | TypedRow::Deletion(_)) => Some(old),
            (AnchorSide::New, TypedRow::Context(_) | TypedRow::Addition(_)) => Some(new),
            _ => None,
        };
        if current == Some(wanted) {
            return true;
        }
        if matches!(row, TypedRow::Context(_) | TypedRow::Deletion(_)) {
            old = old.saturating_add(1);
        }
        if matches!(row, TypedRow::Context(_) | TypedRow::Addition(_)) {
            new = new.saturating_add(1);
        }
    }
    false
}

/// Canonical hunk anchor preserving both base and target coordinates:
/// `prs1:h:<artifact>:<encoded-path>:<old-start>:<old-count>:<new-start>:<new-count>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalHunkAnchor {
    artifact: String,
    path: RepoPath,
    old_start: u64,
    old_count: u64,
    new_start: u64,
    new_count: u64,
    spelling: String,
}

impl CanonicalHunkAnchor {
    pub fn build(
        artifact: &str,
        path: &RepoPath,
        old_start: u64,
        old_count: u64,
        new_start: u64,
        new_count: u64,
    ) -> Result<Self, ModelError> {
        validate_artifact_identity(artifact)?;
        let spelling = format!(
            "{ANCHOR_SCHEME}:h:{artifact}:{}:{}:{}:{}:{}",
            percent_encode_path(path.as_str()),
            old_start,
            old_count,
            new_start,
            new_count
        );
        Ok(Self {
            artifact: artifact.to_owned(),
            path: path.clone(),
            old_start,
            old_count,
            new_start,
            new_count,
            spelling,
        })
    }

    pub fn parse(input: &str) -> Result<Self, ModelError> {
        let parts: Vec<&str> = input.split(':').collect();
        if parts.len() != 8 || parts[0] != ANCHOR_SCHEME || parts[1] != "h" {
            return Err(ModelError::InvalidSpelling);
        }
        validate_artifact_identity(parts[2])?;
        let decoded = percent_decode_path(parts[3])?;
        let path = repo_path(&decoded)?;
        let anchor = Self {
            artifact: parts[2].to_owned(),
            path,
            old_start: canonical_number(parts[4])?,
            old_count: canonical_number(parts[5])?,
            new_start: canonical_number(parts[6])?,
            new_count: canonical_number(parts[7])?,
            spelling: String::new(),
        };
        let spelling = format!(
            "{ANCHOR_SCHEME}:h:{}:{}:{}:{}:{}:{}",
            anchor.artifact,
            percent_encode_path(anchor.path.as_str()),
            anchor.old_start,
            anchor.old_count,
            anchor.new_start,
            anchor.new_count
        );
        if spelling != input {
            return Err(ModelError::InvalidSpelling);
        }
        Ok(Self { spelling, ..anchor })
    }

    pub fn spelling(&self) -> &str {
        &self.spelling
    }

    /// The anchor must exactly match one hunk of the addressed file, which
    /// rejects swapped or invented coordinates.
    pub fn validate(&self, files: &[TypedFilePatch]) -> Result<(), ModelError> {
        let matching = files
            .iter()
            .filter(|file| display_path(file).is_ok_and(|path| path == &self.path));
        for file in matching {
            let exact = file.hunks.iter().any(|hunk| {
                hunk.old_start == self.old_start
                    && hunk.old_count == self.old_count
                    && hunk.new_start == self.new_start
                    && hunk.new_count == self.new_count
            });
            if exact {
                return Ok(());
            }
        }
        Err(ModelError::InvalidAnchor)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceAnchor {
    Line(LineAnchor),
    Hunk(CanonicalHunkAnchor),
}

impl SourceAnchor {
    pub fn spelling(&self) -> &str {
        match self {
            Self::Line(anchor) => anchor.spelling(),
            Self::Hunk(anchor) => anchor.spelling(),
        }
    }
}
