use super::{
    ActionKind, CompactTab, HunkAnchor, HunkDecision, IDENTITY, ModelDegradation, ModelError,
    PaneReason, PaneState, PatchStatus, ReloadOutcome, ReloadScope, ReviewCommand,
    ReviewComparisonV1, ReviewCompletion, ReviewFocus, ReviewModel, ReviewPresentation,
    ReviewRevisionV1, SearchEdit, SearchScope, TestResult, ValidatedReload, addition, comparison,
    context, ensure, file, file_hunk_anchors, hunk, model, path,
};

pub(super) fn navigation_reducers() -> TestResult {
    let mut subject = model(80, 20)?;
    assert_tree_and_diff_navigation(&mut subject)?;
    assert_scroll_and_horizontal_bounds(&mut subject)?;
    assert_compact_focus_sync()?;
    assert_directory_open_rejected()?;
    assert_hunk_decision_recording()?;
    Ok(())
}

fn assert_tree_and_diff_navigation(subject: &mut ReviewModel) -> TestResult {
    subject.apply(&ReviewCommand::TreeToggle {
        path: Some(path("src")?),
    })?;
    subject.apply(&ReviewCommand::TreeMove {
        delta: 1,
        extend_selection: false,
    })?;
    ensure(subject.tree_cursor() == 1, "tree move advances one row")?;
    subject.apply(&ReviewCommand::TreeMove {
        delta: -1,
        extend_selection: false,
    })?;
    subject.apply(&ReviewCommand::TreeMove {
        delta: -1,
        extend_selection: false,
    })?;
    ensure(subject.tree_cursor() == 0, "tree move saturates at zero")?;
    subject.apply(&ReviewCommand::TreeOpen {
        path: Some(path("src/lib/core.rs")?),
    })?;
    ensure(
        subject
            .active_file()
            .is_some_and(|active| active.as_str() == "src/lib/core.rs"),
        "tree open sets the active file",
    )?;
    ensure(
        subject.focus() == ReviewFocus::Diff,
        "tree open focuses the diff",
    )?;
    ensure(
        subject.source_anchor().is_some(),
        "opening a file with hunks aligns the source anchor",
    )?;
    subject.apply(&ReviewCommand::DiffHunkMove { delta: -1 })?;
    ensure(subject.hunk_cursor() == 0, "hunk move saturates at zero")?;
    Ok(())
}

fn assert_scroll_and_horizontal_bounds(subject: &mut ReviewModel) -> TestResult {
    // Scroll clamps to the projected diff length.
    let row_count = subject.project_active_diff().len();
    subject.apply(&ReviewCommand::Scroll { rows: 10_000 })?;
    ensure(
        subject.vertical_row() == row_count.saturating_sub(1),
        "scroll clamps to the last projected row",
    )?;
    subject.apply(&ReviewCommand::Scroll { rows: -1 })?;
    ensure(
        subject.vertical_row() == row_count.saturating_sub(2),
        "scroll up moves back one row",
    )?;
    subject.apply(&ReviewCommand::Page { pages: -9 })?;
    ensure(subject.vertical_row() == 0, "page up clamps to zero")?;
    subject.set_horizontal_column(7);
    ensure(subject.horizontal_column() == 7, "horizontal column stored")?;
    Ok(())
}

fn assert_compact_focus_sync() -> TestResult {
    // Focus and Compact tab stay synchronized.
    let mut compact = model(40, 12)?;
    compact.apply(&ReviewCommand::Focus(ReviewFocus::Diff))?;
    ensure(
        compact.compact_tab() == CompactTab::Diff,
        "focus sets the compact tab",
    )?;
    compact.apply(&ReviewCommand::CompactTabSet(CompactTab::Tree))?;
    ensure(compact.focus() == ReviewFocus::Tree, "tree tab sets focus")?;
    compact.apply(&ReviewCommand::CompactTabMove { delta: 1 })?;
    ensure(
        compact.compact_tab() == CompactTab::Diff,
        "tab move is cyclic forward",
    )?;
    compact.apply(&ReviewCommand::CompactTabSet(CompactTab::Review))?;
    ensure(
        compact.focus() == ReviewFocus::Diff,
        "review tab leaves the current focus unchanged",
    )?;
    Ok(())
}

