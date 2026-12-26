#[allow(
    dead_code,
    reason = "review mode is only partly wired into the demo; the rest waits for source-provider integration"
)]
mod actions;
#[allow(
    dead_code,
    reason = "review mode is only partly wired into the demo; the rest waits for source-provider integration"
)]
mod model;
#[allow(
    dead_code,
    reason = "review mode is only partly wired into the demo; the rest waits for source-provider integration"
)]
mod render;
#[allow(
    dead_code,
    reason = "review mode is only partly wired into the demo; the rest waits for source-provider integration"
)]
mod sanitize;
#[allow(
    dead_code,
    reason = "review mode is only partly wired into the demo; the rest waits for source-provider integration"
)]
mod source;

mod frame;
mod input;
mod reload;
mod screen;
#[cfg(test)]
mod tests;

pub use screen::{ReviewScreen, ReviewScreenError};

const REVIEW_SOURCE_LIMITS: source::ReviewSourceLimitsV1 = source::ReviewSourceLimitsV1 {
    max_files: 32,
    max_bytes: 1024 * 1024,
    max_lines: 4096,
    max_hunks: 128,
    max_process_output: 1024 * 1024,
    deadline: std::time::Duration::from_secs(10),
};
