pub(super) use std::collections::{BTreeMap, BTreeSet};
pub(super) use std::error::Error;

pub(super) use super::{
    ActionKind, AnchorSide, CanonicalHunkAnchor, CompactTab, DiffDiagnostic, HunkAnchor,
    HunkDecision, LineAnchor, ModelDegradation, ModelDiffRow, ModelError, PaneReason, PaneState,
    PatchStatus, ReloadOutcome, ReloadScope, RepoPath, ReviewCommand, ReviewComparisonV1,
    ReviewCompletion, ReviewFocus, ReviewModel, ReviewPresentation, ReviewRevisionV1, SearchEdit,
    SearchScope, SourceAnchor, TreeRowKind, TypedFilePatch, TypedHunk, TypedRow, ValidatedReload,
    canonical_number, display_path, file_canonical_hunks, file_hunk_anchors, hunk_anchor_spelling,
    percent_decode_path, presentation_count, project_file_diff, project_tree_rows, repo_path,
    resolve_presentation, sort_files, validate_artifact_identity, validate_comparison,
    validate_file,
};

pub(super) type TestResult = Result<(), Box<dyn Error>>;

pub(super) const IDENTITY: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[test]
pub(super) fn model_contract_matrix() -> TestResult {
    section("presentations", anchors::presentation_boundaries())?;
    section("canonical anchors", anchors::canonical_anchor_contract())?;
    section("anchor negatives", anchors::anchor_negatives())?;
    section("tree projection", projections::tree_projection_contract())?;
    section("diff projection", projections::diff_projection_contract())?;
    section("navigation reducers", reducers::navigation_reducers())?;
    section("search editor", reducers::search_editor_contract())?;
    section("typed degradation", reducers::degradation_contract())?;
    section("restoration", reducers::restoration_contract())?;
    section("atomic reload", reducers::atomic_reload_contract())?;
    section(
        "identity visibility",
        reducers::identity_visibility_contract(),
    )?;
    Ok(())
}

pub(super) fn section(name: &str, result: TestResult) -> TestResult {
    result.map_err(|error| format!("{name}: {error}").into())
}

#[test]
fn repo_path_rejects_parent_segments() {
    assert_eq!(repo_path("src/../secret.rs"), Err(ModelError::InvalidPath));
}

#[test]
fn artifact_identity_rejects_uppercase_hex() {
    assert_eq!(
        validate_artifact_identity(
            "ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef01234567"
        ),
        Err(ModelError::InvalidArtifactIdentity)
    );
}

#[test]
pub(super) fn comparison_rejects_a_non_working_tree_target() {
    let comparison = ReviewComparisonV1 {
        base: ReviewRevisionV1::GitObject("0123456789abcdef0123456789abcdef01234567".to_owned()),
        target: ReviewRevisionV1::GitObject("0123456789abcdef0123456789abcdef01234567".to_owned()),
    };
    assert_eq!(
        validate_comparison(&comparison),
        Err(ModelError::InvalidFileMetadata("comparison orientation"))
    );
}

#[test]
fn percent_decode_rejects_encoded_unreserved_bytes() {
    assert_eq!(
        percent_decode_path("src%2Ers"),
        Err(ModelError::EncodedUnreserved)
    );
}

#[test]
fn canonical_number_rejects_leading_zeroes() {
    assert_eq!(canonical_number("01"), Err(ModelError::InvalidSpelling));
}

#[test]
fn line_anchor_build_rejects_an_invalid_identity() -> TestResult {
    let path = repo_path("src/lib.rs")?;
    assert_eq!(
        LineAnchor::build("not-an-identity", &path, AnchorSide::Old, 1),
        Err(ModelError::InvalidArtifactIdentity)
    );
    Ok(())
}

#[test]
fn line_anchor_parse_rejects_an_invalid_scheme() {
    assert_eq!(LineAnchor::parse("wrong"), Err(ModelError::InvalidSpelling));
}

#[test]
pub(super) fn hunk_anchor_build_rejects_an_invalid_identity() -> TestResult {
    let path = repo_path("src/lib.rs")?;
    assert_eq!(
        CanonicalHunkAnchor::build("not-an-identity", &path, 1, 1, 1, 1),
        Err(ModelError::InvalidArtifactIdentity)
    );
    Ok(())
}

