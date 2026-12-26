use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;

use super::super::source::RepoPath;
use super::ActionKind;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActionValue {
    Bool(bool),
    Unsigned(u64),
    String(String),
}

pub type ActionArguments = BTreeMap<String, ActionValue>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionInvocation {
    pub(super) invocation_id: u64,
    pub(super) action_id: String,
    pub(super) expected_source_revision: u64,
    pub(super) arguments: ActionArguments,
}

impl ActionInvocation {
    pub fn new(
        invocation_id: u64,
        action_id: impl Into<String>,
        expected_source_revision: u64,
        arguments: ActionArguments,
    ) -> Result<Self, ActionError> {
        if invocation_id == 0 {
            return Err(ActionError::EmptyInvocationId);
        }
        let action_id = action_id.into();
        if action_id.is_empty() {
            return Err(ActionError::EmptyActionId);
        }
        Ok(Self {
            invocation_id,
            action_id,
            expected_source_revision,
            arguments,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewFocus {
    Tree,
    Diff,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewPresentation {
    StatusOnly,
    Compact,
    Unified,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompactTab {
    Tree,
    Diff,
    Review,
}

impl CompactTab {
    pub const fn next(self) -> Self {
        match self {
            Self::Tree => Self::Diff,
            Self::Diff => Self::Review,
            Self::Review => Self::Tree,
        }
    }

    pub const fn previous(self) -> Self {
        match self {
            Self::Tree => Self::Review,
            Self::Diff => Self::Tree,
            Self::Review => Self::Diff,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchScope {
    Tree,
    Diff,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReloadScope {
    ActiveFile,
    AllChangedFiles,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HunkAnchor(pub(super) String);

impl HunkAnchor {
    pub fn new(value: impl Into<String>) -> Result<Self, ActionError> {
        let value = value.into();
        if value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
            return Err(ActionError::InvalidArgument("anchor"));
        }
        Ok(Self(value))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkDecision {
    AcceptTargetPostimage,
    RejectBasePreimage,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewCommand {
    Toggle,
    Close,
    Focus(ReviewFocus),
    TreeMove {
        delta: i8,
        extend_selection: bool,
    },
    TreeToggle {
        path: Option<RepoPath>,
    },
    TreeOpen {
        path: Option<RepoPath>,
    },
    Search {
        query: String,
        scope: SearchScope,
    },
    SearchMove {
        delta: i8,
    },
    DiffHunkMove {
        delta: i8,
    },
    Scroll {
        rows: i64,
    },
    Page {
        pages: i8,
    },
    CompactTabMove {
        delta: i8,
    },
    CompactTabSet(CompactTab),
    DecideHunk {
        anchor: HunkAnchor,
        decision: HunkDecision,
    },
    ClearHunkDecision {
        anchor: HunkAnchor,
    },
    ReloadSource {
        invocation_id: u64,
        scope: ReloadScope,
    },
}

impl ReviewCommand {
    pub const fn kind(&self) -> ActionKind {
        match self {
            Self::Toggle => ActionKind::Toggle,
            Self::Close => ActionKind::Close,
            Self::Focus(ReviewFocus::Tree) => ActionKind::FocusTree,
            Self::Focus(ReviewFocus::Diff) => ActionKind::FocusDiff,
            Self::TreeMove { delta: 1, .. } => ActionKind::TreeNext,
            Self::TreeMove { .. } => ActionKind::TreePrevious,
            Self::TreeToggle { .. } => ActionKind::TreeToggle,
            Self::TreeOpen { .. } => ActionKind::TreeOpen,
            Self::Search { .. } => ActionKind::Search,
            Self::SearchMove { delta: 1 } => ActionKind::SearchNext,
            Self::SearchMove { .. } => ActionKind::SearchPrevious,
            Self::DiffHunkMove { delta: 1 } => ActionKind::DiffNextHunk,
            Self::DiffHunkMove { .. } => ActionKind::DiffPreviousHunk,
            Self::Scroll { rows } if *rows < 0 => ActionKind::ScrollUp,
            Self::Scroll { .. } => ActionKind::ScrollDown,
            Self::Page { pages } if *pages < 0 => ActionKind::PageUp,
            Self::Page { .. } => ActionKind::PageDown,
            Self::CompactTabMove { delta: 1 } => ActionKind::CompactNextTab,
            Self::CompactTabMove { .. } => ActionKind::CompactPreviousTab,
            Self::CompactTabSet(_) => ActionKind::CompactSetTab,
            Self::DecideHunk {
                decision: HunkDecision::AcceptTargetPostimage,
                ..
            } => ActionKind::HunkAccept,
            Self::DecideHunk {
                decision: HunkDecision::RejectBasePreimage,
                ..
            } => ActionKind::HunkReject,
            Self::ClearHunkDecision { .. } => ActionKind::HunkClearDecision,
            Self::ReloadSource { .. } => ActionKind::SourceReload,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewCompletion {
    SurfaceShown,
    SurfaceHidden,
    FocusChanged(ReviewFocus),
    TreeChanged {
        cursor: usize,
    },
    ActiveFileChanged(RepoPath),
    SearchChanged {
        query: String,
        scope: SearchScope,
    },
    SearchMoved {
        ordinal: u64,
    },
    HunkChanged {
        cursor: usize,
    },
    ScrollChanged {
        row: usize,
    },
    CompactTabChanged(CompactTab),
    HunkDecisionRecorded {
        anchor: HunkAnchor,
        decision: HunkDecision,
    },
    HunkDecisionCleared {
        anchor: HunkAnchor,
    },
    ReloadRequested {
        invocation_id: u64,
        generation: u64,
        scope: ReloadScope,
    },
    ReloadCompleted {
        source_revision: u64,
    },
    ReloadFailed {
        source_revision: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchOutcome {
    pub command: ReviewCommand,
    pub completion: ReviewCompletion,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ActionError {
    EmptyInvocationId,
    EmptyActionId,
    UnknownAction(String),
    UnexpectedArgument(String),
    MissingArgument(&'static str),
    WrongArgumentType(&'static str),
    InvalidArgument(&'static str),
    BoundExceeded(&'static str),
    StaleRevision { expected: u64, actual: u64 },
    Unavailable(ActionKind),
    ReloadAlreadyPending,
    UncorrelatedReload,
    InvalidReloadRevision,
}

impl fmt::Display for ActionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl Error for ActionError {}
