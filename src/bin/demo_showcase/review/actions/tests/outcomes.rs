use super::super::super::source::RepoPath;
use super::{
    ActionArguments, ActionController, ActionError, ActionInvocation, ActionKind, ActionRegistry,
    ActionValue, ArgumentSchema, CompactTab, DispatchOutcome, HunkAnchor, HunkDecision,
    RegistryError, ReloadActionResult, ReloadScope, ReviewCommand, ReviewCompletion, ReviewFocus,
    ReviewPresentation, SearchScope, TestResult, ValidatedArguments, build_command,
    canonical_descriptors, controller_for, ensure, fixture_anchor, io, one_argument, two_arguments,
    valid_arguments, validate_arguments,
};

pub(super) fn verify_exact_outcome(kind: ActionKind, outcome: &DispatchOutcome) -> TestResult {
    let expected_path =
        RepoPath::parse("src/lib.rs").map_err(|error| io::Error::other(error.to_string()))?;
    let expected_anchor = fixture_anchor()?;
    let exact = match (kind, &outcome.command, &outcome.completion) {
        (ActionKind::Toggle, ReviewCommand::Toggle, ReviewCompletion::SurfaceShown)
        | (ActionKind::Close, ReviewCommand::Close, ReviewCompletion::SurfaceHidden)
        | (
            ActionKind::FocusTree,
            ReviewCommand::Focus(ReviewFocus::Tree),
            ReviewCompletion::FocusChanged(ReviewFocus::Tree),
        )
        | (
            ActionKind::FocusDiff,
            ReviewCommand::Focus(ReviewFocus::Diff),
            ReviewCompletion::FocusChanged(ReviewFocus::Diff),
        )
        | (
            ActionKind::TreeNext,
            ReviewCommand::TreeMove {
                delta: 1,
                extend_selection: false,
            },
            ReviewCompletion::TreeChanged { cursor: 1 },
        )
        | (
            ActionKind::TreePrevious,
            ReviewCommand::TreeMove {
                delta: -1,
                extend_selection: false,
            },
            ReviewCompletion::TreeChanged { cursor: 0 },
        )
        | (
            ActionKind::TreeToggle,
            ReviewCommand::TreeToggle { path: None },
            ReviewCompletion::TreeChanged { cursor: 0 },
        ) => true,
        (
            ActionKind::TreeOpen,
            ReviewCommand::TreeOpen { path: None },
            ReviewCompletion::ActiveFileChanged(path),
        ) if path == &expected_path => true,
        (
            ActionKind::Search,
            ReviewCommand::Search {
                query,
                scope: SearchScope::All,
            },
            ReviewCompletion::SearchChanged {
                query: completion_query,
                scope: SearchScope::All,
            },
        ) if query == "needle" && completion_query == "needle" => true,
        (
            ActionKind::SearchNext,
            ReviewCommand::SearchMove { delta: 1 },
            ReviewCompletion::SearchMoved { ordinal: 1 },
        )
        | (
            ActionKind::SearchPrevious,
            ReviewCommand::SearchMove { delta: -1 },
            ReviewCompletion::SearchMoved { ordinal: 0 },
        )
        | (
            ActionKind::DiffNextHunk,
            ReviewCommand::DiffHunkMove { delta: 1 },
            ReviewCompletion::HunkChanged { cursor: 0 },
        )
        | (
            ActionKind::DiffPreviousHunk,
            ReviewCommand::DiffHunkMove { delta: -1 },
            ReviewCompletion::HunkChanged { cursor: 0 },
        )
        | (
            ActionKind::ScrollUp,
            ReviewCommand::Scroll { rows: -3 },
            ReviewCompletion::ScrollChanged { row: 0 },
        )
        | (
            ActionKind::ScrollDown,
            ReviewCommand::Scroll { rows: 3 },
            ReviewCompletion::ScrollChanged { row: 3 },
        )
        | (
            ActionKind::PageUp,
            ReviewCommand::Page { pages: -1 },
            ReviewCompletion::ScrollChanged { row: 0 },
        )
        | (
            ActionKind::PageDown,
            ReviewCommand::Page { pages: 1 },
            ReviewCompletion::ScrollChanged { row: 10 },
        )
        | (
            ActionKind::CompactNextTab,
            ReviewCommand::CompactTabMove { delta: 1 },
            ReviewCompletion::CompactTabChanged(CompactTab::Diff),
        )
        | (
            ActionKind::CompactPreviousTab,
            ReviewCommand::CompactTabMove { delta: -1 },
            ReviewCompletion::CompactTabChanged(CompactTab::Review),
        )
        | (
            ActionKind::CompactSetTab,
            ReviewCommand::CompactTabSet(CompactTab::Review),
            ReviewCompletion::CompactTabChanged(CompactTab::Review),
        ) => true,
        (
            ActionKind::HunkAccept,
            ReviewCommand::DecideHunk {
                anchor: command_anchor,
                decision: HunkDecision::AcceptTargetPostimage,
            },
            ReviewCompletion::HunkDecisionRecorded {
                anchor: completion_anchor,
                decision: HunkDecision::AcceptTargetPostimage,
            },
        ) if command_anchor == &expected_anchor && completion_anchor == &expected_anchor => true,
        (
            ActionKind::HunkReject,
            ReviewCommand::DecideHunk {
                anchor: command_anchor,
                decision: HunkDecision::RejectBasePreimage,
            },
            ReviewCompletion::HunkDecisionRecorded {
                anchor: completion_anchor,
                decision: HunkDecision::RejectBasePreimage,
            },
        ) if command_anchor == &expected_anchor && completion_anchor == &expected_anchor => true,
        (
            ActionKind::HunkClearDecision,
            ReviewCommand::ClearHunkDecision {
                anchor: command_anchor,
            },
            ReviewCompletion::HunkDecisionCleared {
                anchor: completion_anchor,
            },
        ) if command_anchor == &expected_anchor && completion_anchor == &expected_anchor => true,
        (
            ActionKind::SourceReload,
            ReviewCommand::ReloadSource {
                invocation_id: 24,
                scope: ReloadScope::AllChangedFiles,
            },
            ReviewCompletion::ReloadRequested {
                invocation_id: 24,
                generation: 1,
                scope: ReloadScope::AllChangedFiles,
            },
        ) => true,
        _ => false,
    };
    ensure(exact, "exact command and completion payload")
}

