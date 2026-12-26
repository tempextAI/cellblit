use std::io::IsTerminal;
use std::sync::Arc;
use std::sync::mpsc::{self, TryRecvError};
use std::thread;

use super::actions::{
    ActionArguments, ActionController, ActionInvocation, CompactTab, ControllerProjection,
    ReloadActionResult, ReviewCommand, ReviewCompletion, ReviewFocus, ReviewPresentation,
};
use super::input::{focus_label, presentation_label};
use super::model;
use super::model::{ModelError, ReviewModel, TreeRowKind, ValidatedReload};
use super::screen::{PendingReload, ReadyReview, ReviewFallback};
use super::source::{
    CancellationToken, InvocationId, ReloadCandidate, RepoPath, ReviewComparisonV1,
    ReviewRevisionV1, ReviewSourceError, ReviewSourceProvider, ReviewSourceRequestV1, WorkspaceId,
    accept_reload,
};
use super::{REVIEW_SOURCE_LIMITS, ReviewScreen, ReviewScreenError};

impl ReviewScreen {
    pub fn dispatch(
        &mut self,
        action_id: &'static str,
        arguments: ActionArguments,
    ) -> Result<ReviewCompletion, ReviewScreenError> {
        let invocation_id = self.take_invocation_id()?;
        let (completion, reload) = {
            let ready = self.ready.as_mut().ok_or(ReviewScreenError::InvalidState)?;
            let invocation = ActionInvocation::new(
                invocation_id,
                action_id,
                ready.model.source_revision(),
                arguments,
            )?;
            let mut next_controller = ready.controller.clone();
            let outcome = next_controller.dispatch(&invocation)?;
            let mut next_model = ready.model.clone();
            let completion = next_model.apply(&outcome.command)?;
            let reload = match &completion {
                ReviewCompletion::ReloadRequested {
                    invocation_id,
                    generation,
                    ..
                } => Some((*invocation_id, *generation, next_model.source_revision())),
                _ => None,
            };
            ready.controller = next_controller;
            ready.model = next_model;
            sync_controller_from_model(ready)?;
            (completion, reload)
        };
        if let Some((invocation_id, generation, expected_revision)) = reload {
            self.start_source_reload(invocation_id, generation, expected_revision)?;
        }
        Ok(completion)
    }

    /// Starts the source load on a worker thread and returns at once.
    pub fn start_source_reload(
        &mut self,
        invocation_id: u64,
        generation: u64,
        expected_revision: u64,
    ) -> Result<(), ReviewScreenError> {
        let source_invocation = InvocationId::new(invocation_id)?;
        let ready = self.ready.as_ref().ok_or(ReviewScreenError::InvalidState)?;
        let request = source_request(
            ready.workspace_id.clone(),
            source_invocation,
            expected_revision,
        );
        let cancellation = request.cancellation.clone();
        let provider = Arc::clone(&ready.provider);
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::spawn(move || {
            // The receiver is gone when the screen was dropped; nothing waits.
            if sender.send(provider.load(&request)).is_err() {
                // The screen no longer needs the completed load.
            }
        });
        self.pending_reload = Some(PendingReload {
            invocation_id,
            generation,
            expected_revision,
            cancellation,
            receiver,
        });
        Ok(())
    }

