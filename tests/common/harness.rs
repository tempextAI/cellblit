//! Conformance and benchmark test harness utilities.
//!
//! This module provides structured logging and artifact capture for E2E tests.
//! Logs are JSONL-formatted with timestamps, step IDs, and enough context
//! to debug mismatches quickly.
//!
//! # Environment Variables
//!
//! - `HARNESS_ARTIFACTS=1` - Enable artifact logging
//! - `HARNESS_ARTIFACTS_DIR` - Custom artifact directory (default: `target/test-artifacts`)
//! - `HARNESS_PRESERVE_SUCCESS=1` - Keep artifacts even for passing tests
//! - `HARNESS_LOG_LEVEL` - Log verbosity: `debug`, `info`, `warn`, `error` (default: `info`)

#![allow(dead_code)]

mod artifacts;
mod e2e;
mod events;
mod logging;
mod macros;

pub use artifacts::{
    ArtifactConfig, ArtifactLogger, CaseResult, case_result, case_timer, ensure_dir,
};
pub use e2e::{AnsiCapture, E2EHarness};
pub use events::{EventType, ExtendedLogEntry, ExtendedLogger, TestPhase};
pub use logging::{LogEntry, LogLevel, StructuredLogger};

const _: Option<(ArtifactConfig, ArtifactLogger, CaseResult)> = None;
const _: Option<(AnsiCapture, E2EHarness)> = None;
const _: Option<(EventType, ExtendedLogEntry, ExtendedLogger, TestPhase)> = None;
const _: Option<(LogEntry, LogLevel, StructuredLogger)> = None;
const _: fn() -> std::time::Instant = case_timer;
const _: fn(&str, bool, std::time::Instant) -> CaseResult = case_result;
const _: fn(&std::path::Path) = ensure_dir;

#[cfg(test)]
mod tests;
