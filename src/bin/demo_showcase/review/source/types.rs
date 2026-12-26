use super::{Arc, AtomicBool, Component, Duration, Ordering, Path, PathBuf, fmt, hex_encode, io};

pub const DOMAIN: &[u8] = b"genesis.review.artifact.v1";

/// Non-Git process environment retained after `env_clear`. Git repository,
/// config, tracing, pager, and output controls are never inherited.
pub const CHILD_ENV_ALLOWLIST: &[&str] = &["SystemRoot", "WINDIR"];

/// Deterministic environment overrides applied after the removals.
pub const GIT_ENV_OVERRIDES: &[(&str, &str)] = &[
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
    ("GIT_ATTR_NOSYSTEM", "1"),
    ("GIT_OPTIONAL_LOCKS", "0"),
    ("LC_ALL", "C"),
    ("LANG", "C"),
    ("GIT_PAGER", "cat"),
    ("TERM", "dumb"),
];

/// Global arguments placed before every Git subcommand.
pub const GIT_GLOBAL_ARGS: &[&str] = &[
    "--no-replace-objects",
    "--no-pager",
    "--no-optional-locks",
    "-c",
    "color.ui=never",
    "-c",
    "core.pager=cat",
    "-c",
    "diff.external=",
    "-c",
    "core.fsmonitor=false",
];

/// Reader chunk size; bytes are reserved from the shared budget before a
/// chunk of this size is allocated and sent.
pub const READER_CHUNK: usize = 4096;