#[test]
pub(super) fn hunk_anchor_parse_rejects_an_invalid_scheme() {
    assert_eq!(
        CanonicalHunkAnchor::parse("wrong"),
        Err(ModelError::InvalidSpelling)
    );
}

#[test]
fn validate_file_rejects_an_added_file_with_an_old_path() -> TestResult {
    let file = file(PatchStatus::Added, Some("old.rs"), None, false, vec![])?;
    assert_eq!(
        validate_file(&file),
        Err(ModelError::InvalidFileMetadata("file orientation"))
    );
    Ok(())
}

#[test]
fn sort_files_rejects_duplicate_paths() -> TestResult {
    let first = file(
        PatchStatus::Modified,
        Some("same.rs"),
        Some("same.rs"),
        false,
        vec![],
    )?;
    let second = file(
        PatchStatus::Modified,
        Some("same.rs"),
        Some("same.rs"),
        false,
        vec![],
    )?;
    assert_eq!(
        sort_files(vec![first, second]),
        Err(ModelError::DuplicateFile)
    );
    Ok(())
}

#[test]
fn anchor_side_parse_rejects_an_unknown_side() {
    assert_eq!(AnchorSide::parse("other"), Err(ModelError::InvalidSpelling));
}

#[test]
fn projections_reject_files_without_display_paths() {
    let malformed = TypedFilePatch {
        status: PatchStatus::Added,
        old_path: None,
        new_path: None,
        binary: false,
        hunks: vec![hunk(1, 1, 1, 1, vec![context("line")])],
    };
    assert_eq!(
        display_path(&malformed),
        Err(ModelError::InvalidFileMetadata("display path"))
    );
    assert_eq!(
        project_tree_rows(std::slice::from_ref(&malformed), &BTreeSet::new(), None),
        Err(ModelError::InvalidFileMetadata("display path"))
    );
    assert_eq!(
        project_file_diff(IDENTITY, &malformed, &BTreeMap::new()),
        Err(ModelError::InvalidFileMetadata("display path"))
    );
}

#[test]
pub(super) fn hunk_projections_reject_an_invalid_artifact_identity() -> TestResult {
    let subject = file(
        PatchStatus::Modified,
        Some("subject.rs"),
        Some("subject.rs"),
        false,
        vec![hunk(1, 1, 1, 1, vec![context("line")])],
    )?;
    assert_eq!(
        hunk_anchor_spelling("invalid", &path("subject.rs")?, &subject.hunks[0]),
        Err(ModelError::InvalidArtifactIdentity)
    );
    assert_eq!(
        file_hunk_anchors("invalid", &subject),
        Err(ModelError::InvalidArtifactIdentity)
    );
    assert_eq!(
        file_canonical_hunks("invalid", &subject),
        Err(ModelError::InvalidArtifactIdentity)
    );
    Ok(())
}

#[test]
pub(super) fn model_constructor_rejects_an_invalid_artifact_identity() -> TestResult {
    assert_eq!(
        ReviewModel::new(comparison(), "invalid", fixture_files()?, 1, 80, 20, 10),
        Err(ModelError::InvalidArtifactIdentity)
    );
    Ok(())
}

#[test]
fn active_hunk_anchors_reject_an_oversized_anchor() -> TestResult {
    let long_path = "a".repeat(1_100);
    let files = vec![file(
        PatchStatus::Modified,
        Some(&long_path),
        Some(&long_path),
        false,
        vec![hunk(1, 1, 1, 1, vec![context("line")])],
    )?];
    let mut subject = ReviewModel::new(comparison(), IDENTITY, files, 1, 80, 20, 10)?;
    subject.active_file = Some(path(&long_path)?);
    assert_eq!(
        subject.active_hunk_anchors(),
        Err(ModelError::InvalidAnchor)
    );
    Ok(())
}

#[test]
fn reload_completion_rejects_an_uncorrelated_result() -> TestResult {
    let mut subject = model(80, 20)?;
    assert_eq!(
        subject.complete_reload(ReloadOutcome {
            invocation_id: 1,
            generation: 1,
            expected_source_revision: 1,
            validated: None,
        }),
        Err(ModelError::UncorrelatedReload)
    );
    Ok(())
}