fn assert_directory_open_rejected() -> TestResult {
    // Opening a directory is not a representable tree-open target.
    let mut dirs = model(80, 20)?;
    ensure(
        dirs.apply(&ReviewCommand::TreeOpen {
            path: Some(path("src")?),
        }) == Err(ModelError::InvalidPath),
        "directory open rejected",
    )?;
    ensure(
        dirs.active_file().is_none(),
        "directory open rejected without state change",
    )?;
    ensure(
        dirs.focus() == ReviewFocus::Tree,
        "focus unchanged by rejected open",
    )?;
    Ok(())
}

fn assert_hunk_decision_recording() -> TestResult {
    // Decisions are record-only and anchored.
    let mut recording = model(80, 20)?;
    recording.apply(&ReviewCommand::TreeOpen {
        path: Some(path("src/lib/core.rs")?),
    })?;
    let anchor = recording
        .active_hunk_anchors()?
        .first()
        .cloned()
        .ok_or("hunk anchor missing")?;
    recording.apply(&ReviewCommand::DecideHunk {
        anchor: anchor.clone(),
        decision: HunkDecision::RejectBasePreimage,
    })?;
    ensure(
        recording.decisions().get(&anchor) == Some(&HunkDecision::RejectBasePreimage),
        "decision recorded in memory only",
    )?;
    recording.apply(&ReviewCommand::ClearHunkDecision {
        anchor: anchor.clone(),
    })?;
    ensure(
        !recording.decisions().contains_key(&anchor),
        "decision cleared",
    )?;
    let invented = HunkAnchor::new(format!("prs1:h:{IDENTITY}:nope%2Ers:1:1:1:1"))?;
    ensure(
        recording
            .apply(&ReviewCommand::DecideHunk {
                anchor: invented,
                decision: HunkDecision::AcceptTargetPostimage,
            })
            .is_err(),
        "unknown anchor decision rejected",
    )?;
    Ok(())
}

pub(super) fn search_editor_contract() -> TestResult {
    let mut editor = SearchEdit::default();
    editor.insert("review")?;
    ensure(editor.draft() == "review", "insert appends")?;
    editor.backspace();
    ensure(editor.draft() == "revie", "backspace removes one grapheme")?;
    // Combining marks stay attached to their base grapheme.
    let mut accents = SearchEdit::default();
    accents.insert("e\u{301}")?;
    accents.insert("a")?;
    accents.backspace();
    ensure(
        accents.draft() == "e\u{301}",
        "backspace keeps the combining mark",
    )?;
    // Grapheme bound: 256 allowed, the 257th rejected.
    let mut bounded = SearchEdit::default();
    bounded.insert(&"a".repeat(200))?;
    bounded.insert(&"b".repeat(56))?;
    ensure(bounded.draft().len() == 256, "256 graphemes accepted")?;
    ensure(
        bounded.insert("c") == Err(ModelError::SearchBoundExceeded("graphemes")),
        "257th grapheme rejected",
    )?;
    // Byte bound: a single long cluster over 4096 bytes.
    let mut wide = SearchEdit::default();
    let long_cluster = format!("a{}", "\u{301}".repeat(2100));
    ensure(
        wide.insert(&long_cluster) == Err(ModelError::SearchBoundExceeded("bytes")),
        "cluster over the byte bound rejected",
    )?;
    ensure(
        wide.draft().is_empty(),
        "rejected insert leaves the draft empty",
    )?;
    // Submission targets review.search; escape cancels.
    let mut subject = model(80, 20)?;
    subject.search_editor_mut().insert("core")?;
    let (action_id, command) = subject.search_editor().submit(SearchScope::Tree)?;
    ensure(
        action_id == "review.search",
        "submission targets review.search",
    )?;
    subject.apply(&command)?;
    ensure(
        subject.search_query() == "core" && subject.search_scope() == SearchScope::Tree,
        "submission stores the query and scope",
    )?;
    subject.search_editor_mut().insert("x")?;
    let submitted_query = subject.search_query().to_owned();
    subject.search_editor_mut().cancel(&submitted_query);
    ensure(
        subject.search_editor().draft() == "core",
        "escape restores the submitted query",
    )?;
    // Next and previous navigate deterministic diff matches and remain
    // bounded at both ends.
    subject.apply(&ReviewCommand::Search {
        query: "body".to_owned(),
        scope: SearchScope::Diff,
    })?;
    ensure(
        subject
            .active_file()
            .is_some_and(|path| path.as_str() == "docs/new-guide.md")
            && subject.focus() == ReviewFocus::Diff,
        "submission selects the first diff match",
    )?;
    subject.apply(&ReviewCommand::SearchMove { delta: 1 })?;
    ensure(
        subject.search_ordinal() == 1
            && subject
                .active_file()
                .is_some_and(|path| path.as_str() == "src/new_name.rs"),
        "search next selects the second diff match",
    )?;
    subject.apply(&ReviewCommand::SearchMove { delta: 1 })?;
    ensure(subject.search_ordinal() == 1, "search next is bounded")?;
    subject.apply(&ReviewCommand::SearchMove { delta: -1 })?;
    subject.apply(&ReviewCommand::SearchMove { delta: -1 })?;
    ensure(
        subject.search_ordinal() == 0
            && subject
                .active_file()
                .is_some_and(|path| path.as_str() == "docs/new-guide.md"),
        "search previous selects the first match and is bounded",
    )?;
    Ok(())
}

