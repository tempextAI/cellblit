//! Direct parity regression tests for the imported threaded demo.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

static THREADED_JSON: OnceLock<serde_json::Value> = OnceLock::new();

fn example_binary_path(example: &str) -> PathBuf {
    let target_dir =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| PathBuf::from("target"), PathBuf::from);
    target_dir
        .join("debug")
        .join("examples")
        .join(format!("{example}{}", std::env::consts::EXE_SUFFIX))
}

fn run_threaded_json() -> &'static serde_json::Value {
    THREADED_JSON.get_or_init(|| {
        let build = Command::new("cargo")
            .args(["build", "--all-features", "--example", "threaded"])
            .output()
            .expect("failed to execute cargo build for threaded example");
        assert!(
            build.status.success(),
            "building threaded example failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let binary = example_binary_path("threaded");
        let output = Command::new(&binary)
            .args([
                "--headless",
                "--headless-dump-json",
                "--max-frames",
                "5",
                "--headless-size",
                "80x24",
            ])
            .output()
            .unwrap_or_else(|err| {
                panic!(
                    "failed to execute threaded example ({}): {err}",
                    binary.display()
                )
            });

        assert!(
            output.status.success(),
            "threaded example failed with stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        serde_json::from_slice(&output.stdout).expect("failed to parse JSON output")
    })
}

#[test]
fn threaded_headless_snapshot() {
    let json = run_threaded_json();
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "markers": json["markers"],
        "sample_rows": json["sample_rows"],
        "non_space_cells": json["non_space_cells"],
    });
    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();

    assert_eq!(snapshot["config"]["max_frames"], 5);
    assert_eq!(snapshot["frames_rendered"], 5);
    assert_eq!(snapshot["headless_size"]["width"], 80);
    assert_eq!(snapshot["headless_size"]["height"], 24);
    assert_eq!(snapshot["non_space_cells"], 37);
    assert_eq!(
        snapshot["markers"],
        serde_json::json!([
            "2,1:F|fg=#FFFFFF|bg=#000000",
            "10,3: |fg=#FFFFFF|bg=#000000",
            "25,3:█|fg=#00FF00|bg=#000000",
            "2,5:P|fg=#FFFFFF|bg=#000000",
        ])
    );
    assert_eq!(
        snapshot["sample_rows"],
        serde_json::json!([
            "  Frame 4",
            "                    ██████████",
            "  Press Ctrl+C to exit",
        ])
    );

    insta::assert_snapshot!("threaded_headless", format!("{snapshot:#}"));
}

#[test]
fn threaded_headless_has_expected_markers() {
    let json = run_threaded_json();
    assert_eq!(json["frames_rendered"], 5);
    assert_eq!(json["sample_rows"][0], "  Frame 4");
    assert_eq!(json["sample_rows"][2], "  Press Ctrl+C to exit");
    assert!(
        json["sample_rows"][1]
            .as_str()
            .is_some_and(|row| row.contains('█')),
        "threaded headless output should keep the moving bar marker"
    );
}
