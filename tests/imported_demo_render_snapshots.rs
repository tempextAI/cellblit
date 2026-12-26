//! Snapshot regression tests for imported render-semantics demos.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

type SnapshotTestResult = Result<(), Box<dyn std::error::Error>>;

const RENDER_EXAMPLES: &[&str] = &[
    "05_scissor",
    "06_opacity",
    "09_text_buffer",
    "11_highlighting",
];

static EXAMPLES_BUILT: OnceLock<Result<(), String>> = OnceLock::new();

fn example_binary_path(example: &str) -> PathBuf {
    let target_dir =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    target_dir
        .join("debug")
        .join("examples")
        .join(format!("{example}{}", std::env::consts::EXE_SUFFIX))
}

fn ensure_examples_built() {
    let result = EXAMPLES_BUILT.get_or_init(|| {
        let mut args = vec!["build", "--all-features"];
        for example in RENDER_EXAMPLES {
            args.push("--example");
            args.push(example);
        }
        let output = Command::new("cargo")
            .args(&args)
            .output()
            .expect("failed to execute cargo build");
        if output.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&output.stderr).into_owned())
        }
    });
    if let Err(stderr) = result {
        panic!("building render-semantics examples failed:\n{stderr}");
    }
}

fn run_headless_json(
    example: &str,
    size: &str,
) -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    ensure_examples_built();
    let output = Command::new(example_binary_path(example))
        .args([
            "--headless",
            "--headless-dump-json",
            "--headless-size",
            size,
        ])
        .output()?;

    assert!(
        output.status.success(),
        "example `{example}` failed with stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    Ok(serde_json::from_slice(&output.stdout)?)
}

fn extract_scissor_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "clip_bounds": json["clip_bounds"],
        "clipped_markers": json["clipped_markers"],
        "sample_rows": json["sample_rows"],
        "non_space_cells": json["non_space_cells"],
    });
    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

fn extract_opacity_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "layered_samples": json["layered_samples"],
        "sample_rows": json["sample_rows"],
        "non_space_cells": json["non_space_cells"],
    });
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

fn extract_text_buffer_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "highlight_samples": json["highlight_samples"],
        "sample_rows": json["sample_rows"],
        "non_space_cells": json["non_space_cells"],
    });
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

fn extract_highlighting_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "style_samples": json["style_samples"],
        "sample_rows": json["sample_rows"],
        "non_space_cells": json["non_space_cells"],
    });
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

#[test]
fn scissor_headless_snapshot() -> SnapshotTestResult {
    let json = run_headless_json("05_scissor", "80x24")?;
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(
        json["headless_size"],
        serde_json::json!({ "width": 80, "height": 24 })
    );
    assert_eq!(
        json["clip_bounds"],
        serde_json::json!({ "x": 4, "y": 5, "w": 52, "h": 10 })
    );
    assert_eq!(json["non_space_cells"], serde_json::json!(361));
    assert_eq!(json["clipped_markers"].as_array().map(Vec::len), Some(6));
    assert!(
        json["sample_rows"][0]
            .as_str()
            .is_some_and(|row| row.contains("Scissor Clipping")),
        "expected scissor header in first sample row"
    );
    insta::assert_snapshot!("scissor_headless", extract_scissor_snapshot(&json));
    Ok(())
}

#[test]
fn opacity_headless_snapshot() -> SnapshotTestResult {
    let json = run_headless_json("06_opacity", "80x24")?;
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(
        json["headless_size"],
        serde_json::json!({ "width": 80, "height": 24 })
    );
    assert_eq!(json["non_space_cells"], serde_json::json!(665));
    assert_eq!(json["layered_samples"].as_array().map(Vec::len), Some(14));
    assert!(
        json["sample_rows"][0]
            .as_str()
            .is_some_and(|row| row.contains("OPACITY DEMO")),
        "expected opacity header in first sample row"
    );
    insta::assert_snapshot!("opacity_headless", extract_opacity_snapshot(&json));
    Ok(())
}

#[test]
fn text_buffer_headless_snapshot() -> SnapshotTestResult {
    let json = run_headless_json("09_text_buffer", "90x24")?;
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(
        json["headless_size"],
        serde_json::json!({ "width": 90, "height": 24 })
    );
    assert_eq!(json["non_space_cells"], serde_json::json!(346));
    assert_eq!(json["highlight_samples"].as_array().map(Vec::len), Some(7));
    assert!(
        json["sample_rows"][0]
            .as_str()
            .is_some_and(|row| row.contains("TextBuffer Demo")),
        "expected text buffer header in first sample row"
    );
    insta::assert_snapshot!("text_buffer_headless", extract_text_buffer_snapshot(&json));
    Ok(())
}

#[test]
fn highlighting_headless_snapshot() -> SnapshotTestResult {
    let json = run_headless_json("11_highlighting", "100x24")?;
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(
        json["headless_size"],
        serde_json::json!({ "width": 100, "height": 24 })
    );
    assert_eq!(json["config"]["theme"], serde_json::json!("Dark"));
    assert_eq!(json["non_space_cells"], serde_json::json!(581));
    assert_eq!(json["style_samples"].as_array().map(Vec::len), Some(5));
    assert!(
        json["sample_rows"][0]
            .as_str()
            .is_some_and(|row| row.contains("Syntax Highlighting Demo")),
        "expected highlighting header in first sample row"
    );
    insta::assert_snapshot!(
        "highlighting_headless",
        extract_highlighting_snapshot(&json)
    );
    Ok(())
}
