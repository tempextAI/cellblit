//! Headless acceptance for the default-off `demo_showcase --review-v1` path
//! (PRS-V1 01-02 Task 3).
//!
//! Each case builds a small Git repository in a temporary directory, runs the
//! built binary from inside it, and reads the `genesis.review.headless.v1`
//! object from stdout. The test checks what a user of the binary can observe:
//! the presentation chosen for each terminal size, the rows and cells drawn,
//! the visible markers for unsafe scalars, the failure for an unreadable
//! source, the default-off path, and that no run changes the repository.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SCHEMA: &str = "genesis.review.headless.v1";
const OK_MARKER: &str = "REVIEW_V1_HEADLESS_OK";

/// Run `git` in `dir` with a fixed identity, fixed dates, and no user or
/// system configuration, so commit identities are the same on every host.
fn git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Review Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
        .env("GIT_COMMITTER_NAME", "Review Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(dir: &Path, path: &str, bytes: &[u8]) {
    let full = dir.join(path);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create fixture directory");
    }
    fs::write(full, bytes).expect("write fixture file");
}

/// A repository with one commit and no changes.
fn clean_repository() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temporary directory");
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    write(root, "kept.txt", b"one\ntwo\nthree\n");
    write(root, "renamed-from.txt", b"alpha\nbeta\ngamma\ndelta\n");
    write(root, "removed.txt", b"remove me\n");
    write(root, "src/lib.rs", b"pub fn value() -> u8 {\n    1\n}\n");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", "base"]);
    dir
}

/// The clean repository plus every file kind the tree draws: modified,
/// added, deleted, renamed, binary, wide and combining Unicode, and file
/// names that hold C1, bidirectional and format scalars.
fn changed_repository() -> tempfile::TempDir {
    let dir = clean_repository();
    let root = dir.path();
    write(root, "kept.txt", b"one\nTWO\nthree\nfour\n");
    write(
        root,
        "src/lib.rs",
        b"pub fn value() -> u8 {\n    2\n}\n\npub fn other() {}\n",
    );
    fs::remove_file(root.join("removed.txt")).expect("remove fixture file");
    git(root, &["mv", "renamed-from.txt", "renamed-to.txt"]);
    write(root, "added.txt", b"new file\n");
    write(root, "blob.bin", b"\xff\xfe\x00binary");
    write(root, "\u{6f22}\u{5b57}\u{1f642}e\u{301}.txt", b"unicode\n");
    write(root, "c1\u{9b}31m.txt", b"c1\n");
    write(root, "bidi\u{202e}txt.exe", b"bidi\n");
    write(root, "zero\u{200b}width.txt", b"format\n");
    dir
}

/// The clean repository with `count` added files. The source accepts at
/// most 32 changed files; 32 rows are more than a 24-row viewport holds.
fn large_repository(count: usize) -> tempfile::TempDir {
    let dir = clean_repository();
    for index in 0..count {
        write(
            dir.path(),
            &format!("many/file{index:03}.txt"),
            format!("{index}\n").as_bytes(),
        );
    }
    dir
}

fn run_showcase(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_demo_showcase"))
        .current_dir(cwd)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run demo_showcase")
}

fn run_review(cwd: &Path, size: &str) -> Output {
    run_showcase(
        cwd,
        &[
            "--review-v1",
            "--headless",
            "--headless-dump-json",
            "--headless-size",
            size,
        ],
    )
}

/// Parse a successful review run. The JSON object must be the only stdout
/// content, and the success marker must be the last stderr line.
fn review_json(cwd: &Path, size: &str) -> serde_json::Value {
    let output = run_review(cwd, size);
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(
        output.status.success(),
        "review run at {size} failed: {stderr}"
    );
    assert_eq!(
        stderr.lines().last(),
        Some(OK_MARKER),
        "success marker must follow rendering: {stderr}"
    );
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    assert_eq!(stdout.lines().count(), 1, "stdout holds one JSON line");
    let json: serde_json::Value = serde_json::from_str(&stdout).expect("stdout is JSON");
    assert_eq!(json["schema"], SCHEMA);
    json
}

