use super::{ArtifactLogger, FixtureCase};
use cellblit::{Style, TextBuffer, TextBufferView, WrapMode};
use serde_json::Value;

pub fn run_text_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.name.as_str() {
        name if name.contains("wrap") || name.contains("multiline") => run_wrap_test(case, logger),
        name if name.starts_with("selection") => run_selection_test(case, logger),
        _ => {
            eprintln!("Unknown text test: {}", case.name);
            true
        }
    }
}

pub fn run_wrap_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let text = case.input.get("text").and_then(Value::as_str).unwrap_or("");
    let width = case
        .input
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(80);
    let mode_str = case
        .input
        .get("mode")
        .and_then(Value::as_str)
        .unwrap_or("char");

    let wrap_mode = match mode_str {
        "none" => WrapMode::None,
        "word" => WrapMode::Word,
        _ => WrapMode::Char,
    };

    let buffer = TextBuffer::with_text(text);
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, width, 100)
        .wrap_mode(wrap_mode);
    let count = view.virtual_line_count();

    // Compare only the line_count field (ignore notes/comments in expected)
    let expected_count = case
        .expected_output
        .get("line_count")
        .and_then(Value::as_u64)
        .unwrap_or(0) as usize;

    let passed = count == expected_count;
    if !passed {
        eprintln!(
            "  [DEBUG] wrap test: text='{}' width={} mode={:?} actual={} expected={}",
            text, width, wrap_mode, count, expected_count
        );
        let actual = serde_json::json!({ "line_count": count });
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

pub fn run_selection_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let text = case.input.get("text").and_then(Value::as_str).unwrap_or("");
    let start = case
        .input
        .get("start")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);
    let end = case
        .input
        .get("end")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(0);

    let buffer = TextBuffer::with_text(text);
    let mut view = TextBufferView::new(&buffer);
    view.set_selection(start, end, Style::NONE);
    let selected = view.selected_text().unwrap_or_default();

    let actual = serde_json::json!({ "selected": selected });
    let passed = actual == case.expected_output;
    if !passed {
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

// =============================================================================
// Input Tests
// =============================================================================
