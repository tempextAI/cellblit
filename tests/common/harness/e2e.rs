use super::artifacts::{ArtifactLogger, CaseResult};
use super::events::ExtendedLogger;
use super::logging::{StructuredLogger, hex_encode, next_step_id};
use cellblit as opentui;
use opentui::input::{Event, InputParser, ParseError};
use opentui::{OptimizedBuffer, Style};
use serde::Serialize;
use std::fmt::Write as FmtWrite;
use std::fs;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Serialize)]
pub struct AnsiCapture {
    /// Step ID when captured.
    pub step_id: u64,
    /// Name/label for this capture.
    pub name: String,
    /// Raw ANSI bytes.
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// Hex-encoded bytes for JSON.
    pub hex: String,
    /// Cursor position at capture time.
    pub cursor: Option<(u32, u32)>,
}

impl AnsiCapture {
    pub fn new(name: impl Into<String>, bytes: Vec<u8>, cursor: Option<(u32, u32)>) -> Self {
        let hex = hex_encode(&bytes);
        Self {
            step_id: next_step_id(),
            name: name.into(),
            bytes,
            hex,
            cursor,
        }
    }
}

/// Full E2E test harness with input injection and output capture.
pub struct E2EHarness {
    artifact_logger: ArtifactLogger,
    structured_log: StructuredLogger,
    input_buffer: Vec<u8>,
    output_buffer: OptimizedBuffer,
    parser: InputParser,
    events: Vec<(Duration, Event)>,
    start_time: Instant,
    cursor_pos: (u32, u32),
    ansi_captures: Vec<AnsiCapture>,
}

impl E2EHarness {
    /// Create a new E2E harness for a test.
    pub fn new(suite: &str, test: &str, width: u32, height: u32) -> Self {
        let artifact_logger = ArtifactLogger::new(suite, test);
        let log_path = artifact_logger.artifact_dir.join("test.jsonl");

        let structured_log = if artifact_logger.config.enabled {
            StructuredLogger::new(&log_path)
        } else {
            StructuredLogger::disabled()
        };

        Self {
            artifact_logger,
            structured_log,
            input_buffer: Vec::new(),
            output_buffer: OptimizedBuffer::new(width, height),
            parser: InputParser::new(),
            events: Vec::new(),
            start_time: Instant::now(),
            cursor_pos: (0, 0),
            ansi_captures: Vec::new(),
        }
    }

    /// Inject input bytes and parse events.
    ///
    /// Note: For bracketed paste, the parser expects chunked delivery:
    /// 1. Call `inject_input(b"\x1b[200~")` to enter paste mode
    /// 2. Call `inject_input(b"content\x1b[201~")` to get the paste event
    pub fn inject_input(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.structured_log.log_input(bytes);
        self.input_buffer.extend_from_slice(bytes);

        let mut events = Vec::new();

        loop {
            if self.input_buffer.is_empty() {
                break;
            }

            match self.parser.parse(&self.input_buffer) {
                Ok((event, consumed)) => {
                    let elapsed = self.start_time.elapsed();
                    self.structured_log.log_event(&event);
                    self.events.push((elapsed, event.clone()));
                    events.push(event);
                    self.input_buffer.drain(..consumed);
                }
                Err(ParseError::Incomplete) => {
                    // Need more data - break and wait for next inject_input call
                    break;
                }
                Err(ParseError::Empty) => {
                    break;
                }
                Err(_) => {
                    // Skip unrecognized byte
                    self.input_buffer.remove(0);
                }
            }
        }
        events
    }

    /// Get the output buffer for rendering.
    pub const fn buffer_mut(&mut self) -> &mut OptimizedBuffer {
        &mut self.output_buffer
    }

    /// Get the output buffer (immutable).
    pub const fn buffer(&self) -> &OptimizedBuffer {
        &self.output_buffer
    }

    /// Dump buffer contents to artifact file.
    pub fn dump_buffer(&mut self, name: &str) {
        let mut output = String::new();
        for y in 0..self.output_buffer.height() {
            for x in 0..self.output_buffer.width() {
                if let Some(cell) = self.output_buffer.get(x, y) {
                    match &cell.content {
                        opentui::CellContent::Char(c) => output.push(*c),
                        opentui::CellContent::Grapheme(_) => output.push(' '),
                        opentui::CellContent::Empty | opentui::CellContent::Continuation => {
                            output.push(' ');
                        }
                    }
                } else {
                    output.push(' ');
                }
            }
            output.push('\n');
        }

        self.structured_log.info(
            "buffer",
            format!(
                "Buffer dump '{name}': {}x{}",
                self.output_buffer.width(),
                self.output_buffer.height()
            ),
        );

        // Also write to artifact file
        self.artifact_logger.log_text(name, &output, &output);
    }

    /// Assert cell at position has expected content.
    pub fn assert_cell(&mut self, x: u32, y: u32, expected_char: char, msg: &str) {
        let cell = self.output_buffer.get(x, y).expect("Cell should exist");
        let actual = match &cell.content {
            opentui::CellContent::Char(c) => c.to_string(),
            opentui::CellContent::Grapheme(_)
            | opentui::CellContent::Empty
            | opentui::CellContent::Continuation => " ".to_string(),
        };
        let expected = expected_char.to_string();
        let passed = actual == expected;

        self.structured_log
            .log_assert(passed, x, y, &expected, &actual);

        assert_eq!(actual, expected, "{msg} at ({x},{y})");
    }

