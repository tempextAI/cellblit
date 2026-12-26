//! Behavioral tests for opt-in, polite `SIGWINCH` resize signal handling
//!.
//!
//! Verifies that constructing a `Renderer` never claims `SIGWINCH` on its own,
//! that `install_resize_handler` receives `SIGWINCH` into `take_resize_pending`
//! and restores the prior disposition on `remove_resize_handler`, and that
//! polite claiming leaves an existing custom `SIGWINCH` handler untouched.

#![cfg_attr(unix, allow(unsafe_code))]

use std::io::{self, Write};
use std::sync::{Mutex, MutexGuard};

use cellblit::renderer::Renderer;
use cellblit::terminal::{is_resize_handler_installed, take_resize_pending};

/// Serialize tests in this binary because `SIGWINCH` disposition and the
/// pending-resize flag are process-wide.
static RESIZE_SIGNAL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock_resize_signal_tests() -> MutexGuard<'static, ()> {
    RESIZE_SIGNAL_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

struct SinkWriter;

impl Write for SinkWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn renderer_construction_does_not_install_resize_handler() -> io::Result<()> {
    let _lock = lock_resize_signal_tests();
    assert!(
        !is_resize_handler_installed(),
        "negative control: resize handler must not be installed before construction"
    );
    assert!(
        !take_resize_pending(),
        "negative control: resize pending flag must start false"
    );

    let mut renderer = Renderer::new_unmanaged_with_writer(40, 10, Box::new(SinkWriter))?;
    assert!(
        !renderer.resize_handler_installed(),
        "constructing Renderer must not install a SIGWINCH handler"
    );
    assert!(
        !renderer.take_resize_pending(),
        "constructing Renderer must not mark a resize pending"
    );
    assert!(
        !is_resize_handler_installed(),
        "module-level resize handler state must stay uninstalled after construction"
    );

    // Removing when uninstalled must be a clean no-op.
    renderer.remove_resize_handler()?;
    assert!(
        !renderer.resize_handler_installed(),
        "removing an uninstalled resize handler must keep state uninstalled"
    );
    Ok(())
}

#[cfg(unix)]
mod unix_sigwinch_tests {
    use std::io;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use cellblit::renderer::Renderer;
    use cellblit::terminal::{
        is_resize_handler_installed, remove_resize_handler, take_resize_pending,
    };

    use super::{SinkWriter, lock_resize_signal_tests};

    static CUSTOM_SIGWINCH_HITS: AtomicUsize = AtomicUsize::new(0);

    // SAFETY: The C ABI matches `sigaction`; this handler uses only a lock-free atomic increment.
    extern "C" fn custom_sigwinch_handler(_: libc::c_int) {
        CUSTOM_SIGWINCH_HITS.fetch_add(1, Ordering::AcqRel);
    }

    fn handler_address(handler: extern "C" fn(libc::c_int)) -> libc::sighandler_t {
        handler as libc::sighandler_t
    }

    fn current_sigwinch_action() -> libc::sigaction {
        // SAFETY: `libc::sigaction` is a plain C struct for which all-zero
        // bytes are a valid initial value before `sigaction` fills it in.
        let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
        // SAFETY: a null `act` makes the call read-only; `current` is valid stack storage.
        let rc = unsafe { libc::sigaction(libc::SIGWINCH, std::ptr::null(), &raw mut current) };
        assert_eq!(rc, 0, "querying SIGWINCH sigaction must succeed");
        current
    }

    fn set_sigwinch_disposition(disposition: libc::sighandler_t) {
        // SAFETY: `libc::sigaction` is a plain C struct for which all-zero
        // bytes are a valid initial value before fields are assigned.
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = disposition;
        // SAFETY: `action.sa_mask` is a valid, aligned `sigset_t` on the stack.
        let empty_rc = unsafe { libc::sigemptyset(&raw mut action.sa_mask) };
        assert_eq!(empty_rc, 0, "sigemptyset must succeed");
        let act_ptr = &raw const action;
        let old_ptr = std::ptr::null_mut();
        // SAFETY: `disposition` is `SIG_DFL`, `SIG_IGN`, or an async-signal-safe C handler.
        let rc = unsafe { libc::sigaction(libc::SIGWINCH, act_ptr, old_ptr) };
        assert_eq!(rc, 0, "setting SIGWINCH sigaction must succeed");
    }

    struct SigwinchRestoreGuard {
        previous: libc::sigaction,
    }

    impl SigwinchRestoreGuard {
        fn capture() -> Self {
            Self {
                previous: current_sigwinch_action(),
            }
        }
    }

    impl Drop for SigwinchRestoreGuard {
        fn drop(&mut self) {
            while is_resize_handler_installed() {
                if remove_resize_handler().is_err() {
                    break;
                }
            }
            // SAFETY: `self.previous` was captured by `libc::sigaction` and remains valid.
            let rc = unsafe {
                libc::sigaction(
                    libc::SIGWINCH,
                    &raw const self.previous,
                    std::ptr::null_mut(),
                )
            };
            if !std::thread::panicking() {
                assert_eq!(
                    rc, 0,
                    "restoring original SIGWINCH disposition must succeed"
                );
            }
        }
    }