pub(super) fn invalid_semantic_arguments() -> TestResult {
    let cases = [
        (
            ActionKind::ScrollDown,
            one_argument("rows", ActionValue::Unsigned(0)),
        ),
        (
            ActionKind::Search,
            two_arguments(
                "query",
                ActionValue::String("needle".to_owned()),
                "scope",
                ActionValue::String("workspace".to_owned()),
            ),
        ),
        (
            ActionKind::CompactSetTab,
            one_argument("tab", ActionValue::String("split".to_owned())),
        ),
        (
            ActionKind::SourceReload,
            one_argument("scope", ActionValue::String("repository".to_owned())),
        ),
    ];
    for (index, (kind, arguments)) in cases.into_iter().enumerate() {
        let mut controller = controller_for(kind)?;
        let invocation = ActionInvocation::new(
            u64::try_from(index)?.saturating_add(60),
            kind.id(),
            7,
            arguments,
        )?;
        ensure(
            matches!(
                controller.dispatch(&invocation),
                Err(ActionError::InvalidArgument(_))
            ),
            "invalid semantic argument rejected",
        )?;
    }

    let mut invalid_path = controller_for(ActionKind::TreeOpen)?;
    let path = one_argument("path", ActionValue::String("src/not-present.rs".to_owned()));
    let invocation = ActionInvocation::new(65, ActionKind::TreeOpen.id(), 7, path)?;
    ensure(
        matches!(
            invalid_path.dispatch(&invocation),
            Err(ActionError::InvalidArgument("path"))
        ),
        "unknown path rejected before dispatch",
    )?;

    let mut invalid_anchor = controller_for(ActionKind::HunkAccept)?;
    let anchor = one_argument("anchor", ActionValue::String("different:anchor".to_owned()));
    let invocation = ActionInvocation::new(66, ActionKind::HunkAccept.id(), 7, anchor)?;
    ensure(
        matches!(
            invalid_anchor.dispatch(&invocation),
            Err(ActionError::InvalidArgument("anchor"))
        ),
        "unknown hunk anchor rejected before dispatch",
    )?;

    let mut empty_tree = ActionController::new(
        7,
        ReviewPresentation::Unified,
        Vec::new(),
        vec![fixture_anchor()?],
        10,
    )?;
    empty_tree.state.visible = true;
    let toggle = ActionInvocation::new(67, ActionKind::TreeToggle.id(), 7, ActionArguments::new())?;
    ensure(
        matches!(
            empty_tree.dispatch(&toggle),
            Err(ActionError::Unavailable(ActionKind::TreeToggle))
        ),
        "empty tree reports the invoked action",
    )?;
    Ok(())
}

