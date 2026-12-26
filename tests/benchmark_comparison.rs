//! Benchmark budget checks using calibrated, interleaved sampling.
//!
//! Method adopted from the upstream `anomalyco/opentui` FFI fast-path
//! benchmark suite: each scenario is first calibrated so one sample lasts a
//! meaningful, stable duration, then samples are collected in interleaved
//! rounds so machine drift and noise land evenly across scenarios instead of
//! concentrating in whichever scenario runs last. Results are summarized with
//! robust statistics: median, minimum, and median absolute deviation (mad).
//!
//! Adaptation note: upstream pairs a baseline revision against a candidate
//! revision and reports bootstrap confidence intervals on their log ratio.
//! Here the comparison is a measurement against a fixed absolute budget, so
//! there is no second implementation to pair with. We keep the interleaved
//! sampling schedule and the robust summary statistics, and drop the
//! two-sided log-ratio bootstrap, which requires two paired measurement
//! streams to make sense.
//!
//! Default test runs record measurements without hard-failing on
//! machine-specific timing noise. Opt-in regression enforcement lives behind
//! an environment flag so truthful green status stays portable.

// Test code - allow various pedantic lints
#![allow(clippy::doc_markdown)] // Allow unbackticked names in docs
#![allow(clippy::uninlined_format_args)] // Allow {:?} style for clarity
#![allow(clippy::cast_precision_loss)] // Nanosecond counts fit f64 for reporting
#![allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Bounded iteration math

#[path = "benchmark_comparison/measurements.rs"]
mod measurements;
#[path = "benchmark_comparison/scenarios.rs"]
mod scenarios;
#[path = "benchmark_comparison/scroll_present.rs"]
mod scroll_present;
