//! Out-of-band terminal restore: suspend and resume (`SIGTSTP` / `SIGCONT`)
//! and termination (`SIGINT` / `SIGTERM`).
//!
//! Upstream evidence: anomalyco/opentui #906 and PR #907. A `Ctrl+Z` from the
//! shell, or `kill -TSTP`, stops the process in the kernel with no chance for
//! ordinary cleanup to run. Mouse tracking, the alternate screen, and raw mode
//! all stay on, so the shell that regains the terminal receives mouse reports
//! as text: `35;89;19M35;84;20M...`.
//!
//! The handler installed here restores the terminal *before* the process
//! stops, then re-raises `SIGTSTP` with the default disposition so the stop
//! still happens. The matching `SIGCONT` handler puts raw mode, the alternate
//! screen, and mouse tracking back.
//!
//! `SIGINT` and `SIGTERM` get the same treatment for the same reason. Raw mode
//! clears `ISIG`, so a `Ctrl+C` typed at a running TUI arrives as byte `0x03`
//! and the application's own quit path restores the terminal. An external
//! `kill -INT` or `kill -TERM`, or a `Ctrl+C` that lands before raw mode is
//! entered, does not go through that path: the default disposition kills the
//! process with mouse tracking and the alternate screen still on. The panic
//! hook does not cover it either, because nothing panics.
//!
//! # Relationship to the renderer's resume handler
//!
//! `crate::renderer::register_resume_handler` installs its own `SIGCONT`
//! handler that sets `RESUME_PENDING` so the next frame is a full repaint.
//! Only one handler can be installed per signal, so the one here sets the same
//! flag; arming it is a superset of the renderer's behavior, never a
//! replacement for it. Arming after the renderer has registered is therefore
//! safe; the reverse order would lose the terminal re-arm.
//!
//! That ordering rule used to be carried by a `debug_assert!` in the renderer,
//! which is compiled out of release builds — so in a release build a late first
//! call to the public `register_resume_handler` silently replaced the handler
//! that re-enters raw mode with the bare flag store, and `Ctrl+Z` followed by
//! `fg` came back to a cooked terminal. [`SIGCONT_OWNED_BY_SUSPEND`] replaces
//! the rule with a check that cannot be compiled out: both installers take that
//! lock, and [`install_sigcont_unless_owned`] refuses to overwrite the handler
//! here. Install order no longer matters.
//!
//! # Safety
//!
//! This module installs signal handlers and writes to the terminal from
//! inside them. A handler makes only async-signal-safe calls — `write`,
//! `tcsetattr`, `signal`, `raise` — plus atomic loads and stores, and it
//! allocates nothing.
//!
//! Allocating is the trap worth naming. `malloc` is not async-signal-safe:
//! its arena lock is not reentrant on either glibc or macOS, and a rendering
//! TUI is inside the allocator constantly (frame buffers, strings, grapheme
//! interning). A signal can arrive on that thread mid-`malloc`, so a handler
//! that allocated would take the lock the interrupted thread already holds and
//! deadlock the process — wedged with raw mode, the alternate screen, and
//! mouse tracking still on, and immune to `Ctrl+C` because the `SIGINT`
//! handler would deadlock the same way. The restore sequences are therefore
//! assembled in a fixed-size stack buffer ([`SequenceBuf`]) from `&'static
//! str` constants. [`suspend_sequence`] and [`resume_sequence`] still return
//! `Vec<u8>`, but only ordinary code calls them.

#![allow(unsafe_code)]

use super::program_status::{StatusExit, StatusExitReport};
use super::raw::raw_termios;
use super::{
    KITTY_KEYBOARD_POP, MODIFY_OTHER_KEYS_OFF, MODIFY_OTHER_KEYS_ON, MouseTrackingLevel,
    SuspendState,
};
use crate::ansi::sequences;
use std::os::unix::io::RawFd;
use std::sync::Mutex;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicPtr, AtomicU8, AtomicU32, AtomicUsize, Ordering,
};

static ARMED: AtomicBool = AtomicBool::new(false);
static TERMINATE_ARMED: AtomicBool = AtomicBool::new(false);
static MOUSE: AtomicBool = AtomicBool::new(false);
static MOUSE_TRACKING: AtomicU8 = AtomicU8::new(0);
static UNARMED_MOUSE_TRACKING: AtomicU8 = AtomicU8::new(0);
static FOCUS: AtomicBool = AtomicBool::new(false);
static ALT_SCREEN: AtomicBool = AtomicBool::new(false);
static MODIFY_OTHER_KEYS: AtomicBool = AtomicBool::new(false);
static KITTY_KEYBOARD: AtomicU32 = AtomicU32::new(0);
static CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
static COLOR_SCHEME_UPDATES: AtomicBool = AtomicBool::new(false);
static UNICODE_GRAPHEME_MODE: AtomicBool = AtomicBool::new(false);
static SCROLL_REGION: AtomicBool = AtomicBool::new(false);
/// What a termination or panic exit writes for program status: bit 0 is the
/// OSC 9;4 mark, bits 1 and 2 the OSC 7501 report (see [`publish_status_exit`]).
static STATUS_EXIT: AtomicU8 = AtomicU8::new(0);
static TTY_FD: AtomicI32 = AtomicI32::new(-1);

