//! A bracketed paste with its raw bytes.
//!
//! Upstream opentui delivers a paste as its bytes and optional metadata, and
//! decodes the text with `decodePasteBytes`. [`PasteRecord`] carries the same
//! values next to the [`PasteEvent`] the input parser delivers, so a caller
//! that needs the bytes does not have to encode the text again.

use super::event::PasteEvent;
use super::parser::ParseError;
use super::paste_helpers::{PasteMetadata, decode_paste_bytes};

/// A paste: its raw bytes, optional metadata and the decoded text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PasteRecord {
    /// The pasted bytes as the terminal sent them, without the bracketed
    /// paste markers. A byte order mark and invalid UTF-8 are kept.
    pub bytes: Vec<u8>,
    /// What the paste holds, when the source reports it.
    pub metadata: Option<PasteMetadata>,
    /// The decoded text, as [`InputParser::parse`](super::InputParser::parse)
    /// delivers it.
    pub event: PasteEvent,
}

impl PasteRecord {
    /// Build a record from pasted bytes.
    ///
    /// The text is decoded with
    /// [`decode_paste_bytes`](super::decode_paste_bytes), so it is the text
    /// the input parser delivers for the same bytes.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::PasteBufferOverflow`] if the decoded text would
    /// be longer than [`MAX_PASTE_BUFFER_SIZE`](super::MAX_PASTE_BUFFER_SIZE).
    pub fn from_bytes(
        bytes: Vec<u8>,
        metadata: Option<PasteMetadata>,
    ) -> Result<PasteRecord, ParseError> {
        let content = decode_paste_bytes(bytes.as_slice())?;
        Ok(Self {
            bytes,
            metadata,
            event: PasteEvent::new(content),
        })
    }

    /// Build a record from text alone: `bytes` is the UTF-8 of the text and
    /// `metadata` is `None`.
    #[must_use]
    pub(crate) fn decoded(event: PasteEvent) -> PasteRecord {
        Self {
            bytes: event.content.as_bytes().to_vec(),
            metadata: None,
            event,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::PasteKind;

    #[test]
    fn from_bytes_keeps_plain_bytes_and_text() -> Result<(), Box<dyn std::error::Error>> {
        let record = PasteRecord::from_bytes(b"hello".to_vec(), None)?;
        assert_eq!(record.bytes, b"hello");
        assert_eq!(record.event.content, "hello");
        assert_eq!(record.metadata, None);
        Ok(())
    }

    #[test]
    fn from_bytes_rejects_oversized_paste() {
        assert_eq!(
            PasteRecord::from_bytes(
                vec![b'x'; super::super::paste_helpers::MAX_PASTE_BUFFER_SIZE + 1],
                None
            ),
            Err(ParseError::PasteBufferOverflow)
        );
    }

    #[test]
    fn from_bytes_keeps_byte_order_mark_in_bytes() -> Result<(), Box<dyn std::error::Error>> {
        let record = PasteRecord::from_bytes(vec![0xEF, 0xBB, 0xBF, b'h', b'i'], None)?;
        assert_eq!(record.bytes.len(), 5);
        assert_eq!(record.bytes, [0xEF, 0xBB, 0xBF, b'h', b'i']);
        assert_eq!(record.event.content, "hi");
        Ok(())
    }

    #[test]
    fn from_bytes_keeps_invalid_bytes_and_metadata() -> Result<(), Box<dyn std::error::Error>> {
        let metadata = PasteMetadata::new().with_kind(PasteKind::Binary);
        let record = PasteRecord::from_bytes(vec![b'a', 0xFF, b'b'], Some(metadata))?;
        assert_eq!(record.bytes.len(), 3);
        assert_eq!(record.event.content, "a\u{fffd}b");
        assert_eq!(
            record.metadata.as_ref().and_then(|m| m.kind),
            Some(PasteKind::Binary)
        );
        Ok(())
    }
}
