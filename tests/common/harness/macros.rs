// ============================================================================

/// Log a message with context using the extended logger.
///
/// # Examples
///
/// ```ignore
/// e2e_log!(harness, info, "Sending keystroke", { "key": "Enter" });
/// e2e_log!(harness, debug, "Buffer state captured");
/// ```
#[macro_export]
macro_rules! e2e_log {
    ($harness:expr, $level:ident, $msg:expr) => {
        $harness.extended_log().$level($msg)
    };
    ($harness:expr, $level:ident, $msg:expr, $ctx:expr) => {
        $harness.extended_log().step_with_context($msg, &$ctx)
    };
}

/// Assert with automatic logging to the extended logger.
///
/// # Examples
///
/// ```ignore
/// e2e_assert!(harness, cell.char() == 'X', "Cell content mismatch");
/// e2e_assert!(harness, actual == expected, "Values differ", expected, actual);
/// ```
#[macro_export]
macro_rules! e2e_assert {
    ($harness:expr, $cond:expr, $msg:expr) => {{
        let passed = $cond;
        $harness
            .extended_log()
            .assertion(passed, "true", &format!("{}", passed), $msg);
        assert!(passed, "{}", $msg);
    }};
    ($harness:expr, $cond:expr, $msg:expr, $expected:expr, $actual:expr) => {{
        let passed = $cond;
        $harness.extended_log().assertion(
            passed,
            &format!("{:?}", $expected),
            &format!("{:?}", $actual),
            $msg,
        );
        assert!(
            passed,
            "{}: expected {:?}, got {:?}",
            $msg, $expected, $actual
        );
    }};
}

/// Log a test step with optional context.
///
/// # Examples
///
/// ```ignore
/// e2e_step!(harness, "Initializing buffer");
/// e2e_step!(harness, "Sending input", { "key": "Enter", "modifiers": [] });
/// ```
#[macro_export]
macro_rules! e2e_step {
    ($harness:expr, $msg:expr) => {
        $harness.extended_log().step($msg)
    };
    ($harness:expr, $msg:expr, $ctx:expr) => {
        $harness.extended_log().step_with_context($msg, &$ctx)
    };
}

/// Set the test phase.
///
/// # Examples
///
/// ```ignore
/// e2e_phase!(harness, Execute);
/// e2e_phase!(harness, Verify);
/// ```
#[macro_export]
macro_rules! e2e_phase {
    ($harness:expr, $phase:ident) => {
        $harness
            .extended_log()
            .set_phase($crate::common::harness::TestPhase::$phase)
    };
}

// ============================================================================
// Extended E2E Harness with Phase Tracking
// ============================================================================
