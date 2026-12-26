use super::{
    BTreeMap, CanonicalHunkAnchor, DiffDiagnostic, HunkDecision, IDENTITY, ModelDiffRow,
    ModelError, PatchStatus, ReviewCommand, ReviewFocus, SearchScope, SourceAnchor, TestResult,
    TreeRowKind, TypedRow, addition, context, deletion, ensure, file, fixture_files, hunk, model,
    path, project_file_diff,
};

pub(super) fn tree_projection_contract() -> TestResult {
    let mut subject = model(80, 20)?;
    let collapsed = subject.visible_tree_rows();
    let spellings: Vec<&str> = collapsed.iter().map(|row| row.path.as_str()).collect();
    ensure(
        spellings == ["assets", "docs", "mode-change.txt", "old", "src"],
        "collapsed tree shows only top-level rows, sorted",
    )?;
    ensure(
        collapsed.iter().all(|row| {
            matches!(
                row.kind,
                TreeRowKind::Directory { expanded: false } | TreeRowKind::File { .. }
            )
        }),
        "directories start collapsed",
    )?;
    subject.apply(&ReviewCommand::TreeToggle {
        path: Some(path("src")?),
    })?;
    let expanded_rows = subject.visible_tree_rows();
    let expanded_paths: Vec<&str> = expanded_rows.iter().map(|row| row.path.as_str()).collect();
    ensure(
        expanded_paths
            == [
                "assets",
                "docs",
                "mode-change.txt",
                "old",
                "src",
                "src/lib",
                "src/new_name.rs",
            ],
        "expanding src reveals its directory and file children",
    )?;
    let src_row = expanded_rows.iter().find(|row| row.path.as_str() == "src");
    ensure(
        matches!(
            src_row.map(|row| &row.kind),
            Some(TreeRowKind::Directory { expanded: true })
        ),
        "expanded directory is marked",
    )?;
    let expansion_before = subject.expansion().clone();
    ensure(
        subject.apply(&ReviewCommand::TreeToggle {
            path: Some(path("mode-change.txt")?),
        }) == Err(ModelError::InvalidPath),
        "file path cannot enter the expansion set",
    )?;
    ensure(
        subject.expansion() == &expansion_before,
        "failed file toggle leaves expansion unchanged",
    )?;
    // Search filtering scopes the tree projection.
    subject.apply(&ReviewCommand::Search {
        query: "core".to_owned(),
        scope: SearchScope::Tree,
    })?;
    let filtered_paths: Vec<String> = subject
        .visible_tree_rows()
        .into_iter()
        .map(|row| row.path.as_str().to_owned())
        .collect();
    ensure(
        filtered_paths == ["src", "src/lib", "src/lib/core.rs"],
        "search keeps matching files and their ancestors only",
    )?;
    ensure(subject.tree_match_count() == 1, "tree match count")?;
    ensure(
        subject.tree_cursor() == 2 && subject.focus() == ReviewFocus::Tree,
        "tree search selects the matching stable row and focus",
    )?;
    Ok(())
}

pub(super) fn diff_projection_contract() -> TestResult {
    let files = fixture_files()?;
    let core = files
        .iter()
        .find(|file| {
            file.new_path
                .as_ref()
                .is_some_and(|candidate| candidate.as_str() == "src/lib/core.rs")
        })
        .cloned()
        .ok_or("core fixture missing")?;
    let rows = project_file_diff(IDENTITY, &core, &BTreeMap::new())?;
    let expected_anchor =
        CanonicalHunkAnchor::build(IDENTITY, &path("src/lib/core.rs")?, 10, 2, 10, 2)?
            .spelling()
            .to_owned();
    ensure(
        rows == vec![
            ModelDiffRow::FileHeader {
                status: PatchStatus::Modified,
                old_path: Some(path("src/lib/core.rs")?),
                new_path: Some(path("src/lib/core.rs")?),
            },
            ModelDiffRow::HunkHeader {
                anchor: expected_anchor,
                old_start: 10,
                old_count: 2,
                new_start: 10,
                new_count: 2,
            },
            ModelDiffRow::Context {
                old_line: 10,
                new_line: 10,
                text: "fn main() {".to_owned(),
            },
            ModelDiffRow::Deletion {
                old_line: 11,
                text: "    old();".to_owned(),
            },
            ModelDiffRow::Addition {
                new_line: 11,
                text: "    new();".to_owned(),
            },
        ],
        "typed rows with exact line numbers and canonical hunk header",
    )?;
    // No-newline markers carry the last row number of their side.
    let no_newline = file(
        PatchStatus::Modified,
        Some("nn.txt"),
        Some("nn.txt"),
        false,
        vec![hunk(
            1,
            2,
            1,
            2,
            vec![
                deletion("tail old"),
                TypedRow::OldNoNewline,
                addition("tail new"),
                TypedRow::NewNoNewline,
            ],
        )],
    )?;
    let nn_rows = project_file_diff(IDENTITY, &no_newline, &BTreeMap::new())?;
    ensure(
        nn_rows.contains(&ModelDiffRow::OldNoNewline { old_line: 1 }),
        "old no-newline marker carries the last old line",
    )?;
    ensure(
        nn_rows.contains(&ModelDiffRow::NewNoNewline { new_line: 1 }),
        "new no-newline marker carries the last new line",
    )?;
    let binary = file(
        PatchStatus::Binary,
        Some("b.bin"),
        Some("b.bin"),
        true,
        vec![],
    )?;
    ensure(
        project_file_diff(IDENTITY, &binary, &BTreeMap::new())?.contains(&ModelDiffRow::Binary),
        "binary file projects a Binary row",
    )?;
    let empty = file(
        PatchStatus::Modified,
        Some("e.txt"),
        Some("e.txt"),
        false,
        vec![],
    )?;
    ensure(
        project_file_diff(IDENTITY, &empty, &BTreeMap::new())?.contains(&ModelDiffRow::Empty),
        "hunkless non-binary file projects an Empty row",
    )?;
    // Declared-count mismatch produces a typed diagnostic, never silence.
    let mismatch = file(
        PatchStatus::Modified,
        Some("m.txt"),
        Some("m.txt"),
        false,
        vec![hunk(1, 5, 1, 1, vec![context("one")])],
    )?;
    let mismatch_rows = project_file_diff(IDENTITY, &mismatch, &BTreeMap::new())?;
    ensure(
        mismatch_rows.contains(&ModelDiffRow::Diagnostic {
            reason: DiffDiagnostic::DeclaredCountMismatch {
                side: "old",
                declared: 5,
                counted: 1,
            },
        }),
        "declared-count mismatch produces a Diagnostic row",
    )?;
    // Decision row appears next to the decided hunk.
    let mut decided = model(80, 20)?;
    decided.apply(&ReviewCommand::TreeOpen {
        path: Some(path("src/lib/core.rs")?),
    })?;
    let hunk_key = decided
        .active_hunk_anchors()?
        .first()
        .cloned()
        .ok_or("active hunk anchor missing")?;
    decided.apply(&ReviewCommand::DecideHunk {
        anchor: hunk_key,
        decision: HunkDecision::AcceptTargetPostimage,
    })?;
    let decided_rows = decided.project_active_diff();
    let decision_spelling = decided
        .source_anchor()
        .map(SourceAnchor::spelling)
        .ok_or("source anchor missing")?
        .to_owned();
    ensure(
        decided_rows.contains(&ModelDiffRow::Decision {
            anchor: decision_spelling,
            decision: HunkDecision::AcceptTargetPostimage,
        }),
        "decision row projected beside its hunk",
    )?;
    Ok(())
}
