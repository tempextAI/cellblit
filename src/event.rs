//! Event and log callback system.

use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Log level for debug callbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    /// Diagnostic detail for debugging.
    Debug,
    /// A routine message about normal operation.
    Info,
    /// A problem that did not stop the operation.
    Warn,
    /// A failure of an operation.
    Error,
}

// `Arc` rather than `Box` so a caller can take a handle to the registered
// callback out of the mutex and run it after the guard is dropped. See
// `emit_event`.
type EventCallback = Arc<dyn Fn(&str, &str) + Send + Sync + 'static>;
type LogCallback = Arc<dyn Fn(LogLevel, &str) + Send + Sync + 'static>;

fn event_callback() -> &'static Mutex<Option<EventCallback>> {
    static CALLBACK: OnceLock<Mutex<Option<EventCallback>>> = OnceLock::new();
    CALLBACK.get_or_init(|| Mutex::new(None))
}

fn log_callback() -> &'static Mutex<Option<LogCallback>> {
    static CALLBACK: OnceLock<Mutex<Option<LogCallback>>> = OnceLock::new();
    CALLBACK.get_or_init(|| Mutex::new(None))
}

/// Lock a callback slot, ignoring poisoning.
///
/// Do not turn this back into `expect`. These are process-global slots holding
/// one `Option<Arc<..>>` each. A panic inside a user callback poisons the slot
/// even though the slot itself was fully written before the callback ran, and
/// with `expect` every later `emit_log` would panic — turning one bad callback
/// into a dead process. Recovering the guard costs nothing: the only state
/// behind the lock is the handle, which is either present and valid or absent.
fn lock_callback<T>(slot: &'static Mutex<Option<T>>) -> MutexGuard<'static, Option<T>> {
    slot.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Set the global event callback.
pub fn set_event_callback<F>(callback: F)
where
    F: Fn(&str, &str) + Send + Sync + 'static,
{
    *lock_callback(event_callback()) = Some(Arc::new(callback));
}

/// Emit an event to the registered callback.
///
/// The callback runs after the guard is dropped, so a callback that emits
/// another event or re-registers itself does not deadlock on this
/// non-reentrant mutex. If another thread replaces the callback in that
/// window, this call still runs the one that was registered when it started;
/// the `Arc` keeps it alive until it returns.
pub fn emit_event(name: &str, data: &str) {
    let callback = lock_callback(event_callback()).clone();
    if let Some(callback) = callback {
        callback(name, data);
    }
}

/// Set the global log callback.
pub fn set_log_callback<F>(callback: F)
where
    F: Fn(LogLevel, &str) + Send + Sync + 'static,
{
    *lock_callback(log_callback()) = Some(Arc::new(callback));
}

/// Emit a log event.
///
/// As with [`emit_event`], the callback runs outside the guard. A logging
/// callback that logs is a realistic mistake, and it must not wedge the
/// process.
pub fn emit_log(level: LogLevel, message: &str) {
    let callback = lock_callback(log_callback()).clone();
    if let Some(callback) = callback {
        callback(level, message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// The log callback is one process-global slot, so tests that install their
    /// own must not overlap.
    static LOG_TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn test_event_callback() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};

        let called = Arc::new(AtomicBool::new(false));
        let called_clone = Arc::clone(&called);
        set_event_callback(move |name, _data| {
            assert_eq!(name, "test");
            called_clone.store(true, Ordering::SeqCst);
        });
        emit_event("test", "{}");
        assert!(called.load(Ordering::SeqCst));
    }

    #[test]
    fn test_log_callback() {
        let _serialize = LOG_TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        set_log_callback(|level, msg| {
            assert_eq!(level, LogLevel::Info);
            assert_eq!(msg, "hello");
        });
        emit_log(LogLevel::Info, "hello");
    }

    /// A logging callback that logs — or that swaps itself out — is a mistake
    /// callers make. It must not wedge the process, which it would if the
    /// callback ran while `emit_log` still held the non-reentrant mutex.
    ///
    /// The work runs on a second thread so a regression reports a failure
    /// instead of hanging the whole test run.
    #[test]
    fn log_callback_may_re_enter_the_log_path() {
        let _serialize = LOG_TEST_LOCK.lock().unwrap_or_else(PoisonError::into_inner);

        static DEPTH: AtomicUsize = AtomicUsize::new(0);
        static NESTED_CALLS: AtomicUsize = AtomicUsize::new(0);
        DEPTH.store(0, Ordering::SeqCst);
        NESTED_CALLS.store(0, Ordering::SeqCst);

        set_log_callback(|level, message| {
            if DEPTH.fetch_add(1, Ordering::SeqCst) == 0 {
                // Both re-entrant paths: emit again, and replace the callback
                // from inside the callback.
                emit_log(level, message);
                set_log_callback(|_, _| {});
            } else {
                NESTED_CALLS.fetch_add(1, Ordering::SeqCst);
            }
            DEPTH.fetch_sub(1, Ordering::SeqCst);
        });

        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            emit_log(LogLevel::Warn, "re-entrant");
            let _ = done_tx.send(());
        });

        assert!(
            done_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "emit_log deadlocked on a re-entrant callback"
        );
        worker.join().expect("log worker thread panicked");
        assert_eq!(
            NESTED_CALLS.load(Ordering::SeqCst),
            1,
            "the nested emit should have reached the callback"
        );

        set_log_callback(|_, _| {});
    }
}
