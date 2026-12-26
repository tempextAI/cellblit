#![cfg(test)]

use std::collections::BTreeSet;
use std::error::Error;
use std::io;
use std::path::PathBuf;

use cellblit::{GraphemePool, OptimizedBuffer};

use super::actions::{self, SearchScope};
use super::frame::frame_from_model;
use super::reload::{complete_reload_pair, sync_controller_from_model};
use super::source::ReviewSourceError;
use super::{ReviewScreen, ReviewScreenError};

const ACTIONS_SOURCE: &str = include_str!("../actions.rs");
const ACTIONS_ARGUMENTS_SOURCE: &str = include_str!("../actions/arguments.rs");
const ACTIONS_COMMAND_SOURCE: &str = include_str!("../actions/command.rs");
const ACTIONS_CONTROLLER_SOURCE: &str = include_str!("../actions/controller.rs");
const ACTIONS_REGISTRY_SOURCE: &str = include_str!("../actions/registry.rs");
const MODEL_SOURCE: &str = include_str!("../model.rs");
const MODEL_ANCHORS_SOURCE: &str = include_str!("../model/anchors.rs");
const MODEL_DIFF_SOURCE: &str = include_str!("../model/diff.rs");
const MODEL_REDUCERS_SOURCE: &str = include_str!("../model/reducers.rs");
const MODEL_SEARCH_SOURCE: &str = include_str!("../model/search.rs");
const MODEL_STATE_SOURCE: &str = include_str!("../model/state.rs");
const MODEL_TREE_SOURCE: &str = include_str!("../model/tree.rs");
const SOURCE_SOURCE: &str = include_str!("../source.rs");
const SOURCE_ADAPTER_SOURCE: &str = include_str!("../source/adapter.rs");
const SOURCE_ARTIFACT_SOURCE: &str = include_str!("../source/artifact.rs");
const SOURCE_CONFINEMENT_SOURCE: &str = include_str!("../source/confinement.rs");
const SOURCE_DIGEST_SOURCE: &str = include_str!("../source/digest.rs");
const SOURCE_PARSER_SOURCE: &str = include_str!("../source/parser.rs");
const SOURCE_PROCESS_SOURCE: &str = include_str!("../source/process.rs");
const SOURCE_TYPES_SOURCE: &str = include_str!("../source/types.rs");
const SOURCE_WORKING_TREE_SOURCE: &str = include_str!("../source/working_tree.rs");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ReviewV1Switch(bool);

impl ReviewV1Switch {
    const fn new(enabled: bool) -> Self {
        Self(enabled)
    }

