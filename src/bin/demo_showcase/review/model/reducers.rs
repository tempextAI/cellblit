use cellblit::unicode::graphemes;

use super::super::actions::ReloadScope;
use super::super::source::RepoPath;
use super::{
    ActionKind, CompactTab, HunkAnchor, HunkDecision, MAX_SEARCH_BYTES, MAX_SEARCH_GRAPHEMES,
    ModelDiffRow, ModelError, ReloadOutcome, ReviewCommand, ReviewCompletion, ReviewFocus,
    ReviewModel, ReviewPresentation, SearchEdit, SearchScope, SourceAnchor, TreeRowKind,
    ValidatedReload, file_hunk_anchors, find_degradation, move_bounded, next_compact_tab,
    previous_compact_tab, resolve_presentation, sort_files, validate_artifact_identity,
    validate_comparison,
};

impl ReviewModel {
    pub fn apply(&mut self, command: &ReviewCommand) -> Result<ReviewCompletion, ModelError> {
        match command {
            ReviewCommand::Toggle
            | ReviewCommand::Close
            | ReviewCommand::Focus(_)
            | ReviewCommand::CompactTabMove { .. }
            | ReviewCommand::CompactTabSet(_) => self.apply_surface_command(command),
            ReviewCommand::TreeMove { .. }
            | ReviewCommand::TreeToggle { .. }
            | ReviewCommand::TreeOpen { .. } => self.apply_tree_command(command),
            ReviewCommand::Search { .. } | ReviewCommand::SearchMove { .. } => {
                self.apply_search_command(command)
            }
            ReviewCommand::DiffHunkMove { .. }
            | ReviewCommand::Scroll { .. }
            | ReviewCommand::Page { .. } => self.apply_viewport_command(command),
            ReviewCommand::DecideHunk { .. }
            | ReviewCommand::ClearHunkDecision { .. }
            | ReviewCommand::ReloadSource { .. } => self.apply_review_state_command(command),
        }
    }

    fn apply_surface_command(
        &mut self,
        command: &ReviewCommand,
    ) -> Result<ReviewCompletion, ModelError> {
        match command {
            ReviewCommand::Toggle => Ok(self.apply_toggle()),
            ReviewCommand::Close => self.apply_close(command.kind()),
            ReviewCommand::Focus(focus) => self.apply_focus(*focus, command.kind()),
            ReviewCommand::CompactTabMove { delta } => {
                self.apply_compact_tab_move(*delta, command.kind())
            }
            ReviewCommand::CompactTabSet(tab) => self.apply_compact_tab_set(*tab, command.kind()),
            _ => Err(ModelError::Unavailable(command.kind())),
        }
    }

    const fn apply_toggle(&mut self) -> ReviewCompletion {
        self.visible = !self.visible;
        if self.visible {
            ReviewCompletion::SurfaceShown
        } else {
            ReviewCompletion::SurfaceHidden
        }
    }

    const fn apply_close(&mut self, kind: ActionKind) -> Result<ReviewCompletion, ModelError> {
        if !self.visible {
            return Err(ModelError::Unavailable(kind));
        }
        self.visible = false;
        Ok(ReviewCompletion::SurfaceHidden)
    }

    fn apply_focus(
        &mut self,
        focus: ReviewFocus,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.visible {
            return Err(ModelError::Unavailable(kind));
        }
        self.focus = focus;
        if self.presentation == ReviewPresentation::Compact {
            self.compact_tab = match focus {
                ReviewFocus::Tree => CompactTab::Tree,
                ReviewFocus::Diff => CompactTab::Diff,
            };
        }
        self.clamp_vertical_row();
        Ok(ReviewCompletion::FocusChanged(focus))
    }

    fn apply_compact_tab_move(
        &mut self,
        delta: i8,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.compact_available() {
            return Err(ModelError::Unavailable(kind));
        }
        self.compact_tab = if delta > 0 {
            next_compact_tab(self.compact_tab)
        } else {
            previous_compact_tab(self.compact_tab)
        };
        self.sync_focus_to_compact_tab();
        Ok(ReviewCompletion::CompactTabChanged(self.compact_tab))
    }

    fn apply_compact_tab_set(
        &mut self,
        tab: CompactTab,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.compact_available() {
            return Err(ModelError::Unavailable(kind));
        }
        self.compact_tab = tab;
        self.sync_focus_to_compact_tab();
        Ok(ReviewCompletion::CompactTabChanged(tab))
    }