/// Cooked-mode settings captured when the handler was armed.
///
/// Published once, from ordinary code, before the handler can observe it; the
/// handlers only read through the pointer. Every allocation stored here is
/// leaked on purpose, so it stays valid for the life of the process — which is
/// what a signal handler reading it requires.
static COOKED_TERMIOS: AtomicPtr<libc::termios> = AtomicPtr::new(std::ptr::null_mut());

/// Whether the `SIGCONT` handler in this module is the one installed.
///
/// A `Mutex` rather than an atomic because it does two jobs: it records the
/// answer and it serializes the two places that install a `SIGCONT` handler, so
/// "is the stronger handler already in place?" and "install mine" are one step.
/// See the module header.
static SIGCONT_OWNED_BY_SUSPEND: Mutex<bool> = Mutex::new(false);

/// The `SIGCONT` handler this crate installed, or `SIG_DFL` if it installed
/// none.
///
/// [`Claim::IfUnclaimed`] has to tell a handler belonging to the program from
/// one this crate installed earlier — the renderer's repaint flag setter is not
/// the program staking a claim on `SIGCONT`.
static OUR_SIGCONT: AtomicUsize = AtomicUsize::new(libc::SIG_DFL);

/// How hard to compete for a signal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Claim {
    /// Install regardless of what is installed now. Used when the program
    /// asked for the handler by name, through one of `Terminal`'s `install_*`
    /// methods.
    Always,
    /// Install only if the signal still has its default disposition, or already
    /// carries a handler this crate installed. Used by the arming that
    /// [`Terminal::enter_raw_mode`](super::Terminal::enter_raw_mode) does on
    /// its own: a program that installed its own `SIGTERM` handler before
    /// entering raw mode meant to own `SIGTERM`, and silently taking it away is
    /// the rudeness that keeps libraries out of signal handling. Claiming only
    /// what nobody else wanted is what makes arming by default defensible.
    IfUnclaimed,
}

/// The disposition currently installed for `signum`.
///
/// Queried with a null `act`, so nothing is installed and nothing races: the
/// alternative — install, look at what came back, put it back if it was
/// somebody else's — leaves a window in which a signal is handled by the wrong
/// handler.
fn current_disposition(signum: libc::c_int) -> libc::sighandler_t {
    // SAFETY: `libc::sigaction` is a plain C struct of integers, a signal
    // mask and function addresses, for which all-zero bytes are a valid value.
    let mut current: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null `act` makes the call read only, so nothing is installed;
    // `current` is a valid, writable `sigaction` that the call fills in.
    unsafe {
        libc::sigaction(signum, std::ptr::null(), &raw mut current);
    }
    current.sa_sigaction
}

/// Whether this crate may install a handler for `signum`.
///
/// `ours` is a handler this crate may already have installed for that signal;
/// finding it in place is not the program staking a claim.
fn may_install(signum: libc::c_int, claim: Claim, ours: libc::sighandler_t) -> bool {
    if claim == Claim::Always {
        return true;
    }
    let current = current_disposition(signum);
    current == libc::SIG_DFL || current == ours
}

/// The integer address `signal` and `sigaction` take for `handler`.
///
/// The parameter type is the signature the kernel calls, so the compiler
/// rejects a handler with the wrong ABI or arguments; a cast through
/// `*const ()` accepts any function. It is one integer conversion with no
/// allocation or lock, so a signal handler may call it.
pub fn handler_address(handler: extern "C" fn(libc::c_int)) -> libc::sighandler_t {
    handler as libc::sighandler_t
}

/// Install `handler` for `SIGCONT` unless the handler in this module already
/// owns the signal, and report whether it was installed.
///
/// The renderer's handler only sets the repaint flag; the one here sets the
/// same flag *and* puts raw mode back. Replacing the second with the first
/// loses the terminal re-arm with no diagnostic at all, so it is refused.
pub fn install_sigcont_unless_owned(handler: libc::sighandler_t) -> bool {
    let owned = lock_sigcont();
    if *owned {
        return false;
    }
    // SAFETY: the caller passes a plain C function restricted to
    // async-signal-safe calls; SIGCONT is not fatal.
    unsafe {
        libc::signal(libc::SIGCONT, handler);
    }
    OUR_SIGCONT.store(handler, Ordering::Release);
    drop(owned);
    true
}

fn lock_sigcont() -> std::sync::MutexGuard<'static, bool> {
    SIGCONT_OWNED_BY_SUSPEND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Install the suspend and resume handlers.
