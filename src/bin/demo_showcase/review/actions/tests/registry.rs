use super::outcomes::verify_exact_outcome;

use super::{
    ACTION_COUNT, ActionDescriptor, ActionInvocation, ActionKind, ActionRegistry,
    ApplicationBindingScope, ArgumentSchema, BTreeSet, EXPECTED_IDS, RegistryError, TestResult,
    canonical_descriptors, controller_for, descriptor_mut, ensure, io, valid_arguments,
};

pub(super) fn registry_contract() -> TestResult {
    let registry = ActionRegistry::new()?;
    ensure(
        registry.descriptors().len() == ACTION_COUNT,
        "registry cardinality",
    )?;
    let actual = registry
        .descriptors()
        .map(|descriptor| descriptor.id)
        .collect::<BTreeSet<_>>();
    let expected = EXPECTED_IDS.into_iter().collect::<BTreeSet<_>>();
    ensure(actual == expected, "registry exact set")?;
    ensure(
        registry
            .descriptors()
            .all(|descriptor| !descriptor.bindings.is_empty()),
        "every action has an application binding descriptor",
    )?;
    ensure(
        registry.descriptors().all(|descriptor| {
            matches!(
                descriptor.binding_scope,
                ApplicationBindingScope::Showcase | ApplicationBindingScope::ReviewActive
            )
        }),
        "bindings are application-scoped",
    )?;

    let canonical = canonical_descriptors();
    let mut missing = canonical.clone();
    let _removed = missing.pop();
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&missing),
            Err(RegistryError::SetMismatch { .. })
        ),
        "missing action rejected",
    )?;

    let mut duplicate = canonical.clone();
    let first = canonical
        .first()
        .copied()
        .ok_or_else(|| io::Error::other("canonical descriptors empty"))?;
    duplicate.push(first);
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&duplicate),
            Err(RegistryError::DuplicateId("review.toggle"))
        ),
        "duplicate action rejected",
    )?;

    let mut malformed = canonical.clone();
    descriptor_mut(&mut malformed, 0)?.id = "Review.Toggle";
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&malformed),
            Err(RegistryError::InvalidId("Review.Toggle"))
        ),
        "malformed action rejected",
    )?;

    let mut proposed = canonical.clone();
    descriptor_mut(&mut proposed, 0)?.id = "review.choose-mode";
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&proposed),
            Err(RegistryError::SetMismatch { .. })
        ),
        "proposed action rejected",
    )?;

    let mut extra_only = canonical.clone();
    extra_only.push(ActionDescriptor {
        id: "review.choose-mode",
        ..first
    });
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&extra_only),
            Err(RegistryError::SetMismatch { ref missing, ref extra })
                if missing.is_empty() && extra == &["review.choose-mode"]
        ),
        "extra-only action rejected",
    )?;

    let mut wrong_schema = canonical;
    descriptor_mut(&mut wrong_schema, 8)?.schema = ArgumentSchema::None;
    ensure(
        matches!(
            ActionRegistry::from_descriptors(&wrong_schema),
            Err(RegistryError::DescriptorMismatch("review.search"))
        ),
        "schema drift rejected",
    )?;

    for proposed_id in [
        "review.choose-mode",
        "review.preference-reset",
        "review.open-gpui",
        "review.patch-retry",
        "review.annotation-add",
        "review.resize-pane",
        "review.set-linked-horizontal-scroll",
    ] {
        ensure(registry.get(proposed_id).is_none(), "proposed id absent")?;
    }
    Ok(())
}

pub(super) fn exact_mapping_contract() -> TestResult {
    for (index, kind) in ActionKind::ALL.into_iter().enumerate() {
        let mut first = controller_for(kind)?;
        let mut second = first.clone();
        let invocation = ActionInvocation::new(
            u64::try_from(index)?.saturating_add(1),
            kind.id(),
            first.state().source_revision,
            valid_arguments(kind),
        )?;
        let first_outcome = first.dispatch(&invocation)?;
        let second_outcome = second.dispatch(&invocation)?;
        ensure(
            first_outcome == second_outcome,
            "deterministic dispatch output",
        )?;
        ensure(
            first.state() == second.state(),
            "deterministic controller state",
        )?;
        ensure(
            first_outcome.command.kind() == kind,
            "command kind matches descriptor",
        )?;
        verify_exact_outcome(kind, &first_outcome)?;
    }
    Ok(())
}
