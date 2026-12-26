use std::collections::{BTreeMap, BTreeSet};

use super::super::source::{PatchStatus, RepoPath, TypedFilePatch, TypedRow};
use super::{ModelError, repo_path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TreeRowKind {
    Directory { expanded: bool },
    File { status: PatchStatus },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeRow {
    pub path: RepoPath,
    pub depth: usize,
    pub kind: TreeRowKind,
}

pub fn display_path(file: &TypedFilePatch) -> Result<&RepoPath, ModelError> {
    let preferred = if file.status == PatchStatus::Deleted {
        file.old_path.as_ref().or(file.new_path.as_ref())
    } else {
        file.new_path.as_ref().or(file.old_path.as_ref())
    };
    preferred.ok_or(ModelError::InvalidFileMetadata("display path"))
}

pub fn validate_file(file: &TypedFilePatch) -> Result<(), ModelError> {
    let paths_ok = match file.status {
        PatchStatus::Added => file.old_path.is_none() && file.new_path.is_some(),
        PatchStatus::Deleted => file.old_path.is_some() && file.new_path.is_none(),
        PatchStatus::Modified | PatchStatus::Renamed | PatchStatus::Binary => {
            file.old_path.is_some() && file.new_path.is_some()
        }
    };
    if !paths_ok {
        return Err(ModelError::InvalidFileMetadata("file orientation"));
    }
    if file.binary && !file.hunks.is_empty() {
        return Err(ModelError::InvalidFileMetadata("binary with hunks"));
    }
    for hunk in &file.hunks {
        for row in &hunk.rows {
            let text_ok = match row {
                TypedRow::Context(text) | TypedRow::Addition(text) | TypedRow::Deletion(text) => {
                    !text.contains('\n')
                }
                TypedRow::OldNoNewline | TypedRow::NewNoNewline => true,
            };
            if !text_ok {
                return Err(ModelError::InvalidFileMetadata("row text"));
            }
        }
    }
    display_path(file)?;
    Ok(())
}

pub fn sort_files(mut files: Vec<TypedFilePatch>) -> Result<Vec<TypedFilePatch>, ModelError> {
    for file in &files {
        validate_file(file)?;
    }
    files.sort_by(|left, right| {
        left.old_path
            .cmp(&right.old_path)
            .then(left.new_path.cmp(&right.new_path))
    });
    let duplicate = files
        .windows(2)
        .any(|pair| pair[0].old_path == pair[1].old_path && pair[0].new_path == pair[1].new_path);
    if duplicate {
        return Err(ModelError::DuplicateFile);
    }
    Ok(files)
}

fn ancestor_paths(path: &str) -> Vec<String> {
    let mut ancestors = Vec::new();
    let mut prefix = String::new();
    for component in path.split('/') {
        if !prefix.is_empty() {
            prefix.push('/');
        }
        prefix.push_str(component);
        ancestors.push(prefix.clone());
    }
    ancestors.truncate(ancestors.len().saturating_sub(1));
    ancestors
}

pub fn project_tree_rows(
    files: &[TypedFilePatch],
    expanded: &BTreeSet<RepoPath>,
    query: Option<&str>,
) -> Result<Vec<TreeRow>, ModelError> {
    let expanded_strings: Vec<&str> = expanded.iter().map(RepoPath::as_str).collect();
    let mut rows: BTreeMap<String, TreeRowKind> = BTreeMap::new();
    for file in files {
        let display = display_path(file)?.as_str().to_owned();
        for ancestor in ancestor_paths(&display) {
            let is_open = expanded_strings.iter().any(|path| *path == ancestor);
            rows.entry(ancestor)
                .or_insert(TreeRowKind::Directory { expanded: is_open });
        }
        rows.insert(
            display,
            TreeRowKind::File {
                status: file.status,
            },
        );
    }
    let file_matches_query = |path: &String| query.is_none_or(|query| path.contains(query));
    let visible_files: Vec<String> = rows
        .iter()
        .filter(|(_, kind)| matches!(kind, TreeRowKind::File { .. }))
        .map(|(path, _)| path.clone())
        .filter(|path| file_matches_query(path))
        .collect();
    let mut projected = Vec::new();
    for (path, kind) in rows {
        let ancestors_open = || {
            ancestor_paths(&path)
                .iter()
                .all(|ancestor| expanded_strings.iter().any(|open| open == ancestor))
        };
        let keep = match &kind {
            TreeRowKind::File { .. } => match query {
                Some(_) => visible_files.iter().any(|visible| visible == &path),
                None => ancestors_open(),
            },
            TreeRowKind::Directory { .. } => match query {
                Some(_) => visible_files
                    .iter()
                    .any(|visible| visible.starts_with(&format!("{path}/"))),
                None => ancestors_open(),
            },
        };
        if !keep {
            continue;
        }
        let kind = match kind {
            TreeRowKind::Directory { expanded } => TreeRowKind::Directory { expanded },
            TreeRowKind::File { status } => TreeRowKind::File { status },
        };
        projected.push(TreeRow {
            path: repo_path(&path)?,
            depth: path.matches('/').count(),
            kind,
        });
    }
    Ok(projected)
}

pub fn tree_match_count(files: &[TypedFilePatch], query: &str) -> usize {
    files
        .iter()
        .filter(|file| display_path(file).is_ok_and(|path| path.as_str().contains(query)))
        .count()
}
