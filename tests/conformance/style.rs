use super::{ArtifactLogger, FixtureCase};
use cellblit::style::TextAttributes;
use serde_json::Value;

pub fn run_style_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.name.as_str() {
        name if name.contains("link_id") => run_link_id_test(case, logger),
        _ => {
            eprintln!("Unknown style test: {}", case.name);
            true
        }
    }
}

fn parse_base_attributes(input: &Value) -> TextAttributes {
    let base_attrs_list: Vec<&str> = input
        .get("base_attributes")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let mut base_attrs = TextAttributes::empty();
    for attr in base_attrs_list {
        match attr {
            "bold" => base_attrs |= TextAttributes::BOLD,
            "dim" => base_attrs |= TextAttributes::DIM,
            "italic" => base_attrs |= TextAttributes::ITALIC,
            "underline" => base_attrs |= TextAttributes::UNDERLINE,
            "blink" => base_attrs |= TextAttributes::BLINK,
            "inverse" => base_attrs |= TextAttributes::INVERSE,
            "hidden" => base_attrs |= TextAttributes::HIDDEN,
            "strikethrough" => base_attrs |= TextAttributes::STRIKETHROUGH,
            _ => {}
        }
    }
    base_attrs
}

fn verify_link_id_packing(
    case: &FixtureCase,
    base_attrs: TextAttributes,
    link_id: u64,
    logger: &ArtifactLogger,
) -> bool {
    let attrs_with_link = base_attrs.with_link_id(link_id as u32);

    // Verify link ID is correctly packed and retrievable
    let expected_link_id = case
        .expected_output
        .get("link_id")
        .and_then(Value::as_u64)
        .unwrap_or(link_id) as u32;

    let actual_link_id = attrs_with_link.link_id().unwrap_or(0);

    // Check that expected link ID is masked to 24 bits
    let masked_expected = expected_link_id & TextAttributes::MAX_LINK_ID;

    if actual_link_id != masked_expected {
        let actual = serde_json::json!({
            "link_id": actual_link_id,
            "expected": masked_expected
        });
        logger.log_case(&case.name, &case.expected_output, &actual);
        return false;
    }

    // Verify flags are preserved
    if let Some(expected_flags) = case
        .expected_output
        .get("flags_preserved")
        .and_then(Value::as_array)
    {
        for flag_name in expected_flags.iter().filter_map(Value::as_str) {
            let flag_preserved = match flag_name {
                "bold" => attrs_with_link.contains(TextAttributes::BOLD),
                "dim" => attrs_with_link.contains(TextAttributes::DIM),
                "italic" => attrs_with_link.contains(TextAttributes::ITALIC),
                "underline" => attrs_with_link.contains(TextAttributes::UNDERLINE),
                _ => true,
            };
            if !flag_preserved {
                let actual = serde_json::json!({
                    "error": format!("Flag '{}' not preserved", flag_name)
                });
                logger.log_case(&case.name, &case.expected_output, &actual);
                return false;
            }
        }
    }

    true
}

fn verify_link_id_merge(case: &FixtureCase, base_link_id: u64, logger: &ArtifactLogger) -> bool {
    let base_with_link = TextAttributes::empty().with_link_id(base_link_id as u32);

    let overlay_link_id = case
        .input
        .get("overlay_link_id")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let overlay_attrs_list: Vec<&str> = case
        .input
        .get("overlay_attributes")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();

    let mut overlay = TextAttributes::empty();
    for attr in overlay_attrs_list {
        match attr {
            "bold" => overlay |= TextAttributes::BOLD,
            "italic" => overlay |= TextAttributes::ITALIC,
            _ => {}
        }
    }
    if overlay_link_id > 0 {
        overlay = overlay.with_link_id(overlay_link_id as u32);
    }

    let merged = base_with_link.merge(overlay);
    let expected_merged_link_id = case
        .expected_output
        .get("merged_link_id")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;

    let actual_merged_link_id = merged.link_id().unwrap_or(0);

    if actual_merged_link_id != expected_merged_link_id {
        let actual = serde_json::json!({
            "merged_link_id": actual_merged_link_id,
            "expected": expected_merged_link_id
        });
        logger.log_case(&case.name, &case.expected_output, &actual);
        return false;
    }

    true
}

fn run_link_id_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    if let Some(link_id) = case.input.get("link_id").and_then(Value::as_u64) {
        let base_attrs = parse_base_attributes(&case.input);
        return verify_link_id_packing(case, base_attrs, link_id, logger);
    }

    if let Some(base_link_id) = case.input.get("base_link_id").and_then(Value::as_u64) {
        return verify_link_id_merge(case, base_link_id, logger);
    }

    true
}

// =============================================================================
// Legacy Tests (for backwards compatibility with original 4 tests)
// =============================================================================