pub(super) fn compact_visibility_contract() -> TestResult {
    let mut tree_hidden = controller_for(ActionKind::TreeNext)?;
    tree_hidden.state.presentation = ReviewPresentation::Compact;
    tree_hidden.state.compact_tab = CompactTab::Diff;
    let tree = ActionInvocation::new(
        70,
        ActionKind::TreeNext.id(),
        7,
        valid_arguments(ActionKind::TreeNext),
    )?;
    ensure(
        matches!(
            tree_hidden.dispatch(&tree),
            Err(ActionError::Unavailable(ActionKind::TreeNext))
        ),
        "hidden compact tree rejects tree action",
    )?;

    let mut diff_hidden = controller_for(ActionKind::HunkAccept)?;
    diff_hidden.state.presentation = ReviewPresentation::Compact;
    diff_hidden.state.compact_tab = CompactTab::Review;
    let decision = ActionInvocation::new(
        71,
        ActionKind::HunkAccept.id(),
        7,
        valid_arguments(ActionKind::HunkAccept),
    )?;
    ensure(
        matches!(
            diff_hidden.dispatch(&decision),
            Err(ActionError::Unavailable(ActionKind::HunkAccept))
        ),
        "hidden compact diff rejects hunk action",
    )?;

    let mut focus = controller_for(ActionKind::FocusDiff)?;
    focus.state.presentation = ReviewPresentation::Compact;
    focus.state.compact_tab = CompactTab::Tree;
    let invocation =
        ActionInvocation::new(72, ActionKind::FocusDiff.id(), 7, ActionArguments::new())?;
    focus.dispatch(&invocation)?;
    ensure(
        focus.state.focus == ReviewFocus::Diff && focus.state.compact_tab == CompactTab::Diff,
        "compact focus selects the matching visible tab",
    )?;

    let mut open = controller_for(ActionKind::TreeOpen)?;
    open.state.presentation = ReviewPresentation::Compact;
    open.state.compact_tab = CompactTab::Tree;
    let invocation =
        ActionInvocation::new(73, ActionKind::TreeOpen.id(), 7, ActionArguments::new())?;
    open.dispatch(&invocation)?;
    ensure(
        open.state.focus == ReviewFocus::Diff && open.state.compact_tab == CompactTab::Diff,
        "compact tree open reveals and focuses the diff tab",
    )?;
    Ok(())
}

#[test]
fn action_negative_paths_return_exact_errors() -> TestResult {
    let canonical = canonical_descriptors();
    let duplicate = canonical[0];
    let mut descriptors = canonical;
    descriptors.push(duplicate);
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&descriptors),
            Err(RegistryError::DuplicateId("review.toggle"))
        ),
        "control: from_descriptors rejects a duplicate id",
    )?;
    ensure(
        matches!(
            ActionInvocation::new(0, "review.toggle", 7, ActionArguments::new()),
            Err(ActionError::EmptyInvocationId)
        ),
        "control: ActionInvocation::new rejects zero",
    )?;

    let mut controller = controller_for(ActionKind::SourceReload)?;
    let reload = ReviewCommand::ReloadSource {
        invocation_id: 1,
        scope: ReloadScope::ActiveFile,
    };
    controller.apply(&reload)?;
    ensure(
        matches!(
            controller.complete_reload(ReloadActionResult {
                invocation_id: 2,
                generation: 1,
                expected_source_revision: 7,
                resulting_source_revision: Some(8)
            }),
            Err(ActionError::UncorrelatedReload)
        ),
        "control: complete_reload rejects another invocation",
    )?;
    ensure(
        matches!(
            controller.validate_contextual_arguments(
                ActionKind::HunkAccept,
                &ValidatedArguments::HunkAnchor(HunkAnchor::new("not-present")?)
            ),
            Err(ActionError::InvalidArgument("anchor"))
        ),
        "control: validate_contextual_arguments rejects another hunk",
    )?;
    ensure(
        matches!(
            controller.apply(&reload),
            Err(ActionError::ReloadAlreadyPending)
        ),
        "control: apply rejects a second reload",
    )?;

    let mut empty =
        ActionController::new(7, ReviewPresentation::Unified, Vec::new(), Vec::new(), 1)?;
    ensure(
        matches!(
            empty.selected_tree_path(None, ActionKind::TreeOpen),
            Err(ActionError::Unavailable(ActionKind::TreeOpen))
        ),
        "control: selected_tree_path rejects an empty tree",
    )?;
    ensure(
        matches!(
            empty.apply_tree_toggle(None),
            Err(ActionError::Unavailable(ActionKind::TreeToggle))
        ),
        "control: apply_tree_toggle rejects an empty tree",
    )?;
    ensure(
        matches!(
            empty.apply_tree_open(None),
            Err(ActionError::Unavailable(ActionKind::TreeOpen))
        ),
        "control: apply_tree_open rejects an empty tree",
    )?;
    let absent = HunkAnchor::new("not-present")?;
    ensure(
        matches!(
            empty.require_hunk(&absent),
            Err(ActionError::InvalidArgument("anchor"))
        ),
        "control: require_hunk rejects another hunk",
    )?;
    let mut unknown = ActionArguments::new();
    unknown.insert("unknown".to_owned(), ActionValue::Bool(true));
    ensure(
        matches!(validate_arguments(ArgumentSchema::None, &unknown), Err(ActionError::UnexpectedArgument(value)) if value == "unknown"),
        "control: validate_arguments rejects an unknown key",
    )?;
    ensure(
        matches!(
            build_command(ActionKind::Toggle, ValidatedArguments::Rows(1), 1),
            Err(ActionError::InvalidArgument("schema mapping"))
        ),
        "control: build_command rejects mismatched schema",
    )
}