pub(super) fn degradation_contract() -> TestResult {
    let long_path = "a".repeat(1_100);
    let files = vec![file(
        PatchStatus::Modified,
        Some(&long_path),
        Some(&long_path),
        false,
        vec![hunk(1, 1, 1, 1, vec![context("line")])],
    )?];
    let long_file = files.first().ok_or("long-path fixture missing")?;
    ensure(
        file_hunk_anchors(IDENTITY, long_file) == Err(ModelError::InvalidAnchor),
        "oversized anchor returns a typed error",
    )?;
    let mut subject = ReviewModel::new(comparison(), IDENTITY, files, 1, 180, 40, 10)?;
    let expected = ModelDegradation::AnchorTooLong {
        path: path(&long_path)?,
    };
    ensure(
        subject.degradation() == Some(&expected)
            && subject.presentation() == ReviewPresentation::StatusOnly,
        "unrepresentable anchor degrades the model to StatusOnly",
    )?;
    subject.resize(180, 40);
    ensure(
        subject.presentation() == ReviewPresentation::StatusOnly
            && subject.panes().tree
                == PaneState::Unavailable(PaneReason::ModelDegradation(expected)),
        "resize cannot bypass typed degradation",
    )?;
    Ok(())
}

pub(super) fn restoration_contract() -> TestResult {
    let mut subject = model(180, 40)?;
    subject.apply(&ReviewCommand::TreeToggle {
        path: Some(path("src")?),
    })?;
    subject.apply(&ReviewCommand::TreeOpen {
        path: Some(path("src/lib/core.rs")?),
    })?;
    subject.apply(&ReviewCommand::DiffHunkMove { delta: 1 })?;
    subject.apply(&ReviewCommand::Scroll { rows: 2 })?;
    subject.set_horizontal_column(5);
    let anchor_before = subject.source_anchor().cloned();
    let expansion_before = subject.expansion().clone();
    let decisions_before = subject.decisions().clone();
    let vertical_before = subject.vertical_row();
    let visible_snapshot = subject.clone();
    subject.apply(&ReviewCommand::Toggle)?;
    ensure(!subject.visible(), "toggle hides the model")?;
    subject.apply(&ReviewCommand::Toggle)?;
    ensure(
        subject == visible_snapshot,
        "hide and show preserve every semantic field",
    )?;
    // Fall back to StatusOnly: panes report the threshold reason and all
    // semantic state is retained.
    subject.resize(39, 12);
    ensure(
        subject.presentation() == ReviewPresentation::StatusOnly,
        "39x12 resolves to StatusOnly",
    )?;
    let panes = subject.panes();
    let reason = PaneReason::BelowPresentationThreshold {
        width: 39,
        height: 12,
    };
    ensure(
        panes.tree == PaneState::Unavailable(reason.clone())
            && panes.diff == PaneState::Unavailable(reason.clone())
            && panes.review == PaneState::Unavailable(reason),
        "StatusOnly reports why panes are unavailable",
    )?;
    ensure(
        matches!(
            subject.apply(&ReviewCommand::TreeMove {
                delta: 1,
                extend_selection: false
            }),
            Err(ModelError::Unavailable(ActionKind::TreeNext))
        ),
        "interactive commands rejected in StatusOnly",
    )?;
    ensure(
        subject.expansion() == &expansion_before,
        "expansion retained",
    )?;
    ensure(
        subject.source_anchor() == anchor_before.as_ref(),
        "anchor retained",
    )?;
    ensure(subject.vertical_row() == vertical_before, "scroll retained")?;
    ensure(
        subject.horizontal_column() == 5,
        "horizontal column retained",
    )?;
    ensure(
        subject.hidden_focus() == Some(ReviewFocus::Diff),
        "hidden focus recorded",
    )?;
    // Restore to Unified: the hidden focus returns and state survives.
    subject.resize(80, 20);
    ensure(
        subject.presentation() == ReviewPresentation::Unified,
        "80x20 restores Unified",
    )?;
    ensure(
        subject.focus() == ReviewFocus::Diff,
        "hidden focus restored",
    )?;
    ensure(
        subject.hidden_focus().is_none(),
        "hidden focus cleared after restore",
    )?;
    ensure(
        subject.source_anchor() == anchor_before.as_ref(),
        "anchor survives the cycle",
    )?;
    ensure(
        subject.decisions() == &decisions_before,
        "decisions survive the cycle",
    )?;
    // Compact keeps focus representable through tabs.
    subject.resize(40, 12);
    ensure(
        subject.compact_tab() == CompactTab::Diff,
        "compact maps diff focus to its tab",
    )?;
    let panes = subject.panes();
    ensure(
        panes.tree == PaneState::Unavailable(PaneReason::RequiresCompactTab(CompactTab::Tree)),
        "compact tree pane reports its tab requirement",
    )?;
    subject.resize(120, 30);
    ensure(
        subject.presentation() == ReviewPresentation::Unified,
        "larger sizes stay Unified",
    )?;
    ensure(
        subject.vertical_row() == vertical_before,
        "scroll survives repeated transitions",
    )?;
    Ok(())
}

