//! Upstream `anomalyco/opentui` `v0.9.18` (`514532afbe14fa133a3ad3ec381d7d5053b72e52`)
//! conformance table runners for the eight MIT-licensed tables ported byte-identically
//! into `tests/fixtures/`:
//!
//! - `diff_conformance.json` (blob `7133707fcacce94fcfe1ab3eef194918c64f4d18`)
//! - `editor_controls_conformance.json` (blob `f03cafb41e8be100017c7c874b73b7a9844fc94f`)
//! - `input_max_length_conformance.json` (blob `65dad64add8b6780d1da63daf442cf16c51c9613`)
//! - `paste_conformance.json` (blob `509ae6567ff7a1174aa9cbdd0de609003c13e9de`)
//! - `markdown_task_markers_conformance.json` (blob `3b59cd4dd896b4c79e1b86e96336d4e997c81bc3`)
//! - `markdown_block_rows_conformance.json` (blob `c1817ab762d2a78b3772dcaeb5d2915f4f7df618`)
//! - `theme_mode_conformance.json` (blob `4276c85c5d5e6748e1ec02ae2ee0030ee2279376`)
//! - `animation_tick_conformance.json` (blob `5eab779178ab19b1fba7bca212cc1b0061740f12`)

use std::cell::RefCell;
use std::rc::Rc;

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::clock::{AnimationClock, AnimationTickOptions};
use cellblit::input::PasteEvent;
use cellblit::retained::{
    EditBufferRenderable, InputOptions, InputRenderable, Renderable, RenderableOptions,
    TextareaOptions, TextareaRenderable, parse_patch,
};
use cellblit::terminal::Terminal;
use serde_json::{Value, json};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn parse_json(raw: &str) -> Result<Value, Box<dyn std::error::Error>> {
    Ok(serde_json::from_str(raw)?)
}

fn buffer_lines(buffer: &OptimizedBuffer) -> String {
    let mut lines: Vec<String> = (0..buffer.height())
        .map(|y| {
            let mut row = String::new();
            let mut x = 0u32;
            while x < buffer.width() {
                let Some(cell) = buffer.get(x, y) else {
                    break;
                };
                if cell.is_continuation() {
                    x += 1;
                    continue;
                }
                match cell.content {
                    CellContent::Char(ch) => row.push(ch),
                    CellContent::Empty => row.push(' '),
                    CellContent::Continuation => {}
                    CellContent::Grapheme(_) => {
                        if let Some(text) = buffer.cell_text(x, y, None) {
                            row.push_str(&text);
                        } else {
                            row.push(' ');
                        }
                    }
                }
                x += 1;
            }
            row.trim_end().to_owned()
        })
        .collect();
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    lines.join("\n")
}

// ---------------------------------------------------------------------------
// 1. Unified diff conformance (`diff_conformance.json`)
// ---------------------------------------------------------------------------

fn check_diff_row(diff: &str, expected: &Value) -> Result<(), String> {
    let shown = match parse_patch(diff) {
        Ok(patch) => {
            let hunks: Vec<Vec<&str>> = patch
                .hunks
                .iter()
                .map(|hunk| {
                    hunk.lines
                        .iter()
                        .filter(|line| !line.starts_with('\\'))
                        .map(String::as_str)
                        .collect()
                })
                .collect();
            json!(hunks)
        }
        Err(_) => json!("error"),
    };
    if shown == *expected {
        Ok(())
    } else {
        Err(format!("actual {shown}, expected {expected}"))
    }
}

