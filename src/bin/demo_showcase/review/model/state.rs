use std::collections::{BTreeMap, BTreeSet};

use super::super::actions::{ReviewFocus, ReviewPresentation};
use super::super::source::{RepoPath, ReviewArtifactV1, ReviewComparisonV1, TypedFilePatch};
use super::{
    CanonicalHunkAnchor, CompactTab, HunkAnchor, HunkDecision, ModelDegradation, ModelDiffRow,
    ModelError, SearchEdit, SearchScope, SearchTarget, SourceAnchor, StatusHeader, TreeRow,
    diff_row_matches, display_path, file_canonical_hunks, file_hunk_anchors, find_degradation,
    project_file_diff, project_tree_rows, resolve_presentation, revision_label, sort_files,
    tree_match_count, validate_artifact_identity, validate_comparison,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneReason {
    BelowPresentationThreshold { width: usize, height: usize },
    ModelDegradation(ModelDegradation),
    RequiresCompactTab(CompactTab),
    RequiresUnified,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneState {
    Available,
    Unavailable(PaneReason),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaneAvailability {
    pub tree: PaneState,
    pub diff: PaneState,
    pub review: PaneState,
}

// ---------------------------------------------------------------------------
// Reload plumbing.
// ---------------------------------------------------------------------------

/// A reload result already validated by `source::accept_reload`. The model
/// re-validates identity, metadata, and revision before the atomic swap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidatedReload {
    pub comparison: ReviewComparisonV1,
    pub artifact_identity: String,
    pub files: Vec<TypedFilePatch>,
    pub source_revision: u64,
}

impl ValidatedReload {
    pub fn from_artifact(artifact: &ReviewArtifactV1) -> Self {
        Self {
            comparison: artifact.comparison().clone(),
            artifact_identity: artifact.artifact_sha256_hex(),
            files: artifact.files().to_vec(),
            source_revision: artifact.source_revision(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReloadOutcome {
    pub invocation_id: u64,
    pub generation: u64,
    pub expected_source_revision: u64,
    pub validated: Option<ValidatedReload>,
}

// ---------------------------------------------------------------------------
// The review model.
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewModel {
    pub comparison: ReviewComparisonV1,
    pub artifact_identity: String,
    pub files: Vec<TypedFilePatch>,
    pub source_revision: u64,
    pub terminal_width: usize,
    pub terminal_height: usize,
    pub presentation: ReviewPresentation,
    pub visible: bool,
    pub focus: ReviewFocus,
    pub hidden_focus: Option<ReviewFocus>,
    pub expansion: BTreeSet<RepoPath>,
    pub tree_cursor: usize,
    pub active_file: Option<RepoPath>,
    pub source_anchor: Option<SourceAnchor>,
    pub hunk_cursor: usize,
    pub vertical_row: usize,
    pub horizontal_column: usize,
    pub compact_tab: CompactTab,
    pub search_query: String,
    pub search_scope: SearchScope,
    pub search_ordinal: u64,
    pub search_editor: SearchEdit,
    pub decisions: BTreeMap<HunkAnchor, HunkDecision>,
    pub degradation: Option<ModelDegradation>,
    pub pending_reload: Option<(u64, u64)>,
    pub reload_generation: u64,
    pub page_rows: usize,
}

impl ReviewModel {
    pub fn new(
        comparison: ReviewComparisonV1,
        artifact_identity: &str,
        files: Vec<TypedFilePatch>,
        source_revision: u64,
        width: usize,
        height: usize,
        page_rows: usize,
    ) -> Result<Self, ModelError> {
        validate_artifact_identity(artifact_identity)?;
        validate_comparison(&comparison)?;
        let files = sort_files(files)?;
        let degradation = find_degradation(artifact_identity, &files);
        let presentation = degradation.as_ref().map_or_else(
            || resolve_presentation(width, height),
            |_| ReviewPresentation::StatusOnly,
        );
        Ok(Self {
            comparison,
            artifact_identity: artifact_identity.to_owned(),
            files,
            source_revision,
            terminal_width: width,
            terminal_height: height,
            presentation,
            visible: false,
            focus: ReviewFocus::Tree,
            hidden_focus: None,
            expansion: BTreeSet::new(),
            tree_cursor: 0,
            active_file: None,
            source_anchor: None,
            hunk_cursor: 0,
            vertical_row: 0,
            horizontal_column: 0,
            compact_tab: CompactTab::Tree,
            search_query: String::new(),
            search_scope: SearchScope::All,
            search_ordinal: 0,
            search_editor: SearchEdit::default(),
            decisions: BTreeMap::new(),
            degradation,
            pending_reload: None,
            reload_generation: 0,
            page_rows: page_rows.max(1),
        })
    }

    /// Connects a provider artifact; the identity is supplied by the provider.
    pub fn from_artifact(
        artifact: &ReviewArtifactV1,
        width: usize,
        height: usize,
        page_rows: usize,
    ) -> Self {
        let artifact_identity = artifact.artifact_sha256_hex();
        let files = artifact.files().to_vec();
        let degradation = find_degradation(&artifact_identity, &files);
        let presentation = degradation.as_ref().map_or_else(
            || resolve_presentation(width, height),
            |_| ReviewPresentation::StatusOnly,
        );
        Self {
            comparison: artifact.comparison().clone(),
            artifact_identity,
            files,
            source_revision: artifact.source_revision(),
            terminal_width: width,
            terminal_height: height,
            presentation,
            visible: false,
            focus: ReviewFocus::Tree,
            hidden_focus: None,
            expansion: BTreeSet::new(),
            tree_cursor: 0,
            active_file: None,
            source_anchor: None,
            hunk_cursor: 0,
            vertical_row: 0,
            horizontal_column: 0,
            compact_tab: CompactTab::Tree,
            search_query: String::new(),
            search_scope: SearchScope::All,
            search_ordinal: 0,
            search_editor: SearchEdit::default(),
            decisions: BTreeMap::new(),
            degradation,
            pending_reload: None,
            reload_generation: 0,
            page_rows: page_rows.max(1),
        }
    }

    // -- accessors ---------------------------------------------------------

    pub const fn source_revision(&self) -> u64 {
        self.source_revision
    }

    pub fn artifact_identity(&self) -> &str {
        &self.artifact_identity
    }

    pub const fn presentation(&self) -> ReviewPresentation {
        self.presentation
    }

    pub const fn terminal(&self) -> (usize, usize) {
        (self.terminal_width, self.terminal_height)
    }

    pub const fn visible(&self) -> bool {
        self.visible
    }

    pub const fn focus(&self) -> ReviewFocus {
        self.focus
    }

    pub const fn hidden_focus(&self) -> Option<ReviewFocus> {
        self.hidden_focus
    }

    pub const fn expansion(&self) -> &BTreeSet<RepoPath> {
        &self.expansion
    }

    pub const fn tree_cursor(&self) -> usize {
        self.tree_cursor
    }

    pub const fn active_file(&self) -> Option<&RepoPath> {
        self.active_file.as_ref()
    }

    pub const fn source_anchor(&self) -> Option<&SourceAnchor> {
        self.source_anchor.as_ref()
    }

    pub const fn hunk_cursor(&self) -> usize {
        self.hunk_cursor
    }

    pub const fn vertical_row(&self) -> usize {
        self.vertical_row
    }

    pub const fn horizontal_column(&self) -> usize {
        self.horizontal_column
    }

    pub const fn compact_tab(&self) -> CompactTab {
        self.compact_tab
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub const fn search_scope(&self) -> SearchScope {
        self.search_scope
    }

    pub const fn search_ordinal(&self) -> u64 {
        self.search_ordinal
    }

    pub const fn search_editor(&self) -> &SearchEdit {
        &self.search_editor
    }

    pub const fn search_editor_mut(&mut self) -> &mut SearchEdit {
        &mut self.search_editor
    }

    pub const fn decisions(&self) -> &BTreeMap<HunkAnchor, HunkDecision> {
        &self.decisions
    }

    pub const fn degradation(&self) -> Option<&ModelDegradation> {
        self.degradation.as_ref()
    }

    pub const fn pending_reload(&self) -> Option<(u64, u64)> {
        self.pending_reload
    }

    // -- projections -------------------------------------------------------

    pub fn visible_tree_rows(&self) -> Vec<TreeRow> {
        let query = match self.search_scope {
            SearchScope::Tree | SearchScope::All if !self.search_query.is_empty() => {
                Some(self.search_query.as_str())
            }
            _ => None,
        };
        project_tree_rows(&self.files, &self.expansion, query).unwrap_or_default()
    }

    pub fn all_tree_rows(&self) -> Vec<TreeRow> {
        project_tree_rows(&self.files, &self.expansion, Some("")).unwrap_or_default()
    }

    pub fn tree_match_count(&self) -> usize {
        tree_match_count(&self.files, &self.search_query)
    }

    pub fn active_file_patch(&self) -> Option<&TypedFilePatch> {
        self.active_file.as_ref().and_then(|path| {
            self.files
                .iter()
                .find(|file| display_path(file).ok() == Some(path))
        })
    }

    /// Controller-facing hunk anchors for the active file.
    pub fn active_hunk_anchors(&self) -> Result<Vec<HunkAnchor>, ModelError> {
        self.active_file_patch().map_or_else(
            || Ok(Vec::new()),
            |file| file_hunk_anchors(&self.artifact_identity, file),
        )
    }

    /// Model-facing canonical hunk anchors for the active file.
    pub fn active_canonical_hunks(&self) -> Vec<CanonicalHunkAnchor> {
        self.active_file_patch()
            .and_then(|file| file_canonical_hunks(&self.artifact_identity, file).ok())
            .unwrap_or_default()
    }

    pub fn project_active_diff(&self) -> Vec<ModelDiffRow> {
        self.active_file_patch()
            .and_then(|file| project_file_diff(&self.artifact_identity, file, &self.decisions).ok())
            .unwrap_or_default()
    }

    pub fn search_targets(&self) -> Vec<SearchTarget> {
        if self.search_query.is_empty() {
            return Vec::new();
        }
        let mut targets = Vec::new();
        if matches!(self.search_scope, SearchScope::Tree | SearchScope::All) {
            for file in &self.files {
                if let Ok(path) = display_path(file)
                    && path.as_str().contains(&self.search_query)
                {
                    targets.push(SearchTarget::Tree { path: path.clone() });
                }
            }
        }
        if matches!(self.search_scope, SearchScope::Diff | SearchScope::All) {
            for file in &self.files {
                let Ok(path) = display_path(file) else {
                    continue;
                };
                let Ok(rows) = project_file_diff(&self.artifact_identity, file, &self.decisions)
                else {
                    continue;
                };
                for (row, item) in rows.iter().enumerate() {
                    if diff_row_matches(item, &self.search_query) {
                        targets.push(SearchTarget::Diff {
                            path: path.clone(),
                            row,
                        });
                    }
                }
            }
        }
        targets
    }

    pub fn navigate_search_target(&mut self) {
        let targets = self.search_targets();
        let Some(target) = usize::try_from(self.search_ordinal)
            .ok()
            .and_then(|index| targets.get(index))
            .cloned()
        else {
            return;
        };
        match target {
            SearchTarget::Tree { path } => {
                if let Some(index) = self
                    .visible_tree_rows()
                    .iter()
                    .position(|row| row.path == path)
                {
                    self.tree_cursor = index;
                }
                self.focus = ReviewFocus::Tree;
                if self.presentation == ReviewPresentation::Compact {
                    self.compact_tab = CompactTab::Tree;
                }
            }
            SearchTarget::Diff { path, row } => {
                self.active_file = Some(path);
                self.focus = ReviewFocus::Diff;
                if self.presentation == ReviewPresentation::Compact {
                    self.compact_tab = CompactTab::Diff;
                }
                self.vertical_row = row;
                let rows = self.project_active_diff();
                let through_target = rows
                    .get(..=row.min(rows.len().saturating_sub(1)))
                    .unwrap_or(&[]);
                if let Some((anchor, hunk_cursor)) = through_target
                    .iter()
                    .rev()
                    .find_map(|item| match item {
                        ModelDiffRow::HunkHeader { anchor, .. } => Some(anchor),
                        _ => None,
                    })
                    .and_then(|anchor| {
                        CanonicalHunkAnchor::parse(anchor)
                            .ok()
                            .map(|canonical| (canonical, anchor.clone()))
                    })
                    .and_then(|(canonical, spelling)| {
                        self.active_canonical_hunks()
                            .iter()
                            .position(|candidate| candidate.spelling() == spelling)
                            .map(|index| (canonical, index))
                    })
                {
                    self.source_anchor = Some(SourceAnchor::Hunk(anchor));
                    self.hunk_cursor = hunk_cursor;
                }
            }
        }
    }

    /// Typed pane availability; `StatusOnly` reports why panes are unavailable.
    pub fn panes(&self) -> PaneAvailability {
        let unavailable = PaneState::Unavailable(self.degradation.as_ref().map_or_else(
            || PaneReason::BelowPresentationThreshold {
                width: self.terminal_width,
                height: self.terminal_height,
            },
            |reason| PaneReason::ModelDegradation(reason.clone()),
        ));
        match self.presentation {
            ReviewPresentation::StatusOnly => PaneAvailability {
                tree: unavailable.clone(),
                diff: unavailable.clone(),
                review: unavailable,
            },
            ReviewPresentation::Compact => PaneAvailability {
                tree: self.compact_tab_state(CompactTab::Tree),
                diff: self.compact_tab_state(CompactTab::Diff),
                review: self.compact_tab_state(CompactTab::Review),
            },
            ReviewPresentation::Unified => PaneAvailability {
                tree: PaneState::Available,
                diff: PaneState::Available,
                review: PaneState::Unavailable(PaneReason::RequiresUnified),
            },
        }
    }

    pub fn compact_tab_state(&self, tab: CompactTab) -> PaneState {
        if self.compact_tab == tab {
            PaneState::Available
        } else {
            PaneState::Unavailable(PaneReason::RequiresCompactTab(tab))
        }
    }

    /// Identities visible in every presentation, including `StatusOnly`.
    pub fn status_header(&self) -> StatusHeader {
        StatusHeader {
            base: revision_label(&self.comparison.base),
            target: revision_label(&self.comparison.target),
            artifact: self.artifact_identity.clone(),
            changed_files: self.files.len(),
            decisions: self.decisions.len(),
        }
    }

    // -- availability ------------------------------------------------------

    pub fn interactive(&self) -> bool {
        self.visible && self.presentation != ReviewPresentation::StatusOnly
    }

    pub fn tree_available(&self) -> bool {
        self.interactive()
            && self.focus == ReviewFocus::Tree
            && (self.presentation != ReviewPresentation::Compact
                || self.compact_tab == CompactTab::Tree)
    }

    pub fn diff_available(&self) -> bool {
        self.interactive()
            && self.focus == ReviewFocus::Diff
            && self
                .active_hunk_anchors()
                .is_ok_and(|anchors| !anchors.is_empty())
            && (self.presentation != ReviewPresentation::Compact
                || self.compact_tab == CompactTab::Diff)
    }

    pub fn compact_available(&self) -> bool {
        self.visible && self.presentation == ReviewPresentation::Compact
    }
}
