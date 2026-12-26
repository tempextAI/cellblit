//! Behaviour tests for the embedded terminal's full reset and its replies
//!. Expected values are from upstream
//! `embedded-terminal/tests.zig`, "drains generated PTY responses
//! incrementally": a full reset keeps the OSC 10, 11 and 12 colours, as xterm
//! does.
#![cfg(feature = "terminal-embed")]

use std::error::Error;
use std::sync::{Arc, Mutex};

use cellblit::Rgba;
use cellblit::TextAttributes;
use cellblit::buffer::OptimizedBuffer;
use cellblit::retained::{
    Renderable, TerminalDataSource, TerminalOptions, TerminalRenderable,
};

type TestResult = Result<(), Box<dyn Error>>;

/// The reply bytes the terminal has sent to the child so far.
type Replies = Arc<Mutex<Vec<u8>>>;

const SET_COLOURS: &str =
    "\x1b]10;rgb:11/22/33\x1b\\\x1b]11;rgb:44/55/66\x1b\\\x1b]12;rgb:77/88/99\x1b\\";
const ASK_COLOURS: &str = "\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b]12;?\x1b\\";

/// A 20x4 terminal and the reply bytes it has sent to the child so far.
fn new_terminal() -> Result<(TerminalRenderable, Replies), Box<dyn Error>> {
    let replies = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&replies);
    let options = TerminalOptions {
        cols: Some(20),
        rows: Some(4),
        on_data: Some(Box::new(move |data, source| {
            if source == TerminalDataSource::Response {
                sink.lock()
                    .expect("replies lock poisoned")
                    .extend_from_slice(data);
            }
        })),
        ..TerminalOptions::default()
    };
    Ok((TerminalRenderable::new("term", options)?, replies))
}

/// Upstream: after RIS the OSC 10, 11 and 12 replies return the colours that
/// were set.
#[test]
fn full_reset_keeps_osc_10_11_12_colours() -> TestResult {
    let (mut terminal, replies) = new_terminal()?;
    terminal.write(format!("{SET_COLOURS}\x1bc{ASK_COLOURS}"));
    let text = String::from_utf8(replies.lock().map_err(|_| "replies lock poisoned")?.clone())?;
    assert_eq!(
        text,
        "\x1b]10;rgb:1111/2222/3333\x1b\\\x1b]11;rgb:4444/5555/6666\x1b\\\x1b]12;rgb:7777/8888/9999\x1b\\"
    );
    Ok(())
}

/// Upstream: the OSC 12 cursor colour also survives RIS.
#[test]
fn full_reset_keeps_the_cursor_colour() -> TestResult {
    let (mut terminal, _replies) = new_terminal()?;
    terminal.write(format!("{SET_COLOURS}\x1bc"));
    assert_eq!(
        terminal.cursor_color(),
        Some(Rgba::from_rgb_u8(0x77, 0x88, 0x99))
    );
    Ok(())
}

/// Guard: RIS still ends reverse video (DECSCNM), so the cell is drawn plain.
#[test]
fn full_reset_still_ends_reverse_video() -> TestResult {
    let (mut terminal, _replies) = new_terminal()?;
    terminal.write("\x1b[?5h\x1bc b");
    let mut buffer = OptimizedBuffer::new(20, 4);
    terminal.render(&mut buffer, 0.0);
    let cell = buffer.get(0, 0).ok_or("no cell at (0, 0)")?;
    assert_eq!(cell.fg, Rgba::WHITE);
    assert_eq!(cell.bg, Rgba::BLACK);
    assert!(!cell.attributes.contains(TextAttributes::INVERSE));
    Ok(())
}

/// Guard: Kitty graphics, the glyph protocol and OSC 72 get no reply, so the
/// status report that follows each is the only reply.
#[test]
fn kitty_graphics_glyph_and_dnd_get_no_reply() -> TestResult {
    let inputs = [
        "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\",
        "\x1b_25a1;s\x1b\\\x1b_25a1;q;cp=41\x1b\\",
        "\x1b]72;t=q\x1b\\\x1b]72;t=p\x1b\\\x1b]72;t=a;text/plain\x1b\\",
    ];
    let (mut terminal, replies) = new_terminal()?;
    for input in inputs {
        replies.lock().map_err(|_| "replies lock poisoned")?.clear();
        terminal.write(format!("{input}\x1b[5n"));
        let reply = replies.lock().map_err(|_| "replies lock poisoned")?.clone();
        assert_eq!(reply.as_slice(), b"\x1b[0n", "{input:?}");
    }
    Ok(())
}
