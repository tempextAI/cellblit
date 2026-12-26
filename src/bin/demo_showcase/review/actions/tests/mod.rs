pub(super) use std::collections::{BTreeMap, BTreeSet};
pub(super) use std::error::Error;
pub(super) use std::io;

pub(super) use super::{
    ACTION_COUNT, ActionArguments, ActionController, ActionDescriptor, ActionError,
    ActionInvocation, ActionKind, ActionRegistry, ActionValue, ApplicationBindingScope,
    ArgumentSchema, CompactTab, DispatchOutcome, EXPECTED_IDS, HunkAnchor, HunkDecision,
    RegistryError, ReloadActionResult, ReloadScope, ReviewCommand, ReviewCompletion, ReviewFocus,
    ReviewPresentation, SearchScope, ValidatedArguments, build_command, optional_bool,
    optional_string, parse_compact_tab, parse_reload_scope, parse_search_scope, required_string,
    required_unsigned, validate_arguments, validate_keys,
};

pub(super) type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn action_contract_matrix() -> TestResult {
    registry::registry_contract()?;
    registry::exact_mapping_contract()?;
    controller::schema_and_availability_negatives()?;
    controller::record_only_decision_contract()?;
    controller::reload_correlation_contract()?;
    Ok(())
}

#[test]
fn search_scope_rejects_an_unknown_value() {
    assert_eq!(
        parse_search_scope("unknown"),
        Err(ActionError::InvalidArgument("scope"))
    );
}

#[test]
fn compact_tab_rejects_an_unknown_value() {
    assert_eq!(
        parse_compact_tab("unknown"),
        Err(ActionError::InvalidArgument("tab"))
    );
}

#[test]
fn reload_scope_rejects_an_unknown_value() {
    assert_eq!(
        parse_reload_scope("unknown"),
        Err(ActionError::InvalidArgument("scope"))
    );
}

#[test]
fn optional_bool_rejects_a_string_value() {
    let arguments = BTreeMap::from([("flag".to_owned(), ActionValue::String("no".to_owned()))]);
    assert_eq!(
        optional_bool(&arguments, "flag"),
        Err(ActionError::WrongArgumentType("flag"))
    );
}

#[test]
fn optional_string_rejects_an_unsigned_value() {
    let arguments = BTreeMap::from([("name".to_owned(), ActionValue::Unsigned(1))]);
    assert_eq!(
        optional_string(&arguments, "name"),
        Err(ActionError::WrongArgumentType("name"))
    );
}

#[test]
fn required_string_rejects_a_missing_value() {
    assert_eq!(
        required_string(&BTreeMap::new(), "name"),
        Err(ActionError::MissingArgument("name"))
    );
}

#[test]
fn required_unsigned_rejects_a_missing_value() {
    assert_eq!(
        required_unsigned(&BTreeMap::new(), "count"),
        Err(ActionError::MissingArgument("count"))
    );
}

#[test]
fn validate_keys_rejects_an_unexpected_argument() {
    let arguments = BTreeMap::from([("extra".to_owned(), ActionValue::Bool(true))]);
    assert_eq!(
        validate_keys(&arguments, &[], &[]),
        Err(ActionError::UnexpectedArgument("extra".to_owned()))
    );
}

mod controller;
mod outcomes;
mod registry;
mod support;

pub(super) use support::{
    canonical_descriptors, controller_for, descriptor_mut, ensure, fixture_anchor, hunk_arguments,
    invocation, one_argument, two_arguments, valid_arguments, wrong_type_arguments,
};
