use super::super::source::RepoPath;
use super::{
    ActionArguments, ActionError, ActionKind, ActionValue, ArgumentSchema, CompactTab, HunkAnchor,
    HunkDecision, ReloadScope, ReviewCommand, ReviewFocus, SearchScope,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ValidatedArguments {
    None,
    ExtendSelection(bool),
    OptionalPath(Option<RepoPath>),
    Search { query: String, scope: SearchScope },
    Rows(u32),
    CompactTab(CompactTab),
    HunkAnchor(HunkAnchor),
    ReloadScope(ReloadScope),
}

pub fn validate_arguments(
    schema: ArgumentSchema,
    arguments: &ActionArguments,
) -> Result<ValidatedArguments, ActionError> {
    match schema {
        ArgumentSchema::None => {
            validate_keys(arguments, &[], &[])?;
            Ok(ValidatedArguments::None)
        }
        ArgumentSchema::ExtendSelection => {
            validate_keys(arguments, &[], &["extend_selection"])?;
            let extend = optional_bool(arguments, "extend_selection")?.unwrap_or(false);
            Ok(ValidatedArguments::ExtendSelection(extend))
        }
        ArgumentSchema::OptionalPath => {
            validate_keys(arguments, &[], &["path"])?;
            let path = optional_string(arguments, "path")?
                .map(RepoPath::parse)
                .transpose()
                .map_err(|_| ActionError::InvalidArgument("path"))?;
            Ok(ValidatedArguments::OptionalPath(path))
        }
        ArgumentSchema::Search => {
            validate_keys(arguments, &["query", "scope"], &[])?;
            let query = required_string(arguments, "query")?;
            if query.is_empty() || query.len() > 4096 {
                return Err(ActionError::InvalidArgument("query"));
            }
            let scope = parse_search_scope(required_string(arguments, "scope")?)?;
            Ok(ValidatedArguments::Search {
                query: query.to_owned(),
                scope,
            })
        }
        ArgumentSchema::Rows => {
            validate_keys(arguments, &["rows"], &[])?;
            let rows = required_unsigned(arguments, "rows")?;
            if rows == 0 || rows > u64::from(u32::MAX) {
                return Err(ActionError::InvalidArgument("rows"));
            }
            Ok(ValidatedArguments::Rows(rows as u32))
        }
        ArgumentSchema::CompactTab => {
            validate_keys(arguments, &["tab"], &[])?;
            Ok(ValidatedArguments::CompactTab(parse_compact_tab(
                required_string(arguments, "tab")?,
            )?))
        }
        ArgumentSchema::HunkAnchor => {
            validate_keys(arguments, &["anchor"], &[])?;
            Ok(ValidatedArguments::HunkAnchor(HunkAnchor::new(
                required_string(arguments, "anchor")?,
            )?))
        }
        ArgumentSchema::ReloadScope => {
            validate_keys(arguments, &["scope"], &[])?;
            Ok(ValidatedArguments::ReloadScope(parse_reload_scope(
                required_string(arguments, "scope")?,
            )?))
        }
    }
}

pub fn validate_keys(
    arguments: &ActionArguments,
    required: &[&'static str],
    optional: &[&str],
) -> Result<(), ActionError> {
    for key in arguments.keys() {
        if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {
            return Err(ActionError::UnexpectedArgument(key.clone()));
        }
    }
    for key in required {
        if !arguments.contains_key(*key) {
            return Err(ActionError::MissingArgument(key));
        }
    }
    Ok(())
}

pub fn optional_bool(
    arguments: &ActionArguments,
    key: &'static str,
) -> Result<Option<bool>, ActionError> {
    match arguments.get(key) {
        None => Ok(None),
        Some(ActionValue::Bool(value)) => Ok(Some(*value)),
        Some(_) => Err(ActionError::WrongArgumentType(key)),
    }
}

pub fn optional_string<'a>(
    arguments: &'a ActionArguments,
    key: &'static str,
) -> Result<Option<&'a str>, ActionError> {
    match arguments.get(key) {
        None => Ok(None),
        Some(ActionValue::String(value)) => Ok(Some(value)),
        Some(_) => Err(ActionError::WrongArgumentType(key)),
    }
}

pub fn required_string<'a>(
    arguments: &'a ActionArguments,
    key: &'static str,
) -> Result<&'a str, ActionError> {
    optional_string(arguments, key)?.ok_or(ActionError::MissingArgument(key))
}

pub fn required_unsigned(
    arguments: &ActionArguments,
    key: &'static str,
) -> Result<u64, ActionError> {
    match arguments.get(key) {
        Some(ActionValue::Unsigned(value)) => Ok(*value),
        Some(_) => Err(ActionError::WrongArgumentType(key)),
        None => Err(ActionError::MissingArgument(key)),
    }
}

