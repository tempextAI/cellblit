//! [`InputParser::parse_record`]: events with the upstream key record and the
//! raw paste bytes.
//!
//! Declared inside `parser.rs` so it can reach the parser's private paste
//! state.

use super::{InputParser, ParseError};
use crate::input::event::Event;
use crate::input::keyboard::KeyEvent;
use crate::input::parse_keypress::{ParseKeypressOptions, ParsedKey, parse_keypress};
use crate::input::paste_record::PasteRecord;

/// One parsed input event with the extra values upstream opentui reports.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputRecord {
    /// A key: the event [`InputParser::parse`] gives and the upstream key
    /// record for the same bytes.
    Key {
        /// The key event.
        event: KeyEvent,
        /// The upstream key record, read with kitty keys on.
        parsed: ParsedKey,
    },
    /// A bracketed paste with its raw bytes.
    Paste(PasteRecord),
    /// Any other event, as [`InputParser::parse`] gives it.
    Other(Event),
}

impl InputParser {
    /// Parse bytes into an event record.
    ///
    /// Consumes the same bytes and follows the same calling contract as
    /// [`InputParser::parse`]. A key also carries its upstream key record
    /// (from [`parse_keypress`](fn@crate::input::parse_keypress) with kitty keys
    /// on, or the unknown record when no rule matches); a paste also carries
    /// its raw bytes.
    ///
    /// # Errors
    ///
    /// Returns the errors [`InputParser::parse`] returns.
    pub fn parse_record(&mut self, input: &[u8]) -> Result<(InputRecord, usize), ParseError> {
        self.keep_paste_bytes = true;
        let result = self.parse(input);
        self.keep_paste_bytes = false;
        let kept = self.kept_paste_bytes.take();
        let (event, consumed) = result?;
        let record = match event {
            Event::Key(event) => {
                let bytes = &input[..consumed.min(input.len())];
                let options = ParseKeypressOptions::default().with_kitty_keyboard(true);
                let parsed = parse_keypress(bytes, &options)
                    .unwrap_or_else(|| ParsedKey::unknown(&String::from_utf8_lossy(bytes)));
                InputRecord::Key { event, parsed }
            }
            Event::Paste(event) => InputRecord::Paste(match kept {
                Some(bytes) => PasteRecord {
                    bytes,
                    metadata: None,
                    event,
                },
                None => PasteRecord::decoded(event),
            }),
            other => InputRecord::Other(other),
        };
        Ok((record, consumed))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_record_keeps_paste_bytes() -> Result<(), Box<dyn std::error::Error>> {
        let input = b"\x1b[200~line one\nline two\x1b[201~";
        let (record, consumed) = InputParser::new().parse_record(input)?;
        let (event, _) = InputParser::new().parse(input)?;
        let InputRecord::Paste(paste) = record else {
            return Err("missing paste record".into());
        };
        assert_eq!(paste.bytes, b"line one\nline two");
        assert_eq!(consumed, input.len());
        assert_eq!(Some(&paste.event), event.paste());
        Ok(())
    }

    #[test]
    fn parse_record_keeps_bytes_of_retried_paste() -> Result<(), Box<dyn std::error::Error>> {
        let mut parser = InputParser::new();
        let first = parser.parse_record(b"\x1b[200~ab");
        assert_eq!(first, Err(ParseError::Incomplete));
        let input = b"\x1b[200~abcd\x1b[201~";
        let (record, consumed) = parser.parse_record(input)?;
        let InputRecord::Paste(paste) = record else {
            return Err("missing paste record".into());
        };
        assert_eq!(paste.bytes, b"abcd");
        assert_eq!(paste.event.content, "abcd");
        assert_eq!(consumed, input.len());
        Ok(())
    }

    #[test]
    fn parse_record_wraps_keys_and_other_events() -> Result<(), Box<dyn std::error::Error>> {
        let mut parser = InputParser::new();
        let (record, consumed) = parser.parse_record(b"\x1b[A")?;
        let InputRecord::Key { event, parsed } = record else {
            return Err("missing key record".into());
        };
        assert_eq!(parsed.raw, "\u{1b}[A");
        assert_eq!(parsed.name, "up");
        assert_eq!(consumed, 3);
        assert_eq!(event, KeyEvent::key(crate::input::KeyCode::Up));
        let (other, consumed) = parser.parse_record(b"\x1b[I")?;
        assert_eq!(other, InputRecord::Other(Event::FocusGained));
        assert_eq!(consumed, 3);
        Ok(())
    }
}
