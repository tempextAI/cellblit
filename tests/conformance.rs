//! Conformance tests based on fixture files.
//!
//! These tests verify that the Rust implementation matches the expected
//! behavior captured in JSON fixtures. Following the porting-to-rust skill
//! methodology: capture expected outputs, then verify against them.

// Allow common patterns in test code that clippy flags as pedantic
#![allow(
    clippy::redundant_closure_for_method_calls,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::uninlined_format_args,
    clippy::unnecessary_map_or,
    clippy::map_unwrap_or
)]

use serde::Deserialize;
use serde_json::Value;

mod common;

use common::harness::{ArtifactLogger, CaseResult, case_result, case_timer};
#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct FixtureSet {
    #[serde(rename = "crate")]
    crate_name: String,
    #[serde(default)]
    version: String,
    captured_at: String,
    tests: Vec<FixtureCase>,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct FixtureCase {
    name: String,
    category: String,
    input: Value,
    expected_output: Value,
}

#[path = "conformance/ansi.rs"]
mod ansi;
#[path = "conformance/buffer.rs"]
mod buffer;
#[path = "conformance/color.rs"]
mod color;
#[path = "conformance/helpers.rs"]
mod helpers;
#[path = "conformance/input.rs"]
mod input;
#[path = "conformance/legacy.rs"]
mod legacy;
#[path = "conformance/style.rs"]
mod style;
#[path = "conformance/text.rs"]
mod text;
#[path = "conformance/unicode.rs"]
mod unicode;

fn load_fixtures() -> FixtureSet {
    let data = std::fs::read_to_string("tests/conformance/fixtures/opentui.json")
        .expect("read conformance fixture");
    let mut parsed: FixtureSet = serde_json::from_str(&data).expect("parse fixture");
    // Normalize field name (crate -> crate_name)
    if parsed.crate_name.is_empty() {
        parsed.crate_name = "opentui".to_string();
    }
    parsed
}

#[test]
fn conformance_fixtures() {
    let fixtures = load_fixtures();
    let logger = ArtifactLogger::new("conformance", "fixtures");
    let mut results: Vec<CaseResult> = Vec::new();
    let mut all_passed = !fixtures.tests.is_empty();
    let mut passed_count = 0;
    let mut failed_count = 0;

    for case in &fixtures.tests {
        let start = case_timer();
        let result = run_case(case, &logger);
        results.push(case_result(&case.name, result, start));
        if result {
            passed_count += 1;
        } else {
            eprintln!("FAILED: {} (category: {})", case.name, case.category);
            eprintln!("  Input: {:?}", case.input);
            eprintln!("  Expected: {:?}", case.expected_output);
            failed_count += 1;
            all_passed = false;
        }
    }

    logger.write_summary(all_passed, &results);
    eprintln!(
        "Conformance: {} passed, {} failed, {} total",
        passed_count,
        failed_count,
        fixtures.tests.len()
    );
    assert!(all_passed, "conformance fixtures failed");
}

#[test]
fn conformance_rejects_unknown_category() -> Result<(), String> {
    let logger = ArtifactLogger::new("conformance", "unknown_category");
    let mut case = load_fixtures().tests.pop().ok_or("empty fixture set")?;
    "unknown-control".clone_into(&mut case.category);
    if run_case(&case, &logger) {
        return Err("unknown fixture category counted as a pass".to_owned());
    }
    Ok(())
}

fn run_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.category.as_str() {
        "color" => color::run_color_case(case, logger),
        "buffer" => buffer::run_buffer_case(case, logger),
        "text" => text::run_text_case(case, logger),
        "input" => input::run_input_case(case, logger),
        "ansi" => ansi::run_ansi_case(case, logger),
        "unicode" => unicode::run_unicode_case(case, logger),
        "style" => style::run_style_case(case, logger),
        // Legacy category name
        "unit" => legacy::run_legacy_case(case, logger),
        _ => {
            eprintln!("Unknown category: {}", case.category);
            false
        }
    }
}
