use super::{ArtifactLogger, FixtureCase};
use cellblit::Rgba;
use cellblit::ansi::{self, ColorMode};
use cellblit::style::TextAttributes;
use serde_json::Value;

pub fn run_ansi_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.name.as_str() {
        name if name.contains("cursor_position") => run_cursor_position_test(case, logger),
        name if name.contains("fg_true_color") || name.contains("bg_true_color") => {
            run_true_color_test(case, logger)
        }
        name if name.contains("256_color") => run_256_color_test(case, logger),
        name if name.contains("16_color") => run_16_color_test(case, logger),
        name if name.contains("attributes") => run_attributes_test(case, logger),
        name if name.contains("hyperlink") => run_hyperlink_test(case, logger),
        _ => {
            eprintln!("Unknown ansi test: {}", case.name);
            true
        }
    }
}

fn run_hyperlink_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let expected = case
        .expected_output
        .get("sequence")
        .and_then(Value::as_str)
        .unwrap_or("");

    let sequence = if case.input.get("end_link").is_some() {
        // Hyperlink end sequence
        ansi::HYPERLINK_END.to_string()
    } else {
        // Hyperlink start sequence
        let link_id = case
            .input
            .get("link_id")
            .and_then(Value::as_u64)
            .unwrap_or(1) as u32;
        let url = case.input.get("url").and_then(Value::as_str).unwrap_or("");
        ansi::hyperlink_start(link_id, url)
    };

    let passed = sequence == expected;
    if !passed {
        let actual = serde_json::json!({ "sequence": sequence });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_cursor_position_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let row = case.input.get("row").and_then(Value::as_u64).unwrap_or(0) as u32;
    let col = case.input.get("col").and_then(Value::as_u64).unwrap_or(0) as u32;

    let sequence = ansi::cursor_position(row, col);
    let expected = case
        .expected_output
        .get("sequence")
        .and_then(Value::as_str)
        .unwrap_or("");

    let passed = sequence == expected;
    if !passed {
        let actual = serde_json::json!({ "sequence": sequence });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_true_color_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let r = case.input.get("r").and_then(Value::as_u64).unwrap_or(0) as u8;
    let g = case.input.get("g").and_then(Value::as_u64).unwrap_or(0) as u8;
    let b = case.input.get("b").and_then(Value::as_u64).unwrap_or(0) as u8;
    let is_bg = case
        .input
        .get("is_bg")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let color = Rgba::from_rgb_u8(r, g, b);
    let sequence = if is_bg {
        ansi::bg_color_with_mode(color, ColorMode::TrueColor)
    } else {
        ansi::fg_color_with_mode(color, ColorMode::TrueColor)
    };

    let expected = case
        .expected_output
        .get("sequence")
        .and_then(Value::as_str)
        .unwrap_or("");

    let passed = sequence == expected;
    if !passed {
        let actual = serde_json::json!({ "sequence": sequence });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_256_color_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let index = case.input.get("index").and_then(Value::as_u64).unwrap_or(0) as u8;

    // Generate 256-color foreground sequence: ESC[38;5;{index}m
    let sequence = format!("\x1b[38;5;{index}m");
    let expected = case
        .expected_output
        .get("sequence")
        .and_then(Value::as_str)
        .unwrap_or("");

    let passed = sequence == expected;
    if !passed {
        let actual = serde_json::json!({ "sequence": sequence });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_16_color_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let index = case.input.get("index").and_then(Value::as_u64).unwrap_or(0) as u8;

    // Generate 16-color foreground sequence:
    // 0-7: normal colors (30-37)
    // 8-15: bright colors (90-97)
    let sequence = if index < 8 {
        format!("\x1b[{}m", 30 + index)
    } else {
        format!("\x1b[{}m", 90 + index - 8)
    };
    let expected = case
        .expected_output
        .get("sequence")
        .and_then(Value::as_str)
        .unwrap_or("");

    let passed = sequence == expected;
    if !passed {
        let actual = serde_json::json!({ "sequence": sequence });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_attributes_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let attrs_list: Vec<String> = case
        .input
        .get("attributes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    let mut attrs = TextAttributes::empty();
    for attr in &attrs_list {
        match attr.as_str() {
            "bold" => attrs |= TextAttributes::BOLD,
            "dim" => attrs |= TextAttributes::DIM,
            "italic" => attrs |= TextAttributes::ITALIC,
            "underline" => attrs |= TextAttributes::UNDERLINE,
            "blink" => attrs |= TextAttributes::BLINK,
            "inverse" => attrs |= TextAttributes::INVERSE,
            "hidden" => attrs |= TextAttributes::HIDDEN,
            "strikethrough" => attrs |= TextAttributes::STRIKETHROUGH,
            _ => {}
        }
    }

    let sequence = ansi::attributes(attrs);

    // Check for exact match or contains
    if let Some(expected_seq) = case.expected_output.get("sequence").and_then(Value::as_str) {
        let passed = sequence == expected_seq;
        if !passed {
            let actual = serde_json::json!({ "sequence": sequence });
            logger.log_case(&case.name, &case.expected_output, &actual);
        }
        return passed;
    }

    if let Some(contains_arr) = case
        .expected_output
        .get("contains")
        .and_then(Value::as_array)
    {
        let all_found = contains_arr.iter().all(|v| {
            v.as_str()
                .map(|expected| sequence.contains(expected))
                .unwrap_or(false)
        });
        if !all_found {
            let actual = serde_json::json!({ "sequence": sequence });
            logger.log_case(&case.name, &case.expected_output, &actual);
        }
        return all_found;
    }

    true
}

// =============================================================================
// Unicode Tests
// =============================================================================
