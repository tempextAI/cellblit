use super::outcomes::{compact_visibility_contract, invalid_semantic_arguments};

use super::{
    ActionArguments, ActionError, ActionInvocation, ActionKind, ActionValue, HunkDecision,
    ReloadActionResult, ReloadScope, ReviewCompletion, ReviewFocus, ReviewPresentation, TestResult,
    controller_for, ensure, fixture_anchor, hunk_arguments, invocation, valid_arguments,
    wrong_type_arguments,
};

pub(super) fn schema_and_availability_negatives() -> TestResult {
    ensure(
        matches!(
            ActionInvocation::new(0, "review.toggle", 7, ActionArguments::new()),
            Err(ActionError::EmptyInvocationId)
        ),
        "empty invocation rejected",
    )?;
    ensure(
        matches!(
            ActionInvocation::new(1, "", 7, ActionArguments::new()),
            Err(ActionError::EmptyActionId)
        ),
        "empty action rejected",
    )?;

    let mut controller = controller_for(ActionKind::Toggle)?;
    let unknown = invocation(1, "review.not-approved", 7, ActionArguments::new())?;
    ensure(
        matches!(
            controller.dispatch(&unknown),
            Err(ActionError::UnknownAction(_))
        ),
        "unknown action rejected",
    )?;

    let mut extra = ActionArguments::new();
    extra.insert("extra".to_owned(), ActionValue::Bool(true));
    let unexpected = invocation(2, "review.toggle", 7, extra)?;
    ensure(
        matches!(
            controller.dispatch(&unexpected),
            Err(ActionError::UnexpectedArgument(_))
        ),
        "unknown argument rejected",
    )?;

    let mut wrong_type = ActionArguments::new();
    wrong_type.insert("rows".to_owned(), ActionValue::String("one".to_owned()));
    let mut scroll = controller_for(ActionKind::ScrollDown)?;
    let wrong = invocation(3, "review.scroll-down", 7, wrong_type)?;
    ensure(
        matches!(
            scroll.dispatch(&wrong),
            Err(ActionError::WrongArgumentType("rows"))
        ),
        "wrong argument type rejected",
    )?;

    let mut search = controller_for(ActionKind::Search)?;
    let missing = invocation(4, "review.search", 7, ActionArguments::new())?;
    ensure(
        matches!(
            search.dispatch(&missing),
            Err(ActionError::MissingArgument("query"))
        ),
        "missing argument rejected",
    )?;

    let stale = invocation(5, "review.toggle", 6, ActionArguments::new())?;
    ensure(
        matches!(
            controller.dispatch(&stale),
            Err(ActionError::StaleRevision {
                expected: 6,
                actual: 7
            })
        ),
        "stale source revision rejected",
    )?;

    let mut unavailable = controller_for(ActionKind::TreeNext)?;
    unavailable.state.focus = ReviewFocus::Diff;
    let tree_move = invocation(
        6,
        "review.tree-next",
        7,
        valid_arguments(ActionKind::TreeNext),
    )?;
    ensure(
        matches!(
            unavailable.dispatch(&tree_move),
            Err(ActionError::Unavailable(ActionKind::TreeNext))
        ),
        "focus-unavailable action rejected",
    )?;

    let mut wrong_presentation = controller_for(ActionKind::CompactNextTab)?;
    wrong_presentation.state.presentation = ReviewPresentation::Unified;
    let tab = invocation(7, "review.compact-next-tab", 7, ActionArguments::new())?;
    ensure(
        matches!(
            wrong_presentation.dispatch(&tab),
            Err(ActionError::Unavailable(ActionKind::CompactNextTab))
        ),
        "presentation-unavailable action rejected",
    )?;

    let mut status_only = controller_for(ActionKind::FocusDiff)?;
    status_only.state.presentation = ReviewPresentation::StatusOnly;
    let focus = invocation(8, "review.focus-diff", 7, ActionArguments::new())?;
    ensure(
        matches!(
            status_only.dispatch(&focus),
            Err(ActionError::Unavailable(ActionKind::FocusDiff))
        ),
        "status-only interactive action rejected",
    )?;

    for kind in ActionKind::ALL {
        let mut stale_controller = controller_for(kind)?;
        let stale = ActionInvocation::new(50, kind.id(), 6, valid_arguments(kind))?;
        ensure(
            matches!(
                stale_controller.dispatch(&stale),
                Err(ActionError::StaleRevision { .. })
            ),
            "every action rejects a stale revision",
        )?;

        let mut extra_controller = controller_for(kind)?;
        let mut arguments = valid_arguments(kind);
        arguments.insert("not_allowed".to_owned(), ActionValue::Bool(true));
        let extra = ActionInvocation::new(51, kind.id(), 7, arguments)?;
        ensure(
            matches!(
                extra_controller.dispatch(&extra),
                Err(ActionError::UnexpectedArgument(_))
            ),
            "every schema rejects unknown arguments",
        )?;
    }

    for kind in ActionKind::ALL {
        let Some(arguments) = wrong_type_arguments(kind.schema()) else {
            continue;
        };
        let mut typed_controller = controller_for(kind)?;
        let invocation = ActionInvocation::new(52, kind.id(), 7, arguments)?;
        ensure(
            matches!(
                typed_controller.dispatch(&invocation),
                Err(ActionError::WrongArgumentType(_))
            ),
            "every typed schema rejects a wrong value type",
        )?;
    }

    invalid_semantic_arguments()?;
    compact_visibility_contract()?;
    Ok(())
}

