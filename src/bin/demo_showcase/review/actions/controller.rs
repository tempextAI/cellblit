use std::collections::{BTreeMap, BTreeSet};

use super::super::source::RepoPath;
use super::{
    ActionError, ActionInvocation, ActionKind, ActionRegistry, Availability, CompactTab,
    DispatchOutcome, HunkAnchor, HunkDecision, RegistryError, ReviewCommand, ReviewCompletion,
    ReviewFocus, ReviewPresentation, SearchScope, ValidatedArguments, build_command,
    validate_arguments,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerState {
    pub visible: bool,
    pub focus: ReviewFocus,
    pub presentation: ReviewPresentation,
    pub source_revision: u64,
    pub tree_cursor: usize,
    pub active_path: Option<RepoPath>,
    pub search_query: String,
    pub search_scope: SearchScope,
    pub search_ordinal: u64,
    pub hunk_cursor: usize,
    pub vertical_row: usize,
    pub compact_tab: CompactTab,
    pub decisions: BTreeMap<HunkAnchor, HunkDecision>,
    pending_reload: Option<ReloadCorrelation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReloadCorrelation {
    invocation_id: u64,
    generation: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionController {
    pub registry: ActionRegistry,
    pub state: ControllerState,
    pub tree_paths: Vec<RepoPath>,
    pub hunks: Vec<HunkAnchor>,
    pub expanded: BTreeSet<RepoPath>,
    pub reload_generation: u64,
    pub page_rows: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerProjection {
    pub focus: ReviewFocus,
    pub tree_cursor: usize,
    pub active_path: Option<RepoPath>,
    pub search_query: String,
    pub search_scope: SearchScope,
    pub search_ordinal: u64,
    pub hunk_cursor: usize,
    pub vertical_row: usize,
    pub compact_tab: CompactTab,
}

impl ActionController {
    pub fn new(
        source_revision: u64,
        presentation: ReviewPresentation,
        tree_paths: Vec<RepoPath>,
        hunks: Vec<HunkAnchor>,
        page_rows: usize,
    ) -> Result<Self, RegistryError> {
        Ok(Self {
            registry: ActionRegistry::new()?,
            state: ControllerState {
                visible: false,
                focus: ReviewFocus::Tree,
                presentation,
                source_revision,
                tree_cursor: 0,
                active_path: None,
                search_query: String::new(),
                search_scope: SearchScope::All,
                search_ordinal: 0,
                hunk_cursor: 0,
                vertical_row: 0,
                compact_tab: CompactTab::Tree,
                decisions: BTreeMap::new(),
                pending_reload: None,
            },
            tree_paths,
            hunks,
            expanded: BTreeSet::new(),
            reload_generation: 0,
            page_rows: page_rows.max(1),
        })
    }

    pub fn from_model_projection(
        source_revision: u64,
        presentation: ReviewPresentation,
        tree_paths: Vec<RepoPath>,
        hunks: Vec<HunkAnchor>,
        page_rows: usize,
    ) -> Self {
        Self {
            registry: ActionRegistry::known(),
            state: ControllerState {
                visible: false,
                focus: ReviewFocus::Tree,
                presentation,
                source_revision,
                tree_cursor: 0,
                active_path: None,
                search_query: String::new(),
                search_scope: SearchScope::All,
                search_ordinal: 0,
                hunk_cursor: 0,
                vertical_row: 0,
                compact_tab: CompactTab::Tree,
                decisions: BTreeMap::new(),
                pending_reload: None,
            },
            tree_paths,
            hunks,
            expanded: BTreeSet::new(),
            reload_generation: 0,
            page_rows: page_rows.max(1),
        }
    }

    pub const fn state(&self) -> &ControllerState {
        &self.state
    }

    pub fn resize(&mut self, presentation: ReviewPresentation, page_rows: usize) {
        self.state.presentation = presentation;
        self.page_rows = page_rows.max(1);
    }

    pub fn refresh_source_projection(
        &mut self,
        tree_paths: Vec<RepoPath>,
        hunks: Vec<HunkAnchor>,
        projection: ControllerProjection,
    ) {
        self.tree_paths = tree_paths;
        self.hunks = hunks;
        self.state.focus = projection.focus;
        self.state.tree_cursor = projection
            .tree_cursor
            .min(self.tree_paths.len().saturating_sub(1));
        self.state.active_path = projection.active_path;
        self.state.search_query = projection.search_query;
        self.state.search_scope = projection.search_scope;
        self.state.search_ordinal = projection.search_ordinal;
        self.state.hunk_cursor = projection
            .hunk_cursor
            .min(self.hunks.len().saturating_sub(1));
        self.state.vertical_row = projection.vertical_row;
        self.state.compact_tab = projection.compact_tab;
    }

    pub fn dispatch(
        &mut self,
        invocation: &ActionInvocation,
    ) -> Result<DispatchOutcome, ActionError> {
        let descriptor = self
            .registry
            .get(&invocation.action_id)
            .ok_or_else(|| ActionError::UnknownAction(invocation.action_id.clone()))?;
        let arguments = validate_arguments(descriptor.schema, &invocation.arguments)?;
        if invocation.expected_source_revision != self.state.source_revision {
            return Err(ActionError::StaleRevision {
                expected: invocation.expected_source_revision,
                actual: self.state.source_revision,
            });
        }
        if !self.available(descriptor.availability) {
            return Err(ActionError::Unavailable(descriptor.kind));
        }
        self.validate_contextual_arguments(descriptor.kind, &arguments)?;
        let command = build_command(descriptor.kind, arguments, invocation.invocation_id)?;
        let completion = self.apply(&command)?;
        Ok(DispatchOutcome {
            command,
            completion,
        })
    }

    pub fn complete_reload(
        &mut self,
        result: ReloadActionResult,
    ) -> Result<ReviewCompletion, ActionError> {
        if self.state.pending_reload
            != Some(ReloadCorrelation {
                invocation_id: result.invocation_id,
                generation: result.generation,
            })
        {
            return Err(ActionError::UncorrelatedReload);
        }
        if result.expected_source_revision != self.state.source_revision {
            return Err(ActionError::StaleRevision {
                expected: result.expected_source_revision,
                actual: self.state.source_revision,
            });
        }
        let Some(resulting_revision) = result.resulting_source_revision else {
            self.state.pending_reload = None;
            return Ok(ReviewCompletion::ReloadFailed {
                source_revision: self.state.source_revision,
            });
        };
        let next = self
            .state
            .source_revision
            .checked_add(1)
            .ok_or(ActionError::InvalidReloadRevision)?;
        if resulting_revision != next {
            return Err(ActionError::InvalidReloadRevision);
        }
        self.state.source_revision = resulting_revision;
        self.state.pending_reload = None;
        self.clear_source_state();
        Ok(ReviewCompletion::ReloadCompleted {
            source_revision: resulting_revision,
        })
    }

    pub fn available(&self, availability: Availability) -> bool {
        let interactive =
            self.state.visible && self.state.presentation != ReviewPresentation::StatusOnly;
        match availability {
            Availability::Always => true,
            Availability::Visible => self.state.visible,
            Availability::Interactive => interactive,
            Availability::Tree => {
                interactive
                    && self.state.focus == ReviewFocus::Tree
                    && (self.state.presentation != ReviewPresentation::Compact
                        || self.state.compact_tab == CompactTab::Tree)
            }
            Availability::Diff => {
                interactive
                    && self.state.focus == ReviewFocus::Diff
                    && !self.hunks.is_empty()
                    && (self.state.presentation != ReviewPresentation::Compact
                        || self.state.compact_tab == CompactTab::Diff)
            }
            Availability::Compact => {
                self.state.visible && self.state.presentation == ReviewPresentation::Compact
            }
            Availability::Search => interactive && !self.state.search_query.is_empty(),
        }
    }

    pub fn validate_contextual_arguments(
        &self,
        kind: ActionKind,
        arguments: &ValidatedArguments,
    ) -> Result<(), ActionError> {
        match arguments {
            ValidatedArguments::OptionalPath(path) => {
                self.selected_tree_path(path.as_ref(), kind)?;
            }
            ValidatedArguments::HunkAnchor(anchor) => self.require_hunk(anchor)?,
            _ => {}
        }
        Ok(())
    }

    pub fn apply(&mut self, command: &ReviewCommand) -> Result<ReviewCompletion, ActionError> {
        match command {
            ReviewCommand::Toggle => Ok(self.apply_toggle()),
            ReviewCommand::Close => {
                self.state.visible = false;
                Ok(ReviewCompletion::SurfaceHidden)
            }
            ReviewCommand::Focus(focus) => {
                self.state.focus = *focus;
                if self.state.presentation == ReviewPresentation::Compact {
                    self.state.compact_tab = match focus {
                        ReviewFocus::Tree => CompactTab::Tree,
                        ReviewFocus::Diff => CompactTab::Diff,
                    };
                }
                Ok(ReviewCompletion::FocusChanged(*focus))
            }
            ReviewCommand::TreeMove { delta, .. } => Ok(self.apply_tree_move(*delta)),
            ReviewCommand::TreeToggle { path } => self.apply_tree_toggle(path.as_ref()),
            ReviewCommand::TreeOpen { path } => self.apply_tree_open(path.as_ref()),
            ReviewCommand::Search { query, scope } => {
                self.state.search_query.clone_from(query);
                self.state.search_scope = *scope;
                self.state.search_ordinal = 0;
                Ok(ReviewCompletion::SearchChanged {
                    query: query.clone(),
                    scope: *scope,
                })
            }
            ReviewCommand::SearchMove { delta } => Ok(self.apply_search_move(*delta)),
            ReviewCommand::DiffHunkMove { delta } => Ok(self.apply_hunk_move(*delta)),
            ReviewCommand::Scroll { rows } => Ok(self.apply_scroll(*rows)),
            ReviewCommand::Page { pages } => {
                let rows = i64::try_from(self.page_rows)
                    .map_err(|_| ActionError::BoundExceeded("page rows"))?;
                Ok(self.apply_scroll(rows.saturating_mul(i64::from(*pages))))
            }
            ReviewCommand::CompactTabMove { delta } => {
                self.state.compact_tab = if *delta > 0 {
                    self.state.compact_tab.next()
                } else {
                    self.state.compact_tab.previous()
                };
                self.sync_focus_to_compact_tab();
                Ok(ReviewCompletion::CompactTabChanged(self.state.compact_tab))
            }
            ReviewCommand::CompactTabSet(tab) => {
                self.state.compact_tab = *tab;
                self.sync_focus_to_compact_tab();
                Ok(ReviewCompletion::CompactTabChanged(*tab))
            }
            ReviewCommand::DecideHunk { anchor, decision } => {
                self.require_hunk(anchor)?;
                self.state.decisions.insert(anchor.clone(), *decision);
                Ok(ReviewCompletion::HunkDecisionRecorded {
                    anchor: anchor.clone(),
                    decision: *decision,
                })
            }
            ReviewCommand::ClearHunkDecision { anchor } => {
                self.require_hunk(anchor)?;
                self.state.decisions.remove(anchor);
                Ok(ReviewCompletion::HunkDecisionCleared {
                    anchor: anchor.clone(),
                })
            }
            ReviewCommand::ReloadSource {
                invocation_id,
                scope,
            } => {
                if self.state.pending_reload.is_some() {
                    return Err(ActionError::ReloadAlreadyPending);
                }
                self.reload_generation = self
                    .reload_generation
                    .checked_add(1)
                    .ok_or(ActionError::BoundExceeded("reload generation"))?;
                self.state.pending_reload = Some(ReloadCorrelation {
                    invocation_id: *invocation_id,
                    generation: self.reload_generation,
                });
                Ok(ReviewCompletion::ReloadRequested {
                    invocation_id: *invocation_id,
                    generation: self.reload_generation,
                    scope: *scope,
                })
            }
        }
    }

    pub const fn apply_toggle(&mut self) -> ReviewCompletion {
        self.state.visible = !self.state.visible;
        if self.state.visible {
            ReviewCompletion::SurfaceShown
        } else {
            ReviewCompletion::SurfaceHidden
        }
    }

    pub fn apply_tree_move(&mut self, delta: i8) -> ReviewCompletion {
        self.state.tree_cursor = move_bounded(self.state.tree_cursor, self.tree_paths.len(), delta);
        ReviewCompletion::TreeChanged {
            cursor: self.state.tree_cursor,
        }
    }

    pub fn selected_tree_path(
        &self,
        path: Option<&RepoPath>,
        kind: ActionKind,
    ) -> Result<RepoPath, ActionError> {
        let selected = path
            .cloned()
            .or_else(|| self.tree_paths.get(self.state.tree_cursor).cloned());
        let selected = selected.ok_or(ActionError::Unavailable(kind))?;
        if !self.tree_paths.contains(&selected) {
            return Err(ActionError::InvalidArgument("path"));
        }
        Ok(selected)
    }

    pub fn apply_tree_toggle(
        &mut self,
        path: Option<&RepoPath>,
    ) -> Result<ReviewCompletion, ActionError> {
        let selected = self.selected_tree_path(path, ActionKind::TreeToggle)?;
        if !self.expanded.remove(&selected) {
            self.expanded.insert(selected);
        }
        Ok(ReviewCompletion::TreeChanged {
            cursor: self.state.tree_cursor,
        })
    }

    pub fn apply_tree_open(
        &mut self,
        path: Option<&RepoPath>,
    ) -> Result<ReviewCompletion, ActionError> {
        let selected = self.selected_tree_path(path, ActionKind::TreeOpen)?;
        self.state.active_path = Some(selected.clone());
        self.state.focus = ReviewFocus::Diff;
        if self.state.presentation == ReviewPresentation::Compact {
            self.state.compact_tab = CompactTab::Diff;
        }
        Ok(ReviewCompletion::ActiveFileChanged(selected))
    }

    pub const fn apply_search_move(&mut self, delta: i8) -> ReviewCompletion {
        self.state.search_ordinal = if delta > 0 {
            self.state.search_ordinal.saturating_add(1)
        } else {
            self.state.search_ordinal.saturating_sub(1)
        };
        ReviewCompletion::SearchMoved {
            ordinal: self.state.search_ordinal,
        }
    }

    pub fn apply_hunk_move(&mut self, delta: i8) -> ReviewCompletion {
        self.state.hunk_cursor = move_bounded(self.state.hunk_cursor, self.hunks.len(), delta);
        ReviewCompletion::HunkChanged {
            cursor: self.state.hunk_cursor,
        }
    }

    pub const fn apply_scroll(&mut self, rows: i64) -> ReviewCompletion {
        if rows < 0 {
            self.state.vertical_row = self
                .state
                .vertical_row
                .saturating_sub(rows.unsigned_abs() as usize);
        } else {
            self.state.vertical_row = self.state.vertical_row.saturating_add(rows as usize);
        }
        ReviewCompletion::ScrollChanged {
            row: self.state.vertical_row,
        }
    }

    pub fn require_hunk(&self, anchor: &HunkAnchor) -> Result<(), ActionError> {
        if self.hunks.contains(anchor) {
            Ok(())
        } else {
            Err(ActionError::InvalidArgument("anchor"))
        }
    }

    pub const fn sync_focus_to_compact_tab(&mut self) {
        match self.state.compact_tab {
            CompactTab::Tree => self.state.focus = ReviewFocus::Tree,
            CompactTab::Diff => self.state.focus = ReviewFocus::Diff,
            CompactTab::Review => {}
        }
    }

    pub fn clear_source_state(&mut self) {
        self.tree_paths.clear();
        self.hunks.clear();
        self.expanded.clear();
        self.state.tree_cursor = 0;
        self.state.active_path = None;
        self.state.search_ordinal = 0;
        self.state.hunk_cursor = 0;
        self.state.vertical_row = 0;
        self.state.decisions.clear();
    }
}

pub fn move_bounded(current: usize, len: usize, delta: i8) -> usize {
    if len == 0 {
        return 0;
    }
    if delta > 0 {
        current.saturating_add(1).min(len - 1)
    } else {
        current.saturating_sub(1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReloadActionResult {
    pub invocation_id: u64,
    pub generation: u64,
    pub expected_source_revision: u64,
    pub resulting_source_revision: Option<u64>,
}
