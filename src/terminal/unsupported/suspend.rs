//! Out-of-band terminal restore on targets without Unix signals.
//!
//! The Unix module (`suspend.rs`) restores the terminal from `SIGTSTP`,
//! `SIGINT` and `SIGTERM` handlers and from the panic hook, using the termios
//! settings saved when raw mode was entered. Raw mode cannot be entered on
//! this target (see `unsupported/raw.rs`), so nothing is ever armed and every
//! function here does nothing.

use super::SuspendState;
use super::program_status::StatusExit;

/// How hard to compete for a signal. Kept so callers share one signature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Claim {
    /// Install regardless of what is installed now.
    Always,
    /// Install only where no other handler is installed.
    IfUnclaimed,
}

/// Install the termination handlers. Does nothing on this target.
pub(super) const fn arm_terminate(_claim: Claim) {}

/// Stop restoring the terminal on suspend. Does nothing on this target.
pub const fn disarm() {}

/// Remove the termination handlers. Does nothing on this target.
pub const fn disarm_terminate() {}

/// Whether the termination handlers are installed. Never on this target.
pub const fn terminate_armed() -> bool {
    false
}

/// Record the terminal features currently switched on. Does nothing on this
/// target, where no restore path reads them.
pub const fn publish(_state: SuspendState) {}

/// Record what a termination or panic exit writes for program status. Does
/// nothing on this target, where no restore path reads it.
pub(super) const fn publish_status_exit(_exit: StatusExit) {}

/// Restore the terminal from ordinary code (the panic hook). Does nothing on
/// this target, where nothing is armed.
pub const fn restore_now() {}
