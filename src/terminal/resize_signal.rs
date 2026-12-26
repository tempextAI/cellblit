//! Opt-in, polite, async-signal-safe `SIGWINCH` resize notification.
//!
//! # Design decision
//!
//! As a core rendering library, `cellblit` must **not** unconditionally
//! install a process-wide `SIGWINCH` handler when a [`crate::renderer::Renderer`]
//! is constructed. Embedding hosts may manage process signals themselves, and
//! silently claiming `SIGWINCH` during construction would overwrite or conflict
//! with host signal handling.
//!
//! Instead, this module provides an opt-in, polite `SIGWINCH` flag mirrored on
//! [`crate::renderer::Renderer`] alongside its suspend-handler controls
//! ([`crate::renderer::Renderer::install_resize_handler`],
//! [`crate::renderer::Renderer::remove_resize_handler`],
//! [`crate::renderer::Renderer::resize_handler_installed`], and
//! [`crate::renderer::Renderer::take_resize_pending`]):
//!
//! - **Opt-in**: nothing is installed unless the caller explicitly requests it.
//! - **Polite claim**: on Unix, if another custom handler is already installed
//!   for `SIGWINCH` (neither `SIG_DFL`, nor `SIG_IGN`, nor this module's own
//!   handler), [`install_resize_handler`] leaves it untouched and returns
//!   `Ok(false)`.
//! - **Application-paced resizing**: the signal handler sets only an atomic
//!   pending flag; the application still decides when to query terminal
//!   dimensions and call [`crate::renderer::Renderer::resize`] by polling
//!   [`take_resize_pending`] in its event loop. This avoids mid-frame resize
//!   races while catching net-zero shrink-and-restore resize bursts that
//!   terminal-size polling alone misses.
//! - **Reference-counted restore**: the first successful installation saves the
//!   previous `sigaction` structure and installs with `SA_RESTART`. Subsequent
//!   installations increment the registration count without overwriting the
//!   saved disposition, and the matching final [`remove_resize_handler`]
//!   restores the saved disposition cleanly.
//!
//! # Safety
//!
//! On Unix, the installed handler executes only a single lock-free atomic store
//! (`AtomicBool::store(true, Ordering::Release)`). It performs no heap
//! allocation, takes no locks, and makes no non-async-signal-safe calls. On
//! non-Unix targets, every function in this module is a safe no-op stub.

#![cfg_attr(unix, allow(unsafe_code))]

use std::io;

#[cfg(unix)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::{Mutex, MutexGuard};

#[cfg(unix)]
static RESIZE_PENDING: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
static RESIZE_HANDLER_INSTALLED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
struct ResizeSignalState {
    installed_count: usize,
    previous: Option<libc::sigaction>,
}

#[cfg(unix)]
impl ResizeSignalState {
    const fn new() -> Self {
        Self {
            installed_count: 0,
            previous: None,
        }
    }
}

#[cfg(unix)]
static RESIZE_SIGNAL_STATE: Mutex<ResizeSignalState> = Mutex::new(ResizeSignalState::new());

#[cfg(unix)]
fn lock_state() -> MutexGuard<'static, ResizeSignalState> {
    RESIZE_SIGNAL_STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(unix)]
fn handler_address(handler: extern "C" fn(libc::c_int)) -> libc::sighandler_t {
    handler as libc::sighandler_t
}

#[cfg(unix)]
// SAFETY: The C ABI matches `sigaction`; this handler uses only a lock-free atomic store.
extern "C" fn handle_sigwinch(_: libc::c_int) {
    RESIZE_PENDING.store(true, Ordering::Release);
}

#[cfg(unix)]
const fn is_our_handler(action: &libc::sigaction, ours: libc::sighandler_t) -> bool {
    (action.sa_flags & libc::SA_SIGINFO) == 0 && action.sa_sigaction == ours
}

#[cfg(unix)]
const fn is_polite_to_claim(action: &libc::sigaction, ours: libc::sighandler_t) -> bool {
    (action.sa_flags & libc::SA_SIGINFO) == 0
        && (action.sa_sigaction == libc::SIG_DFL
            || action.sa_sigaction == libc::SIG_IGN
            || action.sa_sigaction == ours)
}