///
/// `fd` is the terminal input descriptor and `cooked` the settings in force
/// before raw mode was entered. Calling this again updates the stored state.
///
/// The saved state is published even when `claim` leaves the signals alone, so
/// the panic hook and [`restore_now`] still have something to restore from.
pub(super) fn arm(fd: RawFd, cooked: libc::termios, state: SuspendState, claim: Claim) {
    // Re-arming leaks the settings it replaces, and must. A signal delivered
    // to another thread can have `restore_termios` load the old pointer just
    // before this store and dereference it in `tcsetattr` just after, so
    // freeing here would be a use-after-free on the terminal settings. Nothing
    // in this module can establish that no handler is running. The leak is one
    // `termios` — about a hundred bytes — per re-arm, and re-arming happens a
    // handful of times in the life of a process.
    COOKED_TERMIOS.store(Box::into_raw(Box::new(cooked)), Ordering::Release);

    TTY_FD.store(fd, Ordering::Release);
    let unarmed_mouse = MouseTrackingLevel::from_u8(
        UNARMED_MOUSE_TRACKING.swap(MouseTrackingLevel::Off.to_u8(), Ordering::AcqRel),
    );
    if state.mouse {
        if unarmed_mouse.is_enabled() {
            MOUSE_TRACKING.store(unarmed_mouse.to_u8(), Ordering::Release);
        } else if MOUSE_TRACKING.load(Ordering::Acquire) == MouseTrackingLevel::Off.to_u8() {
            MOUSE_TRACKING.store(MouseTrackingLevel::AllEvents.to_u8(), Ordering::Release);
        }
    } else {
        MOUSE_TRACKING.store(MouseTrackingLevel::Off.to_u8(), Ordering::Release);
    }
    publish(state);
    ARMED.store(true, Ordering::Release);

    let mut owned = lock_sigcont();
    // Both signals or neither. Stopping without restoring, then resuming into
    // a re-entered raw mode, would leave the terminal in a state neither the
    // program nor the shell expects.
    if may_install(libc::SIGTSTP, claim, handler_address(suspend_handler))
        && may_install(libc::SIGCONT, claim, OUR_SIGCONT.load(Ordering::Acquire))
    {
        // SAFETY: `suspend_handler` is a plain C function restricted to
        // async-signal-safe calls (write, tcsetattr, signal, raise, atomics).
        unsafe {
            libc::signal(libc::SIGTSTP, handler_address(suspend_handler));
        }
        // SAFETY: `resume_handler` is a plain C function restricted to
        // async-signal-safe calls (write, tcsetattr, signal, atomics).
        unsafe {
            libc::signal(libc::SIGCONT, handler_address(resume_handler));
        }
        OUR_SIGCONT.store(handler_address(resume_handler), Ordering::Release);
        *owned = true;
    }
    drop(owned);
}

/// Stop restoring the terminal on suspend.
///
/// Called during teardown, once ordinary cleanup owns the restore again.
pub fn disarm() {
    ARMED.store(false, Ordering::Release);
}

/// Arm the handlers again after an explicit suspend stood them down with
/// [`disarm`].
///
/// A `SIGTSTP` taken while the terminal was handed back ran
/// [`suspend_handler`] with nothing armed, and that handler leaves the default
/// disposition in place. The stop handler is therefore installed again here
/// when this module owns the job-control signals.
pub(super) fn rearm() {
    ARMED.store(true, Ordering::Release);
    let owned = lock_sigcont();
    if *owned {
        // SAFETY: `suspend_handler` is a plain C function restricted to
        // async-signal-safe calls (write, tcsetattr, signal, raise, atomics).
        unsafe {
            libc::signal(libc::SIGTSTP, handler_address(suspend_handler));
        }
    }
    drop(owned);
}

/// Whether the handlers are currently armed.
pub fn is_armed() -> bool {
    ARMED.load(Ordering::Acquire)
}

/// Install the `SIGINT` and `SIGTERM` handlers.
///
/// Requires [`arm`] to have published the terminal settings first; the
/// handler restores from the same saved state the suspend handler uses, and
/// restores nothing while [`disarm`] is in force, because at that point
/// ordinary cleanup owns the restore.
///
/// Under [`Claim::IfUnclaimed`] both signals must be free, and nothing is
/// installed otherwise: taking `SIGINT` and leaving the program's `SIGTERM`
/// handler alone would restore the terminal on one route out and not the
/// other, which is harder to reason about than doing neither.
pub(super) fn arm_terminate(claim: Claim) {
    let handler = handler_address(terminate_handler);
    if !may_install(libc::SIGINT, claim, handler) || !may_install(libc::SIGTERM, claim, handler) {
        return;
    }

    TERMINATE_ARMED.store(true, Ordering::Release);

    // SAFETY: `handler` is `terminate_handler`, a plain C function restricted
    // to async-signal-safe calls (write, tcsetattr, signal, raise, atomics).
    unsafe {
        libc::signal(libc::SIGINT, handler);
    }
    // SAFETY: `handler` is `terminate_handler`, a plain C function restricted
    // to async-signal-safe calls (write, tcsetattr, signal, raise, atomics).
    unsafe {
        libc::signal(libc::SIGTERM, handler);
    }
}