    fn apply_tree_command(
        &mut self,
        command: &ReviewCommand,
    ) -> Result<ReviewCompletion, ModelError> {
        match command {
            ReviewCommand::TreeMove { delta, .. } => self.apply_tree_move(*delta, command.kind()),
            ReviewCommand::TreeToggle { path } => {
                self.apply_tree_toggle(path.as_ref(), command.kind())
            }
            ReviewCommand::TreeOpen { path } => self.apply_tree_open(path.as_ref(), command.kind()),
            _ => Err(ModelError::Unavailable(command.kind())),
        }
    }

    fn apply_tree_move(
        &mut self,
        delta: i8,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.tree_available() {
            return Err(ModelError::Unavailable(kind));
        }
        let rows = self.visible_tree_rows();
        self.tree_cursor = move_bounded(self.tree_cursor, rows.len(), delta);
        Ok(ReviewCompletion::TreeChanged {
            cursor: self.tree_cursor,
        })
    }

    fn apply_tree_toggle(
        &mut self,
        path: Option<&RepoPath>,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.tree_available() {
            return Err(ModelError::Unavailable(kind));
        }
        let selected = self.selected_tree_path(path, kind)?;
        let is_directory = self
            .all_tree_rows()
            .iter()
            .any(|row| row.path == selected && matches!(row.kind, TreeRowKind::Directory { .. }));
        if !is_directory {
            return Err(ModelError::InvalidPath);
        }
        if !self.expansion.remove(&selected) {
            self.expansion.insert(selected);
        }
        Ok(ReviewCompletion::TreeChanged {
            cursor: self.tree_cursor,
        })
    }

    fn apply_tree_open(
        &mut self,
        path: Option<&RepoPath>,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.tree_available() {
            return Err(ModelError::Unavailable(kind));
        }
        let selected = self.selected_tree_path(path, kind)?;
        let is_file = self
            .all_tree_rows()
            .iter()
            .any(|row| row.path == selected && matches!(row.kind, TreeRowKind::File { .. }));
        if !is_file {
            return Err(ModelError::InvalidPath);
        }
        self.active_file = Some(selected.clone());
        self.focus = ReviewFocus::Diff;
        if self.presentation == ReviewPresentation::Compact {
            self.compact_tab = CompactTab::Diff;
        }
        self.hunk_cursor = 0;
        self.vertical_row = 0;
        self.align_anchor_to_hunk_cursor();
        Ok(ReviewCompletion::ActiveFileChanged(selected))
    }

    fn apply_search_command(
        &mut self,
        command: &ReviewCommand,
    ) -> Result<ReviewCompletion, ModelError> {
        match command {
            ReviewCommand::Search { query, scope } => {
                self.apply_search(query, *scope, command.kind())
            }
            ReviewCommand::SearchMove { delta } => self.apply_search_move(*delta, command.kind()),
            _ => Err(ModelError::Unavailable(command.kind())),
        }
    }

    fn apply_search(
        &mut self,
        query: &str,
        scope: SearchScope,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.interactive() {
            return Err(ModelError::Unavailable(kind));
        }
        if graphemes(query).count() > MAX_SEARCH_GRAPHEMES {
            return Err(ModelError::SearchBoundExceeded("graphemes"));
        }
        if query.len() > MAX_SEARCH_BYTES {
            return Err(ModelError::SearchBoundExceeded("bytes"));
        }
        query.clone_into(&mut self.search_query);
        self.search_scope = scope;
        self.search_ordinal = 0;
        self.navigate_search_target();
        Ok(ReviewCompletion::SearchChanged {
            query: query.to_owned(),
            scope,
        })
    }

    fn apply_search_move(
        &mut self,
        delta: i8,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.interactive() || self.search_query.is_empty() {
            return Err(ModelError::Unavailable(kind));
        }
        let count = self.search_targets().len();
        let current = usize::try_from(self.search_ordinal).unwrap_or(usize::MAX);
        let next = if delta > 0 {
            current.saturating_add(1).min(count.saturating_sub(1))
        } else {
            current.saturating_sub(1)
        };
        self.search_ordinal = u64::try_from(next).unwrap_or(u64::MAX);
        self.navigate_search_target();
        Ok(ReviewCompletion::SearchMoved {
            ordinal: self.search_ordinal,
        })
    }

    fn apply_viewport_command(
        &mut self,
        command: &ReviewCommand,
    ) -> Result<ReviewCompletion, ModelError> {
        match command {
            ReviewCommand::DiffHunkMove { delta } => {
                self.apply_diff_hunk_move(*delta, command.kind())
            }
            ReviewCommand::Scroll { rows } => self.apply_scroll(*rows, command.kind()),
            ReviewCommand::Page { pages } => self.apply_page(*pages, command.kind()),
            _ => Err(ModelError::Unavailable(command.kind())),
        }
    }

