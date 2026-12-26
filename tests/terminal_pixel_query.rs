//! Behaviour tests for the pixel-only query, `Terminal::query_cell_pixel_size`.
//! The real-PTY query rows live in `terminal_restore_pty.rs`.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use cellblit::terminal::Terminal;

/// A writer that keeps a copy of every byte written, so a test can read what
/// a `Terminal` sent after the writer moved into it.
#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn bytes(&self) -> io::Result<Vec<u8>> {
        let bytes = self
            .0
            .lock()
            .map_err(|_| io::Error::other("writer lock poisoned"))?;
        Ok(bytes.clone())
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("writer lock poisoned"))?
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The `CSI 14 t` request for the text area size in pixels.
const PIXEL_QUERY: &[u8] = b"\x1b[14t";

/// A terminal with a 100 x 24 grid that has sent no query.
fn grid_terminal() -> (Terminal<SharedWriter>, SharedWriter) {
    let writer = SharedWriter::default();
    let mut terminal = Terminal::new(writer.clone());
    terminal.profile_set_text_cell_geometry(100, 24);
    (terminal, writer)
}

#[test]
fn the_pixel_query_writes_only_csi_14_t() -> io::Result<()> {
    let (mut terminal, writer) = grid_terminal();
    let before = terminal.capabilities().clone();

    let sent = terminal.query_cell_pixel_size()?;

    assert!(sent, "the first pixel query must be written");
    assert_eq!(writer.bytes()?, PIXEL_QUERY, "only CSI 14 t may be written");
    assert_eq!(
        terminal.capabilities(),
        &before,
        "the pixel query must not change the capabilities"
    );
    let passthrough = terminal.feed_capability_input(b"\x1b[4;480;800tX");
    assert_eq!(passthrough, b"X");
    assert_eq!(terminal.profile().cell_pixel_size(), Some((8, 20)));
    Ok(())
}

#[test]
fn one_pixel_query_waits_at_a_time() -> io::Result<()> {
    let (mut terminal, writer) = grid_terminal();

    let first = terminal.query_cell_pixel_size()?;
    let second = terminal.query_cell_pixel_size()?;

    assert!(first, "the first pixel query must be written");
    assert!(!second, "a second query must wait for the first reply");
    assert_eq!(
        writer.bytes()?,
        PIXEL_QUERY,
        "only one CSI 14 t may be written"
    );
    terminal.feed_capability_input(b"\x1b[4;480;800t");
    assert_eq!(terminal.profile().cell_pixel_size(), Some((8, 20)));
    terminal.feed_capability_input(b"\x1b[4;480;1000t");
    assert_eq!(
        terminal.profile().cell_pixel_size(),
        None,
        "a second reply in one window clears the size"
    );
    Ok(())
}