/// Return `SIGINT` and `SIGTERM` to the default disposition.
pub fn disarm_terminate() {
    if !TERMINATE_ARMED.swap(false, Ordering::AcqRel) {
        return;
    }
    // SAFETY: `SIG_DFL` is the `SIGINT` disposition the process started with;
    // installing it runs none of this crate's code on a later signal.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_DFL);
    }
    // SAFETY: `SIG_DFL` is the `SIGTERM` disposition the process started with;
    // installing it runs none of this crate's code on a later signal.
    unsafe {
        libc::signal(libc::SIGTERM, libc::SIG_DFL);
    }
}

/// Whether the termination handlers are currently installed.
pub fn terminate_armed() -> bool {
    TERMINATE_ARMED.load(Ordering::Acquire)
}

/// Record the terminal features currently switched on.
pub fn publish(state: SuspendState) {
    if !state.mouse {
        MOUSE_TRACKING.store(MouseTrackingLevel::Off.to_u8(), Ordering::Release);
    } else if MOUSE_TRACKING.load(Ordering::Acquire) == MouseTrackingLevel::Off.to_u8() {
        MOUSE_TRACKING.store(MouseTrackingLevel::AllEvents.to_u8(), Ordering::Release);
    }
    MOUSE.store(state.mouse, Ordering::Release);
    FOCUS.store(state.focus, Ordering::Release);
    ALT_SCREEN.store(state.alt_screen, Ordering::Release);
    MODIFY_OTHER_KEYS.store(state.modify_other_keys, Ordering::Release);
    KITTY_KEYBOARD.store(state.kitty_keyboard, Ordering::Release);
    CURSOR_HIDDEN.store(state.cursor_hidden, Ordering::Release);
    COLOR_SCHEME_UPDATES.store(state.color_scheme_updates, Ordering::Release);
    UNICODE_GRAPHEME_MODE.store(state.unicode_grapheme_mode, Ordering::Release);
    SCROLL_REGION.store(state.scroll_region, Ordering::Release);
}

/// Record the active mouse tracking level for out-of-band restore handlers.
pub(super) fn publish_mouse_tracking(level: MouseTrackingLevel) {
    MOUSE_TRACKING.store(level.to_u8(), Ordering::Release);
    MOUSE.store(level.is_enabled(), Ordering::Release);
}

/// Record the mouse tracking level chosen before restore handlers are armed.
pub(super) fn record_unarmed_mouse_tracking(level: MouseTrackingLevel) {
    UNARMED_MOUSE_TRACKING.store(level.to_u8(), Ordering::Release);
}

/// Read back the recorded mouse tracking level.
#[must_use]
pub(super) fn current_mouse_tracking() -> MouseTrackingLevel {
    if !MOUSE.load(Ordering::Acquire) {
        return MouseTrackingLevel::Off;
    }
    match MouseTrackingLevel::from_u8(MOUSE_TRACKING.load(Ordering::Acquire)) {
        MouseTrackingLevel::Off => MouseTrackingLevel::AllEvents,
        level => level,
    }
}

/// Record what a termination or panic exit writes for program status.
pub(super) fn publish_status_exit(exit: StatusExit) {
    let report = match exit.report {
        StatusExitReport::None => 0,
        StatusExitReport::ClearAll => 1,
        StatusExitReport::RootIdle => 2,
    };
    STATUS_EXIT.store(u8::from(exit.osc94_mark) | (report << 1), Ordering::Release);
}

/// Read back the recorded terminal features.
pub fn current() -> SuspendState {
    SuspendState {
        mouse: MOUSE.load(Ordering::Acquire),
        focus: FOCUS.load(Ordering::Acquire),
        alt_screen: ALT_SCREEN.load(Ordering::Acquire),
        modify_other_keys: MODIFY_OTHER_KEYS.load(Ordering::Acquire),
        kitty_keyboard: KITTY_KEYBOARD.load(Ordering::Acquire),
        cursor_hidden: CURSOR_HIDDEN.load(Ordering::Acquire),
        color_scheme_updates: COLOR_SCHEME_UPDATES.load(Ordering::Acquire),
        unicode_grapheme_mode: UNICODE_GRAPHEME_MODE.load(Ordering::Acquire),
        scroll_region: SCROLL_REGION.load(Ordering::Acquire),
    }
}

/// Restore the terminal from ordinary code (the panic hook).
///
/// Uses the same published state and the same unbuffered write path as the
/// signal handler, because a panic can strike with frame output still sitting
/// in a buffered writer that will never be flushed.
pub fn restore_now() {
    if !is_armed() {
        return;
    }
    write_all_raw(exit_bytes().as_slice());
    restore_termios();
}

/// `DECSTBM` with no parameters: the whole screen scrolls again.
///
/// It also moves the cursor to the top-left corner, so the restore saves the
/// cursor before it and puts the cursor back after it.
const SCROLL_REGION_RESET: &str = "\x1b[r";