    /// Assert cell style matches predicate.
    pub fn assert_style<F>(&mut self, x: u32, y: u32, predicate: F, msg: &str)
    where
        F: Fn(&Style) -> bool,
    {
        let cell = self.output_buffer.get(x, y).expect("Cell should exist");
        let style = Style {
            fg: Some(cell.fg),
            bg: Some(cell.bg),
            attributes: cell.attributes,
        };
        let passed = predicate(&style);

        self.structured_log
            .log_assert(passed, x, y, "style predicate", &format!("{style:?}"));

        assert!(predicate(&style), "{msg} at ({x},{y})");
    }

    /// Get all parsed events.
    pub fn events(&self) -> &[(Duration, Event)] {
        &self.events
    }

    /// Set cursor position for tracking in logs.
    pub fn set_cursor(&mut self, x: u32, y: u32) {
        self.cursor_pos = (x, y);
        self.structured_log
            .debug("cursor", format!("Cursor moved to ({x}, {y})"));
    }

    /// Get current cursor position.
    pub const fn cursor(&self) -> (u32, u32) {
        self.cursor_pos
    }

    /// Capture ANSI output bytes for artifact storage.
    pub fn capture_ansi(&mut self, name: &str, bytes: Vec<u8>) {
        self.structured_log
            .log_render(Some(self.cursor_pos), &bytes);
        let capture = AnsiCapture::new(name, bytes, Some(self.cursor_pos));
        self.ansi_captures.push(capture);
    }

    /// Capture ANSI output from a rendering callback.
    pub fn capture_render<F>(&mut self, name: &str, render_fn: F)
    where
        F: FnOnce(&mut Vec<u8>),
    {
        let mut output = Vec::new();
        render_fn(&mut output);
        self.capture_ansi(name, output);
    }

    /// Get all ANSI captures.
    pub fn ansi_captures(&self) -> &[AnsiCapture] {
        &self.ansi_captures
    }

    /// Write ANSI captures to artifact files on failure.
    fn write_ansi_artifacts(&self) {
        if !self.artifact_logger.config.enabled {
            return;
        }

        for capture in &self.ansi_captures {
            // Write raw bytes
            let raw_path = self
                .artifact_logger
                .artifact_dir
                .join(format!("{}.ansi.bin", capture.name));
            fs::write(&raw_path, &capture.bytes).ok();

            // Write hex dump
            let hex_path = self
                .artifact_logger
                .artifact_dir
                .join(format!("{}.ansi.hex", capture.name));
            fs::write(&hex_path, &capture.hex).ok();

            // Write readable escape sequence format
            let readable = ansi_to_readable(&capture.bytes);
            let readable_path = self
                .artifact_logger
                .artifact_dir
                .join(format!("{}.ansi.txt", capture.name));
            fs::write(readable_path, readable).ok();
        }
    }

    /// Access the structured logger directly.
    pub const fn log(&mut self) -> &mut StructuredLogger {
        &mut self.structured_log
    }

    /// Write test summary.
    pub fn finish(&mut self, passed: bool) {
        self.structured_log.info(
            "summary",
            format!("Test {}", if passed { "PASSED" } else { "FAILED" }),
        );

        let cases: Vec<CaseResult> = self
            .events
            .iter()
            .enumerate()
            .map(|(i, (dur, _event))| CaseResult {
                name: format!("event_{i}"),
                result: if passed { "pass" } else { "fail" }.to_string(),
                duration_ms: dur.as_millis(),
            })
            .collect();

        self.artifact_logger.write_summary(passed, &cases);

        // Write ANSI artifacts on failure
        if !passed {
            self.write_ansi_artifacts();
        }

        self.structured_log.flush();
    }
}

/// Convert ANSI bytes to a readable format for debugging.
fn ansi_to_readable(bytes: &[u8]) -> String {
    let mut result = String::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            0x1b => {
                result.push_str("ESC");
                i += 1;
            }
            0x07 => {
                result.push_str("<BEL>");
                i += 1;
            }
            0x08 => {
                result.push_str("<BS>");
                i += 1;
            }
            0x09 => {
                result.push_str("<TAB>");
                i += 1;
            }
            0x0a => {
                result.push_str("<LF>\n");
                i += 1;
            }
            0x0d => {
                result.push_str("<CR>");
                i += 1;
            }
            b if (0x20..0x7f).contains(&b) => {
                result.push(b as char);
                i += 1;
            }
            b => {
                let _ = write!(result, "<{b:02X}>");
                i += 1;
            }
        }
    }
    result
}

impl E2EHarness {
    /// Create an extended logger for this harness.
    ///
    /// Note: This creates a new logger. For most uses, prefer the built-in
    /// structured_log methods which are already integrated.
    pub fn create_extended_logger(&self) -> ExtendedLogger {
        let log_path = self.artifact_logger.artifact_dir.join("extended.jsonl");
        if self.artifact_logger.config.enabled {
            ExtendedLogger::new(
                &log_path,
                &format!(
                    "{}::{}",
                    self.artifact_logger.suite, self.artifact_logger.test
                ),
            )
        } else {
            ExtendedLogger::disabled()
        }
    }
}

// ============================================================================
// Tests for Extended Logging
// ============================================================================
