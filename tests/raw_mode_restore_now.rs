//! A caller that enters raw mode itself can learn whether the terminal was
//! put back.
//!
//! `RawModeGuard::restore_now` was crate-only, and `Drop` discards the
//! restore error, so an `enable_raw_mode()` caller could never see it.
//! Approved tests R1 and R2. Each opens its own
//! pseudo-terminal in the test process; no child process is needed.

#![cfg(unix)]
// libc::openpty, tcgetattr and dup2 build and break the test's own terminal.
#![allow(unsafe_code)]

use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};

use cellblit::terminal::RawModeGuard;

fn open_pty() -> (File, File) {
    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    // SAFETY: both out-pointers are valid; the name, settings and size
    // pointers may be null.
    let result = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    assert_eq!(result, 0, "openpty failed: {}", io::Error::last_os_error());
    // SAFETY: openpty succeeded, so both descriptors are open and owned here.
    unsafe { (File::from_raw_fd(master), File::from_raw_fd(slave)) }
}

fn local_flags(fd: RawFd) -> libc::tcflag_t {
    // SAFETY: an all-zero termios is a valid value for tcgetattr to fill.
    let mut termios: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: `fd` is open and `termios` is a valid out-pointer.
    let result = unsafe { libc::tcgetattr(fd, &raw mut termios) };
    assert_eq!(
        result,
        0,
        "tcgetattr failed: {}",
        io::Error::last_os_error()
    );
    termios.c_lflag
}

#[test]
fn restore_now_puts_back_canonical_mode_for_an_outside_caller() -> io::Result<()> {
    let (_master, slave) = open_pty();
    let fd = slave.as_raw_fd();
    let before = local_flags(fd);
    let guard = RawModeGuard::new(&slave)?;
    let during = local_flags(fd);
    assert_eq!(during & (libc::ICANON | libc::ECHO), 0);
    assert_ne!(during, before, "entering raw mode must change local flags");

    guard.restore_now()?;
    let after = local_flags(fd);
    assert_eq!(after & libc::ICANON, libc::ICANON, "ICANON is still off");
    assert_eq!(after & libc::ECHO, libc::ECHO, "ECHO is still off");
    assert_eq!(after, before, "local flags were not restored to baseline");
    Ok(())
}

#[test]
fn restore_now_reports_a_failed_restore_to_an_outside_caller() -> io::Result<()> {
    let (master, slave) = open_pty();
    let guard = RawModeGuard::new(&slave)?;
    // Put /dev/null under the slave's number, so the restore meets a
    // descriptor that is no longer a terminal. Closing it instead would free
    // the number for another test thread to reuse.
    let null = File::open("/dev/null")?;
    // SAFETY: both descriptors are open; dup2 replaces the second.
    let replaced = unsafe { libc::dup2(null.as_raw_fd(), slave.as_raw_fd()) };
    assert_eq!(replaced, slave.as_raw_fd());
    drop(master);

    let Err(error) = guard.restore_now() else {
        return Err(io::Error::other(
            "a restore over /dev/null reported success",
        ));
    };
    assert_ne!(error.raw_os_error(), None);
    assert!(
        matches!(
            error.raw_os_error(),
            Some(libc::ENOTTY | libc::ENODEV | libc::EINVAL | libc::EBADF)
        ),
        "expected a terminal ioctl OS error on /dev/null, got {error:?}"
    );
    Ok(())
}
