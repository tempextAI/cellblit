use cellblit::unicode::graphemes;

use super::ReviewScreen;
use super::actions::{CompactTab, HunkDecision, ReviewFocus, ReviewPresentation};
use super::model::{DiffDiagnostic, ModelDiffRow, ReviewModel, StatusHeader, TreeRow, TreeRowKind};
use super::render::{self, CheckedReviewFrame, PaneViewports, ReviewRenderError, RowViewport};
use super::sanitize::{self, CheckedCellText, ReviewTextIngress};
use super::screen::ReviewFallback;
use super::source::{PatchStatus, RepoPath};

impl ReviewScreen {
    pub(super) fn fallback_frame(&self, fallback: ReviewFallback) -> CheckedReviewFrame {
        let mut status = self.ready.as_ref().map_or_else(
            || StatusHeader {
                base: "unavailable".to_owned(),
                target: "working-tree".to_owned(),
                artifact: fallback.label().to_owned(),
                changed_files: 0,
                decisions: 0,
            },
            |ready| ready.model.status_header(),
        );
        if self.ready.is_some() {
            status.base = format!("[{}] {}", fallback.label(), status.base);
        }
        CheckedReviewFrame::from_projections(
            ReviewPresentation::StatusOnly,
            CompactTab::Tree,
            ReviewFocus::Tree,
            0,
            &status,
            &[],
            &[],
        )
    }
}

/// The first row of each pane.
///
/// The model keeps one scroll row, for the pane with focus. The tree starts
/// where its cursor is visible, at the model's row when the tree has focus;
/// the diff starts at the model's row when it has focus, and otherwise at
/// the header of its current hunk, so neither pane scrolls with the other.
pub(super) fn pane_viewports(model: &ReviewModel, height: usize) -> PaneViewports {
    let rows = render::pane_rows(model.presentation(), height).max(1);
    let cursor = model.tree_cursor();
    let tree_base = if model.focus() == ReviewFocus::Tree {
        model.vertical_row()
    } else {
        0
    };
    let tree_start = if cursor < tree_base {
        cursor
    } else if cursor >= tree_base.saturating_add(rows) {
        cursor + 1 - rows
    } else {
        tree_base
    };
    let diff_start = if model.focus() == ReviewFocus::Diff {
        model.vertical_row()
    } else {
        let anchor = model
            .source_anchor()
            .map(|anchor| anchor.spelling().to_owned());
        model
            .project_active_diff()
            .iter()
            .position(|row| match row {
                ModelDiffRow::HunkHeader { anchor: header, .. } => {
                    anchor.as_deref() == Some(header.as_str())
                }
                _ => false,
            })
            .unwrap_or(0)
    };
    PaneViewports {
        tree: RowViewport::from_start(tree_start),
        diff: RowViewport::from_start(diff_start),
    }
}

pub(super) fn frame_from_model(
    model: &ReviewModel,
    notice: Option<&str>,
) -> Result<CheckedReviewFrame, ReviewRenderError> {
    let mut status = model.status_header();
    if let Some(notice) = notice {
        status.base = format!("[{notice}] {}", status.base);
    }
    Ok(CheckedReviewFrame::from_projections(
        model.presentation(),
        model.compact_tab(),
        model.focus(),
        match model.focus() {
            ReviewFocus::Tree => model.tree_cursor(),
            ReviewFocus::Diff => model.vertical_row(),
        },
        &status,
        &model.visible_tree_rows(),
        &model.project_active_diff(),
    ))
}

pub(super) fn search_draft_preview(draft: &str) -> String {
    const MAX_GRAPHEMES: usize = 12;

    let mut values = graphemes(draft);
    let mut preview = values.by_ref().take(MAX_GRAPHEMES).collect::<String>();
    if values.next().is_some() {
        preview.push_str("...");
    } else if preview.is_empty() {
        preview.push('_');
    }
    preview
}

pub(super) fn append_semantic_rows(output: &mut String, model: &ReviewModel) {
    let tree_rows = model.visible_tree_rows();
    let diff_rows = model.project_active_diff();
    let mut first = true;
    for (index, row) in tree_rows.iter().enumerate() {
        append_semantic_row(
            output,
            &mut first,
            "tree",
            index,
            tree_row_kind(row),
            &checked_tree_text(
                row,
                model.focus() == ReviewFocus::Tree && index == model.tree_cursor(),
            ),
        );
    }
    for (index, row) in diff_rows.iter().enumerate() {
        let (kind, text) = checked_diff_text(
            row,
            model.focus() == ReviewFocus::Diff && index == model.vertical_row(),
        );
        append_semantic_row(output, &mut first, "diff", index, kind, &text);
    }
}

pub(super) fn append_semantic_row(
    output: &mut String,
    first: &mut bool,
    pane: &str,
    index: usize,
    kind: &str,
    text: &CheckedCellText,
) {
    if !*first {
        output.push(',');
    }
    *first = false;
    output.push_str("{\"pane\":");
    push_json_string(output, pane);
    output.push_str(",\"index\":");
    output.push_str(&index.to_string());
    output.push_str(",\"kind\":");
    push_json_string(output, kind);
    output.push_str(",\"text\":");
    push_json_string(output, text.checked_text());
    output.push('}');
}