/// SHA-256 of every file under `root` (including `.git`) plus
/// `git status --porcelain`. Equal values before and after a run show the run
/// wrote nothing to the repository.
fn repository_state(root: &Path) -> (BTreeMap<PathBuf, Vec<u8>>, String) {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read fixture directory")
            .map(|entry| entry.expect("fixture entry").path())
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(base, &path, out);
            } else {
                let bytes = fs::read(&path).expect("read fixture file");
                let relative = path
                    .strip_prefix(base)
                    .expect("relative path")
                    .to_path_buf();
                out.insert(relative, bytes);
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(root, root, &mut files);
    let status = Command::new("git")
        .current_dir(root)
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .expect("git status");
    (files, String::from_utf8_lossy(&status.stdout).into_owned())
}

/// True for scalars that must never reach a cell as themselves: C0, DEL, C1,
/// bidirectional controls and isolates, and the zero-width format scalars.
fn is_unsafe_scalar(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
        )
}

/// Check the cell grid and return it as screen rows plus per-row style runs.
///
/// Every cell must be present exactly once, inside the size, and free of
/// unsafe scalars. The text rows join cell text; continuation cells of wide
/// graphemes are empty strings and add nothing. The style runs list each
/// span of equal foreground, background and attributes.
fn screen_and_styles(json: &serde_json::Value) -> (Vec<String>, Vec<String>) {
    let width = json["size"]["width"].as_u64().expect("width");
    let height = json["size"]["height"].as_u64().expect("height");
    let cells = json["cells"].as_array().expect("cells");
    assert_eq!(cells.len() as u64, width * height, "one cell per position");

    let mut rows = vec![String::new(); usize::try_from(height).expect("height")];
    let mut styles = Vec::new();
    let mut run: Option<(u64, u64, u64, String)> = None;
    for (index, cell) in cells.iter().enumerate() {
        let index = index as u64;
        let (x, y) = (
            cell["x"].as_u64().expect("x"),
            cell["y"].as_u64().expect("y"),
        );
        assert_eq!((x, y), (index % width, index / width), "cells in row order");
        let text = cell["text"].as_str().expect("cell text");
        assert!(
            !text.chars().any(is_unsafe_scalar),
            "unsafe scalar in cell ({x},{y}): {text:?}"
        );
        rows[usize::try_from(y).expect("row")].push_str(text);

        let style = format!(
            "fg={} bg={} attr={}",
            cell["fg"], cell["bg"], cell["attributes"]
        );
        match &mut run {
            Some((run_y, _, end, current)) if *run_y == y && *current == style => *end = x,
            _ => {
                if let Some((run_y, start, end, current)) = run.take() {
                    styles.push(format!("{run_y}:{start}-{end} {current}"));
                }
                run = Some((y, x, x, style));
            }
        }
    }
    if let Some((run_y, start, end, current)) = run {
        styles.push(format!("{run_y}:{start}-{end} {current}"));
    }
    (rows, styles)
}

/// Format a `serde_json::Value` with deterministic sorted object keys even when
/// another workspace feature enables `serde_json/preserve_order`.
fn format_canonical_json(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Object(map) => {
            let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
            keys.sort_unstable();
            let mut out = String::from("{");
            for (idx, key) in keys.into_iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                if let Ok(encoded_key) = serde_json::to_string(key) {
                    out.push_str(&encoded_key);
                }
                out.push(':');
                if let Some(entry) = map.get(key) {
                    out.push_str(&format_canonical_json(entry));
                }
            }
            out.push('}');
            out
        }
        serde_json::Value::Array(items) => {
            let mut out = String::from("[");
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&format_canonical_json(item));
            }
            out.push(']');
            out
        }
        _ => value.to_string(),
    }
}

/// A reviewable text form of one run: header fields, semantic rows, the
/// screen and its style runs.
fn snapshot_text(json: &serde_json::Value) -> String {
    let (rows, styles) = screen_and_styles(json);
    let mut out = String::new();
    for key in [
        "size",
        "presentation",
        "focus",
        "resolved_base_identity",
        "target_descriptor",
        "target_artifact_identity",
        "source_revision",
        "active_file",
    ] {
        writeln!(out, "{key}: {}", format_canonical_json(&json[key])).expect("write");
    }
    out.push_str("semantic_rows:\n");
    for row in json["semantic_rows"].as_array().expect("semantic rows") {
        writeln!(
            out,
            "  {} {} {} {}",
            row["pane"], row["index"], row["kind"], row["text"]
        )
        .expect("write");
    }
    out.push_str("screen:\n");
    for row in &rows {
        writeln!(out, "  |{row}|").expect("write");
    }
    out.push_str("styles:\n");
    for style in &styles {
        writeln!(out, "  {style}").expect("write");
    }
    out
}

