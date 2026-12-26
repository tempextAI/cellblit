//! Chunk-boundary invariance for the input parser.
//!
//! A terminal delivers bytes in whatever pieces the kernel hands over: a
//! slow link can split `ESC [` from the rest of a sequence across two reads.
//! The decoded event stream must not depend on where those splits fall. This
//! harness drives the same byte corpus through the parser whole, one byte at
//! a time, and split at every single boundary, using the documented caller
//! contract (keep unconsumed bytes, re-feed the growing buffer until
//! `Incomplete` or `Empty`), and asserts identical events.
//!
//! Paste content may arrive as several `Paste` events depending on the
//! split, so consecutive paste events are merged before comparison; that is
//! the one boundary the contract allows to vary.
//!
//! Technique reference: aymanbagabas/uncurses `event/decode_safety_tests.rs`
//! (MIT), idea only.

use cellblit::input::{Event, InputParser, ParseError, PasteEvent};

/// The caller contract from `InputParser::parse` docs, as a consumer writes
/// it: append the read, then parse until the parser asks for more.
struct Driver {
    parser: InputParser,
    pending: Vec<u8>,
    events: Vec<Event>,
    errors: Vec<ParseError>,
}

impl Driver {
    fn new() -> Self {
        Self {
            parser: InputParser::new(),
            pending: Vec::new(),
            events: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn feed(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        loop {
            match self.parser.parse(&self.pending) {
                Ok((event, consumed)) => {
                    self.events.push(event);
                    self.pending.drain(..consumed);
                }
                Err(ParseError::Empty | ParseError::Incomplete) => break,
                Err(other) => {
                    // Not expected for this corpus; keep it visible and drop
                    // one byte so the driver cannot spin.
                    self.errors.push(other);
                    self.pending.drain(..1);
                }
            }
        }
    }

    /// Events with consecutive paste chunks merged into one paste event.
    fn normalized(&self) -> Vec<Event> {
        let mut out: Vec<Event> = Vec::new();
        for event in &self.events {
            if let (Some(Event::Paste(last)), Event::Paste(next)) = (out.last_mut(), event) {
                let mut merged = last.content.clone();
                merged.push_str(&next.content);
                *last = PasteEvent::new(merged);
                continue;
            }
            out.push(event.clone());
        }
        out
    }
}

/// Every byte sequence the parser must decode identically however it is cut.
const CORPUS: &[(&str, &[u8])] = &[
    ("ascii text", b"hello, world"),
    ("utf-8 text", "héllo 世界 🎉".as_bytes()),
    ("control keys", b"\x01\x09\x0d\x7f"),
    ("arrow up", b"\x1b[A"),
    ("ctrl+right", b"\x1b[1;5C"),
    ("home and delete", b"\x1b[H\x1b[3~"),
    ("ss3 f1", b"\x1bOP"),
    ("kitty ctrl+j", b"\x1b[106;5u"),
    ("sgr mouse press", b"\x1b[<0;10;20M"),
    ("sgr mouse release", b"\x1b[<0;10;20m"),
    ("sgr wheel", b"\x1b[<64;5;5M"),
    ("focus in and out", b"\x1b[I\x1b[O"),
    ("resize", b"\x1b[8;24;80t"),
    ("bracketed paste", b"\x1b[200~hello\nworld\x1b[201~"),
    (
        "mixed stream",
        b"ab\x1b[A\x1b[<0;1;1M\x1b[200~x\x1b[201~\x1b[1;5Cz",
    ),
];

fn drive(bytes: &[u8], split: impl Fn(usize) -> bool) -> Driver {
    let mut driver = Driver::new();
    let mut start = 0;
    for i in 1..=bytes.len() {
        if i == bytes.len() || split(i) {
            driver.feed(&bytes[start..i]);
            start = i;
        }
    }
    driver
}

#[test]
fn whole_input_decodes_without_errors() {
    for (name, bytes) in CORPUS {
        let driver = drive(bytes, |_| false);
        assert!(driver.errors.is_empty(), "{name}: {:?}", driver.errors);
        assert!(!driver.events.is_empty(), "{name}: no events decoded");
        assert!(driver.pending.is_empty(), "{name}: bytes left pending");
    }
}

#[test]
fn per_byte_delivery_matches_whole_delivery() {
    for (name, bytes) in CORPUS {
        let whole = drive(bytes, |_| false);
        let bytewise = drive(bytes, |_| true);
        assert!(bytewise.errors.is_empty(), "{name}: {:?}", bytewise.errors);
        assert_eq!(
            bytewise.normalized(),
            whole.normalized(),
            "{name}: per-byte delivery changed the event stream"
        );
    }
}

#[test]
fn every_single_split_matches_whole_delivery() {
    let mut checked_cases = 0usize;
    let mut checked_splits = 0usize;
    for (name, bytes) in CORPUS {
        let whole = drive(bytes, |_| false).normalized();
        for cut in 1..bytes.len() {
            let split = drive(bytes, |i| i == cut);
            assert!(
                split.errors.is_empty(),
                "{name} cut at {cut}: {:?}",
                split.errors
            );
            assert_eq!(
                split.normalized(),
                whole,
                "{name}: a read boundary at byte {cut} changed the event stream"
            );
            checked_splits += 1;
        }
        checked_cases += 1;
    }
    assert_eq!(checked_cases, CORPUS.len());
    assert!(
        checked_splits > 0,
        "at least one split point must be verified"
    );
}