/// Trusted absolute Git locations used when the host does not pass an
/// explicit absolute path to [`ShowcaseGitSourceAdapter::new`](super::ShowcaseGitSourceAdapter::new).
pub const TRUSTED_GIT_CANDIDATES: &[&str] = &[
    "/usr/bin/git",
    "/opt/homebrew/bin/git",
    "/usr/local/bin/git",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceId(String);
impl WorkspaceId {
    pub fn new(value: impl Into<String>) -> Result<Self, ReviewSourceError> {
        let value = value.into();
        if value.is_empty() || value.len() > 128 {
            return Err(ReviewSourceError::InvalidMetadata("workspace id"));
        }
        Ok(Self(value))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct InvocationId(pub u64);

impl InvocationId {
    pub const fn new(value: u64) -> Result<Self, ReviewSourceError> {
        if value == 0 {
            return Err(ReviewSourceError::InvalidMetadata("invocation id"));
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, Default)]
pub struct CancellationToken(Arc<AtomicBool>);
impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewRevisionV1 {
    GitObject(String),
    WorkingTree,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewComparisonV1 {
    pub base: ReviewRevisionV1,
    pub target: ReviewRevisionV1,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewSourceLimitsV1 {
    pub max_files: usize,
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_hunks: usize,
    pub max_process_output: usize,
    pub deadline: Duration,
}
impl ReviewSourceLimitsV1 {
    pub const fn validate(self) -> Result<(), ReviewSourceError> {
        if self.max_files == 0
            || self.max_bytes == 0
            || self.max_lines == 0
            || self.max_hunks == 0
            || self.max_process_output == 0
            || self.deadline.is_zero()
        {
            return Err(ReviewSourceError::InvalidLimits);
        }
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub struct ReviewSourceRequestV1 {
    pub workspace_id: WorkspaceId,
    pub comparison: ReviewComparisonV1,
    pub limits: ReviewSourceLimitsV1,
    pub invocation_id: InvocationId,
    pub cancellation: CancellationToken,
    pub expected_source_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RepoPath(String);
impl RepoPath {
    pub fn parse(value: &str) -> Result<Self, ReviewSourceError> {
        if value.is_empty()
            || value.starts_with('/')
            || value.ends_with('/')
            || value.contains('\\')
            || value.as_bytes().contains(&0)
        {
            return Err(ReviewSourceError::InvalidPath(value.to_owned()));
        }
        // Raw segment validation: `Path::components` normalizes away middle
        // "." segments, so the check must run on the spelling itself.
        if value
            .split('/')
            .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        {
            return Err(ReviewSourceError::InvalidPath(value.to_owned()));
        }
        if Path::new(value)
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
        {
            return Err(ReviewSourceError::InvalidPath(value.to_owned()));
        }
        Ok(Self(value.to_owned()))
    }
    /// Read accessor for sibling application modules; the spelling is the
    /// same validated root-relative text passed to `parse`.
    pub fn as_str(&self) -> &str {
        &self.0
    }
    pub const fn bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PatchStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Binary,
}
impl PatchStatus {
    pub const fn byte(self) -> u8 {
        match self {
            Self::Modified => 1,
            Self::Added => 2,
            Self::Deleted => 3,
            Self::Renamed => 4,
            Self::Binary => 5,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypedRow {
    Context(String),
    Addition(String),
    Deletion(String),
    OldNoNewline,
    NewNoNewline,
}
impl TypedRow {
    pub const fn byte(&self) -> u8 {
        match self {
            Self::Context(_) => 1,
            Self::Addition(_) => 2,
            Self::Deletion(_) => 3,
            Self::OldNoNewline => 4,
            Self::NewNoNewline => 5,
        }
    }
    pub fn text(&self) -> &str {
        match self {
            Self::Context(value) | Self::Addition(value) | Self::Deletion(value) => value,
            Self::OldNoNewline | Self::NewNoNewline => "",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedHunk {
    pub old_start: u64,
    pub old_count: u64,
    pub new_start: u64,
    pub new_count: u64,
    pub rows: Vec<TypedRow>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypedFilePatch {
    pub status: PatchStatus,
    pub old_path: Option<RepoPath>,
    pub new_path: Option<RepoPath>,
    pub binary: bool,
    pub hunks: Vec<TypedHunk>,
}
impl TypedFilePatch {
    pub const fn validate(&self) -> Result<(), ReviewSourceError> {
        let paths_valid = match self.status {
            PatchStatus::Added => self.old_path.is_none() && self.new_path.is_some(),
            PatchStatus::Deleted => self.old_path.is_some() && self.new_path.is_none(),
            PatchStatus::Modified | PatchStatus::Renamed | PatchStatus::Binary => {
                self.old_path.is_some() && self.new_path.is_some()
            }
        };
        if !paths_valid || (self.binary && !self.hunks.is_empty()) {
            return Err(ReviewSourceError::InvalidMetadata("file orientation"));
        }
        Ok(())
    }
    pub fn sort_key(&self) -> (&str, &str) {
        (
            self.old_path.as_ref().map_or("", |path| path.as_str()),
            self.new_path.as_ref().map_or("", |path| path.as_str()),
        )
    }
}

/// Immutable comparison snapshot. All fields are private; read access is
/// `pub(super)` accessors only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewArtifactV1 {
    pub artifact_sha256: [u8; 32],
    pub comparison: ReviewComparisonV1,
    pub files: Vec<TypedFilePatch>,
    pub source_revision: u64,
}
impl ReviewArtifactV1 {
    pub const fn artifact_sha256(&self) -> [u8; 32] {
        self.artifact_sha256
    }
    pub fn artifact_sha256_hex(&self) -> String {
        hex_encode(&self.artifact_sha256)
    }
    pub const fn comparison(&self) -> &ReviewComparisonV1 {
        &self.comparison
    }
    pub fn files(&self) -> &[TypedFilePatch] {
        &self.files
    }
    pub const fn source_revision(&self) -> u64 {
        self.source_revision
    }
}

/// Sealed reload proposal returned by a load. The artifact revision is always
/// exactly the request's expected revision plus one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReloadCandidate {
    pub invocation_id: InvocationId,
    pub expected_source_revision: u64,
    pub artifact: ReviewArtifactV1,
}
impl ReloadCandidate {
    pub const fn invocation_id(&self) -> InvocationId {
        self.invocation_id
    }
    pub const fn expected_source_revision(&self) -> u64 {
        self.expected_source_revision
    }
    pub const fn artifact(&self) -> &ReviewArtifactV1 {
        &self.artifact
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReviewSourceError {
    InvalidLimits,
    InvalidMetadata(&'static str),
    InvalidPath(String),
    NonCanonicalRoot(PathBuf),
    SymlinkRejected(PathBuf),
    Escape(PathBuf),
    BoundExceeded(&'static str),
    #[cfg(not(unix))]
    UnsupportedPlatform(&'static str),
    UnsupportedObjectFormat(String),
    DigestMismatch,
    Timeout,
    Cancelled,
    Process(String),
    Parse(String),
    StaleInvocation,
    StaleRevision,
    Io(String),
}
impl fmt::Display for ReviewSourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}
impl From<io::Error> for ReviewSourceError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

pub trait ReviewSourceProvider {
    fn load(&self, request: &ReviewSourceRequestV1) -> Result<ReloadCandidate, ReviewSourceError>;
}