#[test]
fn diff_conformance_matches_upstream_vectors() -> TestResult {
    let corpus = parse_json(include_str!("fixtures/diff_conformance.json"))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("diff_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 15);

    let mut failures = Vec::new();
    for row in rows {
        let name = row[0].as_str().ok_or("diff row missing name")?;
        let diff = row[1].as_str().ok_or("diff row missing diff")?;
        if let Err(err) = check_diff_row(diff, &row[2]) {
            failures.push(format!("{name}: {err}"));
        }
    }
    assert!(
        failures.is_empty(),
        "diff conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Negative control: corrupting expected output must fail the checker.
    assert!(
        check_diff_row("@@ -1 +1 @@\n-a\n+b\n", &json!("error")).is_err(),
        "negative control: mismatched diff expectation must fail"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 2. Editor control-character conformance (`editor_controls_conformance.json`)
// ---------------------------------------------------------------------------

fn run_editor_control_row(widget: &str, path: &str, text: &str) -> String {
    match (widget, path) {
        ("input", "constructor") => {
            let mut input = InputRenderable::new(
                "ctrl-input-ctor",
                RenderableOptions::default(),
                InputOptions {
                    value: text.to_owned(),
                    max_length: Some(6),
                    ..InputOptions::default()
                },
            );
            let _ = input.insert("!");
            input.plain_text()
        }
        ("input", "value") => {
            let mut input = InputRenderable::new(
                "ctrl-input-val",
                RenderableOptions::default(),
                InputOptions {
                    max_length: Some(6),
                    ..InputOptions::default()
                },
            );
            input.set_text(text);
            let _ = input.insert("!");
            input.plain_text()
        }
        ("input", "insert") => {
            let mut input = InputRenderable::new(
                "ctrl-input-ins",
                RenderableOptions::default(),
                InputOptions {
                    max_length: Some(6),
                    ..InputOptions::default()
                },
            );
            let _ = input.insert(text);
            let _ = input.insert("!");
            input.plain_text()
        }
        (_, "insert") => {
            let mut area = TextareaRenderable::new(
                "ctrl-area-ins",
                RenderableOptions::default(),
                TextareaOptions::default(),
            );
            let _ = area.insert(text);
            let _ = area.insert("!");
            area.plain_text()
        }
        _ => {
            let mut area = TextareaRenderable::new(
                "ctrl-area-val",
                RenderableOptions::default(),
                TextareaOptions::default(),
            );
            area.set_text(text);
            let _ = area.goto_buffer_end();
            let _ = area.insert("!");
            area.plain_text()
        }
    }
}

#[test]
fn editor_controls_conformance_matches_upstream_vectors() -> TestResult {
    let corpus = parse_json(include_str!("fixtures/editor_controls_conformance.json"))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("editor_controls_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 10);

    let mut failures = Vec::new();
    for row in rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let widget = row[1].as_str().ok_or("missing widget")?;
        let path = row[2].as_str().ok_or("missing path")?;
        let text = row[3].as_str().ok_or("missing text")?;
        let expected = row[4].as_str().ok_or("missing expected")?;
        let actual = run_editor_control_row(widget, path, text);
        if actual != expected {
            failures.push(format!(
                "{name} ({widget}/{path}): actual {actual:?}, expected {expected:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "editor-controls conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Drawn output must never contain raw control characters (other than newline).
    let mut area = TextareaRenderable::new(
        "ctrl-draw",
        RenderableOptions {
            width: Some(20),
            height: Some(2),
            ..RenderableOptions::default()
        },
        TextareaOptions::default(),
    );
    area.set_text("A\x07B\x1bC\x0cD\u{85}E");
    let mut buf = OptimizedBuffer::new(20, 2);
    area.render(&mut buf, 0.0);
    let rendered = buffer_lines(&buf);
    assert!(
        !rendered.chars().any(|ch| ch.is_control() && ch != '\n'),
        "rendered buffer contained raw control char: {rendered:?}"
    );

    // Negative control: wrong expectation must differ from runner output.
    assert_ne!(
        run_editor_control_row("input", "insert", "a\r\nb\u{0007}"),
        "a\r\nb\u{0007}!"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 3. Input maxLength conformance (`input_max_length_conformance.json`)
// ---------------------------------------------------------------------------

fn run_input_max_length_row(value: &str, max: usize, select: usize, insert: &str) -> [String; 3] {
    let run_one = |mut input: InputRenderable| {
        for _ in 0..select {
            let _ = input.move_left_select();
        }
        let _ = input.insert(insert);
        input.plain_text()
    };

    // Order A: constructor carries both value and max_length.
    let ctor = InputRenderable::new(
        "max-ctor",
        RenderableOptions::default(),
        InputOptions {
            value: value.to_owned(),
            max_length: Some(max),
            ..InputOptions::default()
        },
    );

    // Order B: max_length set first, then value.
    let mut max_then_val = InputRenderable::new(
        "max-first",
        RenderableOptions::default(),
        InputOptions {
            max_length: Some(max),
            ..InputOptions::default()
        },
    );
    max_then_val.set_text(value);

    // Order C: value set first, then max_length.
    let mut val_then_max = InputRenderable::new(
        "val-first",
        RenderableOptions::default(),
        InputOptions {
            value: value.to_owned(),
            ..InputOptions::default()
        },
    );
    val_then_max.set_max_length(Some(max));
    val_then_max.goto_line_end();

    [run_one(ctor), run_one(max_then_val), run_one(val_then_max)]
}

#[test]
fn input_max_length_conformance_matches_upstream_vectors() -> TestResult {
    let corpus = parse_json(include_str!("fixtures/input_max_length_conformance.json"))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("input_max_length_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 14);

    let mut failures = Vec::new();
    for row in rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let value = row[1].as_str().ok_or("missing value")?;
        let max = usize::try_from(row[2].as_u64().ok_or("missing max")?)?;
        let select = usize::try_from(row[3].as_u64().ok_or("missing select")?)?;
        let insert = row[4].as_str().ok_or("missing insert")?;
        let expected = row[5].as_str().ok_or("missing expected")?;
        let outcomes = run_input_max_length_row(value, max, select, insert);
        for (label, actual) in ["ctor", "max-then-val", "val-then-max"]
            .into_iter()
            .zip(outcomes)
        {
            if actual != expected {
                failures.push(format!(
                    "{name} ({label}): actual {actual:?}, expected {expected:?}"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "input-max-length conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Negative control: wrong expected text must not match runner output.
    assert_ne!(
        run_input_max_length_row("hello world", 5, 0, "")[0],
        "hello world"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 4. Paste sanitization conformance (`paste_conformance.json`)
// ---------------------------------------------------------------------------

fn run_paste_row(pasted: &str) -> (String, String) {
    let mut area = TextareaRenderable::new(
        "paste-area",
        RenderableOptions::default(),
        TextareaOptions {
            common: InputOptions {
                value: "x".to_owned(),
                ..InputOptions::default()
            },
            ..TextareaOptions::default()
        },
    );
    let _ = area.goto_buffer_end();
    area.handle_paste(&PasteEvent::new(pasted.to_owned()));

    let mut input = InputRenderable::new(
        "paste-input",
        RenderableOptions::default(),
        InputOptions {
            value: "x".to_owned(),
            ..InputOptions::default()
        },
    );
    input.handle_paste(&PasteEvent::new(pasted.to_owned()));
    (area.plain_text(), input.plain_text())
}

#[test]
fn paste_conformance_matches_upstream_vectors() -> TestResult {
    let corpus = parse_json(include_str!("fixtures/paste_conformance.json"))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("paste_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 18);

    let mut failures = Vec::new();
    for row in rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let pasted = row[1].as_str().ok_or("missing pasted")?;
        let expected_area = row[2].as_str().ok_or("missing textarea expected")?;
        let expected_input = row[3].as_str().ok_or("missing input expected")?;
        let (actual_area, actual_input) = run_paste_row(pasted);
        if actual_area != expected_area || actual_input != expected_input {
            failures.push(format!(
                "{name}: area actual={actual_area:?} expected={expected_area:?}; input actual={actual_input:?} expected={expected_input:?}"
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "paste conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Negative control: raw CSI sequence must not survive paste sanitization.
    let (area, input) = run_paste_row("\x1b[31mred\x1b[0m");
    assert_ne!(area, "x\x1b[31mred\x1b[0m");
    assert_ne!(input, "x\x1b[31mred\x1b[0m");
    Ok(())
}

// ---------------------------------------------------------------------------
// 5. Markdown task markers conformance (`markdown_task_markers_conformance.json`)
// ---------------------------------------------------------------------------

#[cfg(feature = "markdown")]
#[test]
fn markdown_task_markers_conformance_matches_upstream_vectors() -> TestResult {
    use cellblit::markdown::{
        MarkdownOptions as FlatMarkdownOptions, MarkdownStyle, TaskMarkers,
    };
    use cellblit::retained::{MarkdownRenderable, MarkdownRenderableOptions};

    let corpus = parse_json(include_str!(
        "fixtures/markdown_task_markers_conformance.json"
    ))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("markdown_task_markers_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 7);

    let parse_markers = |val: &Value| -> Result<Option<TaskMarkers>, Box<dyn std::error::Error>> {
        if val.is_null() {
            return Ok(None);
        }
        let unchecked = val["unchecked"].as_str().ok_or("missing unchecked")?;
        let checked = val["checked"].as_str().ok_or("missing checked")?;
        Ok(Some(TaskMarkers::new(unchecked, checked)))
    };

    let mut failures = Vec::new();
    for row in rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let width = u32::try_from(row[1].as_u64().ok_or("missing width")?)?;
        let conceal = row[2].as_bool().ok_or("missing conceal")?;
        let markers = parse_markers(&row[3])?;
        let source = row[4].as_str().ok_or("missing source")?;
        let expected = row[5].as_str().ok_or("missing frame")?;
        let then = row.get(6);

        let mut md = MarkdownRenderable::new(
            "md-task-conf",
            MarkdownRenderableOptions {
                content: source.to_owned(),
                conceal,
                streaming: then.is_some(),
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                layout: FlatMarkdownOptions {
                    upstream_block_layout: true,
                    block_spacing: true,
                    ..FlatMarkdownOptions::default()
                },
                renderable: RenderableOptions {
                    width: Some(width),
                    height: Some(12),
                    ..RenderableOptions::default()
                },
                ..MarkdownRenderableOptions::default()
            },
        );
        if let Some(m) = markers {
            md.set_task_markers(Some(m));
        }
        let mut buf = OptimizedBuffer::new(width, 12);
        md.render(&mut buf, 0.0);
        let actual = buffer_lines(&buf);
        if actual != expected {
            failures.push(format!(
                "{name}: actual:\n{actual:?}\nexpected:\n{expected:?}"
            ));
        }

        if let Some(then) = then {
            let next_markers = parse_markers(&then[0])?;
            let next_expected = then[1].as_str().ok_or("missing then frame")?;
            md.set_task_markers(next_markers);
            let mut next_buf = OptimizedBuffer::new(width, 12);
            md.render(&mut next_buf, 0.0);
            let next_actual = buffer_lines(&next_buf);
            if next_actual != next_expected {
                failures.push(format!(
                    "{name} (changed): actual:\n{next_actual:?}\nexpected:\n{next_expected:?}"
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "markdown-task-markers conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Negative control: conceal=true default box must not equal unconcealed "[ ]".
    let md = MarkdownRenderable::new(
        "md-task-neg",
        MarkdownRenderableOptions {
            content: "- [ ] todo\n".to_owned(),
            conceal: true,
            style: MarkdownStyle {
                margin: 0,
                ..MarkdownStyle::default()
            },
            layout: FlatMarkdownOptions {
                upstream_block_layout: true,
                ..FlatMarkdownOptions::default()
            },
            renderable: RenderableOptions {
                width: Some(30),
                height: Some(4),
                ..RenderableOptions::default()
            },
            ..MarkdownRenderableOptions::default()
        },
    );
    let mut neg_buf = OptimizedBuffer::new(30, 4);
    md.render(&mut neg_buf, 0.0);
    assert_ne!(buffer_lines(&neg_buf), "- [ ] todo");
    Ok(())
}

// ---------------------------------------------------------------------------
// 6. Markdown block rows conformance (`markdown_block_rows_conformance.json`)
// ---------------------------------------------------------------------------

#[cfg(feature = "markdown")]
#[test]
fn markdown_block_rows_conformance_matches_upstream_vectors() -> TestResult {
    use cellblit::markdown::{MarkdownOptions as FlatMarkdownOptions, MarkdownStyle};
    use cellblit::retained::{MarkdownRenderable, MarkdownRenderableOptions};

    let corpus = parse_json(include_str!(
        "fixtures/markdown_block_rows_conformance.json"
    ))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("markdown_block_rows_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 1);

    for row in rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let chunks = row[1].as_array().ok_or("missing chunks")?;
        let width = u32::try_from(row[2].as_u64().ok_or("missing width")?)?;
        let expected_committed = usize::try_from(row[3].as_u64().ok_or("missing committed")?)?;
        let expected_rows: Vec<[u32; 2]> = row[4]
            .as_array()
            .ok_or("missing rows")?
            .iter()
            .map(|pair| {
                let start = u32::try_from(pair[0].as_u64().ok_or("missing start")?)?;
                let end = u32::try_from(pair[1].as_u64().ok_or("missing end")?)?;
                Ok([start, end])
            })
            .collect::<Result<_, Box<dyn std::error::Error>>>()?;

        let mut md = MarkdownRenderable::new(
            "md-block-rows",
            MarkdownRenderableOptions {
                streaming: true,
                conceal: true,
                style: MarkdownStyle {
                    margin: 0,
                    ..MarkdownStyle::default()
                },
                layout: FlatMarkdownOptions {
                    upstream_block_layout: true,
                    block_spacing: true,
                    ..FlatMarkdownOptions::default()
                },
                renderable: RenderableOptions {
                    width: Some(width),
                    ..RenderableOptions::default()
                },
                ..MarkdownRenderableOptions::default()
            },
        );
        for chunk in chunks {
            let text = chunk.as_str().ok_or("chunk not string")?;
            md.append_content(text);
        }
        let height = md.measure(width);
        let mut buf = OptimizedBuffer::new(width, height.max(1));
        md.render(&mut buf, 0.0);

        let actual_rows: Vec<[u32; 2]> = md
            .block_rows()
            .into_iter()
            .map(|range| [range.start, range.end])
            .collect();
        assert_eq!(
            actual_rows, expected_rows,
            "{name}: block_rows mismatch (committed expected {expected_committed})"
        );
        assert!(
            actual_rows.len() > expected_committed,
            "{name}: streamed tail must exist past committed count {expected_committed}"
        );

        // Negative control: wrong row range must not match.
        assert_ne!(actual_rows, vec![[0, 1]]);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 7. Theme mode OSC 11 conformance (`theme_mode_conformance.json`)
// ---------------------------------------------------------------------------

fn theme_mode_for_osc11(reply: &str) -> Option<&'static str> {
    let mut terminal = Terminal::new(Vec::<u8>::new());
    let _ = terminal.feed_capability_input(reply.as_bytes());
    terminal.color_scheme().as_upstream_name()
}

#[test]
fn theme_mode_conformance_matches_upstream_vectors() -> TestResult {
    let corpus = parse_json(include_str!("fixtures/theme_mode_conformance.json"))?;
    let rows = corpus["rows"]
        .as_array()
        .ok_or("theme_mode_conformance.json missing rows array")?;
    assert_eq!(rows.len(), 11);

    let mut failures = Vec::new();
    for row in rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let reply = row[1].as_str().ok_or("missing reply")?;
        let expected = row[2].as_str().ok_or("missing mode")?;
        let actual = theme_mode_for_osc11(reply);
        if actual != Some(expected) {
            failures.push(format!("{name}: actual {actual:?}, expected {expected:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "theme-mode conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Negative control: black OSC 11 reply must not report "light".
    assert_ne!(
        theme_mode_for_osc11("\x1b]11;rgb:0000/0000/0000\x07"),
        Some("light")
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// 8. Animation tick conformance (`animation_tick_conformance.json`)
// ---------------------------------------------------------------------------

struct AnimatedResult {
    frames: f64,
    ticks: Vec<f64>,
    gaps: Vec<Vec<f64>>,
}

type TickCounts = Rc<RefCell<Vec<(u64, Vec<f64>, Option<f64>)>>>;

/// Drive [`AnimationClock`] on a 1 ms manual-clock loop capped at 60 FPS,
/// matching upstream `packages/rust/crates/opentui/tests/animation.rs::animate`.
fn simulate_animation(
    rates: &[f64],
    offsets: &[f64],
    tolerance_ms: Option<f64>,
    early_1ms: bool,
    live: bool,
    content: &[u64],
    seconds: u64,
) -> Result<AnimatedResult, Box<dyn std::error::Error>> {
    let mut clock = AnimationClock::new();
    let counts: TickCounts = Rc::new(RefCell::new(vec![(0, Vec::new(), None); rates.len()]));
    let redraw_requested = Rc::new(RefCell::new(false));

    let min_frame_interval_ms = 1000.0 / 60.0;
    let mut last_frame_ms: Option<f64> = None;
    let mut frames_after_first_second: u64 = 0;

    let total_ms = (1 + seconds) * 1000;
    for millis in 0..total_ms {
        let t0 = millis as f64;
        let t1 = (millis + 1) as f64;
        for (index, &fps) in rates.iter().enumerate() {
            if offsets[index] as u64 != millis {
                continue;
            }
            let counts_cb = Rc::clone(&counts);
            let redraw_cb = Rc::clone(&redraw_requested);
            let _ = clock.subscribe(
                fps,
                t0,
                move |tick| {
                    if tick.frame_time_ms <= 1000.0 {
                        return;
                    }
                    let mut guard = counts_cb.borrow_mut();
                    let (ticks, gaps, last) = &mut guard[index];
                    *ticks += tick.ticks;
                    if let Some(prev) = *last {
                        gaps.push(tick.frame_time_ms - prev);
                    }
                    *last = Some(tick.frame_time_ms);
                    *redraw_cb.borrow_mut() = true;
                },
                AnimationTickOptions { tolerance_ms },
            )?;
        }

        let content_due = content.binary_search(&millis).is_ok();
        let next_due = clock.next_due_ms();
        let wake_at = next_due.map(|due| if early_1ms { (due - 1.0).max(0.0) } else { due });

        let desired_time = if live || content_due {
            Some(t0)
        } else {
            wake_at.filter(|&wake| wake <= t1)
        };

        if let Some(desired) = desired_time {
            let earliest_allowed = last_frame_ms.map_or(0.0, |prev| prev + min_frame_interval_ms);
            let frame_t = desired.max(earliest_allowed);
            if frame_t <= t1 + 1e-9 {
                let present_t = frame_t.min(t1);
                last_frame_ms = Some(present_t);
                *redraw_requested.borrow_mut() = false;
                let _ = clock.run_due(present_t);
                if millis >= 1000 {
                    frames_after_first_second += 1;
                }
            }
        }
    }

    let per_second = |count: u64| count as f64 / seconds as f64;
    let data = counts.borrow().clone();
    Ok(AnimatedResult {
        frames: per_second(frames_after_first_second),
        ticks: data
            .iter()
            .map(|(ticks, _, _)| per_second(*ticks))
            .collect(),
        gaps: data.into_iter().map(|(_, gaps, _)| gaps).collect(),
    })
}

fn json_f64_vec(value: &Value) -> Result<Vec<f64>, Box<dyn std::error::Error>> {
    value
        .as_array()
        .ok_or("expected JSON array")?
        .iter()
        .map(|entry| entry.as_f64().ok_or_else(|| "expected f64".into()))
        .collect()
}

#[test]
fn animation_tick_conformance_matches_upstream_vectors() -> TestResult {
    let corpus = parse_json(include_str!("fixtures/animation_tick_conformance.json"))?;
    let frame_rows = corpus["frames"]
        .as_array()
        .ok_or("animation_tick_conformance.json missing frames array")?;
    assert_eq!(frame_rows.len(), 14);

    let mut failures = Vec::new();
    for row in frame_rows {
        let name = row[0].as_str().ok_or("missing name")?;
        let rates = json_f64_vec(&row[1])?;
        let offsets = json_f64_vec(&row[2])?;
        let options = &row[3];
        let tolerance_ms = options.get("tolerance").and_then(Value::as_f64);
        let early_1ms = options
            .get("early")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let live = options
            .get("live")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let result = simulate_animation(&rates, &offsets, tolerance_ms, early_1ms, live, &[], 5)?;
        let (expected_frames, expected_ticks) = if let Some(rust_pair) = options.get("rust") {
            (
                rust_pair[0].as_f64().ok_or("missing rust frames")?,
                json_f64_vec(&rust_pair[1])?,
            )
        } else {
            (
                row[4].as_f64().ok_or("missing frames")?,
                json_f64_vec(&row[5])?,
            )
        };

        if (result.frames - expected_frames).abs() > 1e-9 || result.ticks != expected_ticks {
            failures.push(format!(
                "{name}: actual frames={} ticks={:?}, expected frames={} ticks={:?}",
                result.frames, result.ticks, expected_frames, expected_ticks
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "animation-tick frame conformance failures ({}):\n{}",
        failures.len(),
        failures.join("\n")
    );

    // Seeded Park-Miller bound trials from `animation_tick_conformance.json`.
    let bound = &corpus["bound"];
    let mut seed = bound["seed"].as_u64().ok_or("missing seed")?;
    let mut next_rand = || {
        seed = seed * 48271 % 2_147_483_647;
        (seed - 1) as f64 / 2_147_483_646.0
    };
    let bases = json_f64_vec(&bound["bases"])?;
    let divisors = json_f64_vec(&bound["divisors"])?;
    let mixed = json_f64_vec(&bound["mixed"])?;
    let seconds = bound["seconds"].as_u64().ok_or("missing seconds")?;
    let trials = bound["trials"].as_u64().ok_or("missing trials")?;

    for trial in 0..trials {
        let base = bases[(next_rand() * bases.len() as f64).floor() as usize];
        let count = 1 + (next_rand() * 3.0).floor() as usize;
        let rates: Vec<f64> = (0..count)
            .map(|_| match trial % 3 {
                2 => mixed[(next_rand() * mixed.len() as f64).floor() as usize],
                _ => base / divisors[(next_rand() * divisors.len() as f64).floor() as usize],
            })
            .collect();
        let offsets: Vec<f64> = rates
            .iter()
            .map(|_| (next_rand() * 200.0).floor())
            .collect();
        let content_len = (next_rand() * 40.0).floor() as usize;
        let mut content: Vec<u64> = (0..content_len)
            .map(|_| 1000 + (next_rand() * 2000.0).floor() as u64)
            .collect();
        content.sort_unstable();

        let alone = simulate_animation(&[], &[], None, false, false, &content, seconds)?;
        let run = simulate_animation(&rates, &offsets, None, false, false, &content, seconds)?;
        let fastest = rates.iter().copied().fold(0.0_f64, f64::max);
        assert!(
            run.frames <= fastest.min(60.0) + alone.frames + 1e-9,
            "trial {trial}: frames {} exceeded fastest.min(60) {} + alone {}",
            run.frames,
            fastest.min(60.0),
            alone.frames
        );
        for (index, &fps) in rates.iter().enumerate() {
            let slack = (1000.0 / fps).min(1000.0 / fastest) + 1000.0 / 60.0 + 1.0;
            assert!(
                (run.ticks[index] - fps).abs() <= 1.0,
                "trial {trial} subscriber {index}: ticks {} vs fps {fps}",
                run.ticks[index]
            );
            for &gap in &run.gaps[index] {
                assert!(
                    (gap - 1000.0 / fps).abs() <= slack,
                    "trial {trial} subscriber {index}: gap {gap} exceeded slack {slack}"
                );
            }
        }
    }

    // Negative control: 20 fps subscriber cannot produce 0 frames/sec.
    let neg = simulate_animation(&[20.0], &[0.0], None, false, false, &[], 5)?;
    assert_ne!(neg.frames, 0.0);
    Ok(())
}