/// Politely install an async-signal-safe `SIGWINCH` handler that marks
/// [`take_resize_pending`] when the terminal window changes size.
///
/// On Unix, inspects the current `SIGWINCH` disposition without modifying it:
/// - If another custom handler is already installed (not `SIG_DFL`, not
///   `SIG_IGN`, and not this module's handler), leaves that handler untouched
///   and returns `Ok(false)`.
/// - If `SIGWINCH` is unclaimed or already owned by this module, installs the
///   handler with `SA_RESTART` on the first registration (saving the previous
///   `sigaction`), increments the reference count, and returns `Ok(true)`.
///
/// On platforms without Unix signals, performs no action and returns
/// `Ok(false)`.
///
/// # Errors
///
/// Returns an OS error if `sigemptyset` or `sigaction` fails on Unix.
pub fn install_resize_handler() -> io::Result<bool> {
    #[cfg(unix)]
    {
        let mut state = lock_state();
        let ours = handler_address(handle_sigwinch);

        // SAFETY: `libc::sigaction` is a plain C struct for which all-zero
        // bytes are a valid initial value before `sigaction` fills it in.
        let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
        let query_rc = {
            // SAFETY: a null `act` makes the call read-only so nothing is
            // installed; `current` is a valid, writable stack `sigaction`.
            unsafe { libc::sigaction(libc::SIGWINCH, std::ptr::null(), &raw mut current) }
        };
        if query_rc != 0 {
            let error = io::Error::last_os_error();
            drop(state);
            return Err(error);
        }

        if !is_polite_to_claim(&current, ours) {
            if state.installed_count > 0 {
                RESIZE_HANDLER_INSTALLED.store(false, Ordering::Release);
                state.previous = None;
                state.installed_count = 0;
            }
            drop(state);
            return Ok(false);
        }

        if state.installed_count > 0 && is_our_handler(&current, ours) {
            RESIZE_HANDLER_INSTALLED.store(true, Ordering::Release);
            state.installed_count = state.installed_count.saturating_add(1);
            drop(state);
            return Ok(true);
        }

        // SAFETY: `libc::sigaction` is a plain C struct for which all-zero
        // bytes are a valid initial value before fields are assigned.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = ours;
        action.sa_flags = libc::SA_RESTART;
        // SAFETY: `action.sa_mask` is a valid, aligned `sigset_t` on the stack.
        let empty_rc = unsafe { libc::sigemptyset(&raw mut action.sa_mask) };
        if empty_rc != 0 {
            let error = io::Error::last_os_error();
            drop(state);
            return Err(error);
        }

        RESIZE_PENDING.store(false, Ordering::Release);

        // SAFETY: `libc::sigaction` is a plain C struct populated by `sigaction`.
        let mut previous: libc::sigaction = unsafe { std::mem::zeroed() };
        let install_rc = {
            // SAFETY: `handle_sigwinch` uses the C ABI and performs only a lock-free
            // atomic store; `action` and `previous` are valid stack values.
            unsafe { libc::sigaction(libc::SIGWINCH, &raw const action, &raw mut previous) }
        };
        if install_rc != 0 {
            let error = io::Error::last_os_error();
            drop(state);
            return Err(error);
        }

        RESIZE_HANDLER_INSTALLED.store(true, Ordering::Release);
        state.previous = Some(previous);
        state.installed_count = state.installed_count.saturating_add(1);
        drop(state);
        Ok(true)
    }
    #[cfg(not(unix))]
    {
        Ok(false)
    }
}

/// Decrement the `SIGWINCH` handler registration count and restore the saved
/// disposition when the final registration is removed.
///
/// If no handler is currently registered, this is a no-op returning `Ok(())`.
/// If external code replaced the `SIGWINCH` disposition after installation,
/// that external handler is left untouched while this module clears its own
/// bookkeeping.
///
/// On platforms without Unix signals, performs no action and returns `Ok(())`.
///
/// # Errors
///
/// Returns an OS error if querying or restoring `sigaction` fails on Unix.
pub fn remove_resize_handler() -> io::Result<()> {
    #[cfg(unix)]
    {
        let mut state = lock_state();
        if state.installed_count == 0 {
            drop(state);
            return Ok(());
        }
        if state.installed_count > 1 {
            state.installed_count -= 1;
            drop(state);
            return Ok(());
        }

        let ours = handler_address(handle_sigwinch);
        if let Some(previous_action) = state.previous.as_ref() {
            // SAFETY: `libc::sigaction` is a plain C struct for which all-zero
            // bytes are a valid initial value before `sigaction` fills it in.
            let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
            let query_rc = {
                // SAFETY: a null `act` makes the call read-only; `current` is a
                // valid, writable stack `sigaction`.
                unsafe { libc::sigaction(libc::SIGWINCH, std::ptr::null(), &raw mut current) }
            };
            if query_rc != 0 {
                let error = io::Error::last_os_error();
                drop(state);
                return Err(error);
            }

            if is_our_handler(&current, ours) {
                // SAFETY: `previous_action` was populated by `libc::sigaction`
                // during `install_resize_handler` and remains valid to restore.
                let restore_rc = unsafe {
                    libc::sigaction(
                        libc::SIGWINCH,
                        &raw const *previous_action,
                        std::ptr::null_mut(),
                    )
                };
                if restore_rc != 0 {
                    let error = io::Error::last_os_error();
                    drop(state);
                    return Err(error);
                }
            }
        }

        RESIZE_HANDLER_INSTALLED.store(false, Ordering::Release);
        RESIZE_PENDING.store(false, Ordering::Release);
        state.previous = None;
        state.installed_count = 0;
        drop(state);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        Ok(())
    }
}

/// Return `true` once if `SIGWINCH` arrived since the last check and clear the
/// pending flag.
///
/// Always returns `false` on platforms without Unix signals.
#[must_use]
pub fn take_resize_pending() -> bool {
    #[cfg(unix)]
    {
        RESIZE_PENDING.swap(false, Ordering::AcqRel)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Return whether this crate's opt-in `SIGWINCH` handler is currently
/// installed.
///
/// Always returns `false` on platforms without Unix signals.
#[must_use]
pub fn is_resize_handler_installed() -> bool {
    #[cfg(unix)]
    {
        RESIZE_HANDLER_INSTALLED.load(Ordering::Acquire)
    }
    #[cfg(not(unix))]
    {
        false
    }
}
