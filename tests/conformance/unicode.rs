use super::helpers::strip_ansi;
use super::{ArtifactLogger, FixtureCase};
use cellblit::ansi::AnsiWriter;
use cellblit::grapheme_pool::GraphemePool;
use cellblit::unicode;
use cellblit::{OptimizedBuffer, Style};
use serde_json::Value;

pub fn run_unicode_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let text = case.input.get("text").and_then(Value::as_str).unwrap_or("");
    let mut all_passed = true;

    // Check grapheme count if expected
    if let Some(expected_count) = case
        .expected_output
        .get("grapheme_count")
        .and_then(Value::as_u64)
    {
        let count = unicode::graphemes(text).count();
        if count != expected_count as usize {
            let actual = serde_json::json!({ "grapheme_count": count, "expected": expected_count });
            logger.log_case(&case.name, &case.expected_output, &actual);
            all_passed = false;
        }
    }

    // Check display width if expected
    if let Some(expected_width) = case
        .expected_output
        .get("display_width")
        .and_then(Value::as_u64)
    {
        let width = unicode::display_width(text);
        if width != expected_width as usize {
            let actual = serde_json::json!({ "display_width": width, "expected": expected_width });
            logger.log_case(&case.name, &case.expected_output, &actual);
            all_passed = false;
        }
    }

    if let Some(expected_line) = case
        .expected_output
        .get("rendered_line")
        .and_then(Value::as_str)
    {
        let width = case
            .input
            .get("width")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(10);
        let mut buffer = OptimizedBuffer::new(width, 1);
        buffer.draw_text(0, 0, text, Style::NONE);

        let mut bytes = Vec::new();
        let mut writer = AnsiWriter::new(&mut bytes);
        let pool = GraphemePool::new();
        for x in 0..width {
            if let Some(cell) = buffer.get(x, 0)
                && !cell.is_continuation()
            {
                writer.write_cell_with_pool(cell, &pool);
            }
        }
        writer
            .flush()
            .expect("unicode conformance render should succeed");

        let actual_line = strip_ansi(&String::from_utf8_lossy(&bytes));
        if actual_line != expected_line {
            let actual =
                serde_json::json!({ "rendered_line": actual_line, "expected": expected_line });
            logger.log_case(&case.name, &case.expected_output, &actual);
            all_passed = false;
        }
    }

    all_passed
}

// =============================================================================
// Style Tests (link ID packing, attributes)
// =============================================================================
