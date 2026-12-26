use std::error::Error;
use std::io;

use super::super::super::source::RepoPath;
use super::{
    ActionArguments, ActionController, ActionDescriptor, ActionError, ActionInvocation, ActionKind,
    ActionValue, ArgumentSchema, HunkAnchor, ReviewFocus, ReviewPresentation, TestResult,
};

pub fn canonical_descriptors() -> Vec<ActionDescriptor> {
    ActionKind::ALL
        .iter()
        .copied()
        .map(ActionKind::descriptor)
        .collect()
}

pub fn descriptor_mut(
    descriptors: &mut [ActionDescriptor],
    index: usize,
) -> Result<&mut ActionDescriptor, io::Error> {
    descriptors
        .get_mut(index)
        .ok_or_else(|| io::Error::other("descriptor index unavailable"))
}

pub fn controller_for(kind: ActionKind) -> Result<ActionController, Box<dyn Error>> {
    let path =
        RepoPath::parse("src/lib.rs").map_err(|error| io::Error::other(error.to_string()))?;
    let second =
        RepoPath::parse("src/style.rs").map_err(|error| io::Error::other(error.to_string()))?;
    let anchor = fixture_anchor()?;
    let presentation = if matches!(
        kind,
        ActionKind::CompactNextTab | ActionKind::CompactPreviousTab | ActionKind::CompactSetTab
    ) {
        ReviewPresentation::Compact
    } else {
        ReviewPresentation::Unified
    };
    let mut controller =
        ActionController::new(7, presentation, vec![path, second], vec![anchor], 10)?;
    controller.state.visible = !matches!(kind, ActionKind::Toggle);
    controller.state.focus = if matches!(
        kind,
        ActionKind::DiffNextHunk
            | ActionKind::DiffPreviousHunk
            | ActionKind::HunkAccept
            | ActionKind::HunkReject
            | ActionKind::HunkClearDecision
    ) {
        ReviewFocus::Diff
    } else {
        ReviewFocus::Tree
    };
    if matches!(kind, ActionKind::SearchNext | ActionKind::SearchPrevious) {
        controller.state.search_query = "needle".to_owned();
    }
    Ok(controller)
}

pub fn valid_arguments(kind: ActionKind) -> ActionArguments {
    let mut arguments = ActionArguments::new();
    match kind.schema() {
        ArgumentSchema::None | ArgumentSchema::OptionalPath => {}
        ArgumentSchema::ExtendSelection => {
            arguments.insert("extend_selection".to_owned(), ActionValue::Bool(false));
        }
        ArgumentSchema::Search => {
            arguments.insert("query".to_owned(), ActionValue::String("needle".to_owned()));
            arguments.insert("scope".to_owned(), ActionValue::String("all".to_owned()));
        }
        ArgumentSchema::Rows => {
            arguments.insert("rows".to_owned(), ActionValue::Unsigned(3));
        }
        ArgumentSchema::CompactTab => {
            arguments.insert("tab".to_owned(), ActionValue::String("review".to_owned()));
        }
        ArgumentSchema::HunkAnchor => {
            arguments.insert(
                "anchor".to_owned(),
                ActionValue::String("sha256:src/lib.rs:old:1,1:new:1,1".to_owned()),
            );
        }
        ArgumentSchema::ReloadScope => {
            arguments.insert(
                "scope".to_owned(),
                ActionValue::String("all-changed-files".to_owned()),
            );
        }
    }
    arguments
}

pub fn wrong_type_arguments(schema: ArgumentSchema) -> Option<ActionArguments> {
    let arguments = match schema {
        ArgumentSchema::None => return None,
        ArgumentSchema::ExtendSelection => {
            one_argument("extend_selection", ActionValue::String("false".to_owned()))
        }
        ArgumentSchema::OptionalPath => one_argument("path", ActionValue::Bool(false)),
        ArgumentSchema::Search => two_arguments(
            "query",
            ActionValue::Bool(false),
            "scope",
            ActionValue::String("all".to_owned()),
        ),
        ArgumentSchema::Rows => one_argument("rows", ActionValue::String("three".to_owned())),
        ArgumentSchema::CompactTab => one_argument("tab", ActionValue::Bool(false)),
        ArgumentSchema::HunkAnchor => one_argument("anchor", ActionValue::Bool(false)),
        ArgumentSchema::ReloadScope => one_argument("scope", ActionValue::Bool(false)),
    };
    Some(arguments)
}

pub fn one_argument(name: &str, value: ActionValue) -> ActionArguments {
    let mut arguments = ActionArguments::new();
    arguments.insert(name.to_owned(), value);
    arguments
}

pub fn two_arguments(
    first_name: &str,
    first_value: ActionValue,
    second_name: &str,
    second_value: ActionValue,
) -> ActionArguments {
    let mut arguments = one_argument(first_name, first_value);
    arguments.insert(second_name.to_owned(), second_value);
    arguments
}

pub fn hunk_arguments(anchor: &HunkAnchor) -> ActionArguments {
    let mut arguments = ActionArguments::new();
    arguments.insert("anchor".to_owned(), ActionValue::String(anchor.0.clone()));
    arguments
}

pub fn fixture_anchor() -> Result<HunkAnchor, ActionError> {
    HunkAnchor::new("sha256:src/lib.rs:old:1,1:new:1,1")
}

pub fn invocation(
    id: u64,
    action: &str,
    revision: u64,
    arguments: ActionArguments,
) -> Result<ActionInvocation, ActionError> {
    ActionInvocation::new(id, action, revision, arguments)
}

pub fn ensure(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message).into())
    }
}