fn semantic_texts(json: &serde_json::Value) -> Vec<String> {
    json["semantic_rows"]
        .as_array()
        .expect("semantic rows")
        .iter()
        .map(|row| row["text"].as_str().expect("row text").to_owned())
        .collect()
}

fn assert_default_off(root: &Path) {
    let default = run_showcase(root, &["--headless", "--headless-dump-json"]);
    assert!(default.status.success(), "default headless run failed");
    let default_out = String::from_utf8_lossy(&default.stdout);
    let default_err = String::from_utf8_lossy(&default.stderr);
    assert!(
        !default_out.contains(SCHEMA),
        "default run printed review JSON"
    );
    assert!(
        !default_out.contains("REVIEW"),
        "default stdout names review"
    );
    assert!(
        !default_err.contains("REVIEW"),
        "default stderr names review"
    );
}

fn assert_presentation_boundaries(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    for (size, presentation) in [
        ("39x12", "status-only"),
        ("40x11", "status-only"),
        ("40x12", "compact"),
        ("79x20", "compact"),
        ("80x19", "compact"),
        ("80x20", "unified"),
        ("200x60", "unified"),
    ] {
        let json = review_json(root, size);
        assert_eq!(json["presentation"], presentation, "presentation at {size}");
        let (width, height) = size.split_once('x').ok_or("size")?;
        assert_eq!(json["size"]["width"].to_string(), width);
        assert_eq!(json["size"]["height"].to_string(), height);
        // Base and target identities are visible in every presentation.
        let (rows, _) = screen_and_styles(&json);
        let screen = rows.concat();
        let base = json["resolved_base_identity"].as_str().ok_or("base")?;
        assert_eq!(base.len(), 40, "base is a full commit id");
        assert!(
            screen.contains(&base[..8]),
            "base identity not drawn at {size}"
        );
    }
    Ok(())
}

fn assert_changed_tree_and_snapshots(
    root: &Path,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let unified = review_json(root, "80x24");
    assert_eq!(unified["target_descriptor"], "working-tree");
    assert_eq!(unified["source_revision"], 1);
    assert_eq!(unified["active_file"], serde_json::Value::Null);
    assert_eq!(unified["focus"], "tree");
    let texts = semantic_texts(&unified);
    let kinds = unified["semantic_rows"]
        .as_array()
        .ok_or("rows")?
        .iter()
        .map(|row| row["kind"].as_str().map(str::to_owned).ok_or("kind"))
        .collect::<Result<Vec<_>, _>>()?;
    for kind in [
        "file-modified",
        "file-added",
        "file-deleted",
        "file-renamed",
    ] {
        assert!(kinds.iter().any(|k| k == kind), "no {kind} row: {kinds:?}");
    }
    for expected in [
        "c1<C1:CSI>31m.txt",
        "bidi<BIDI:RLO>txt.exe",
        "zero<FORMAT:ZWSP>width.txt",
        "\u{6f22}\u{5b57}\u{1f642}e\u{301}.txt",
        "R renamed-to.txt",
        "D removed.txt",
        "A blob.bin",
    ] {
        assert!(
            texts.iter().any(|text| text.contains(expected)),
            "no tree row holds {expected:?}: {texts:?}"
        );
    }
    let (rows, _) = screen_and_styles(&unified);
    assert!(rows.concat().contains("<BIDI:RLO>"), "marker not drawn");
    insta::assert_snapshot!("review_v1_unified_80x24", snapshot_text(&unified));
    insta::assert_snapshot!(
        "review_v1_compact_40x12",
        snapshot_text(&review_json(root, "40x12"))
    );
    insta::assert_snapshot!(
        "review_v1_status_only_39x12",
        snapshot_text(&review_json(root, "39x12"))
    );
    Ok(unified)
}

