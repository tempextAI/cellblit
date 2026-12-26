//! PRS-V1 canonical model: anchors, projections, reducers, and restoration.
//!
//! Application-local contracts for the default-off review surface. The model
//! owns canonical line and hunk anchors, the deterministic changed-file tree,
//! typed unified-diff projections, bounded search editing, the three terminal
//! presentations, representable-state restoration, and the atomic
//! source-revision swap. It stores no renderer handle, hit id, arena id,
//! device coordinate, or preference layer, and no Split or Review
//! presentation exists here.

use std::error::Error;
use std::fmt;

#[cfg(test)]
use super::actions::ReloadScope;
use super::actions::{
    ActionKind, CompactTab, HunkAnchor, HunkDecision, ReviewCommand, ReviewCompletion, ReviewFocus,
    ReviewPresentation, SearchScope,
};
use super::source::{RepoPath, ReviewComparisonV1, ReviewRevisionV1};

mod anchors;
mod diff;
mod reducers;
mod search;
mod state;
#[cfg(test)]
mod tests;
mod tree;

#[cfg(test)]
pub(super) use super::source::{PatchStatus, TypedFilePatch, TypedHunk, TypedRow};
#[cfg(test)]
pub(super) use anchors::{AnchorSide, LineAnchor, canonical_number, percent_decode_path};
pub(super) use anchors::{CanonicalHunkAnchor, SourceAnchor};
#[cfg(test)]
pub(super) use diff::hunk_anchor_spelling;
pub(super) use diff::{
    DiffDiagnostic, ModelDiffRow, SearchTarget, diff_row_matches, file_canonical_hunks,
    file_hunk_anchors, find_degradation, project_file_diff,
};
pub(super) use reducers::StatusHeader;
pub(super) use search::SearchEdit;
#[cfg(test)]
pub(super) use state::{PaneReason, PaneState};
pub(super) use state::{ReloadOutcome, ReviewModel, ValidatedReload};
#[cfg(test)]
pub(super) use tree::validate_file;
pub(super) use tree::{
    TreeRow, TreeRowKind, display_path, project_tree_rows, sort_files, tree_match_count,
};

pub(super) const SEARCH_ACTION_ID: &str = "review.search";
pub(super) const MAX_SEARCH_GRAPHEMES: usize = 256;
pub(super) const MAX_SEARCH_BYTES: usize = 4096;
pub(super) const COMPACT_MIN_WIDTH: usize = 40;
pub(super) const COMPACT_MIN_HEIGHT: usize = 12;
pub(super) const UNIFIED_MIN_WIDTH: usize = 80;
pub(super) const UNIFIED_MIN_HEIGHT: usize = 20;
const ANCHOR_SCHEME: &str = "prs1";

#[derive(Debug, PartialEq, Eq)]
pub enum ModelError {
    InvalidArtifactIdentity,
    InvalidFileMetadata(&'static str),
    DuplicateFile,
    InvalidPath,
    InvalidAnchor,
    EncodedUnreserved,
    InvalidSpelling,
    Unavailable(ActionKind),
    SearchBoundExceeded(&'static str),
    BoundExceeded(&'static str),
    ReloadAlreadyPending,
    UncorrelatedReload,
    InvalidReloadRevision,
    StaleRevision { expected: u64, actual: u64 },
}

impl fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl Error for ModelError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelDegradation {
    AnchorTooLong { path: RepoPath },
}

fn repo_path(value: &str) -> Result<RepoPath, ModelError> {
    RepoPath::parse(value).map_err(|_| ModelError::InvalidPath)
}

fn validate_artifact_identity(value: &str) -> Result<(), ModelError> {
    let valid = value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    if valid {
        Ok(())
    } else {
        Err(ModelError::InvalidArtifactIdentity)
    }
}

fn revision_label(value: &ReviewRevisionV1) -> String {
    match value {
        ReviewRevisionV1::GitObject(identity) => identity.clone(),
        ReviewRevisionV1::WorkingTree => "working-tree".to_owned(),
    }
}

fn validate_comparison(comparison: &ReviewComparisonV1) -> Result<(), ModelError> {
    let base_ok = matches!(&comparison.base, ReviewRevisionV1::GitObject(identity)
        if matches!(identity.len(), 40 | 64)
            && identity.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
    if base_ok && comparison.target == ReviewRevisionV1::WorkingTree {
        Ok(())
    } else {
        Err(ModelError::InvalidFileMetadata("comparison orientation"))
    }
}

pub(super) const fn resolve_presentation(width: usize, height: usize) -> ReviewPresentation {
    if width < COMPACT_MIN_WIDTH || height < COMPACT_MIN_HEIGHT {
        ReviewPresentation::StatusOnly
    } else if width < UNIFIED_MIN_WIDTH || height < UNIFIED_MIN_HEIGHT {
        ReviewPresentation::Compact
    } else {
        ReviewPresentation::Unified
    }
}

/// Compile-time exhaustive match over the closed presentation enum: no fourth
/// presentation can exist without editing this count.
pub(super) const fn presentation_count() -> usize {
    match ReviewPresentation::StatusOnly {
        ReviewPresentation::StatusOnly
        | ReviewPresentation::Compact
        | ReviewPresentation::Unified => 3,
    }
}

fn move_bounded(current: usize, len: usize, delta: i8) -> usize {
    if len == 0 {
        return 0;
    }
    if delta > 0 {
        current.saturating_add(1).min(len - 1)
    } else {
        current.saturating_sub(1)
    }
}

const fn next_compact_tab(tab: CompactTab) -> CompactTab {
    match tab {
        CompactTab::Tree => CompactTab::Diff,
        CompactTab::Diff => CompactTab::Review,
        CompactTab::Review => CompactTab::Tree,
    }
}

const fn previous_compact_tab(tab: CompactTab) -> CompactTab {
    match tab {
        CompactTab::Tree => CompactTab::Review,
        CompactTab::Diff => CompactTab::Tree,
        CompactTab::Review => CompactTab::Diff,
    }
}
