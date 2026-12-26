//! Snapshot regression tests for imported dynamic demos.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

const DYNAMIC_EXAMPLES: &[&str] = &["08_animation", "15_dashboard"];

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
        for example in DYNAMIC_EXAMPLES {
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
        panic!("building dynamic examples failed:\n{stderr}");
    }
}

fn run_headless_json(example: &str, args: &[&str]) -> serde_json::Value {
    ensure_examples_built();
    let binary = example_binary_path(example);
    let output = Command::new(&binary)
        .args(["--headless", "--headless-dump-json"])
        .args(args)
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

fn extract_animation_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "sprite_x": json["sprite_x"],
        "direction": json["direction"],
        "baseline": json["baseline"],
        "non_space_cells": json["non_space_cells"],
        "sample_rows": json["sample_rows"],
    });
    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

fn extract_dashboard_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "frames_rendered": json["frames_rendered"],
        "focused_panel": json["focused_panel"],
        "sidebar_selection": json["sidebar_selection"],
        "cpu_usage": json["cpu_usage"],
        "memory_usage": json["memory_usage"],
        "disk_read": json["disk_read"],
        "disk_write": json["disk_write"],
        "event_log_len": json["event_log_len"],
        "panel_titles": json["panel_titles"],
        "non_space_cells": json["non_space_cells"],
        "sample_rows": json["sample_rows"],
    });
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

#[test]
fn animation_headless_snapshot() {
    let json = run_headless_json(
        "08_animation",
        &[
            "--max-frames",
            "8",
            "--headless-size",
            "80x24",
            "--seed",
            "5",
        ],
    );

    assert_eq!(json["config"]["max_frames"].as_u64(), Some(8));
    assert_eq!(json["config"]["seed"].as_u64(), Some(5));
    assert_eq!(json["headless_size"]["width"].as_u64(), Some(80));
    assert_eq!(json["headless_size"]["height"].as_u64(), Some(24));
    assert_eq!(json["frames_rendered"].as_u64(), Some(8));
    assert_eq!(json["sprite_x"].as_u64(), Some(15));
    assert_eq!(json["direction"].as_i64(), Some(1));
    assert_eq!(json["baseline"].as_u64(), Some(18));
    assert_eq!(json["non_space_cells"].as_u64(), Some(59));
    assert_eq!(
        json["sample_rows"][0].as_str(),
        Some("                                Simple Animation"),
        "animation title row should be centered"
    );
    assert_eq!(json["sample_rows"][1].as_str(), Some("               ●"));

    insta::assert_snapshot!("animation_headless", extract_animation_snapshot(&json));
}

#[test]
fn dashboard_headless_snapshot() {
    let json = run_headless_json(
        "15_dashboard",
        &[
            "--max-frames",
            "4",
            "--headless-size",
            "100x30",
            "--seed",
            "3",
        ],
    );

    assert_eq!(json["config"]["max_frames"].as_u64(), Some(4));
    assert_eq!(json["config"]["seed"].as_u64(), Some(3));
    assert_eq!(json["headless_size"]["width"].as_u64(), Some(100));
    assert_eq!(json["headless_size"]["height"].as_u64(), Some(30));
    assert_eq!(json["frames_rendered"].as_u64(), Some(4));
    assert_eq!(json["focused_panel"].as_u64(), Some(0));
    assert_eq!(json["sidebar_selection"].as_u64(), Some(0));
    assert_eq!(json["cpu_usage"].as_u64(), Some(68));
    assert_eq!(json["memory_usage"].as_u64(), Some(31));
    assert_eq!(json["disk_read"].as_u64(), Some(125));
    assert_eq!(json["disk_write"].as_u64(), Some(42));
    assert_eq!(json["event_log_len"].as_u64(), Some(3));
    assert_eq!(json["non_space_cells"].as_u64(), Some(860));
    assert_eq!(
        json["panel_titles"],
        serde_json::json!(["Sidebar", "Main Panel", "Recent Events"]),
        "dashboard should expose all three panels in order"
    );
    assert_eq!(
        json["sample_rows"][0].as_str().map(str::trim),
        Some("Dashboard Demo              [Tab] Switch Focus  [q] Quit"),
        "dashboard header row should render title and key hints"
    );

    insta::assert_snapshot!("dashboard_headless", extract_dashboard_snapshot(&json));
}