fn assert_determinism_and_clean_repo(root: &Path, unified: &serde_json::Value) {
    // The same review from a nested directory of the repository.
    let nested = review_json(&root.join("src"), "80x24");
    assert_eq!(snapshot_text(&nested), snapshot_text(unified));

    // The same content in a second directory gives the same identities: no
    // absolute path enters the artifact.
    let again = changed_repository();
    let second = review_json(again.path(), "80x24");
    assert_eq!(
        second["target_artifact_identity"],
        unified["target_artifact_identity"]
    );
    assert_eq!(
        second["resolved_base_identity"],
        unified["resolved_base_identity"]
    );

    // A clean repository draws an empty tree.
    let clean = clean_repository();
    let clean_json = review_json(clean.path(), "80x24");
    assert_eq!(semantic_texts(&clean_json), [] as [std::string::String; 0]);
    insta::assert_snapshot!("review_v1_clean_80x24", snapshot_text(&clean_json));
}

fn assert_file_bounds() {
    // The file bound: 32 changed files render inside the viewport; 33 fail
    // closed with the typed bound error and no JSON.
    let large = large_repository(32);
    let large_json = review_json(large.path(), "80x24");
    let (rows, _) = screen_and_styles(&large_json);
    assert_eq!(rows.len(), 24);
    assert!(rows.concat().contains("many"), "folder row not drawn");
    let over = large_repository(33);
    let output = run_review(over.path(), "80x24");
    assert_eq!(output.status.code(), Some(1), "33 files must fail");
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("REVIEW_V1_SOURCE_ERROR category=review source bound exceeded")
    );
}

fn assert_hostile_and_invalid_sources() -> Result<(), Box<dyn std::error::Error>> {
    // A path that holds an OSC title sequence draws as inert text: ESC and
    // BEL become named markers, and no raw control reaches stdout.
    let hostile = clean_repository();
    write(hostile.path(), "evil\u{1b}]0;PWNED\u{7}.txt", b"x\n");
    let hostile_before = repository_state(hostile.path());
    let output = run_review(hostile.path(), "80x24");
    assert!(output.status.success(), "C0 path run failed");
    assert!(
        !output
            .stdout
            .iter()
            .any(|byte| *byte == 0x1b || *byte == 0x07),
        "raw ESC or BEL reached stdout"
    );
    let hostile_json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert!(
        semantic_texts(&hostile_json)
            .iter()
            .any(|text| text.ends_with("A evil<C0:ESC>]0;PWNED<C0:BEL>.txt")),
        "{:?}",
        semantic_texts(&hostile_json)
    );
    let (rows, _) = screen_and_styles(&hostile_json);
    // The 24-column tree pane cuts the row; the drawn part keeps the marker.
    assert!(rows.concat().contains("A evil<C0:ESC>]0;"));
    assert_eq!(repository_state(hostile.path()), hostile_before);

    // A path the source cannot represent (a backslash) fails closed: exit 1,
    // a typed error, and no JSON.
    let invalid = clean_repository();
    write(invalid.path(), "back\\slash.txt", b"x\n");
    let output = run_review(invalid.path(), "80x24");
    assert_eq!(output.status.code(), Some(1), "invalid path must fail");
    assert!(output.stdout.is_empty(), "no JSON for an invalid source");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(
        stderr.contains("REVIEW_V1_SOURCE_ERROR category=review source is invalid"),
        "{stderr}"
    );
    assert!(!stderr.contains(OK_MARKER));

    // Outside any repository: exit 1 with the typed root error.
    let outside = tempfile::tempdir()?;
    let output = run_review(outside.path(), "80x24");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("REVIEW_V1_SOURCE_ERROR category=repository root unavailable")
    );
    Ok(())
}

#[test]
fn review_v1_headless_contract() -> Result<(), Box<dyn std::error::Error>> {
    let changed = changed_repository();
    let root = changed.path();
    let before = repository_state(root);

    // Default-off: without the flag, no review output and no review marker.
    assert_default_off(root);
    // Presentation boundaries: Compact needs 40x12, Unified needs 80x20.
    assert_presentation_boundaries(root)?;
    // File kinds and scalar markers in the tree.
    let unified = assert_changed_tree_and_snapshots(root)?;
    assert_determinism_and_clean_repo(root, &unified);
    // No run wrote to the repository.
    assert_eq!(
        repository_state(root),
        before,
        "a run changed the repository"
    );
    assert_file_bounds();
    assert_hostile_and_invalid_sources()?;
    Ok(())
}