pub fn parse_search_scope(value: &str) -> Result<SearchScope, ActionError> {
    match value {
        "tree" => Ok(SearchScope::Tree),
        "diff" => Ok(SearchScope::Diff),
        "all" => Ok(SearchScope::All),
        _ => Err(ActionError::InvalidArgument("scope")),
    }
}

pub fn parse_compact_tab(value: &str) -> Result<CompactTab, ActionError> {
    match value {
        "tree" => Ok(CompactTab::Tree),
        "diff" => Ok(CompactTab::Diff),
        "review" => Ok(CompactTab::Review),
        _ => Err(ActionError::InvalidArgument("tab")),
    }
}

pub fn parse_reload_scope(value: &str) -> Result<ReloadScope, ActionError> {
    match value {
        "active-file" => Ok(ReloadScope::ActiveFile),
        "all-changed-files" => Ok(ReloadScope::AllChangedFiles),
        _ => Err(ActionError::InvalidArgument("scope")),
    }
}

pub fn build_command(
    kind: ActionKind,
    arguments: ValidatedArguments,
    invocation_id: u64,
) -> Result<ReviewCommand, ActionError> {
    let command = match (kind, arguments) {
        (ActionKind::Toggle, ValidatedArguments::None) => ReviewCommand::Toggle,
        (ActionKind::Close, ValidatedArguments::None) => ReviewCommand::Close,
        (ActionKind::FocusTree, ValidatedArguments::None) => {
            ReviewCommand::Focus(ReviewFocus::Tree)
        }
        (ActionKind::FocusDiff, ValidatedArguments::None) => {
            ReviewCommand::Focus(ReviewFocus::Diff)
        }
        (ActionKind::TreeNext, ValidatedArguments::ExtendSelection(extend_selection)) => {
            ReviewCommand::TreeMove {
                delta: 1,
                extend_selection,
            }
        }
        (ActionKind::TreePrevious, ValidatedArguments::ExtendSelection(extend_selection)) => {
            ReviewCommand::TreeMove {
                delta: -1,
                extend_selection,
            }
        }
        (ActionKind::TreeToggle, ValidatedArguments::OptionalPath(path)) => {
            ReviewCommand::TreeToggle { path }
        }
        (ActionKind::TreeOpen, ValidatedArguments::OptionalPath(path)) => {
            ReviewCommand::TreeOpen { path }
        }
        (ActionKind::Search, ValidatedArguments::Search { query, scope }) => {
            ReviewCommand::Search { query, scope }
        }
        (ActionKind::SearchNext, ValidatedArguments::None) => {
            ReviewCommand::SearchMove { delta: 1 }
        }
        (ActionKind::SearchPrevious, ValidatedArguments::None) => {
            ReviewCommand::SearchMove { delta: -1 }
        }
        (ActionKind::DiffNextHunk, ValidatedArguments::None) => {
            ReviewCommand::DiffHunkMove { delta: 1 }
        }
        (ActionKind::DiffPreviousHunk, ValidatedArguments::None) => {
            ReviewCommand::DiffHunkMove { delta: -1 }
        }
        (ActionKind::ScrollUp, ValidatedArguments::Rows(rows)) => ReviewCommand::Scroll {
            rows: -i64::from(rows),
        },
        (ActionKind::ScrollDown, ValidatedArguments::Rows(rows)) => ReviewCommand::Scroll {
            rows: i64::from(rows),
        },
        (ActionKind::PageUp, ValidatedArguments::None) => ReviewCommand::Page { pages: -1 },
        (ActionKind::PageDown, ValidatedArguments::None) => ReviewCommand::Page { pages: 1 },
        (ActionKind::CompactNextTab, ValidatedArguments::None) => {
            ReviewCommand::CompactTabMove { delta: 1 }
        }
        (ActionKind::CompactPreviousTab, ValidatedArguments::None) => {
            ReviewCommand::CompactTabMove { delta: -1 }
        }
        (ActionKind::CompactSetTab, ValidatedArguments::CompactTab(tab)) => {
            ReviewCommand::CompactTabSet(tab)
        }
        (ActionKind::HunkAccept, ValidatedArguments::HunkAnchor(anchor)) => {
            ReviewCommand::DecideHunk {
                anchor,
                decision: HunkDecision::AcceptTargetPostimage,
            }
        }
        (ActionKind::HunkReject, ValidatedArguments::HunkAnchor(anchor)) => {
            ReviewCommand::DecideHunk {
                anchor,
                decision: HunkDecision::RejectBasePreimage,
            }
        }
        (ActionKind::HunkClearDecision, ValidatedArguments::HunkAnchor(anchor)) => {
            ReviewCommand::ClearHunkDecision { anchor }
        }
        (ActionKind::SourceReload, ValidatedArguments::ReloadScope(scope)) => {
            ReviewCommand::ReloadSource {
                invocation_id,
                scope,
            }
        }
        _ => return Err(ActionError::InvalidArgument("schema mapping")),
    };
    Ok(command)
}