/// OSC 9;4 with state 0: the progress mark goes away. The bytes
/// `ansi::status::progress_osc94(ProgressOsc94::Remove)` builds.
const STATUS_OSC94_REMOVE: &str = "\x1b]9;4;0;0\x1b\\";
/// OSC 7501 `clear` with no id: every record goes away. The bytes
/// `ansi::status::program_status_clear(None)` builds.
const STATUS_CLEAR_ALL: &str = "\x1b]7501;state=clear\x1b\\";
/// OSC 7501 `idle` for the root record, which a terminal may drop at exit
/// while `done` and `error` records stay.
const STATUS_ROOT_IDLE: &str = "\x1b]7501;state=idle\x1b\\";

/// The start of a Kitty keyboard push; the flags and `u` follow.
const KITTY_KEYBOARD_PUSH_PREFIX: &str = "\x1b[>";

/// The longest Kitty keyboard push plus its confirmation query (`CSI ? u`):
/// the prefix, the ten digits of `u32::MAX`, `u`, and `CSI ? u`.
const KITTY_KEYBOARD_PUSH_MAX: usize =
    KITTY_KEYBOARD_PUSH_PREFIX.len() + 10 + 1 + sequences::query::KITTY_KEYBOARD.len();

/// Room for the longest sequence either direction can produce.
///
/// Derived from the constants themselves, so adding a mode cannot leave the
/// buffer too small and silently drop the bytes that turn that mode off.
const SEQUENCE_CAPACITY: usize = {
    let mouse_off_len = if sequences::MOUSE_OFF.len() > sequences::MOUSE_CLICKS_OFF.len() {
        sequences::MOUSE_OFF.len()
    } else {
        sequences::MOUSE_CLICKS_OFF.len()
    };
    let mouse_on_len = if sequences::MOUSE_ON.len() > sequences::MOUSE_CLICKS_ON.len() {
        sequences::MOUSE_ON.len()
    } else {
        sequences::MOUSE_CLICKS_ON.len()
    };
    let off = mouse_off_len
        + sequences::FOCUS_OFF.len()
        + sequences::COLOR_SCHEME_UPDATES_OFF.len()
        + sequences::UNICODE_GRAPHEME_OFF.len()
        + MODIFY_OTHER_KEYS_OFF.len()
        + KITTY_KEYBOARD_POP.len()
        + sequences::CURSOR_SHOW.len()
        + sequences::ALT_SCREEN_OFF.len()
        + sequences::CURSOR_SAVE.len()
        + SCROLL_REGION_RESET.len()
        + sequences::CURSOR_RESTORE.len()
        + STATUS_OSC94_REMOVE.len()
        + if STATUS_CLEAR_ALL.len() > STATUS_ROOT_IDLE.len() {
            STATUS_CLEAR_ALL.len()
        } else {
            STATUS_ROOT_IDLE.len()
        };
    let on = sequences::ALT_SCREEN_ON.len()
        + sequences::CURSOR_HIDE.len()
        + MODIFY_OTHER_KEYS_ON.len()
        + KITTY_KEYBOARD_PUSH_MAX
        + sequences::UNICODE_GRAPHEME_ON.len()
        + sequences::COLOR_SCHEME_UPDATES_ON.len()
        + sequences::FOCUS_ON.len()
        + mouse_on_len;
    if off > on { off } else { on }
};

/// A restore sequence assembled on the stack.
///
/// The signal handlers build their output here rather than in a `Vec`, because
/// a handler must not call `malloc`; see the module-level safety notes.
struct SequenceBuf {
    bytes: [u8; SEQUENCE_CAPACITY],
    len: usize,
}

impl SequenceBuf {
    const fn new() -> Self {
        Self {
            bytes: [0; SEQUENCE_CAPACITY],
            len: 0,
        }
    }

    /// Append one mode sequence.
    ///
    /// The bounds check can never fail — `SEQUENCE_CAPACITY` is the largest
    /// total either direction can produce — but it is written out rather than
    /// left to indexing, because a panic inside a signal handler would be far
    /// worse than a dropped byte.
    fn push(&mut self, sequence: &str) {
        self.push_bytes(sequence.as_bytes());
    }

    /// Append raw bytes, under the same bound as [`push`](Self::push).
    fn push_bytes(&mut self, source: &[u8]) {
        let end = self.len + source.len();
        if end <= SEQUENCE_CAPACITY {
            self.bytes[self.len..end].copy_from_slice(source);
            self.len = end;
        }
    }

    /// Append `value` in decimal, without allocating.
    fn push_decimal(&mut self, value: u32) {
        let mut digits = [0u8; 10];
        let mut start = digits.len();
        let mut rest = value;
        loop {
            start -= 1;
            // `rest % 10` is below 10, so the cast cannot truncate.
            #[allow(clippy::cast_possible_truncation)]
            let digit = (rest % 10) as u8;
            digits[start] = b'0' + digit;
            rest /= 10;
            if rest == 0 || start == 0 {
                break;
            }
        }
        self.push_bytes(&digits[start..]);
    }