    fn apply_diff_hunk_move(
        &mut self,
        delta: i8,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.diff_available() {
            return Err(ModelError::Unavailable(kind));
        }
        let hunks = self.active_hunk_anchors()?;
        self.hunk_cursor = move_bounded(self.hunk_cursor, hunks.len(), delta);
        self.align_anchor_to_hunk_cursor();
        Ok(ReviewCompletion::HunkChanged {
            cursor: self.hunk_cursor,
        })
    }

    fn apply_scroll(
        &mut self,
        rows: i64,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.interactive() {
            return Err(ModelError::Unavailable(kind));
        }
        Ok(self.scroll_by_rows(rows))
    }

    fn apply_page(&mut self, pages: i8, kind: ActionKind) -> Result<ReviewCompletion, ModelError> {
        if !self.interactive() {
            return Err(ModelError::Unavailable(kind));
        }
        let page =
            i64::try_from(self.page_rows).map_err(|_| ModelError::BoundExceeded("page rows"))?;
        let rows = page.saturating_mul(i64::from(pages));
        Ok(self.scroll_by_rows(rows))
    }

    fn scroll_by_rows(&mut self, rows: i64) -> ReviewCompletion {
        if rows < 0 {
            self.vertical_row = self
                .vertical_row
                .saturating_sub(rows.unsigned_abs() as usize);
        } else {
            self.vertical_row = self.vertical_row.saturating_add(rows as usize);
        }
        self.clamp_vertical_row();
        ReviewCompletion::ScrollChanged {
            row: self.vertical_row,
        }
    }

    fn apply_review_state_command(
        &mut self,
        command: &ReviewCommand,
    ) -> Result<ReviewCompletion, ModelError> {
        match command {
            ReviewCommand::DecideHunk { anchor, decision } => {
                self.apply_decide_hunk(anchor, *decision, command.kind())
            }
            ReviewCommand::ClearHunkDecision { anchor } => {
                self.apply_clear_hunk_decision(anchor, command.kind())
            }
            ReviewCommand::ReloadSource {
                invocation_id,
                scope,
            } => self.apply_reload_source(*invocation_id, *scope, command.kind()),
            _ => Err(ModelError::Unavailable(command.kind())),
        }
    }

    fn apply_decide_hunk(
        &mut self,
        anchor: &HunkAnchor,
        decision: HunkDecision,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.diff_available() {
            return Err(ModelError::Unavailable(kind));
        }
        if !self.require_hunk(anchor) {
            return Err(ModelError::InvalidAnchor);
        }
        self.decisions.insert(anchor.clone(), decision);
        Ok(ReviewCompletion::HunkDecisionRecorded {
            anchor: anchor.clone(),
            decision,
        })
    }

    fn apply_clear_hunk_decision(
        &mut self,
        anchor: &HunkAnchor,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.diff_available() {
            return Err(ModelError::Unavailable(kind));
        }
        if !self.require_hunk(anchor) {
            return Err(ModelError::InvalidAnchor);
        }
        self.decisions.remove(anchor);
        Ok(ReviewCompletion::HunkDecisionCleared {
            anchor: anchor.clone(),
        })
    }

    fn apply_reload_source(
        &mut self,
        invocation_id: u64,
        scope: ReloadScope,
        kind: ActionKind,
    ) -> Result<ReviewCompletion, ModelError> {
        if !self.visible {
            return Err(ModelError::Unavailable(kind));
        }
        if self.pending_reload.is_some() {
            return Err(ModelError::ReloadAlreadyPending);
        }
        self.reload_generation = self
            .reload_generation
            .checked_add(1)
            .ok_or(ModelError::BoundExceeded("reload generation"))?;
        self.pending_reload = Some((invocation_id, self.reload_generation));
        Ok(ReviewCompletion::ReloadRequested {
            invocation_id,
            generation: self.reload_generation,
            scope,
        })
    }

    pub fn selected_tree_path(
        &self,
        path: Option<&RepoPath>,
        kind: ActionKind,
    ) -> Result<RepoPath, ModelError> {
        let visible = self.visible_tree_rows();
        let all = self.all_tree_rows();
        let selected = path
            .cloned()
            .or_else(|| visible.get(self.tree_cursor).map(|row| row.path.clone()));
        let selected = selected.ok_or(ModelError::Unavailable(kind))?;
        if !all.iter().any(|row| row.path == selected) {
            return Err(ModelError::InvalidPath);
        }
        Ok(selected)
    }

    fn require_hunk(&self, anchor: &HunkAnchor) -> bool {
        self.files.iter().any(|file| {
            file_hunk_anchors(&self.artifact_identity, file)
                .is_ok_and(|anchors| anchors.contains(anchor))
        })
    }

    const fn sync_focus_to_compact_tab(&mut self) {
        match self.compact_tab {
            CompactTab::Tree => self.focus = ReviewFocus::Tree,
            CompactTab::Diff => self.focus = ReviewFocus::Diff,
            CompactTab::Review => {}
        }
    }