    #[test]
    fn install_resize_handler_receives_sigwinch_and_restores_disposition() -> io::Result<()> {
        let _lock = lock_resize_signal_tests();
        let _restore_guard = SigwinchRestoreGuard::capture();
        set_sigwinch_disposition(libc::SIG_DFL);

        let mut renderer = Renderer::new_unmanaged_with_writer(40, 10, Box::new(SinkWriter))?;
        assert!(
            !renderer.resize_handler_installed(),
            "negative control: handler must be uninstalled before install_resize_handler"
        );
        assert!(
            !renderer.take_resize_pending(),
            "negative control: pending flag must be false before install_resize_handler"
        );
        assert_eq!(
            current_sigwinch_action().sa_sigaction,
            libc::SIG_DFL,
            "negative control: SIGWINCH must start at SIG_DFL"
        );

        let installed = renderer.install_resize_handler()?;
        assert!(
            installed,
            "install_resize_handler must return Ok(true) when SIGWINCH is unclaimed"
        );
        assert!(renderer.resize_handler_installed());
        assert!(
            !renderer.take_resize_pending(),
            "flag must stay false before SIGWINCH arrives"
        );

        let installed_action = current_sigwinch_action();
        assert_ne!(
            installed_action.sa_sigaction,
            libc::SIG_DFL,
            "install_resize_handler must install a real SIGWINCH handler"
        );
        assert_ne!(
            installed_action.sa_flags & libc::SA_RESTART,
            0,
            "SIGWINCH handler must be installed with SA_RESTART"
        );

        // SAFETY: `SIGWINCH` is handled by our async-signal-safe atomic flag setter.
        let raise_rc = unsafe { libc::raise(libc::SIGWINCH) };
        assert_eq!(raise_rc, 0, "raising SIGWINCH must succeed");
        assert!(
            renderer.take_resize_pending(),
            "raising SIGWINCH must set take_resize_pending to true"
        );
        assert!(
            !renderer.take_resize_pending(),
            "take_resize_pending must clear the flag on first read"
        );

        // Reference-counted second install keeps the saved disposition intact.
        let installed_again = renderer.install_resize_handler()?;
        assert!(
            installed_again,
            "second install_resize_handler must return Ok(true)"
        );
        assert!(renderer.resize_handler_installed());

        // First remove drops the reference count from 2 to 1; handler stays active.
        renderer.remove_resize_handler()?;
        assert!(
            renderer.resize_handler_installed(),
            "handler must remain active while reference count is still positive"
        );
        // SAFETY: handler is still installed and sets only an atomic flag.
        let raise_again_rc = unsafe { libc::raise(libc::SIGWINCH) };
        assert_eq!(raise_again_rc, 0, "second SIGWINCH raise must succeed");
        assert!(
            renderer.take_resize_pending(),
            "handler must continue recording SIGWINCH until final remove"
        );

        // Final remove restores the original SIG_DFL disposition cleanly.
        renderer.remove_resize_handler()?;
        assert!(!renderer.resize_handler_installed());
        assert!(!renderer.take_resize_pending());
        assert_eq!(
            current_sigwinch_action().sa_sigaction,
            libc::SIG_DFL,
            "final remove_resize_handler must restore SIG_DFL"
        );

        // Extra remove when already uninstalled stays a clean no-op.
        renderer.remove_resize_handler()?;
        assert!(!renderer.resize_handler_installed());
        Ok(())
    }

    #[test]
    fn polite_claim_preserves_existing_custom_sigwinch_handler() -> io::Result<()> {
        let _lock = lock_resize_signal_tests();
        let _restore_guard = SigwinchRestoreGuard::capture();

        let custom_addr = handler_address(custom_sigwinch_handler);
        CUSTOM_SIGWINCH_HITS.store(0, Ordering::Release);
        set_sigwinch_disposition(custom_addr);

        let mut renderer = Renderer::new_unmanaged_with_writer(40, 10, Box::new(SinkWriter))?;
        let installed = renderer.install_resize_handler()?;
        assert!(
            !installed,
            "polite claim must return Ok(false) when a custom SIGWINCH handler is already installed"
        );
        assert!(
            !renderer.resize_handler_installed(),
            "refused polite claim must not mark resize handler as installed"
        );
        assert_eq!(
            current_sigwinch_action().sa_sigaction,
            custom_addr,
            "polite claim must leave the existing custom SIGWINCH handler untouched"
        );

        // SAFETY: `custom_sigwinch_handler` uses only a lock-free atomic increment.
        let raise_rc = unsafe { libc::raise(libc::SIGWINCH) };
        assert_eq!(
            raise_rc, 0,
            "raising SIGWINCH for custom handler must succeed"
        );
        assert_eq!(
            CUSTOM_SIGWINCH_HITS.load(Ordering::Acquire),
            1,
            "existing custom SIGWINCH handler must still receive SIGWINCH"
        );
        assert!(
            !renderer.take_resize_pending(),
            "refused handler must not report a pending resize"
        );
        assert!(
            !take_resize_pending(),
            "module-level pending flag must remain false after polite refusal"
        );

        // Verify SIG_IGN is politely claimable and restored cleanly on removal.
        set_sigwinch_disposition(libc::SIG_IGN);
        let claimed_ign = renderer.install_resize_handler()?;
        assert!(
            claimed_ign,
            "install_resize_handler must claim SIG_IGN politely"
        );
        assert!(renderer.resize_handler_installed());
        renderer.remove_resize_handler()?;
        assert!(!renderer.resize_handler_installed());
        assert_eq!(
            current_sigwinch_action().sa_sigaction,
            libc::SIG_IGN,
            "remove_resize_handler must restore the prior SIG_IGN disposition"
        );
        Ok(())
    }
}