    fn as_slice(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

/// Bytes that return the terminal to the state the shell expects.
///
/// Every mode that makes the terminal *send* something goes off first and the
/// alternate screen last, so no mouse report, focus report, or color-scheme
/// notice can be emitted after the screen has been handed back.
///
/// A split-footer frame sets a scroll region around the rows it appends and
/// resets it in the same write; a signal that lands while only part of that
/// write has reached the terminal would leave the shell confined to the
/// region. The reset comes after the alternate-screen exit, on the screen the
/// shell gets back, inside a cursor save and restore because `DECSTBM` moves
/// the cursor to the top-left corner. Only split-footer mode publishes the
/// flag, so in the other screen modes a region the user set before starting
/// the application is left alone, as every other mode is.
fn suspend_bytes(state: SuspendState) -> SequenceBuf {
    let mouse = if state.mouse {
        MouseTrackingLevel::AllEvents
    } else {
        MouseTrackingLevel::Off
    };
    suspend_bytes_with_mouse(state, mouse)
}

fn suspend_bytes_with_mouse(state: SuspendState, mouse: MouseTrackingLevel) -> SequenceBuf {
    let mut buf = SequenceBuf::new();
    if let Some(seq) = mouse.disable_sequence() {
        buf.push(seq);
    }
    if state.focus {
        buf.push(sequences::FOCUS_OFF);
    }
    if state.color_scheme_updates {
        buf.push(sequences::COLOR_SCHEME_UPDATES_OFF);
    }
    if state.unicode_grapheme_mode {
        buf.push(sequences::UNICODE_GRAPHEME_OFF);
    }
    if state.modify_other_keys {
        buf.push(MODIFY_OTHER_KEYS_OFF);
    }
    // Kitty keeps one stack per screen, so the pop must come before the
    // alternate-screen exit.
    if state.kitty_keyboard != 0 {
        buf.push(KITTY_KEYBOARD_POP);
    }
    if state.cursor_hidden {
        buf.push(sequences::CURSOR_SHOW);
    }
    if state.alt_screen {
        buf.push(sequences::ALT_SCREEN_OFF);
    }
    if state.scroll_region {
        buf.push(sequences::CURSOR_SAVE);
        buf.push(SCROLL_REGION_RESET);
        buf.push(sequences::CURSOR_RESTORE);
    }
    buf
}

/// Bytes that put the terminal back the way the application had it.
///
/// The exact reverse of [`suspend_bytes`]: the alternate screen is entered
/// before mouse tracking resumes, so the shell's screen never sees a report.
fn resume_bytes(state: SuspendState) -> SequenceBuf {
    let mouse = if state.mouse {
        MouseTrackingLevel::AllEvents
    } else {
        MouseTrackingLevel::Off
    };
    resume_bytes_with_mouse(state, mouse)
}

fn resume_bytes_with_mouse(state: SuspendState, mouse: MouseTrackingLevel) -> SequenceBuf {
    let mut buf = SequenceBuf::new();
    if state.alt_screen {
        buf.push(sequences::ALT_SCREEN_ON);
    }
    if state.cursor_hidden {
        buf.push(sequences::CURSOR_HIDE);
    }
    if state.kitty_keyboard != 0 {
        buf.push(KITTY_KEYBOARD_PUSH_PREFIX);
        buf.push_decimal(state.kitty_keyboard);
        buf.push("u");
        buf.push(sequences::query::KITTY_KEYBOARD);
    }
    if state.modify_other_keys {
        buf.push(MODIFY_OTHER_KEYS_ON);
    }
    if state.color_scheme_updates {
        buf.push(sequences::COLOR_SCHEME_UPDATES_ON);
    }
    if state.unicode_grapheme_mode {
        buf.push(sequences::UNICODE_GRAPHEME_ON);
    }
    if state.focus {
        buf.push(sequences::FOCUS_ON);
    }
    if let Some(seq) = mouse.enable_sequence() {
        buf.push(seq);
    }
    buf
}

/// Bytes that return the terminal to the state the shell expects.
///
/// The same bytes in the same order as the signal handlers write; only
/// ordinary code may call this, because building the `Vec` allocates.
#[must_use]
pub fn suspend_sequence(state: SuspendState) -> Vec<u8> {
    suspend_bytes(state).as_slice().to_vec()
}

/// Bytes that return the terminal to the state the shell expects for an
/// explicit [`MouseTrackingLevel`].
#[must_use]
pub fn suspend_sequence_with_mouse(state: SuspendState, mouse: MouseTrackingLevel) -> Vec<u8> {
    suspend_bytes_with_mouse(state, mouse).as_slice().to_vec()
}

/// Bytes that put the terminal back the way the application had it.
///
/// Allocates, exactly as [`suspend_sequence`] does, and is subject to the same
/// restriction: not from a signal handler.
#[must_use]
pub fn resume_sequence(state: SuspendState) -> Vec<u8> {
    resume_bytes(state).as_slice().to_vec()
}

/// Bytes that put the terminal back the way the application had it for an
/// explicit [`MouseTrackingLevel`].
#[must_use]
pub fn resume_sequence_with_mouse(state: SuspendState, mouse: MouseTrackingLevel) -> Vec<u8> {
    resume_bytes_with_mouse(state, mouse).as_slice().to_vec()
}

/// Return a pointer to the current thread's `errno` slot.
fn errno_location() -> *mut libc::c_int {
    // SAFETY: returns the thread-local errno pointer for the current thread.
    unsafe {
        #[cfg(any(
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "dragonfly"
        ))]
        {
            libc::__error()
        }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        {
            libc::__errno_location()
        }
        #[cfg(any(target_os = "netbsd", target_os = "openbsd"))]
        {
            libc::__errno()
        }
    }
}

