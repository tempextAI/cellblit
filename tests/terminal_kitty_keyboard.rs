//! Kitty keyboard protocol push and pop on a `Terminal`.
//!
//! Approved test K1. Upstream
//! `enableKittyKeyboard` and `disableKittyKeyboard`
//! (`packages/core/src/renderer.ts:3186-3204` at `891bb88`).

use cellblit::terminal::Terminal;
use std::cell::RefCell;
use std::io::{self, Write};
use std::rc::Rc;

/// A writer whose bytes stay readable while the terminal still holds it.
#[derive(Clone, Default)]
struct SharedWriter(Rc<RefCell<Vec<u8>>>);

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|index| index + from)
}

/// K1: enable pushes `CSI > 5 u`, and cleanup pops it with `CSI < u`.
#[test]
fn terminal_pushes_and_pops_kitty_keyboard() {
    let output = SharedWriter::default();
    let mut terminal = Terminal::new(output.clone());

    terminal
        .enable_kitty_keyboard(5)
        .expect("enable_kitty_keyboard failed");
    assert_eq!(terminal.kitty_keyboard_flags(), 5);

    terminal.cleanup().expect("cleanup failed");
    assert_eq!(terminal.kitty_keyboard_flags(), 0);

    let bytes = output.0.borrow().clone();
    let push = find(&bytes, b"\x1b[>5u", 0).unwrap_or_else(|| {
        panic!(
            "enable must write ESC[>5u; got {:?}",
            String::from_utf8_lossy(&bytes)
        )
    });
    assert!(
        find(&bytes, b"\x1b[<u", push).is_some(),
        "cleanup must write ESC[<u after the push; got {:?}",
        String::from_utf8_lossy(&bytes)
    );
}
