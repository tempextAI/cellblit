use super::logging::{LogLevel, hex_encode, millis_to_u64, next_step_id, unix_millis};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

/// Event type for structured logging - provides semantic meaning to log entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventType {
    /// Test starting - includes initial config and setup info.
    TestStart,
    /// Test phase transition (setup -> execute -> verify -> teardown).
    PhaseChange,
    /// A discrete step within a test.
    Step,
    /// An assertion being checked.
    Assertion,
    /// An error occurred.
    Error,
    /// Test finished - includes summary stats.
    TestEnd,
    /// Input was sent to the terminal.
    Input,
    /// Output was rendered.
    Render,
    /// Buffer state captured.
    BufferCapture,
    /// Timing/performance metric.
    Metric,
}

impl std::fmt::Display for EventType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TestStart => write!(f, "test_start"),
            Self::PhaseChange => write!(f, "phase_change"),
            Self::Step => write!(f, "step"),
            Self::Assertion => write!(f, "assertion"),
            Self::Error => write!(f, "error"),
            Self::TestEnd => write!(f, "test_end"),
            Self::Input => write!(f, "input"),
            Self::Render => write!(f, "render"),
            Self::BufferCapture => write!(f, "buffer_capture"),
            Self::Metric => write!(f, "metric"),
        }
    }
}

/// Test phase for tracking progress through a test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TestPhase {
    /// Initial setup phase.
    #[default]
    Setup,
    /// Main test execution phase.
    Execute,
    /// Verification/assertion phase.
    Verify,
    /// Cleanup/teardown phase.
    Teardown,
}

impl std::fmt::Display for TestPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Setup => write!(f, "setup"),
            Self::Execute => write!(f, "execute"),
            Self::Verify => write!(f, "verify"),
            Self::Teardown => write!(f, "teardown"),
        }
    }
}

/// Extended log entry with event type and phase tracking.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtendedLogEntry {
    /// Monotonic step ID for ordering.
    pub step_id: u64,
    /// Unix timestamp in milliseconds.
    pub ts_ms: u64,
    /// Duration since test start.
    pub elapsed_ms: u64,
    /// Test name.
    pub test_name: String,
    /// Event type.
    pub event_type: EventType,
    /// Log level.
    pub level: LogLevel,
    /// Current test phase.
    pub phase: TestPhase,
    /// Sequence number within the phase.
    pub sequence_num: u32,
    /// Human-readable message.
    pub message: String,
    /// Optional context data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
}

impl ExtendedLogEntry {
    fn new(
        start_time: Instant,
        test_name: &str,
        event_type: EventType,
        level: LogLevel,
        phase: TestPhase,
        sequence_num: u32,
        message: impl Into<String>,
    ) -> Self {
        Self {
            step_id: next_step_id(),
            ts_ms: unix_millis(),
            elapsed_ms: millis_to_u64(start_time.elapsed().as_millis()),
            test_name: test_name.to_string(),
            event_type,
            level,
            phase,
            sequence_num,
            message: message.into(),
            context: None,
        }
    }

    fn with_context<T: Serialize>(mut self, ctx: &T) -> Self {
        self.context = serde_json::to_value(ctx).ok();
        self
    }
}

/// Extended structured logger with event types and phase tracking.
pub struct ExtendedLogger {
    writer: Option<BufWriter<File>>,
    start_time: Instant,
    min_level: LogLevel,
    test_name: String,
    pub(super) current_phase: TestPhase,
    sequence_num: u32,
    entries: Vec<ExtendedLogEntry>,
    pub(super) assertion_count: u32,
    pub(super) assertion_passed: u32,
}

impl ExtendedLogger {
    /// Create a new extended logger for a test.
    pub fn new(log_path: &Path, test_name: &str) -> Self {
        let writer = File::create(log_path).ok().map(BufWriter::new);
        Self {
            writer,
            start_time: Instant::now(),
            min_level: LogLevel::from_env(),
            test_name: test_name.to_string(),
            current_phase: TestPhase::Setup,
            sequence_num: 0,
            entries: Vec::new(),
            assertion_count: 0,
            assertion_passed: 0,
        }
    }

    /// Create a disabled logger (no-op).
    pub fn disabled() -> Self {
        Self {
            writer: None,
            start_time: Instant::now(),
            min_level: LogLevel::Error,
            test_name: String::new(),
            current_phase: TestPhase::Setup,
            sequence_num: 0,
            entries: Vec::new(),
            assertion_count: 0,
            assertion_passed: 0,
        }
    }

