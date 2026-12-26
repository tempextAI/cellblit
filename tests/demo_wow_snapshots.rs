//! Snapshot and determinism tests for `demo_wow`.

use std::process::Command;

fn run_headless_json(args: &[&str]) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_demo_wow"))
        .args(["--headless", "--headless-dump-json"])
        .args(args)
        .output()
        .expect("failed to execute demo_wow");

    assert!(
        output.status.success(),
        "demo_wow failed with stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    serde_json::from_slice(&output.stdout).expect("failed to parse demo_wow json")
}

fn extract_snapshot(json: &serde_json::Value) -> String {
    let mut snapshot = serde_json::json!({
        "config": json["config"],
        "headless_size": json["headless_size"],
        "layout_mode": json["layout_mode"],
        "frames_rendered": json["frames_rendered"],
        "non_space_cells": json["non_space_cells"],
        "pulse_band_width": json["pulse_band_width"],
        "beacon_x": json["beacon_x"],
        "waveform_energy": json["waveform_energy"],
        "sample_rows": json["sample_rows"],
    });
    // Sorted keys printed by serde_json give the same text whether or not a
    // workspace turns on serde_json's preserve_order or arbitrary_precision.
    snapshot.sort_all_objects();
    format!("{snapshot:#}")
}

#[test]
fn demo_wow_default_snapshot() {
    let json = run_headless_json(&["--seed", "11", "--max-frames", "8"]);

    assert_eq!(json["config"]["seed"].as_u64(), Some(11));
    assert_eq!(json["config"]["max_frames"].as_u64(), Some(8));
    assert_eq!(json["headless_size"]["width"].as_u64(), Some(100));
    assert_eq!(json["headless_size"]["height"].as_u64(), Some(30));
    assert_eq!(json["layout_mode"].as_str(), Some("Full"));
    assert_eq!(json["frames_rendered"].as_u64(), Some(8));
    assert_eq!(json["non_space_cells"].as_u64(), Some(392));
    assert_eq!(json["pulse_band_width"].as_u64(), Some(20));
    assert_eq!(json["beacon_x"].as_u64(), Some(36));
    assert_eq!(json["waveform_energy"].as_u64(), Some(79));
    assert_eq!(
        json["sample_rows"][0].as_str(),
        Some("    mode: sync                             AURORA SIGNAL"),
        "full layout header row should match expected spacing"
    );

    insta::assert_snapshot!("demo_wow_default", extract_snapshot(&json));
}

#[test]
fn demo_wow_compact_snapshot() {
    let json = run_headless_json(&[
        "--seed",
        "11",
        "--max-frames",
        "8",
        "--headless-size",
        "72x20",
    ]);

    assert_eq!(json["config"]["seed"].as_u64(), Some(11));
    assert_eq!(json["config"]["max_frames"].as_u64(), Some(8));
    assert_eq!(json["headless_size"]["width"].as_u64(), Some(72));
    assert_eq!(json["headless_size"]["height"].as_u64(), Some(20));
    assert_eq!(json["layout_mode"].as_str(), Some("Compact"));
    assert_ne!(json["layout_mode"].as_str(), Some("Full"));
    assert_eq!(json["frames_rendered"].as_u64(), Some(8));
    assert_eq!(json["non_space_cells"].as_u64(), Some(259));
    assert_eq!(json["pulse_band_width"].as_u64(), Some(14));
    assert_eq!(json["beacon_x"].as_u64(), Some(36));
    assert_eq!(json["waveform_energy"].as_u64(), Some(63));
    assert_eq!(
        json["sample_rows"][0].as_str(),
        Some("    mode: sync               AURORA SIGNAL"),
        "compact layout header row should match expected spacing"
    );

    insta::assert_snapshot!("demo_wow_compact", extract_snapshot(&json));
}

#[test]
fn demo_wow_is_deterministic() {
    let json1 = run_headless_json(&["--seed", "17", "--max-frames", "6"]);
    let json2 = run_headless_json(&["--seed", "17", "--max-frames", "6"]);

    assert_eq!(json1, json2, "demo_wow output should be deterministic");
}