    const fn enabled(self) -> bool {
        self.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReviewCapability {
    UiState,
    InMemoryDecision,
    ReadOnlyReload,
}

const fn action_capability(kind: actions::ActionKind) -> ReviewCapability {
    match kind {
        actions::ActionKind::Toggle
        | actions::ActionKind::Close
        | actions::ActionKind::FocusTree
        | actions::ActionKind::FocusDiff
        | actions::ActionKind::TreeNext
        | actions::ActionKind::TreePrevious
        | actions::ActionKind::TreeToggle
        | actions::ActionKind::TreeOpen
        | actions::ActionKind::Search
        | actions::ActionKind::SearchNext
        | actions::ActionKind::SearchPrevious
        | actions::ActionKind::DiffNextHunk
        | actions::ActionKind::DiffPreviousHunk
        | actions::ActionKind::ScrollUp
        | actions::ActionKind::ScrollDown
        | actions::ActionKind::PageUp
        | actions::ActionKind::PageDown
        | actions::ActionKind::CompactNextTab
        | actions::ActionKind::CompactPreviousTab
        | actions::ActionKind::CompactSetTab => ReviewCapability::UiState,
        actions::ActionKind::HunkAccept
        | actions::ActionKind::HunkReject
        | actions::ActionKind::HunkClearDecision => ReviewCapability::InMemoryDecision,
        actions::ActionKind::SourceReload => ReviewCapability::ReadOnlyReload,
    }
}

const fn command_capability(command: &actions::ReviewCommand) -> ReviewCapability {
    match command {
        actions::ReviewCommand::Toggle
        | actions::ReviewCommand::Close
        | actions::ReviewCommand::Focus(_)
        | actions::ReviewCommand::TreeMove { .. }
        | actions::ReviewCommand::TreeToggle { .. }
        | actions::ReviewCommand::TreeOpen { .. }
        | actions::ReviewCommand::Search { .. }
        | actions::ReviewCommand::SearchMove { .. }
        | actions::ReviewCommand::DiffHunkMove { .. }
        | actions::ReviewCommand::Scroll { .. }
        | actions::ReviewCommand::Page { .. }
        | actions::ReviewCommand::CompactTabMove { .. }
        | actions::ReviewCommand::CompactTabSet(_) => ReviewCapability::UiState,
        actions::ReviewCommand::DecideHunk { .. }
        | actions::ReviewCommand::ClearHunkDecision { .. } => ReviewCapability::InMemoryDecision,
        actions::ReviewCommand::ReloadSource { .. } => ReviewCapability::ReadOnlyReload,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceAuditError {
    MissingTestBoundary,
    ProhibitedSink(&'static str),
}

impl std::fmt::Display for SourceAuditError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl std::error::Error for SourceAuditError {}

fn production_source(source: &str) -> Result<&str, SourceAuditError> {
    source
        .rsplit_once("\n#[cfg(test)]\nmod tests")
        .map(|(production, _)| production)
        .ok_or(SourceAuditError::MissingTestBoundary)
}

fn audit_production_source(source: &str) -> Result<(), SourceAuditError> {
    const PROHIBITED_SINKS: &[&str] = &[
        "fs::write(",
        "std::fs::write(",
        "File::create(",
        ".create(true)",
        ".append(true)",
        ".truncate(true)",
        ".write(true)",
        ".write_all(",
        ".set_len(",
        ".set_permissions(",
        "fs::copy(",
        "std::fs::copy(",
        "fs::remove_file(",
        "fs::remove_dir(",
        "fs::remove_dir_all(",
        "fs::rename(",
        "Command::new(\"sh\")",
        "Command::new(\"bash\")",
        "Command::new(\"zsh\")",
        "\"apply\"",
        "\"commit\"",
        "\"reset\"",
        "\"checkout\"",
        "\"restore\"",
        "\"clean\"",
        "\"add\"",
        "\"rm\"",
        "\"mv\"",
        "\"update-ref\"",
        "\"write-tree\"",
        "\"commit-tree\"",
        "\"merge\"",
        "\"rebase\"",
        "\"push\"",
    ];
    for &sink in PROHIBITED_SINKS {
        if source.contains(sink) {
            return Err(SourceAuditError::ProhibitedSink(sink));
        }
    }
    Ok(())
}

type TestResult = Result<(), Box<dyn Error>>;

#[test]
fn switch_and_no_write_contract() -> TestResult {
    ensure(
        !ReviewV1Switch::default().enabled(),
        "ReviewV1Switch defaults false",
    )?;
    ensure(
        ReviewV1Switch::new(true).enabled(),
        "ReviewV1Switch is a pure boolean value",
    )?;

    let registry = actions::ActionRegistry::new()?;
    let descriptors = registry.descriptors().collect::<Vec<_>>();
    ensure(descriptors.len() == 24, "all 24 action descriptors audited")?;
    let ids = descriptors
        .iter()
        .map(|descriptor| descriptor.id)
        .collect::<BTreeSet<_>>();
    ensure(ids.len() == 24, "all action descriptor ids are unique")?;
    let mut capability_counts = [0_usize; 3];
    for descriptor in descriptors {
        let index = match action_capability(descriptor.kind) {
            ReviewCapability::UiState => 0,
            ReviewCapability::InMemoryDecision => 1,
            ReviewCapability::ReadOnlyReload => 2,
        };
        capability_counts[index] += 1;
    }
    ensure(
        capability_counts == [20, 3, 1],
        "actions have only UI-state, in-memory-decision, or read-only-reload capability",
    )?;

    let command_samples = [
        (actions::ReviewCommand::Toggle, ReviewCapability::UiState),
        (actions::ReviewCommand::Close, ReviewCapability::UiState),
        (
            actions::ReviewCommand::Focus(actions::ReviewFocus::Tree),
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::TreeMove {
                delta: 1,
                extend_selection: false,
            },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::TreeToggle { path: None },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::TreeOpen { path: None },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::Search {
                query: "term".to_owned(),
                scope: actions::SearchScope::All,
            },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::SearchMove { delta: 1 },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::DiffHunkMove { delta: 1 },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::Scroll { rows: 1 },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::Page { pages: 1 },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::CompactTabMove { delta: 1 },
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::CompactTabSet(actions::CompactTab::Tree),
            ReviewCapability::UiState,
        ),
        (
            actions::ReviewCommand::DecideHunk {
                anchor: actions::HunkAnchor::new("hunk")?,
                decision: actions::HunkDecision::AcceptTargetPostimage,
            },
            ReviewCapability::InMemoryDecision,
        ),
        (
            actions::ReviewCommand::ClearHunkDecision {
                anchor: actions::HunkAnchor::new("hunk")?,
            },
            ReviewCapability::InMemoryDecision,
        ),
        (
            actions::ReviewCommand::ReloadSource {
                invocation_id: 1,
                scope: actions::ReloadScope::ActiveFile,
            },
            ReviewCapability::ReadOnlyReload,
        ),
    ];
    for (command, expected) in &command_samples {
        ensure(
            command_capability(command) == *expected,
            "every ReviewCommand variant has its expected allowed capability",
        )?;
    }

    let production_sources = [
        production_source(ACTIONS_SOURCE)?,
        ACTIONS_ARGUMENTS_SOURCE,
        ACTIONS_COMMAND_SOURCE,
        ACTIONS_CONTROLLER_SOURCE,
        ACTIONS_REGISTRY_SOURCE,
        production_source(MODEL_SOURCE)?,
        MODEL_ANCHORS_SOURCE,
        MODEL_DIFF_SOURCE,
        MODEL_REDUCERS_SOURCE,
        MODEL_SEARCH_SOURCE,
        MODEL_STATE_SOURCE,
        MODEL_TREE_SOURCE,
        production_source(SOURCE_SOURCE)?,
        SOURCE_ADAPTER_SOURCE,
        SOURCE_ARTIFACT_SOURCE,
        SOURCE_CONFINEMENT_SOURCE,
        SOURCE_DIGEST_SOURCE,
        SOURCE_PARSER_SOURCE,
        SOURCE_PROCESS_SOURCE,
        SOURCE_TYPES_SOURCE,
        SOURCE_WORKING_TREE_SOURCE,
    ];
    for source_text in production_sources {
        audit_production_source(source_text)?;
    }
    let source_production = production_source(SOURCE_SOURCE)?;
    ensure(
        source_production.matches(".spawn()?").count() == 1,
        "the source adapter starts one sanitized Git child",
    )?;
    for required_read in [
        "\"rev-parse\",",
        "\"diff\",",
        "\"ls-files\",",
        "libc::O_RDONLY",
    ] {
        ensure(
            source_production.contains(required_read),
            "source retains only declared read operations",
        )?;
    }
    ensure(
        matches!(
            audit_production_source("fn injected() { std::fs::write(\"x\", b\"y\"); }"),
            Err(SourceAuditError::ProhibitedSink("fs::write("))
        ),
        "injected write sink is rejected",
    )?;
    ensure(
        matches!(
            audit_production_source("fn injected() { Command::new(\"sh\"); }"),
            Err(SourceAuditError::ProhibitedSink("Command::new(\"sh\")"))
        ),
        "injected shell process is rejected",
    )?;
    for (injected, sink) in [
        (
            "fn injected() { OpenOptions::new().write(true); }",
            ".write(true)",
        ),
        ("fn injected() { fs::copy(a, b); }", "fs::copy("),
        ("fn injected() { let arg = \"commit\"; }", "\"commit\""),
    ] {
        ensure(
            matches!(
                audit_production_source(injected),
                Err(SourceAuditError::ProhibitedSink(actual)) if actual == sink
            ),
            "alternate write capability is rejected",
        )?;
    }

    Ok(())
}

#[test]
fn canonical_root_constructor_rejects_a_missing_repository() {
    assert!(matches!(
        ReviewScreen::from_canonical_root(PathBuf::from("/review-missing-root"), 80, 20),
        Err(ReviewScreenError::Source(_))
    ));
}

#[test]
fn unavailable_screen_rejects_operations_that_require_a_loaded_model() {
    let mut screen = ReviewScreen::unavailable(80, 20);
    let buffer = OptimizedBuffer::new(80, 20);
    let pool = GraphemePool::default();
    assert!(matches!(
        screen.headless_json(&buffer, &pool),
        Err(ReviewScreenError::InvalidState)
    ));
    assert!(matches!(
        screen.submit_search("query".to_owned(), SearchScope::All),
        Err(ReviewScreenError::InvalidState)
    ));
    assert!(matches!(
        screen.start_source_reload(1, 1, 0),
        Err(ReviewScreenError::InvalidState)
    ));
    assert!(matches!(
        screen.complete_source_reload(1, 1, 0, Err(ReviewSourceError::Cancelled)),
        Err(ReviewScreenError::InvalidState)
    ));
}

#[test]
fn direct_review_helpers_reject_an_uncorrelated_reload() -> TestResult {
    use std::fs;
    use std::process::Command;

    struct TempDirGuard(PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    let base = std::env::temp_dir().join(format!(
        "genesis-review-helpers-fixture-{}",
        std::process::id()
    ));
    drop(fs::remove_dir_all(&base));
    fs::create_dir_all(&base)?;
    let _guard = TempDirGuard(base.clone());

    let non_git = base.join("not-a-repo");
    fs::create_dir_all(&non_git)?;
    assert!(
        ReviewScreen::from_canonical_root(non_git.canonicalize()?, 80, 20).is_err(),
        "negative control: a non-git directory must be rejected"
    );

    let repo = base.join("repo");
    fs::create_dir_all(&repo)?;
    let run_git = |args: &[&str]| -> TestResult {
        let status = Command::new("git")
            .current_dir(&repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .status()?;
        ensure(status.success(), &format!("git {args:?} failed"))
    };
    run_git(&["init", "-q"])?;
    fs::write(
        repo.join("sample.rs"),
        "pub fn answer() -> u32 {\n    41\n}\n",
    )?;
    run_git(&["add", "sample.rs"])?;
    run_git(&["commit", "-q", "-m", "initial"])?;
    fs::write(
        repo.join("sample.rs"),
        "pub fn answer() -> u32 {\n    42\n}\n",
    )?;

    let root = repo.canonicalize()?;
    let mut screen = ReviewScreen::from_canonical_root(root, 80, 20)?;
    let ready = screen.ready.as_mut().ok_or("ready review")?;
    assert!(matches!(
        complete_reload_pair(ready, 99, 1, 0, None),
        Err(ReviewScreenError::Action)
    ));
    sync_controller_from_model(ready)?;
    let _frame = frame_from_model(&ready.model, None)?;
    Ok(())
}

#[test]
fn invocation_counter_rejects_overflow() {
    let mut screen = ReviewScreen::unavailable(80, 20);
    screen.next_invocation_id = u64::MAX;
    assert!(matches!(
        screen.take_invocation_id(),
        Err(ReviewScreenError::InvocationOverflow)
    ));
}

fn ensure(condition: bool, message: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message).into())
    }
}