/// Async-signal-safe RAII guard that saves `errno` on entry and restores it on exit.
struct ErrnoGuard(libc::c_int);

impl ErrnoGuard {
    fn save() -> Self {
        // SAFETY: `errno_location()` returns a valid aligned thread-local pointer.
        Self(unsafe { *errno_location() })
    }
}

impl Drop for ErrnoGuard {
    fn drop(&mut self) {
        // SAFETY: `errno_location()` returns a valid aligned thread-local pointer.
        unsafe {
            *errno_location() = self.0;
        }
    }
}

/// Write bytes straight to stdout, bypassing any buffered writer.
///
/// A buffered writer cannot be flushed from a signal handler, and unflushed
/// mouse-disable bytes are exactly the failure of upstream #904.
fn write_all_raw(bytes: &[u8]) {
    let mut offset = 0;
    while offset < bytes.len() {
        // SAFETY: writing a sub-slice of a live buffer to a descriptor.
        let written = unsafe {
            libc::write(
                libc::STDOUT_FILENO,
                bytes[offset..].as_ptr().cast::<libc::c_void>(),
                bytes.len() - offset,
            )
        };
        if written > 0 {
            offset += usize::try_from(written).unwrap_or(0);
            continue;
        }
        if written < 0 {
            // SAFETY: `errno_location()` returns a valid aligned thread-local pointer.
            let err = unsafe { *errno_location() };
            if err == libc::EINTR {
                continue;
            }
        }
        return;
    }
}

/// Restore the terminal, then let the process actually stop.
// SAFETY: The C ABI matches `signal`; this handler uses async-signal-safe operations only.
extern "C" fn suspend_handler(_: libc::c_int) {
    let _errno = ErrnoGuard::save();
    if ARMED.load(Ordering::Acquire) {
        // Stack buffer, not a Vec: this is a signal handler and must not
        // allocate.
        write_all_raw(suspend_bytes_with_mouse(current(), current_mouse_tracking()).as_slice());
        restore_termios();
    }

    // SAFETY: `signal` is async-signal-safe, and `SIG_DFL` runs no code of
    // ours, so the re-raise below gets the kernel's default stop.
    unsafe {
        libc::signal(libc::SIGTSTP, libc::SIG_DFL);
    }
    // SAFETY: `raise` is async-signal-safe; with the default disposition
    // installed above, the kernel performs the stop this handler intercepted.
    unsafe {
        libc::raise(libc::SIGTSTP);
    }
}

/// What the termination handler must write, or `None` when it must write
/// nothing.
///
/// Nothing is written unless both flags hold: the handlers were installed, and
/// no ordinary cleanup has taken the restore back. Writing after
/// [`disarm`] would emit a second set of mode-off bytes — including a second
/// alternate-screen exit — onto a terminal the shell already owns.
fn terminate_sequence() -> Option<SequenceBuf> {
    if !TERMINATE_ARMED.load(Ordering::Acquire) || !ARMED.load(Ordering::Acquire) {
        return None;
    }
    Some(exit_bytes())
}

/// Bytes for a process that is going away: the program status the terminal
/// would otherwise keep showing, then the modes [`suspend_bytes`] turns off.
///
/// [`Terminal::cleanup`](super::Terminal::cleanup) clears status on an
/// ordinary exit; a signal or a panic skips it. A suspend does not clear
/// status, because the program comes back.
fn exit_bytes() -> SequenceBuf {
    let mut buf = SequenceBuf::new();
    let status = STATUS_EXIT.load(Ordering::Acquire);
    match (status >> 1) & 0b11 {
        1 => buf.push(STATUS_CLEAR_ALL),
        2 => buf.push(STATUS_ROOT_IDLE),
        _ => {}
    }
    if status & 1 != 0 {
        buf.push(STATUS_OSC94_REMOVE);
    }
    buf.push_bytes(suspend_bytes_with_mouse(current(), current_mouse_tracking()).as_slice());
    buf
}

