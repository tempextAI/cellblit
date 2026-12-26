//! Validates benchmarks compile and produce reasonable output.
//!
//! Run with: cargo test --test `benchmarks_validate`

use std::process::Command;
use std::sync::{Mutex, MutexGuard};

static CARGO_COMMAND: Mutex<()> = Mutex::new(());

fn serialize_cargo_command() -> MutexGuard<'static, ()> {
    match CARGO_COMMAND.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Test that all benchmarks compile successfully.
#[test]
fn benchmarks_compile() -> Result<(), Box<dyn std::error::Error>> {
    let _cargo_command = serialize_cargo_command();
    let output = Command::new("cargo")
        .args(["build", "--benches"])
        .output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "Benchmarks failed to compile:\n{stderr}"
    );
    Ok(())
}

/// List all available benchmarks and verify every declared benchmark target
/// registers runnable benchmark entries.
#[test]
fn list_benchmarks() -> Result<(), Box<dyn std::error::Error>> {
    let _cargo_command = serialize_cargo_command();
    let output = Command::new("cargo")
        .args(["bench", "--profile", "dev", "--benches", "--", "--list"])
        .output()?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "cargo bench --profile dev --benches -- --list failed:\n{stderr}"
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let listed_count = stdout
        .lines()
        .filter(|line| line.ends_with(": benchmark"))
        .count();
    assert!(
        listed_count >= 10,
        "expected at least 10 listed Criterion benchmarks, found {listed_count}"
    );
    for expected in [
        "buffer",
        "color",
        "renderer",
        "text",
        "unicode",
        "highlight",
    ] {
        assert!(
            stdout.contains(expected),
            "benchmark listing missing expected group `{expected}`"
        );
    }
    Ok(())
}
