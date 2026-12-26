//! E2E performance regression tests.
//!
//! These tests time buffer, text and input operations and compare each time
//! with a baseline in `tests/baselines/perf_baseline.json`, in microseconds.
//! Each measurement runs its batch seven times and keeps the fastest, because
//! load on the machine only ever adds time. The baselines were taken on a reference macOS arm64 host
//! at this repository's `[profile.dev] opt-level = 1`: each is the slowest of
//! four runs' minimums. A test fails at five times its baseline
//! (`regression_threshold_percent` 400), so a tenfold regression fails, the
//! property `tests/benchmark_comparison.rs` sets its budgets for. Until
//! 2026-10-05 times were whole milliseconds against budgets set by hand, and
//! most readings were 0 ms.
//!
//! A plain test run prints the timings and fails on none of them, because a
//! timing in a test build measures the build profile and the machine as much
//! as the crate. A workspace that vendors this crate and sets no
//! `[profile.dev]` builds it at opt-level 0, where `perf_cell_iteration` took
//! 67 ms against its 30 ms baseline; at opt-level 1 it took 7 ms (reference macOS arm64 host,
//! 2026-10-05). Enforcement is opt-in through
//! `OPENTUI_ENFORCE_BENCHMARK_BUDGETS=1`, the flag `tests/benchmark_comparison.rs`
//! uses, and local benchmark runs set it when enforcing strict budgets.
//!
//! ```bash
//! # Print the timings
//! cargo test --test e2e_perf -- --nocapture
//!
//! # Fail on a regression, as the local gate does
//! OPENTUI_ENFORCE_BENCHMARK_BUDGETS=1 cargo test --test e2e_perf -- --test-threads=1
//!
//! # Print suggested baselines; copy reviewed values into the baseline file by hand
//! UPDATE_BASELINES=1 cargo test --test e2e_perf -- --nocapture
//! ```

#![allow(clippy::format_push_string, clippy::uninlined_format_args)] // Test code - clarity over micro-optimization
#![allow(clippy::doc_markdown)]
#![allow(clippy::missing_panics_doc)]
#![allow(clippy::struct_field_names)] // Field names match JSON baseline format

use cellblit as opentui;
use opentui::{Cell, OptimizedBuffer, Rgba, Style};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Path to baseline file.
const BASELINE_PATH: &str = "tests/baselines/perf_baseline.json";

/// Default regression threshold (20%).
const DEFAULT_REGRESSION_THRESHOLD: f64 = 0.20;

