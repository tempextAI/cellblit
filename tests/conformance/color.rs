use super::{ArtifactLogger, FixtureCase};
use cellblit::Rgba;
use serde_json::Value;

// =============================================================================
// Color Tests
// =============================================================================

pub fn run_color_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.name.as_str() {
        name if name.starts_with("rgba_blend") => run_blend_test(case, logger),
        name if name.starts_with("rgba_from_hex") => run_hex_parse_test(case, logger),
        name if name.starts_with("rgba_from_hsv") => run_hsv_test(case, logger),
        name if name.starts_with("rgba_to_256") => run_to_256_test(case, logger),
        name if name.starts_with("rgba_to_16") => run_to_16_test(case, logger),
        _ => {
            eprintln!("Unknown color test: {}", case.name);
            true
        }
    }
}

pub fn run_blend_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let fg = case
        .input
        .get("fg")
        .and_then(|v| v.as_str())
        .and_then(Rgba::from_hex)
        .expect("fg color");
    let bg = case
        .input
        .get("bg")
        .and_then(|v| v.as_str())
        .and_then(Rgba::from_hex)
        .expect("bg color");
    let blended = fg.blend_over(bg);
    let actual = serde_json::json!({ "hex": format!("{blended}") });
    let expected = case.expected_output.clone();
    let passed = actual == expected;
    if !passed {
        logger.log_case(&case.name, &expected, &actual);
    }
    passed
}

fn run_hex_parse_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let hex = case.input.get("hex").and_then(|v| v.as_str()).unwrap_or("");
    let parsed = Rgba::from_hex(hex);

    let valid_expected = case
        .expected_output
        .get("valid")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    if !valid_expected {
        let success = parsed.is_none();
        if !success {
            let actual = serde_json::json!({ "valid": true });
            let expected = serde_json::json!({ "valid": false });
            logger.log_case(&case.name, &expected, &actual);
        }
        return success;
    }

    let Some(color) = parsed else {
        let actual = serde_json::json!({ "valid": false });
        logger.log_case(&case.name, &case.expected_output, &actual);
        return false;
    };

    let (r, g, b) = color.to_rgb_u8();
    let mut actual = serde_json::json!({ "r": r, "g": g, "b": b, "valid": true });

    // Include alpha if expected
    if case.expected_output.get("a").is_some() {
        let alpha_byte = (color.a * 255.0).round() as u8;
        actual["a"] = serde_json::json!(alpha_byte);
    }

    let success = actual == case.expected_output;
    if !success {
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    success
}

#[allow(clippy::many_single_char_names)]
fn run_hsv_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let h = case.input.get("h").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let s = case.input.get("s").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
    let v = case.input.get("v").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;

    let color = Rgba::from_hsv(h, s, v);
    let (r, g, b) = color.to_rgb_u8();
    let actual = serde_json::json!({ "r": r, "g": g, "b": b });

    let passed = actual == case.expected_output;
    if !passed {
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_to_256_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let hex = case.input.get("hex").and_then(|v| v.as_str()).unwrap_or("");
    let color = Rgba::from_hex(hex).expect("valid hex");
    let index = color.to_256_color();

    let min = case
        .expected_output
        .get("index_min")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u8;
    let max = case
        .expected_output
        .get("index_max")
        .and_then(|v| v.as_u64())
        .unwrap_or(255) as u8;

    let passed = index >= min && index <= max;
    if !passed {
        let actual = serde_json::json!({ "index": index, "expected_range": [min, max] });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_to_16_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let hex = case.input.get("hex").and_then(|v| v.as_str()).unwrap_or("");
    let color = Rgba::from_hex(hex).expect("valid hex");
    let index = color.to_16_color();

    let expected_index = case
        .expected_output
        .get("index")
        .and_then(|v| v.as_u64())
        .unwrap_or(0) as u8;

    let passed = index == expected_index;
    if !passed {
        let actual = serde_json::json!({ "index": index });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

// =============================================================================
// Buffer Tests
// =============================================================================