    fn projected_row_count(&self) -> usize {
        match self.focus {
            ReviewFocus::Tree => self.visible_tree_rows().len(),
            ReviewFocus::Diff => self.project_active_diff().len(),
        }
    }

    fn clamp_vertical_row(&mut self) {
        let max = self.projected_row_count().saturating_sub(1);
        self.vertical_row = self.vertical_row.min(max);
    }

    fn align_anchor_to_hunk_cursor(&mut self) {
        let anchors = self.active_canonical_hunks();
        if let Some(canonical) = anchors.get(self.hunk_cursor) {
            self.source_anchor = Some(SourceAnchor::Hunk(canonical.clone()));
            let spelling = canonical.spelling().to_owned();
            let rows = self.project_active_diff();
            if let Some(index) = rows.iter().position(|row| match row {
                ModelDiffRow::HunkHeader { anchor, .. } => *anchor == spelling,
                _ => false,
            }) {
                self.vertical_row = index;
            }
        }
    }

    pub const fn set_horizontal_column(&mut self, column: usize) {
        self.horizontal_column = column;
    }

    // -- resize and restoration -------------------------------------------

    pub fn resize(&mut self, width: usize, height: usize) {
        let next = self.degradation.as_ref().map_or_else(
            || resolve_presentation(width, height),
            |_| ReviewPresentation::StatusOnly,
        );
        if next == ReviewPresentation::StatusOnly
            && self.presentation != ReviewPresentation::StatusOnly
        {
            self.hidden_focus = Some(self.focus);
        }
        if self.presentation == ReviewPresentation::StatusOnly
            && next != ReviewPresentation::StatusOnly
        {
            self.focus = self.hidden_focus.take().unwrap_or(self.focus);
        }
        self.presentation = next;
        self.terminal_width = width;
        self.terminal_height = height;
        if next == ReviewPresentation::Compact {
            self.compact_tab = match self.focus {
                ReviewFocus::Tree => CompactTab::Tree,
                ReviewFocus::Diff => CompactTab::Diff,
            };
        }
        self.clamp_vertical_row();
    }

    // -- atomic reload -----------------------------------------------------

    pub fn complete_reload(
        &mut self,
        outcome: ReloadOutcome,
    ) -> Result<ReviewCompletion, ModelError> {
        if self.pending_reload != Some((outcome.invocation_id, outcome.generation)) {
            return Err(ModelError::UncorrelatedReload);
        }
        if outcome.expected_source_revision != self.source_revision {
            return Err(ModelError::StaleRevision {
                expected: outcome.expected_source_revision,
                actual: self.source_revision,
            });
        }
        let Some(validated) = outcome.validated else {
            self.pending_reload = None;
            return Ok(ReviewCompletion::ReloadFailed {
                source_revision: self.source_revision,
            });
        };
        let next = self
            .source_revision
            .checked_add(1)
            .ok_or(ModelError::InvalidReloadRevision)?;
        // Validate everything before the first mutation so every rejection
        // leaves the model byte-identical.
        let ValidatedReload {
            comparison,
            artifact_identity,
            files: candidate_files,
            source_revision,
        } = validated;
        validate_artifact_identity(&artifact_identity)?;
        validate_comparison(&comparison)?;
        if source_revision != next {
            return Err(ModelError::InvalidReloadRevision);
        }
        let files = sort_files(candidate_files)?;
        let degradation = find_degradation(&artifact_identity, &files);
        let presentation = degradation.as_ref().map_or_else(
            || resolve_presentation(self.terminal_width, self.terminal_height),
            |_| ReviewPresentation::StatusOnly,
        );
        // Atomic swap: no early return past this point.
        self.comparison = comparison;
        self.artifact_identity = artifact_identity;
        self.files = files;
        self.source_revision = next;
        self.expansion.clear();
        self.tree_cursor = 0;
        self.active_file = None;
        self.source_anchor = None;
        self.hunk_cursor = 0;
        self.vertical_row = 0;
        self.horizontal_column = 0;
        self.search_ordinal = 0;
        self.search_editor = SearchEdit {
            draft: self.search_query.clone(),
        };
        self.decisions.clear();
        self.degradation = degradation;
        self.presentation = presentation;
        if self.degradation.is_some() {
            self.hidden_focus = Some(self.focus);
        } else if let Some(focus) = self.hidden_focus.take() {
            self.focus = focus;
        }
        self.pending_reload = None;
        Ok(ReviewCompletion::ReloadCompleted {
            source_revision: next,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusHeader {
    pub base: String,
    pub target: String,
    pub artifact: String,
    pub changed_files: usize,
    pub decisions: usize,
}
