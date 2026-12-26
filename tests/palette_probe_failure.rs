use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard};

use cellblit::terminal::{Terminal, query_constants};

const DEFAULT_REPLY: &[u8] = b"\x1b]11;rgb:ff/ff/ff\x07";

#[derive(Default)]
struct Wire {
    bytes: Vec<u8>,
    fail_write: bool,
    fail_flush: bool,
}

#[derive(Clone, Default)]
struct Writer(Arc<Mutex<Wire>>);

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut wire = self.wire()?;
        if std::mem::take(&mut wire.fail_write) {
            return Err(io::Error::other("injected write failure"));
        }
        wire.bytes.extend_from_slice(bytes);
        drop(wire);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if std::mem::take(&mut self.wire()?.fail_flush) {
            return Err(io::Error::other("injected flush failure"));
        }
        Ok(())
    }
}

impl Writer {
    fn wire(&self) -> io::Result<MutexGuard<'_, Wire>> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("palette probe writer lock poisoned"))
    }

    fn palette_queries(&self) -> io::Result<usize> {
        Ok(String::from_utf8_lossy(&self.wire()?.bytes)
            .matches("\x1b]4;")
            .count())
    }
}

#[test]
fn failed_default_color_flush_does_not_release_palette() -> io::Result<()> {
    let sink = Writer::default();
    let mut terminal = Terminal::new(sink.clone());
    sink.wire()?.fail_flush = true;
    assert_eq!(
        terminal
            .request_palette_with_sentinel(2)
            .err()
            .map(|e| e.kind()),
        Some(io::ErrorKind::Other)
    );
    assert!(
        sink.wire()?
            .bytes
            .ends_with(query_constants::DA1.as_bytes())
    );
    let _ = terminal.scan_capability_input(DEFAULT_REPLY);
    assert!(terminal.default_colors_reported());
    assert_eq!(
        sink.palette_queries()?,
        0,
        "failed probe released palette queries"
    );
    assert!(terminal.request_palette_with_sentinel(2)?);
    assert_eq!(sink.palette_queries()?, 2);
    Ok(())
}

#[test]
fn failed_replacement_cannot_release_the_old_palette() -> io::Result<()> {
    for size in [0, 3] {
        let sink = Writer::default();
        let mut terminal = Terminal::new(sink.clone());
        terminal.request_palette(2)?;
        sink.wire()?.fail_write = true;
        assert_eq!(
            terminal.request_palette(size).err().map(|e| e.kind()),
            Some(io::ErrorKind::Other)
        );
        let _ = terminal.scan_capability_input(DEFAULT_REPLY);
        assert!(terminal.default_colors_reported());
        assert_eq!(
            sink.palette_queries()?,
            0,
            "failed replacement of size {size} released old palette queries"
        );
    }
    Ok(())
}

#[test]
fn successful_requests_still_release_the_latest_palette_once() -> io::Result<()> {
    let sink = Writer::default();
    let mut terminal = Terminal::new(sink.clone());
    assert!(terminal.request_palette_with_sentinel(2)?);
    terminal.request_palette(3)?;
    let _ = terminal.scan_capability_input(b"\x1b[?62;22c");
    assert_eq!(sink.palette_queries()?, 0);
    let _ = terminal.scan_capability_input(DEFAULT_REPLY);
    let _ = terminal.scan_capability_input(b"\x1b]10;rgb:00/00/00\x07");
    assert_eq!(sink.palette_queries()?, 3);
    Ok(())
}
