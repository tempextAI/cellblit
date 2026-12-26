use super::helpers::buffer_to_lines;
use super::{ArtifactLogger, FixtureCase};
use cellblit as opentui;
use opentui::buffer::{BoxOptions, BoxStyle, ClipRect};
use opentui::{OptimizedBuffer, Style};
use serde_json::Value;

pub fn run_buffer_case(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    match case.name.as_str() {
        name if name.starts_with("buffer_draw_box") => run_box_test(case, logger),
        "buffer_clear_size" => run_clear_test(case, logger),
        name if name.starts_with("buffer_draw_text") => run_draw_text_test(case, logger),
        "buffer_scissor_clip" => run_scissor_test(case, logger),
        _ => {
            eprintln!("Unknown buffer test: {}", case.name);
            true
        }
    }
}

pub fn run_box_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let width = case
        .input
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(10);
    let height = case
        .input
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(4);
    let title = case
        .input
        .get("title")
        .and_then(Value::as_str)
        .map(String::from);

    let mut buffer = OptimizedBuffer::new(width, height);
    let options = BoxOptions {
        style: BoxStyle::single(Style::NONE),
        sides: opentui::buffer::BoxSides::default(),
        fill: None,
        title,
        title_align: opentui::buffer::TitleAlign::default(),
    };
    buffer.draw_box_with_options(0, 0, width, height, options);

    let actual_lines = buffer_to_lines(&buffer);
    let actual = serde_json::json!({ "lines": actual_lines });
    let expected = case.expected_output.clone();
    let passed = actual == expected;
    if !passed {
        logger.log_case(&case.name, &expected, &actual);
    }
    passed
}

fn run_clear_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let width = case
        .input
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(5);
    let height = case
        .input
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(3);

    let buffer = OptimizedBuffer::new(width, height);
    let (w, h) = buffer.size();

    let mut all_empty = true;
    for y in 0..h {
        for x in 0..w {
            if let Some(cell) = buffer.get(x, y)
                && !cell.content.is_empty()
            {
                all_empty = false;
            }
        }
    }

    let cell_count = (w * h) as usize;
    let actual = serde_json::json!({ "all_empty": all_empty, "cell_count": cell_count });
    let passed = actual == case.expected_output;
    if !passed {
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_draw_text_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let width = case
        .input
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(20);
    let height = case
        .input
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(1);
    let text = case.input.get("text").and_then(Value::as_str).unwrap_or("");
    let x = case
        .input
        .get("x")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let y = case
        .input
        .get("y")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);

    let mut buffer = OptimizedBuffer::new(width, height);
    buffer.draw_text(x, y, text, Style::NONE);

    let lines = buffer_to_lines(&buffer);
    let line = lines.first().cloned().unwrap_or_default();
    let actual = serde_json::json!({ "line": line });

    // Compare just the line field, ignore "note" in expected
    let expected_line = case
        .expected_output
        .get("line")
        .and_then(Value::as_str)
        .unwrap_or("");
    let passed = line == expected_line;
    if !passed {
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

fn run_scissor_test(case: &FixtureCase, logger: &ArtifactLogger) -> bool {
    let width = case
        .input
        .get("width")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(10);
    let height = case
        .input
        .get("height")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(5);
    let scissor = case.input.get("scissor").expect("scissor object");
    let sx = scissor
        .get("x")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let sy = scissor
        .get("y")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let sw = scissor
        .get("w")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let sh = scissor
        .get("h")
        .and_then(Value::as_u64)
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or(0);
    let fill_char = case
        .input
        .get("fill_char")
        .and_then(Value::as_str)
        .and_then(|s| s.chars().next())
        .unwrap_or('X');

    let mut buffer = OptimizedBuffer::new(width, height);
    buffer.push_scissor(ClipRect::new(sx as i32, sy as i32, sw, sh));

    // Fill entire buffer - scissor should clip
    for y in 0..height {
        for x in 0..width {
            buffer.set(x, y, opentui::Cell::new(fill_char, Style::NONE));
        }
    }
    buffer.pop_scissor();

    let actual_lines = buffer_to_lines(&buffer);
    let actual = serde_json::json!({ "lines": actual_lines });
    let passed = actual == case.expected_output;
    if !passed {
        logger.log_case(&case.name, &case.expected_output, &actual);
    }
    passed
}

// =============================================================================
// Text Tests
// =============================================================================