pub(super) fn atomic_reload_contract() -> TestResult {
    let mut subject = model(80, 20)?;
    subject.apply(&ReviewCommand::TreeToggle {
        path: Some(path("src")?),
    })?;
    subject.apply(&ReviewCommand::TreeOpen {
        path: Some(path("src/lib/core.rs")?),
    })?;
    let anchor = subject
        .active_hunk_anchors()?
        .first()
        .cloned()
        .ok_or("hunk anchor missing")?;
    subject.apply(&ReviewCommand::DecideHunk {
        anchor,
        decision: HunkDecision::AcceptTargetPostimage,
    })?;
    subject.search_editor_mut().insert("core")?;
    subject.apply(&ReviewCommand::Search {
        query: "core".to_owned(),
        scope: SearchScope::Tree,
    })?;
    let completion = subject.apply(&ReviewCommand::ReloadSource {
        invocation_id: 7,
        scope: ReloadScope::AllChangedFiles,
    })?;
    let ReviewCompletion::ReloadRequested { generation, .. } = completion else {
        return Err("reload request did not complete".into());
    };
    ensure(generation == 1, "first reload generation is one")?;
    ensure(
        subject.apply(&ReviewCommand::ReloadSource {
            invocation_id: 8,
            scope: ReloadScope::ActiveFile,
        }) == Err(ModelError::ReloadAlreadyPending),
        "second pending reload rejected",
    )?;
    let next_files = vec![file(
        PatchStatus::Added,
        None,
        Some("only.txt"),
        false,
        vec![hunk(0, 0, 1, 1, vec![addition("fresh")])],
    )?];
    let make_outcome =
        |invocation: u64, generation: u64, expected: u64, revision: u64| ReloadOutcome {
            invocation_id: invocation,
            generation,
            expected_source_revision: expected,
            validated: Some(ValidatedReload {
                comparison: comparison(),
                artifact_identity: IDENTITY.to_owned(),
                files: next_files.clone(),
                source_revision: revision,
            }),
        };
    let mut snapshot = subject.clone();
    ensure(
        subject
            .complete_reload(make_outcome(9, generation, 1, 2))
            .is_err(),
        "wrong invocation correlation rejected",
    )?;
    ensure(
        subject == snapshot,
        "uncorrelated reload leaves the model unchanged",
    )?;
    ensure(
        subject
            .complete_reload(make_outcome(7, generation, 1, 3))
            .is_err(),
        "wrong resulting revision rejected",
    )?;
    ensure(
        subject == snapshot,
        "stale revision leaves the model unchanged",
    )?;
    let mut bad_identity = make_outcome(7, generation, 1, 2);
    if let Some(validated) = bad_identity.validated.as_mut() {
        validated.artifact_identity = "short".to_owned();
    }
    ensure(
        subject.complete_reload(bad_identity).is_err(),
        "malformed identity rejected",
    )?;
    ensure(
        subject == snapshot,
        "malformed identity leaves the model unchanged",
    )?;
    let mut bad_comparison = make_outcome(7, generation, 1, 2);
    if let Some(validated) = bad_comparison.validated.as_mut() {
        validated.comparison = ReviewComparisonV1 {
            base: ReviewRevisionV1::WorkingTree,
            target: ReviewRevisionV1::GitObject(
                "0123456789abcdef0123456789abcdef01234567".to_owned(),
            ),
        };
    }
    ensure(
        subject.complete_reload(bad_comparison).is_err() && subject == snapshot,
        "invalid comparison orientation leaves the model unchanged",
    )?;
    // Failed reload retains the revision and clears the pending token.
    let failed = ReloadOutcome {
        invocation_id: 7,
        generation,
        expected_source_revision: subject.source_revision(),
        validated: None,
    };
    let ReviewCompletion::ReloadFailed { source_revision } = subject.complete_reload(failed)?
    else {
        return Err("failure path did not report ReloadFailed".into());
    };
    ensure(source_revision == 1, "failure retains the revision")?;
    ensure(
        subject.pending_reload().is_none(),
        "pending token cleared on failure",
    )?;
    snapshot.pending_reload = None;
    ensure(
        subject == snapshot,
        "failed reload changes only the pending token",
    )?;
    // Successful correlated swap is atomic and resets derived state.
    subject.apply(&ReviewCommand::ReloadSource {
        invocation_id: 21,
        scope: ReloadScope::ActiveFile,
    })?;
    let completed = subject.complete_reload(make_outcome(21, 2, 1, 2))?;
    ensure(
        completed == ReviewCompletion::ReloadCompleted { source_revision: 2 },
        "success advances exactly one revision",
    )?;
    ensure(subject.source_revision() == 2, "revision advanced")?;
    ensure(subject.active_file().is_none(), "active file reset")?;
    ensure(subject.source_anchor().is_none(), "source anchor reset")?;
    ensure(subject.expansion().is_empty(), "expansion reset")?;
    ensure(subject.decisions().is_empty(), "decisions reset")?;
    ensure(subject.vertical_row() == 0, "scroll reset")?;
    ensure(subject.horizontal_column() == 0, "horizontal column reset")?;
    ensure(
        subject.search_query() == "core"
            && subject.search_scope() == SearchScope::Tree
            && subject.search_editor().draft() == "core",
        "reload keeps submitted search and editor state consistent",
    )?;
    let rebuilt_paths: Vec<String> = subject
        .all_tree_rows()
        .into_iter()
        .map(|row| row.path.as_str().to_owned())
        .collect();
    ensure(
        rebuilt_paths == ["only.txt"] && subject.visible_tree_rows().is_empty(),
        "tree rebuilt before the retained search filter is applied",
    )?;
    Ok(())
}

pub(super) fn identity_visibility_contract() -> TestResult {
    let subject = model(180, 40)?;
    let header = subject.status_header();
    ensure(
        header.base == "0123456789abcdef0123456789abcdef01234567",
        "base commit identity visible",
    )?;
    ensure(header.target == "working-tree", "target identity visible")?;
    ensure(header.artifact == IDENTITY, "artifact identity visible")?;
    ensure(
        subject.artifact_identity() == IDENTITY,
        "model exposes the provider artifact identity",
    )?;
    ensure(header.changed_files == 6, "changed-file count visible")?;
    let mut small = model(39, 12)?;
    small.resize(20, 8);
    let small_header = small.status_header();
    ensure(
        small_header.base == header.base
            && small_header.target == header.target
            && small_header.artifact == header.artifact,
        "identities stay visible in StatusOnly",
    )?;
    Ok(())
}