pub(super) fn record_only_decision_contract() -> TestResult {
    let anchor = fixture_anchor()?;
    let mut controller = controller_for(ActionKind::HunkAccept)?;
    let accept = invocation(10, "review.hunk-accept", 7, hunk_arguments(&anchor))?;
    let accepted = controller.dispatch(&accept)?;
    ensure(
        matches!(
            accepted.completion,
            ReviewCompletion::HunkDecisionRecorded {
                decision: HunkDecision::AcceptTargetPostimage,
                ..
            }
        ),
        "accept records target postimage intent",
    )?;
    ensure(
        controller.state().decisions.get(&anchor) == Some(&HunkDecision::AcceptTargetPostimage),
        "accept decision held in memory",
    )?;

    let reject = invocation(11, "review.hunk-reject", 7, hunk_arguments(&anchor))?;
    controller.dispatch(&reject)?;
    ensure(
        controller.state().decisions.get(&anchor) == Some(&HunkDecision::RejectBasePreimage),
        "reject records base preimage intent",
    )?;

    let clear = invocation(12, "review.hunk-clear-decision", 7, hunk_arguments(&anchor))?;
    controller.dispatch(&clear)?;
    ensure(
        !controller.state().decisions.contains_key(&anchor),
        "clear removes only in-memory intent",
    )?;
    Ok(())
}

pub(super) fn reload_correlation_contract() -> TestResult {
    let mut controller = controller_for(ActionKind::SourceReload)?;
    let reload = invocation(
        20,
        "review.source-reload",
        7,
        valid_arguments(ActionKind::SourceReload),
    )?;
    let requested = controller.dispatch(&reload)?;
    ensure(
        requested.completion
            == ReviewCompletion::ReloadRequested {
                invocation_id: 20,
                generation: 1,
                scope: ReloadScope::AllChangedFiles,
            },
        "reload request correlation",
    )?;
    ensure(
        matches!(
            controller.dispatch(&reload),
            Err(ActionError::ReloadAlreadyPending)
        ),
        "second reload rejected while pending",
    )?;
    ensure(
        matches!(
            controller.complete_reload(ReloadActionResult {
                invocation_id: 21,
                generation: 1,
                expected_source_revision: 7,
                resulting_source_revision: Some(8),
            }),
            Err(ActionError::UncorrelatedReload)
        ),
        "uncorrelated reload result rejected",
    )?;
    ensure(
        matches!(
            controller.complete_reload(ReloadActionResult {
                invocation_id: 20,
                generation: 1,
                expected_source_revision: 6,
                resulting_source_revision: Some(8),
            }),
            Err(ActionError::StaleRevision { .. })
        ),
        "stale reload result rejected",
    )?;
    ensure(
        matches!(
            controller.complete_reload(ReloadActionResult {
                invocation_id: 20,
                generation: 1,
                expected_source_revision: 7,
                resulting_source_revision: Some(9),
            }),
            Err(ActionError::InvalidReloadRevision)
        ),
        "non-monotonic reload result rejected",
    )?;
    ensure(
        controller.complete_reload(ReloadActionResult {
            invocation_id: 20,
            generation: 1,
            expected_source_revision: 7,
            resulting_source_revision: Some(8),
        })? == ReviewCompletion::ReloadCompleted { source_revision: 8 },
        "correlated reload accepted",
    )?;
    ensure(
        controller.state().source_revision == 8,
        "reload revision advanced once",
    )?;
    ensure(
        controller.tree_paths.is_empty()
            && controller.hunks.is_empty()
            && controller.state().active_path.is_none()
            && controller.state().decisions.is_empty(),
        "successful reload clears state derived from the prior revision",
    )?;

    let failed = invocation(
        22,
        "review.source-reload",
        8,
        valid_arguments(ActionKind::SourceReload),
    )?;
    controller.dispatch(&failed)?;
    ensure(
        controller.complete_reload(ReloadActionResult {
            invocation_id: 22,
            generation: 2,
            expected_source_revision: 8,
            resulting_source_revision: None,
        })? == ReviewCompletion::ReloadFailed { source_revision: 8 },
        "failed reload retains source revision",
    )?;
    ensure(
        controller.state().source_revision == 8,
        "failed reload preserves state",
    )?;
    let retried = controller.dispatch(&failed)?;
    ensure(
        retried.completion
            == ReviewCompletion::ReloadRequested {
                invocation_id: 22,
                generation: 3,
                scope: ReloadScope::AllChangedFiles,
            },
        "reused external id receives a fresh controller generation",
    )?;
    ensure(
        matches!(
            controller.complete_reload(ReloadActionResult {
                invocation_id: 22,
                generation: 2,
                expected_source_revision: 8,
                resulting_source_revision: None,
            }),
            Err(ActionError::UncorrelatedReload)
        ),
        "old reload result cannot satisfy a new generation",
    )?;
    ensure(
        controller.complete_reload(ReloadActionResult {
            invocation_id: 22,
            generation: 3,
            expected_source_revision: 8,
            resulting_source_revision: None,
        })? == ReviewCompletion::ReloadFailed { source_revision: 8 },
        "current reload generation completes normally",
    )?;
    Ok(())
}