pub(super) fn checked_tree_text(row: &TreeRow, focused: bool) -> CheckedCellText {
    let indent = "  ".repeat(row.depth);
    let (icon, status) = match row.kind {
        TreeRowKind::Directory { expanded: true } => ("v ", ""),
        TreeRowKind::Directory { expanded: false } => ("> ", ""),
        TreeRowKind::File { status } => ("  ", patch_status(status)),
    };
    sanitize::sanitize_review_fragments(
        ReviewTextIngress::Path,
        &[
            if focused { ">" } else { " " },
            &indent,
            icon,
            status,
            row.path.as_str(),
        ],
    )
}

pub(super) fn checked_diff_text(
    row: &ModelDiffRow,
    focused: bool,
) -> (&'static str, CheckedCellText) {
    let (kind, checked) = match row {
        ModelDiffRow::FileHeader {
            status,
            old_path,
            new_path,
        } => {
            let old = old_path.as_ref().map_or("/dev/null", RepoPath::as_str);
            let new = new_path.as_ref().map_or("/dev/null", RepoPath::as_str);
            (
                "file",
                sanitize::sanitize_review_fragments(
                    ReviewTextIngress::Path,
                    &["file ", patch_status(*status), old, " -> ", new],
                ),
            )
        }
        ModelDiffRow::HunkHeader {
            old_start,
            old_count,
            new_start,
            new_count,
            ..
        } => (
            "hunk",
            sanitize::sanitize_review_text(
                ReviewTextIngress::DiffRow,
                &format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@"),
            ),
        ),
        ModelDiffRow::Context {
            old_line,
            new_line,
            text,
        } => (
            "context",
            checked_source_text(" ", Some(*old_line), Some(*new_line), text),
        ),
        ModelDiffRow::Addition { new_line, text } => (
            "addition",
            checked_source_text("+", None, Some(*new_line), text),
        ),
        ModelDiffRow::Deletion { old_line, text } => (
            "deletion",
            checked_source_text("-", Some(*old_line), None, text),
        ),
        ModelDiffRow::OldNoNewline { old_line } => (
            "old-no-newline",
            sanitize::sanitize_review_text(
                ReviewTextIngress::DiffRow,
                &format!("\\ no newline after base line {old_line}"),
            ),
        ),
        ModelDiffRow::NewNoNewline { new_line } => (
            "new-no-newline",
            sanitize::sanitize_review_text(
                ReviewTextIngress::DiffRow,
                &format!("\\ no newline after target line {new_line}"),
            ),
        ),
        ModelDiffRow::Binary => (
            "binary",
            sanitize::sanitize_review_text(
                ReviewTextIngress::Status,
                "binary file; content unavailable",
            ),
        ),
        ModelDiffRow::Empty => (
            "empty",
            sanitize::sanitize_review_text(ReviewTextIngress::Status, "no textual changes"),
        ),
        ModelDiffRow::Decision { decision, .. } => (
            "decision",
            sanitize::sanitize_review_text(
                ReviewTextIngress::Status,
                match decision {
                    HunkDecision::AcceptTargetPostimage => "decision: accept target (record only)",
                    HunkDecision::RejectBasePreimage => "decision: reject target (record only)",
                },
            ),
        ),
        ModelDiffRow::Diagnostic { reason } => {
            let message = match reason {
                DiffDiagnostic::DeclaredCountMismatch {
                    side,
                    declared,
                    counted,
                } => format!("diagnostic: {side} count {declared}, projected {counted}"),
                DiffDiagnostic::CoordinateOverflow => {
                    "diagnostic: source coordinate overflow".to_owned()
                }
            };
            (
                "diagnostic",
                sanitize::sanitize_review_text(ReviewTextIngress::Diagnostic, &message),
            )
        }
    };
    if focused {
        (
            "focus",
            sanitize::sanitize_review_fragments(
                ReviewTextIngress::Status,
                &[">", checked.checked_text()],
            ),
        )
    } else {
        (kind, checked)
    }
}

pub(super) fn checked_source_text(
    mark: &str,
    old_line: Option<u64>,
    new_line: Option<u64>,
    text: &str,
) -> CheckedCellText {
    let old = old_line.map_or_else(|| "-".to_owned(), |line| line.to_string());
    let new = new_line.map_or_else(|| "-".to_owned(), |line| line.to_string());
    sanitize::sanitize_review_fragments(
        ReviewTextIngress::DiffRow,
        &[mark, " ", &old, ":", &new, " ", text],
    )
}

pub(super) const fn tree_row_kind(row: &TreeRow) -> &'static str {
    match row.kind {
        TreeRowKind::Directory { expanded: true } => "directory-expanded",
        TreeRowKind::Directory { expanded: false } => "directory-collapsed",
        TreeRowKind::File { status } => match status {
            PatchStatus::Modified => "file-modified",
            PatchStatus::Added => "file-added",
            PatchStatus::Deleted => "file-deleted",
            PatchStatus::Renamed => "file-renamed",
            PatchStatus::Binary => "file-binary",
        },
    }
}

pub(super) const fn patch_status(status: PatchStatus) -> &'static str {
    match status {
        PatchStatus::Modified => "M ",
        PatchStatus::Added => "A ",
        PatchStatus::Deleted => "D ",
        PatchStatus::Renamed => "R ",
        PatchStatus::Binary => "B ",
    }
}

pub(super) fn push_json_string(output: &mut String, value: &str) {
    output.push('"');
    for value in value.chars() {
        match value {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\u{08}' => output.push_str("\\b"),
            '\u{0c}' => output.push_str("\\f"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if value <= '\u{1f}' => output.push_str(&format!("\\u{:04x}", u32::from(value))),
            value => output.push(value),
        }
    }
    output.push('"');
}