/// Restore the terminal, then let the signal kill the process as usual.
///
/// The same shape as [`suspend_handler`]: restore, reset the disposition to
/// the default, re-raise. Re-raising rather than calling `exit` keeps the wait
/// status the parent sees correct — a shell script testing for `130` on
/// `Ctrl+C` still gets it — and skips the `atexit` and destructor work that is
/// not safe to run from a handler.
// SAFETY: The C ABI matches `signal`; this handler uses async-signal-safe operations only.
extern "C" fn terminate_handler(signum: libc::c_int) {
    let _errno = ErrnoGuard::save();
    if let Some(bytes) = terminate_sequence() {
        write_all_raw(bytes.as_slice());
        restore_termios();
    }

    // SAFETY: `signal` is async-signal-safe, and `SIG_DFL` runs no code of
    // ours, so the re-raise below gets the kernel's default action.
    unsafe {
        libc::signal(signum, libc::SIG_DFL);
    }
    // SAFETY: `raise` is async-signal-safe; with the default disposition
    // installed above, the process dies exactly as it would have without this
    // handler.
    unsafe {
        libc::raise(signum);
    }
}

/// Put raw mode and the application's terminal state back.
// SAFETY: The C ABI matches `signal`; this handler uses async-signal-safe operations only.
extern "C" fn resume_handler(_: libc::c_int) {
    let _errno = ErrnoGuard::save();
    // The renderer diffs frames, so the first frame after a resume has to be a
    // full repaint (anomalyco/opentui #1008). Setting the same flag the
    // renderer's own handler sets keeps that behavior when this handler
    // replaces it.
    crate::renderer::RESUME_PENDING.store(true, Ordering::Release);
    crate::renderer::RESUME_COUNT.fetch_add(1, Ordering::AcqRel);

    if !ARMED.load(Ordering::Acquire) {
        return;
    }

    // SAFETY: re-arming the stop handler that suspend_handler reset to
    // SIG_DFL before re-raising.
    unsafe {
        libc::signal(libc::SIGTSTP, handler_address(suspend_handler));
    }

    enter_raw_termios();
    // Stack buffer, not a Vec: this is a signal handler and must not allocate.
    write_all_raw(resume_bytes_with_mouse(current(), current_mouse_tracking()).as_slice());
}

/// Apply the saved cooked-mode settings.
fn restore_termios() {
    let fd = TTY_FD.load(Ordering::Acquire);
    let cooked = COOKED_TERMIOS.load(Ordering::Acquire);
    if fd < 0 || cooked.is_null() {
        return;
    }
    // SAFETY: the pointer was published by `arm` and is never freed while
    // armed; tcsetattr is async-signal-safe.
    unsafe {
        libc::tcsetattr(fd, libc::TCSAFLUSH, cooked);
    }
}

/// Re-apply raw mode, derived from the saved cooked-mode settings.
fn enter_raw_termios() {
    let fd = TTY_FD.load(Ordering::Acquire);
    let cooked = COOKED_TERMIOS.load(Ordering::Acquire);
    if fd < 0 || cooked.is_null() {
        return;
    }
    // SAFETY: `cooked` is not null (checked above), was published by `arm`,
    // and is never freed, so reading the `termios` it points to is valid.
    let saved = unsafe { *cooked };
    let raw = raw_termios(saved);
    // SAFETY: `raw` is a valid `termios` that lives on this stack frame for
    // the whole call; tcsetattr is async-signal-safe.
    unsafe {
        libc::tcsetattr(fd, libc::TCSANOW, &raw const raw);
    }
}

/// Mark the handlers armed without installing them.
///
/// The `Terminal::cleanup` tests need the flags in the state a running program
/// would have them in, but installing real `SIGTSTP` and `SIGINT` handlers in
/// the test binary would change how the test runner itself reacts to a signal.
/// Take [`lock_globals`] first; these are process-wide.
#[cfg(test)]
pub(super) fn force_armed_for_test() {
    ARMED.store(true, Ordering::Release);
    TERMINATE_ARMED.store(true, Ordering::Release);
}

/// Set the `SIGCONT` ownership flag and return what it was.
///
/// Lets the ordering test drive the guard without installing a real `SIGTSTP`
/// handler in the test binary, which would change how the test runner reacts
/// to a stop. Take [`lock_globals`] first; the flag is process-wide.
#[cfg(test)]
fn set_sigcont_owner_for_test(owned: bool) -> bool {
    std::mem::replace(&mut *lock_sigcont(), owned)
}

/// Serializes the tests that write the process-wide handler state, so they
/// cannot observe each other's writes when the harness runs them in parallel.
///
/// Shared with the `Terminal` tests in the parent module: `cleanup` arms and
/// disarms the same statics, so both sets of tests must take one lock.
#[cfg(test)]
pub(super) fn lock_globals() -> std::sync::MutexGuard<'static, ()> {
    static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GLOBALS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
fn set_errno_for_test(value: libc::c_int) {
    // SAFETY: `errno_location()` returns a valid aligned thread-local pointer.
    unsafe {
        *errno_location() = value;
    }
}

#[cfg(test)]
fn get_errno_for_test() -> libc::c_int {
    // SAFETY: `errno_location()` returns a valid aligned thread-local pointer.
    unsafe { *errno_location() }
}

#[cfg(test)]
mod tests;