#[test]
fn reducers_reject_commands_when_the_surface_is_hidden() -> TestResult {
    let mut subject = model(80, 20)?;
    subject.visible = false;
    assert_eq!(
        subject.apply(&ReviewCommand::Close),
        Err(ModelError::Unavailable(ActionKind::Close))
    );
    let empty = ReviewModel::new(comparison(), IDENTITY, Vec::new(), 1, 80, 20, 10)?;
    assert_eq!(
        empty.selected_tree_path(None, ActionKind::TreeOpen),
        Err(ModelError::Unavailable(ActionKind::TreeOpen))
    );
    Ok(())
}

// -- fixtures ----------------------------------------------------------

pub(super) fn path(value: &str) -> Result<RepoPath, ModelError> {
    repo_path(value)
}

pub(super) fn context(text: &str) -> TypedRow {
    TypedRow::Context(text.to_owned())
}

pub(super) fn addition(text: &str) -> TypedRow {
    TypedRow::Addition(text.to_owned())
}

pub(super) fn deletion(text: &str) -> TypedRow {
    TypedRow::Deletion(text.to_owned())
}

pub(super) fn hunk(
    old_start: u64,
    old_count: u64,
    new_start: u64,
    new_count: u64,
    rows: Vec<TypedRow>,
) -> TypedHunk {
    TypedHunk {
        old_start,
        old_count,
        new_start,
        new_count,
        rows,
    }
}

pub(super) fn file(
    status: PatchStatus,
    old: Option<&str>,
    new: Option<&str>,
    binary: bool,
    hunks: Vec<TypedHunk>,
) -> Result<TypedFilePatch, ModelError> {
    Ok(TypedFilePatch {
        status,
        old_path: old.map(path).transpose()?,
        new_path: new.map(path).transpose()?,
        binary,
        hunks,
    })
}

pub(super) fn comparison() -> ReviewComparisonV1 {
    ReviewComparisonV1 {
        base: ReviewRevisionV1::GitObject("0123456789abcdef0123456789abcdef01234567".to_owned()),
        target: ReviewRevisionV1::WorkingTree,
    }
}

pub(super) fn fixture_files() -> Result<Vec<TypedFilePatch>, ModelError> {
    Ok(vec![
        file(
            PatchStatus::Added,
            None,
            Some("docs/new-guide.md"),
            false,
            vec![hunk(0, 0, 1, 2, vec![addition("guide"), addition("body")])],
        )?,
        file(
            PatchStatus::Deleted,
            Some("old/legacy.txt"),
            None,
            false,
            vec![hunk(3, 2, 0, 0, vec![deletion("legacy"), deletion("text")])],
        )?,
        file(
            PatchStatus::Modified,
            Some("src/lib/core.rs"),
            Some("src/lib/core.rs"),
            false,
            vec![hunk(
                10,
                2,
                10,
                2,
                vec![
                    context("fn main() {"),
                    deletion("    old();"),
                    addition("    new();"),
                ],
            )],
        )?,
        file(
            PatchStatus::Renamed,
            Some("src/old_name.rs"),
            Some("src/new_name.rs"),
            false,
            vec![hunk(1, 1, 1, 1, vec![context("body")])],
        )?,
        file(
            PatchStatus::Binary,
            Some("assets/logo.png"),
            Some("assets/logo.png"),
            true,
            vec![],
        )?,
        file(
            PatchStatus::Modified,
            Some("mode-change.txt"),
            Some("mode-change.txt"),
            false,
            vec![],
        )?,
    ])
}

pub(super) fn model(width: usize, height: usize) -> Result<ReviewModel, ModelError> {
    let mut subject = ReviewModel::new(
        comparison(),
        IDENTITY,
        fixture_files()?,
        1,
        width,
        height,
        10,
    )?;
    subject.visible = true;
    Ok(subject)
}

pub(super) fn ensure(condition: bool, context: &str) -> TestResult {
    if condition {
        Ok(())
    } else {
        Err(format!("assertion failed: {context}").into())
    }
}

mod anchors;
mod projections;
mod reducers;
