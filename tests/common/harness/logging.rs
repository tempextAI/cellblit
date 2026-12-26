use cellblit::input::Event;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// Global step counter for unique step IDs across all tests.
static GLOBAL_STEP_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn next_step_id() -> u64 {
    GLOBAL_STEP_ID.fetch_add(1, Ordering::SeqCst)
}

pub(super) fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| millis_to_u64(d.as_millis()))
}

pub(super) fn millis_to_u64(ms: u128) -> u64 {
    u64::try_from(ms).unwrap_or(u64::MAX)
}

/// Log level for structured logging.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub(super) fn from_env() -> Self {
        match std::env::var("HARNESS_LOG_LEVEL")
            .unwrap_or_default()
            .to_lowercase()
            .as_str()
        {
            "debug" => Self::Debug,
            "warn" => Self::Warn,
            "error" => Self::Error,
            _ => Self::Info,
        }
    }

    pub(super) const fn should_log(self, min_level: Self) -> bool {
        (self as u8) >= (min_level as u8)
    }
}

/// A single structured log entry in JSONL format.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogEntry {
    /// Monotonic step ID for ordering.
    pub step_id: u64,
    /// Unix timestamp in milliseconds.
    pub ts_ms: u64,
    /// Duration since test start.
    pub elapsed_ms: u64,
    /// Log level.
    pub level: LogLevel,
    /// Log category (e.g., "input", "render", "assert").
    pub category: String,
    /// Human-readable message.
    pub message: String,
    /// Optional cursor position (x, y).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<(u32, u32)>,
    /// Optional ANSI payload bytes (hex-encoded for readability).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ansi_hex: Option<String>,
    /// Optional arbitrary context data.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<serde_json::Value>,
}

impl LogEntry {
    fn new(
        start_time: Instant,
        level: LogLevel,
        category: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            step_id: next_step_id(),
            ts_ms: unix_millis(),
            elapsed_ms: millis_to_u64(start_time.elapsed().as_millis()),
            level,
            category: category.into(),
            message: message.into(),
            cursor: None,
            ansi_hex: None,
            context: None,
        }
    }

    const fn with_cursor(mut self, x: u32, y: u32) -> Self {
        self.cursor = Some((x, y));
        self
    }

    fn with_ansi(mut self, bytes: &[u8]) -> Self {
        self.ansi_hex = Some(hex_encode(bytes));
        self
    }

    fn with_context<T: Serialize>(mut self, ctx: &T) -> Self {
        self.context = serde_json::to_value(ctx).ok();
        self
    }
}

pub(super) fn hex_encode(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Structured logger that writes JSONL to a file.
pub struct StructuredLogger {
    writer: Option<BufWriter<File>>,
    start_time: Instant,
    min_level: LogLevel,
    entries: Vec<LogEntry>,
}

impl StructuredLogger {
    pub fn new(log_path: &Path) -> Self {
        let writer = File::create(log_path).ok().map(BufWriter::new);
        Self {
            writer,
            start_time: Instant::now(),
            min_level: LogLevel::from_env(),
            entries: Vec::new(),
        }
    }

    pub fn disabled() -> Self {
        Self {
            writer: None,
            start_time: Instant::now(),
            min_level: LogLevel::Error,
            entries: Vec::new(),
        }
    }

    pub fn log(&mut self, entry: LogEntry) {
        if !entry.level.should_log(self.min_level) {
            return;
        }

        // Also print to stderr for immediate visibility
        eprintln!(
            "[{:06}ms] {} [{}] {}",
            entry.elapsed_ms,
            entry.level.to_string().to_uppercase(),
            entry.category,
            entry.message
        );

        if let Some(ref mut writer) = self.writer
            && let Ok(json) = serde_json::to_string(&entry)
        {
            let _ = writeln!(writer, "{json}");
        }

        self.entries.push(entry);
    }

    pub fn debug(&mut self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(
            self.start_time,
            LogLevel::Debug,
            category,
            message,
        ));
    }

    pub fn info(&mut self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(
            self.start_time,
            LogLevel::Info,
            category,
            message,
        ));
    }

    pub fn warn(&mut self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(
            self.start_time,
            LogLevel::Warn,
            category,
            message,
        ));
    }

    pub fn error(&mut self, category: &str, message: impl Into<String>) {
        self.log(LogEntry::new(
            self.start_time,
            LogLevel::Error,
            category,
            message,
        ));
    }

    pub fn log_input(&mut self, bytes: &[u8]) {
        let entry = LogEntry::new(
            self.start_time,
            LogLevel::Debug,
            "input",
            format!("Injecting {} bytes", bytes.len()),
        )
        .with_ansi(bytes);
        self.log(entry);
    }

    pub fn log_event(&mut self, event: &Event) {
        let entry = LogEntry::new(
            self.start_time,
            LogLevel::Info,
            "event",
            format!("{event:?}"),
        );
        self.log(entry);
    }

    pub fn log_render(&mut self, cursor: Option<(u32, u32)>, ansi_bytes: &[u8]) {
        let mut entry = LogEntry::new(
            self.start_time,
            LogLevel::Debug,
            "render",
            format!("Rendered {} bytes", ansi_bytes.len()),
        )
        .with_ansi(ansi_bytes);
        if let Some((x, y)) = cursor {
            entry = entry.with_cursor(x, y);
        }
        self.log(entry);
    }

    pub fn log_assert(&mut self, passed: bool, x: u32, y: u32, expected: &str, actual: &str) {
        let level = if passed {
            LogLevel::Debug
        } else {
            LogLevel::Error
        };
        let msg = if passed {
            format!("Assert passed: expected='{expected}' actual='{actual}'")
        } else {
            format!("Assert FAILED: expected='{expected}' actual='{actual}'")
        };
        let entry = LogEntry::new(self.start_time, level, "assert", msg).with_cursor(x, y);
        self.log(entry);
    }

    pub fn flush(&mut self) {
        if let Some(ref mut writer) = self.writer {
            let _ = writer.flush();
        }
    }

    pub fn entries(&self) -> &[LogEntry] {
        &self.entries
    }
}

impl Drop for StructuredLogger {
    fn drop(&mut self) {
        self.flush();
    }
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Debug => write!(f, "debug"),
            Self::Info => write!(f, "info"),
            Self::Warn => write!(f, "warn"),
            Self::Error => write!(f, "error"),
        }
    }
}
