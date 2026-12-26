//! Sealed PRS-V1 action registry and record-only controller.

mod arguments;
mod command;
mod controller;
mod registry;
#[cfg(test)]
mod tests;

pub(super) use arguments::{ValidatedArguments, build_command, validate_arguments};
#[cfg(test)]
pub(super) use arguments::{
    optional_bool, optional_string, parse_compact_tab, parse_reload_scope, parse_search_scope,
    required_string, required_unsigned, validate_keys,
};
pub(super) use command::{
    ActionArguments, ActionError, ActionInvocation, ActionValue, CompactTab, DispatchOutcome,
    HunkAnchor, HunkDecision, ReloadScope, ReviewCommand, ReviewCompletion, ReviewFocus,
    ReviewPresentation, SearchScope,
};
pub(super) use controller::{ActionController, ControllerProjection, ReloadActionResult};
#[cfg(test)]
pub(super) use registry::{ACTION_COUNT, ActionDescriptor, ApplicationBindingScope, EXPECTED_IDS};
pub(super) use registry::{
    ActionKind, ActionRegistry, ArgumentSchema, Availability, RegistryError,
};