    /// Applies a finished reload. Call once per frame; returns true when a
    /// reload result was applied and the surface needs a redraw.
    pub fn poll_reload(&mut self) -> bool {
        let Some(pending) = self.pending_reload.as_ref() else {
            return false;
        };
        let received = match pending.receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err(ReviewSourceError::Cancelled),
        };
        let Some(pending) = self.pending_reload.take() else {
            return false;
        };
        if self
            .complete_source_reload(
                pending.invocation_id,
                pending.generation,
                pending.expected_revision,
                received,
            )
            .is_err()
        {
            self.fallback = Some(ReviewFallback::SourceReload);
        }
        self.state_marker("review.source-reload-complete");
        true
    }

    pub fn complete_source_reload(
        &mut self,
        invocation_id: u64,
        generation: u64,
        expected_revision: u64,
        received: Result<ReloadCandidate, ReviewSourceError>,
    ) -> Result<(), ReviewScreenError> {
        let source_invocation = InvocationId::new(invocation_id)?;
        let load_result = {
            let ready = self.ready.as_ref().ok_or(ReviewScreenError::InvalidState)?;
            received.and_then(|candidate| {
                accept_reload(
                    Some(&ready.artifact),
                    source_invocation,
                    &candidate,
                    REVIEW_SOURCE_LIMITS,
                )
            })
        };

        match load_result {
            Ok(artifact) => {
                let validated = ValidatedReload::from_artifact(&artifact);
                let ready = self.ready.as_mut().ok_or(ReviewScreenError::InvalidState)?;
                let previous = ReloadRestore::capture(&ready.model);
                complete_reload_pair(
                    ready,
                    invocation_id,
                    generation,
                    expected_revision,
                    Some(validated),
                )?;
                ready.artifact = artifact;
                previous.replay(&mut ready.model);
                sync_controller_from_model(ready)?;
                self.fallback = None;
            }
            Err(_error) => {
                let ready = self.ready.as_mut().ok_or(ReviewScreenError::InvalidState)?;
                complete_reload_pair(ready, invocation_id, generation, expected_revision, None)?;
                self.fallback = Some(ReviewFallback::SourceReload);
            }
        }
        Ok(())
    }

    pub fn take_invocation_id(&mut self) -> Result<u64, ReviewScreenError> {
        let current = self.next_invocation_id;
        self.next_invocation_id = current
            .checked_add(1)
            .ok_or(ReviewScreenError::InvocationOverflow)?;
        Ok(current)
    }

    pub fn state_marker(&self, reason: &str) {
        if std::io::stderr().is_terminal() {
            return;
        }
        let (presentation, focus, revision) =
            self.ready
                .as_ref()
                .map_or(("status-only", "tree", 0), |ready| {
                    (
                        presentation_label(ready.model.presentation()),
                        focus_label(ready.model.focus()),
                        ready.model.source_revision(),
                    )
                });
        eprintln!(
            "REVIEW_V1_STATE reason={reason} valid={} visible={} presentation={presentation} focus={focus} source_revision={revision} search_editing={}",
            self.valid_artifact(),
            self.visible(),
            self.search_editing
        );
    }
}

pub(super) fn source_request(
    workspace_id: WorkspaceId,
    invocation_id: InvocationId,
    expected_source_revision: u64,
) -> ReviewSourceRequestV1 {
    ReviewSourceRequestV1 {
        workspace_id,
        comparison: ReviewComparisonV1 {
            base: ReviewRevisionV1::GitObject("HEAD".to_owned()),
            target: ReviewRevisionV1::WorkingTree,
        },
        limits: REVIEW_SOURCE_LIMITS,
        invocation_id,
        cancellation: CancellationToken::default(),
        expected_source_revision,
    }
}

pub(super) fn controller_from_model(model: &ReviewModel, page_rows: usize) -> ActionController {
    ActionController::from_model_projection(
        model.source_revision(),
        model.presentation(),
        model
            .visible_tree_rows()
            .into_iter()
            .map(|row| row.path)
            .collect(),
        model.active_hunk_anchors().unwrap_or_default(),
        page_rows,
    )
}

/// The view state a successful reload puts back, where the new artifact can
/// still represent it.
///
/// The model resets its derived state on a reload swap; this replays the
/// representable part through ordinary model commands, so every step passes
/// the model's own checks, and a step that no longer applies (a folder or
/// file that is gone) is skipped. Folders, the open file, the tree cursor
/// (by path), the hunk position (by index; hunk anchors carry the artifact
/// identity), focus, the compact tab and the diff scroll are restored.
/// Decisions are not: they name hunks of the previous artifact.
struct ReloadRestore {
    expansion: Vec<RepoPath>,
    active_file: Option<RepoPath>,
    cursor_path: Option<RepoPath>,
    hunk_cursor: usize,
    focus: ReviewFocus,
    compact_tab: CompactTab,
    diff_row: Option<usize>,
}

impl ReloadRestore {
    fn capture(model: &ReviewModel) -> Self {
        Self {
            expansion: model.expansion().iter().cloned().collect(),
            active_file: model.active_file().cloned(),
            cursor_path: model
                .visible_tree_rows()
                .get(model.tree_cursor())
                .map(|row| row.path.clone()),
            hunk_cursor: model.hunk_cursor(),
            focus: model.focus(),
            compact_tab: model.compact_tab(),
            diff_row: (model.focus() == ReviewFocus::Diff).then(|| model.vertical_row()),
        }
    }