    /// Log a test start event.
    pub fn test_start<T: Serialize>(&mut self, context: &T) {
        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::TestStart,
            LogLevel::Info,
            phase,
            seq,
            "Test started",
        )
        .with_context(context);
        self.log(entry);
    }

    /// Log a test end event.
    pub fn test_end(&mut self, passed: bool) {
        #[derive(Serialize)]
        struct TestEndContext {
            passed: bool,
            duration_ms: u64,
            assertions_total: u32,
            assertions_passed: u32,
        }

        let context = TestEndContext {
            passed,
            duration_ms: millis_to_u64(self.start_time.elapsed().as_millis()),
            assertions_total: self.assertion_count,
            assertions_passed: self.assertion_passed,
        };

        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::TestEnd,
            if passed {
                LogLevel::Info
            } else {
                LogLevel::Error
            },
            phase,
            seq,
            format!("Test {}", if passed { "PASSED" } else { "FAILED" }),
        )
        .with_context(&context);
        self.log(entry);
    }

    /// Transition to a new phase.
    pub fn set_phase(&mut self, phase: TestPhase) {
        let old_phase = self.current_phase;
        self.current_phase = phase;
        self.sequence_num = 0;

        let (start_time, test_name, _, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::PhaseChange,
            LogLevel::Debug,
            phase,
            seq,
            format!("Phase: {old_phase} -> {phase}"),
        );
        self.log(entry);
    }

    /// Log a step within the current phase.
    pub fn step(&mut self, message: impl Into<String>) {
        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Step,
            LogLevel::Info,
            phase,
            seq,
            message,
        );
        self.log(entry);
    }

    /// Log a step with context data.
    pub fn step_with_context<T: Serialize>(&mut self, message: impl Into<String>, context: &T) {
        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Step,
            LogLevel::Info,
            phase,
            seq,
            message,
        )
        .with_context(context);
        self.log(entry);
    }

    /// Log an assertion result.
    pub fn assertion(&mut self, passed: bool, expected: &str, actual: &str, message: &str) {
        self.assertion_count += 1;
        if passed {
            self.assertion_passed += 1;
        }

        #[derive(Serialize)]
        struct AssertionContext<'a> {
            expected: &'a str,
            actual: &'a str,
            passed: bool,
        }

        let context = AssertionContext {
            expected,
            actual,
            passed,
        };

        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Assertion,
            if passed {
                LogLevel::Debug
            } else {
                LogLevel::Error
            },
            phase,
            seq,
            message,
        )
        .with_context(&context);
        self.log(entry);
    }

    /// Log an error.
    pub fn error(&mut self, message: impl Into<String>) {
        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Error,
            LogLevel::Error,
            phase,
            seq,
            message,
        );
        self.log(entry);
    }

    /// Log an error with context.
    pub fn error_with_context<T: Serialize>(&mut self, message: impl Into<String>, context: &T) {
        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Error,
            LogLevel::Error,
            phase,
            seq,
            message,
        )
        .with_context(context);
        self.log(entry);
    }

    /// Log input being sent.
    pub fn input(&mut self, bytes: &[u8], description: &str) {
        #[derive(Serialize)]
        struct InputContext {
            bytes_len: usize,
            hex: String,
        }

        let context = InputContext {
            bytes_len: bytes.len(),
            hex: hex_encode(bytes),
        };

        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Input,
            LogLevel::Debug,
            phase,
            seq,
            description,
        )
        .with_context(&context);
        self.log(entry);
    }

    /// Log a timing metric.
    pub fn metric(&mut self, name: &str, value_ms: u64) {
        #[derive(Serialize)]
        struct MetricContext {
            metric_name: String,
            value_ms: u64,
        }

        let context = MetricContext {
            metric_name: name.to_string(),
            value_ms,
        };

        let (start_time, test_name, phase, seq) = self.entry_context();
        let entry = ExtendedLogEntry::new(
            start_time,
            &test_name,
            EventType::Metric,
            LogLevel::Info,
            phase,
            seq,
            format!("Metric: {name} = {value_ms}ms"),
        )
        .with_context(&context);
        self.log(entry);
    }

    fn next_sequence(&mut self) -> u32 {
        self.sequence_num += 1;
        self.sequence_num
    }

    /// Helper to get common entry fields, avoiding borrow checker issues.
    fn entry_context(&mut self) -> (Instant, String, TestPhase, u32) {
        let seq = self.next_sequence();
        (
            self.start_time,
            self.test_name.clone(),
            self.current_phase,
            seq,
        )
    }

    fn log(&mut self, entry: ExtendedLogEntry) {
        if !entry.level.should_log(self.min_level) {
            return;
        }

        // Print to stderr for immediate visibility
        eprintln!(
            "[{:06}ms] {:5} [{}] [{}] {}",
            entry.elapsed_ms,
            entry.level.to_string().to_uppercase(),
            entry.phase,
            entry.event_type,
            entry.message
        );

        // Write to file
        if let Some(ref mut writer) = self.writer
            && let Ok(json) = serde_json::to_string(&entry)
        {
            let _ = writeln!(writer, "{json}");
        }

        self.entries.push(entry);
    }

    /// Flush the log buffer.
    pub fn flush(&mut self) {
        if let Some(ref mut writer) = self.writer {
            let _ = writer.flush();
        }
    }

    /// Get all entries.
    pub fn entries(&self) -> &[ExtendedLogEntry] {
        &self.entries
    }
}

impl Drop for ExtendedLogger {
    fn drop(&mut self) {
        self.flush();
    }
}

// ============================================================================