/// Baseline configuration loaded from JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PerfBaseline {
    version: String,
    generated_at: String,
    machine_info: MachineInfo,
    thresholds: Thresholds,
    baselines: Baselines,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MachineInfo {
    os: String,
    note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Thresholds {
    regression_threshold_percent: f64,
    improvement_threshold_percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Baselines {
    rendering: RenderingBaselines,
    buffer_operations: BufferBaselines,
    text_operations: TextBaselines,
    input_processing: InputBaselines,
    e2e: E2EBaselines,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RenderingBaselines {
    full_screen_clear_100x_us: u64,
    full_screen_text_render_100x_us: u64,
    diff_render_10pct_changes_ms: u64,
    diff_render_50pct_changes_ms: u64,
    diff_render_90pct_changes_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BufferBaselines {
    large_buffer_create_200x60_us: u64,
    scissor_push_pop_1000x_us: u64,
    opacity_stack_1000x_us: u64,
    cell_iteration_full_buffer_us: u64,
    blended_set_1000x_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TextBaselines {
    large_file_load_100kb_ms: u64,
    text_insert_1000_chars_us: u64,
    undo_redo_100x_us: u64,
    wrap_recalculation_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InputBaselines {
    parse_1000_keystrokes_us: u64,
    parse_1000_mouse_events_us: u64,
    parse_large_paste_10kb_us: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct E2EBaselines {
    demo_showcase_tour_max_runtime_s: u64,
    demo_showcase_tour_min_fps: u64,
    demo_showcase_headless_max_ms: u64,
}

/// Result of a performance test.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PerfResult {
    name: String,
    actual_us: u64,
    baseline_us: u64,
    diff_percent: f64,
    status: PerfStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum PerfStatus {
    Pass,
    Regression,
    Improvement,
}

impl PerfResult {
    fn new(name: &str, actual_us: u64, baseline_us: u64, threshold_percent: f64) -> Self {
        // `u64 -> f64` is potentially lossy, but these values are microseconds measured in tests
        // and are expected to be well within the precise integer range of `f64`.
        #[allow(clippy::cast_precision_loss)]
        let diff_percent = if baseline_us == 0 {
            0.0
        } else {
            ((actual_us as f64 - baseline_us as f64) / baseline_us as f64) * 100.0
        };

        let status = if diff_percent > threshold_percent * 100.0 {
            PerfStatus::Regression
        } else if diff_percent < -50.0 {
            // Twice as fast as the slowest minimum the baseline records: the
            // baseline is probably stale. A smaller margin fires on every run,
            // because a baseline is the slowest of several minimums.
            PerfStatus::Improvement
        } else {
            PerfStatus::Pass
        };

        Self {
            name: name.to_string(),
            actual_us,
            baseline_us,
            diff_percent,
            status,
        }
    }
}

/// Collected results from all performance tests.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PerfReport {
    results: Vec<PerfResult>,
    regressions: Vec<String>,
    improvements: Vec<String>,
    all_passed: bool,
}

impl PerfReport {
    fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, result: PerfResult) {
        match result.status {
            PerfStatus::Regression => {
                self.regressions.push(format!(
                    "{}: {:.1}% slower ({} us vs {} us baseline)",
                    result.name, result.diff_percent, result.actual_us, result.baseline_us
                ));
            }
            PerfStatus::Improvement => {
                self.improvements.push(format!(
                    "{}: {:.1}% faster ({} us vs {} us baseline)",
                    result.name, -result.diff_percent, result.actual_us, result.baseline_us
                ));
            }
            PerfStatus::Pass => {}
        }
        self.results.push(result);
    }

    const fn finalize(&mut self) {
        self.all_passed = self.regressions.is_empty();
    }

    fn to_summary(&self) -> String {
        let mut summary = String::new();
        summary.push_str("=== Performance Test Report ===\n\n");

        if !self.regressions.is_empty() {
            summary.push_str("REGRESSIONS DETECTED:\n");
            for r in &self.regressions {
                summary.push_str(&format!("  - {r}\n"));
            }
            summary.push('\n');
        }

        if !self.improvements.is_empty() {
            summary.push_str("Improvements:\n");
            for i in &self.improvements {
                summary.push_str(&format!("  + {i}\n"));
            }
            summary.push('\n');
        }

        summary.push_str(&format!(
            "Total: {} tests, {} regressions, {} improvements\n",
            self.results.len(),
            self.regressions.len(),
            self.improvements.len()
        ));

        if self.all_passed {
            summary.push_str("\nResult: PASS\n");
        } else {
            summary.push_str("\nResult: FAIL (regressions detected)\n");
        }

        summary
    }

    fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// Load baseline configuration.
fn load_baseline() -> Option<PerfBaseline> {
    let path = Path::new(BASELINE_PATH);
    if !path.exists() {
        eprintln!("Warning: Baseline file not found at {BASELINE_PATH}");
        return None;
    }

    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

/// Batches per measurement. The fastest is kept, because load on the machine
/// only ever adds time.
const SAMPLES: u32 = 7;

/// Run `iterations` calls of a closure as one batch, `SAMPLES` times, and
/// return the fastest batch in microseconds.
fn time_us<F: FnMut()>(mut f: F, iterations: u32) -> u64 {
    static PERF_MEASUREMENT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = PERF_MEASUREMENT_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);

    let mut fastest = Duration::MAX;
    for _ in 0..SAMPLES {
        let start = Instant::now();
        for _ in 0..iterations {
            f();
        }
        fastest = fastest.min(start.elapsed());
    }
    u64::try_from(fastest.as_micros()).unwrap_or(u64::MAX)
}

/// Check if we should update baselines.
fn should_update_baselines() -> bool {
    std::env::var("UPDATE_BASELINES").is_ok()
}

/// Whether a timing over its baseline fails the test. Off by default; the
/// module documentation says why.
fn budgets_enforced() -> bool {
    std::env::var("OPENTUI_ENFORCE_BENCHMARK_BUDGETS").as_deref() == Ok("1")
}

fn regression_threshold(baseline: Option<&PerfBaseline>) -> f64 {
    baseline.map_or(DEFAULT_REGRESSION_THRESHOLD, |b| {
        b.thresholds.regression_threshold_percent / 100.0
    })
}

// =============================================================================
// RENDERING PERFORMANCE TESTS
// =============================================================================

#[path = "e2e_perf/benchmarks.rs"]
mod benchmarks;
