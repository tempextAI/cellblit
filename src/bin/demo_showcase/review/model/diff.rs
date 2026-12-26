use std::collections::BTreeMap;

use super::super::source::{PatchStatus, RepoPath, TypedFilePatch, TypedHunk, TypedRow};
use super::{
    CanonicalHunkAnchor, HunkAnchor, HunkDecision, ModelDegradation, ModelError, display_path,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffDiagnostic {
    DeclaredCountMismatch {
        side: &'static str,
        declared: u64,
        counted: u64,
    },
    CoordinateOverflow,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelDiffRow {
    FileHeader {
        status: PatchStatus,
        old_path: Option<RepoPath>,
        new_path: Option<RepoPath>,
    },
    HunkHeader {
        anchor: String,
        old_start: u64,
        old_count: u64,
        new_start: u64,
        new_count: u64,
    },
    Context {
        old_line: u64,
        new_line: u64,
        text: String,
    },
    Addition {
        new_line: u64,
        text: String,
    },
    Deletion {
        old_line: u64,
        text: String,
    },
    OldNoNewline {
        old_line: u64,
    },
    NewNoNewline {
        new_line: u64,
    },
    Binary,
    Empty,
    Decision {
        anchor: String,
        decision: HunkDecision,
    },
    Diagnostic {
        reason: DiffDiagnostic,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchTarget {
    Tree { path: RepoPath },
    Diff { path: RepoPath, row: usize },
}

pub fn diff_row_matches(row: &ModelDiffRow, query: &str) -> bool {
    match row {
        ModelDiffRow::FileHeader {
            old_path, new_path, ..
        } => old_path
            .iter()
            .chain(new_path.iter())
            .any(|path| path.as_str().contains(query)),
        ModelDiffRow::HunkHeader { anchor, .. } | ModelDiffRow::Decision { anchor, .. } => {
            anchor.contains(query)
        }
        ModelDiffRow::Context { text, .. }
        | ModelDiffRow::Addition { text, .. }
        | ModelDiffRow::Deletion { text, .. } => text.contains(query),
        ModelDiffRow::OldNoNewline { .. } | ModelDiffRow::NewNoNewline { .. } => {
            "no newline".contains(query)
        }
        ModelDiffRow::Binary => "binary".contains(query),
        ModelDiffRow::Empty => "empty".contains(query),
        ModelDiffRow::Diagnostic { .. } => "diagnostic".contains(query),
    }
}

pub fn hunk_anchor_spelling(
    artifact: &str,
    path: &RepoPath,
    hunk: &TypedHunk,
) -> Result<String, ModelError> {
    Ok(CanonicalHunkAnchor::build(
        artifact,
        path,
        hunk.old_start,
        hunk.old_count,
        hunk.new_start,
        hunk.new_count,
    )?
    .spelling()
    .to_owned())
}

/// Canonical hunk anchors for one file, in hunk order. An anchor that exceeds
/// the controller's 1024-byte bound is a typed model error, never omission.
pub fn file_hunk_anchors(
    artifact: &str,
    file: &TypedFilePatch,
) -> Result<Vec<HunkAnchor>, ModelError> {
    let path = display_path(file)?;
    let mut anchors = Vec::new();
    for hunk in &file.hunks {
        let spelling = hunk_anchor_spelling(artifact, path, hunk)?;
        anchors.push(HunkAnchor::new(spelling).map_err(|_| ModelError::InvalidAnchor)?);
    }
    Ok(anchors)
}

pub fn find_degradation(artifact: &str, files: &[TypedFilePatch]) -> Option<ModelDegradation> {
    for file in files {
        if file_hunk_anchors(artifact, file).is_err()
            && let Ok(path) = display_path(file)
        {
            return Some(ModelDegradation::AnchorTooLong { path: path.clone() });
        }
    }
    None
}

pub fn file_canonical_hunks(
    artifact: &str,
    file: &TypedFilePatch,
) -> Result<Vec<CanonicalHunkAnchor>, ModelError> {
    let path = display_path(file)?;
    let mut anchors = Vec::new();
    for hunk in &file.hunks {
        anchors.push(CanonicalHunkAnchor::build(
            artifact,
            path,
            hunk.old_start,
            hunk.old_count,
            hunk.new_start,
            hunk.new_count,
        )?);
    }
    Ok(anchors)
}

#[derive(Clone, Copy)]
struct SideCounter {
    line: u64,
    counted: u64,
    overflow: bool,
}

impl SideCounter {
    const fn new(start: u64) -> Self {
        Self {
            line: start,
            counted: 0,
            overflow: false,
        }
    }

    const fn advance(&mut self) -> u64 {
        let current = self.line;
        if let Some(next) = self.line.checked_add(1) {
            self.line = next;
        } else {
            self.overflow = true;
        }
        self.counted += 1;
        current
    }
}

pub fn project_file_diff(
    artifact: &str,
    file: &TypedFilePatch,
    decisions: &BTreeMap<HunkAnchor, HunkDecision>,
) -> Result<Vec<ModelDiffRow>, ModelError> {
    let mut rows = vec![ModelDiffRow::FileHeader {
        status: file.status,
        old_path: file.old_path.clone(),
        new_path: file.new_path.clone(),
    }];
    if file.binary {
        rows.push(ModelDiffRow::Binary);
        return Ok(rows);
    }
    if file.hunks.is_empty() {
        rows.push(ModelDiffRow::Empty);
        return Ok(rows);
    }
    let path = display_path(file)?;
    for hunk in &file.hunks {
        let anchor = hunk_anchor_spelling(artifact, path, hunk)?;
        rows.push(ModelDiffRow::HunkHeader {
            anchor: anchor.clone(),
            old_start: hunk.old_start,
            old_count: hunk.old_count,
            new_start: hunk.new_start,
            new_count: hunk.new_count,
        });
        if let Ok(key) = HunkAnchor::new(anchor.clone())
            && let Some(decision) = decisions.get(&key)
        {
            rows.push(ModelDiffRow::Decision {
                anchor,
                decision: *decision,
            });
        }
        let mut old = SideCounter::new(hunk.old_start);
        let mut new = SideCounter::new(hunk.new_start);
        let mut last_old = hunk.old_start;
        let mut last_new = hunk.new_start;
        for row in &hunk.rows {
            match row {
                TypedRow::Context(text) => {
                    last_old = old.line;
                    last_new = new.line;
                    let (old_line, new_line) = (old.advance(), new.advance());
                    rows.push(ModelDiffRow::Context {
                        old_line,
                        new_line,
                        text: text.clone(),
                    });
                }
                TypedRow::Addition(text) => {
                    last_new = new.line;
                    let new_line = new.advance();
                    rows.push(ModelDiffRow::Addition {
                        new_line,
                        text: text.clone(),
                    });
                }
                TypedRow::Deletion(text) => {
                    last_old = old.line;
                    let old_line = old.advance();
                    rows.push(ModelDiffRow::Deletion {
                        old_line,
                        text: text.clone(),
                    });
                }
                TypedRow::OldNoNewline => {
                    rows.push(ModelDiffRow::OldNoNewline { old_line: last_old });
                }
                TypedRow::NewNoNewline => {
                    rows.push(ModelDiffRow::NewNoNewline { new_line: last_new });
                }
            }
        }
        if old.overflow || new.overflow {
            rows.push(ModelDiffRow::Diagnostic {
                reason: DiffDiagnostic::CoordinateOverflow,
            });
        }
        if old.counted != hunk.old_count {
            rows.push(ModelDiffRow::Diagnostic {
                reason: DiffDiagnostic::DeclaredCountMismatch {
                    side: "old",
                    declared: hunk.old_count,
                    counted: old.counted,
                },
            });
        }
        if new.counted != hunk.new_count {
            rows.push(ModelDiffRow::Diagnostic {
                reason: DiffDiagnostic::DeclaredCountMismatch {
                    side: "new",
                    declared: hunk.new_count,
                    counted: new.counted,
                },
            });
        }
    }
    Ok(rows)
}