    /// Apply `command` to a copy and keep the copy only when it succeeds.
    fn step(model: &mut ReviewModel, command: &ReviewCommand) -> bool {
        let mut next = model.clone();
        if next.apply(command).is_ok() {
            *model = next;
            true
        } else {
            false
        }
    }

    fn replay(&self, model: &mut ReviewModel) {
        Self::step(model, &ReviewCommand::Focus(ReviewFocus::Tree));
        // Parents sort before their children, so each folder is visible by
        // the time it is expanded.
        for path in &self.expansion {
            let collapsed = model.visible_tree_rows().iter().any(|row| {
                row.path == *path && row.kind == TreeRowKind::Directory { expanded: false }
            });
            if collapsed {
                Self::step(
                    model,
                    &ReviewCommand::TreeToggle {
                        path: Some(path.clone()),
                    },
                );
            }
        }
        if let Some(file) = &self.active_file
            && Self::step(
                model,
                &ReviewCommand::TreeOpen {
                    path: Some(file.clone()),
                },
            )
        {
            for _ in 0..self.hunk_cursor {
                if !Self::step(model, &ReviewCommand::DiffHunkMove { delta: 1 }) {
                    break;
                }
            }
            Self::step(model, &ReviewCommand::Focus(ReviewFocus::Tree));
        }
        if let Some(path) = &self.cursor_path
            && let Some(target) = model
                .visible_tree_rows()
                .iter()
                .position(|row| row.path == *path)
        {
            let current = model.tree_cursor();
            let delta: i8 = if target > current { 1 } else { -1 };
            for _ in 0..target.abs_diff(current) {
                if !Self::step(
                    model,
                    &ReviewCommand::TreeMove {
                        delta,
                        extend_selection: false,
                    },
                ) {
                    break;
                }
            }
        }
        Self::step(model, &ReviewCommand::Focus(self.focus));
        if model.presentation() == ReviewPresentation::Compact
            && self.compact_tab == CompactTab::Review
        {
            Self::step(model, &ReviewCommand::CompactTabSet(CompactTab::Review));
        }
        if let Some(row) = self.diff_row
            && model.focus() == ReviewFocus::Diff
        {
            let delta = i64::try_from(row)
                .unwrap_or(i64::MAX)
                .saturating_sub(i64::try_from(model.vertical_row()).unwrap_or(0));
            if delta != 0 {
                Self::step(model, &ReviewCommand::Scroll { rows: delta });
            }
        }
    }
}

pub(super) fn sync_controller_from_model(ready: &mut ReadyReview) -> Result<(), ModelError> {
    let tree_paths = ready
        .model
        .visible_tree_rows()
        .into_iter()
        .map(|row| row.path)
        .collect();
    let hunks = ready.model.active_hunk_anchors()?;
    ready.controller.refresh_source_projection(
        tree_paths,
        hunks,
        ControllerProjection {
            focus: ready.model.focus(),
            tree_cursor: ready.model.tree_cursor(),
            active_path: ready.model.active_file().cloned(),
            search_query: ready.model.search_query().to_owned(),
            search_scope: ready.model.search_scope(),
            search_ordinal: ready.model.search_ordinal(),
            hunk_cursor: ready.model.hunk_cursor(),
            vertical_row: ready.model.vertical_row(),
            compact_tab: ready.model.compact_tab(),
        },
    );
    Ok(())
}

pub(super) fn complete_reload_pair(
    ready: &mut ReadyReview,
    invocation_id: u64,
    generation: u64,
    expected_source_revision: u64,
    validated: Option<ValidatedReload>,
) -> Result<(), ReviewScreenError> {
    let resulting_source_revision = validated
        .clone()
        .map(|candidate| {
            let mut probe = ready.model.clone();
            probe
                .complete_reload(model::ReloadOutcome {
                    invocation_id,
                    generation,
                    expected_source_revision,
                    validated: Some(candidate),
                })
                .map(|_| probe.source_revision())
        })
        .transpose()?;
    let mut next_controller = ready.controller.clone();
    next_controller.complete_reload(ReloadActionResult {
        invocation_id,
        generation,
        expected_source_revision,
        resulting_source_revision,
    })?;
    let mut next_model = ready.model.clone();
    next_model.complete_reload(model::ReloadOutcome {
        invocation_id,
        generation,
        expected_source_revision,
        validated,
    })?;
    ready.controller = next_controller;
    ready.model = next_model;
    Ok(())
}
