//! Snapshot regression tests for imported visual demos.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

const VISUAL_EXAMPLES: &[&str] = &["02_colors", "03_styles", "04_drawing"];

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
        for example in VISUAL_EXAMPLES {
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
        panic!("building visual examples failed:\n{stderr}");
    }
}

fn run_headless_json(example: &str) -> serde_json::Value {
    ensure_examples_built();
    let binary = example_binary_path(example);
    let output = Command::new(&binary)
        .args([
            "--headless",
            "--headless-dump-json",
            "--headless-size",
            "80x24",
        ])
        .output()
        .unwrap_or_else(|err| {
            panic!(
                "failed to execute `{example}` ({}): {err}",
                binary.display()
            )
        });

    assert!(
        output.status.success(),
        "example `{example}` failed with stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    serde_json::from_slice(&output.stdout).expect("failed to parse JSON output")
}

fn extract_colors_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "creation_swatches": json["creation_swatches"],
        "alpha_swatches": json["alpha_swatches"],
        "gradient_samples": json["gradient_samples"],
        "non_space_cells": json["non_space_cells"],
        "sample_rows": json["sample_rows"],
    });
    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

fn extract_styles_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "attribute_samples": json["attribute_samples"],
        "combined_samples": json["combined_samples"],
        "background_samples": json["background_samples"],
        "non_space_cells": json["non_space_cells"],
        "sample_rows": json["sample_rows"],
    });
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

fn extract_drawing_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "box_samples": json["box_samples"],
        "line_samples": json["line_samples"],
        "fill_samples": json["fill_samples"],
        "non_space_cells": json["non_space_cells"],
        "sample_rows": json["sample_rows"],
    });
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

#[test]
fn colors_headless_snapshot() {
    let json = run_headless_json("02_colors");
    assert_eq!(json["config"]["max_frames"], serde_json::json!(1));
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(json["headless_size"]["width"], serde_json::json!(80));
    assert_eq!(json["headless_size"]["height"], serde_json::json!(24));
    assert_eq!(json["non_space_cells"], serde_json::json!(343));
    assert_eq!(
        json["creation_swatches"],
        serde_json::json!([
            "#FF6600",
            "#663399",
            "#00FF00",
            "#3399FF",
            "#E63333CC",
            "#0000FF"
        ])
    );
    assert_eq!(
        json["alpha_swatches"],
        serde_json::json!([
            "#FF0000E6",
            "#FF0000AC",
            "#FF000073",
            "#FF000039",
            "#0000FF"
        ])
    );
    assert_eq!(
        json["gradient_samples"],
        serde_json::json!([
            "#FF0000", "#CB0034", "#970068", "#63009C", "#3000CF", "#0000FF"
        ])
    );
    assert_eq!(
        json["sample_rows"][0].as_str().map(str::trim),
        Some("OpenTUI Color Demonstration")
    );
    insta::assert_snapshot!("colors_headless", extract_colors_snapshot(&json));
}

#[test]
fn styles_headless_snapshot() {
    let json = run_headless_json("03_styles");
    assert_eq!(json["config"]["max_frames"], serde_json::json!(1));
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(json["headless_size"]["width"], serde_json::json!(80));
    assert_eq!(json["headless_size"]["height"], serde_json::json!(24));
    assert_eq!(json["non_space_cells"], serde_json::json!(381));
    assert_eq!(
        json["attribute_samples"],
        serde_json::json!([
            "N|fg=#FFFFFF|bg=#10131A|attrs=none",
            "B|fg=#FFFFFF|bg=#10131A|attrs=bold",
            "I|fg=#FFFFFF|bg=#10131A|attrs=italic",
            "U|fg=#FFFFFF|bg=#10131A|attrs=underline",
            "D|fg=#FFFFFF|bg=#10131A|attrs=dim",
            "I|fg=#FFFFFF|bg=#10131A|attrs=inverse"
        ])
    );
    assert_eq!(
        json["combined_samples"],
        serde_json::json!([
            "B|fg=#FFFFFF|bg=#10131A|attrs=bold+italic",
            "B|fg=#FFFFFF|bg=#10131A|attrs=bold+underline",
            "B|fg=#FFFFFF|bg=#10131A|attrs=bold+italic+underline"
        ])
    );
    assert_eq!(
        json["background_samples"],
        serde_json::json!([
            "W|fg=#FFFFFF|bg=#000000|attrs=none",
            "B|fg=#000000|bg=#FFFFFF|attrs=none",
            "B|fg=#1E3799|bg=#FBC531|attrs=none"
        ])
    );
    assert_eq!(
        json["sample_rows"][0].as_str().map(str::trim),
        Some("Text Styles Demo")
    );
    insta::assert_snapshot!("styles_headless", extract_styles_snapshot(&json));
}

#[test]
fn drawing_headless_snapshot() {
    let json = run_headless_json("04_drawing");
    assert_eq!(json["config"]["max_frames"], serde_json::json!(1));
    assert_eq!(json["frames_rendered"], serde_json::json!(1));
    assert_eq!(json["headless_size"]["width"], serde_json::json!(80));
    assert_eq!(json["headless_size"]["height"], serde_json::json!(24));
    assert_eq!(json["non_space_cells"], serde_json::json!(363));
    assert_eq!(
        json["box_samples"],
        serde_json::json!([
            "┌|fg=#74B9FF|bg=#101820",
            "╔|fg=#FFEAA7|bg=#101820",
            "╭|fg=#55EFC4|bg=#101820",
            "┏|fg=#FAB1A0|bg=#101820",
            "+|fg=#DFE6E9|bg=#101820"
        ])
    );
    assert_eq!(
        json["line_samples"],
        serde_json::json!([
            "─|fg=#A29BFE|bg=#101820",
            "│|fg=#FD79A8|bg=#101820",
            "│|fg=#FD79A8|bg=#101820"
        ])
    );
    assert_eq!(
        json["fill_samples"],
        serde_json::json!([
            "┌|fg=#DFE6E9|bg=#272E32",
            "f|fg=#FFFFFF|bg=#272E32",
            "─|fg=#DFE6E9|bg=#272E32"
        ])
    );
    assert_eq!(
        json["sample_rows"][0].as_str().map(str::trim),
        Some("Drawing Primitives")
    );
    insta::assert_snapshot!("drawing_headless", extract_drawing_snapshot(&json));
}
