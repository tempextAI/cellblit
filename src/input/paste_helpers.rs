//! Paste metadata and the helpers that turn pasted bytes into text.
//!
//! These are the Rust forms of upstream `lib/paste.ts`: [`PasteKind`] and
//! [`PasteMetadata`] describe a paste, [`decode_paste_bytes`] turns its bytes
//! into text, and [`strip_ansi_sequences`] removes escape sequences from that
//! text. The input parser decodes every bracketed paste with
//! [`decode_paste_bytes`], so [`PasteEvent::content`](super::PasteEvent::content)
//! is the text upstream gets from `decodePasteBytes(event.bytes)`.

use super::parser::ParseError;

pub use crate::ansi::strip_ansi_sequences;

/// Largest paste the input parser buffers, and the largest text
/// [`decode_paste_bytes`] returns, in bytes (4 MiB, matching upstream
/// `PASTE_BYTES_MAX` in `packages/rust/crates/opentui/src/input/parser.rs`).
pub const MAX_PASTE_BUFFER_SIZE: usize = 4 * 1024 * 1024;

/// The UTF-8 byte order mark, which decoding removes from the start of a paste.
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";

/// What a paste holds, as upstream `PasteKind` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PasteKind {
    /// Text (upstream `"text"`).
    Text,
    /// Binary data (upstream `"binary"`).
    Binary,
    /// Content of unknown kind (upstream `"unknown"`).
    Unknown,
}

impl PasteKind {
    /// The upstream name: `"text"`, `"binary"`, or `"unknown"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Binary => "binary",
            Self::Unknown => "unknown",
        }
    }

    /// The kind with the upstream name `name`, or `None` for any other string.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "text" => Some(Self::Text),
            "binary" => Some(Self::Binary),
            "unknown" => Some(Self::Unknown),
            _ => None,
        }
    }
}

/// Optional facts about a paste, as upstream `PasteMetadata` carries them.
///
/// Both fields are optional, as upstream. Bracketed paste carries neither, so
/// the input parser does not produce metadata; a clipboard source that knows
/// the MIME type or kind fills it in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct PasteMetadata {
    /// MIME type of the pasted content (upstream `mimeType`).
    pub mime_type: Option<String>,
    /// What the paste holds (upstream `kind`).
    pub kind: Option<PasteKind>,
}

impl PasteMetadata {
    /// Metadata with neither field set.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            mime_type: None,
            kind: None,
        }
    }

    /// Set the MIME type.
    #[must_use]
    pub fn with_mime_type(mut self, mime_type: impl Into<String>) -> Self {
        self.mime_type = Some(mime_type.into());
        self
    }

    /// Set the kind.
    #[must_use]
    pub fn with_kind(mut self, kind: PasteKind) -> Self {
        self.kind = Some(kind);
        self
    }
}

/// Decode pasted bytes into text, as upstream `decodePasteBytes` does.
///
/// Upstream decodes with a default `TextDecoder`, and so does this function:
/// UTF-8, a leading byte order mark removed, and each invalid sequence
/// replaced by one U+FFFD under the WHATWG maximal-subpart rule.
///
/// Valid UTF-8 — everything a terminal normally sends — keeps the allocation
/// of a `Vec` passed in rather than copying it. A borrowed argument such as a
/// `&[u8]` is copied into a new `Vec` first, whatever its length. Each
/// replaced sequence becomes a three-byte U+FFFD, so the text can be up to
/// three times longer than the bytes. The length of that replaced text is
/// measured before the text is built, and the text is held to
/// [`MAX_PASTE_BUFFER_SIZE`].
///
/// # Errors
///
/// Returns [`ParseError::PasteBufferOverflow`] if the decoded text would be
/// longer than [`MAX_PASTE_BUFFER_SIZE`] bytes.
pub fn decode_paste_bytes(bytes: impl Into<Vec<u8>>) -> Result<String, ParseError> {
    let mut bytes = bytes.into();
    if bytes.starts_with(BYTE_ORDER_MARK) {
        bytes.drain(..BYTE_ORDER_MARK.len());
    }
    // Replacement never shortens the text, so longer input cannot fit.
    if bytes.len() > MAX_PASTE_BUFFER_SIZE {
        return Err(ParseError::PasteBufferOverflow);
    }
    match String::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(error) => {
            let bytes = error.into_bytes();
            if lossy_len(&bytes) > MAX_PASTE_BUFFER_SIZE {
                Err(ParseError::PasteBufferOverflow)
            } else {
                Ok(String::from_utf8_lossy(&bytes).into_owned())
            }
        }
    }
}

/// Length of `String::from_utf8_lossy(bytes)` without allocating it.
///
/// Lets an oversized lossy expansion be rejected before the string is built.
fn lossy_len(bytes: &[u8]) -> usize {
    /// U+FFFD REPLACEMENT CHARACTER is three bytes in UTF-8.
    const REPLACEMENT_LEN: usize = 3;

    let mut len = 0;
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(_) => return len + rest.len(),
            Err(error) => {
                let valid = error.valid_up_to();
                len += valid + REPLACEMENT_LEN;
                match error.error_len() {
                    // An invalid sequence: one replacement, then keep going.
                    Some(invalid) => rest = &rest[valid + invalid..],
                    // A truncated final sequence: one replacement, and the
                    // input ends there.
                    None => return len,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_rejects_oversized_paste() {
        assert_eq!(
            decode_paste_bytes(vec![b'x'; MAX_PASTE_BUFFER_SIZE + 1]),
            Err(ParseError::PasteBufferOverflow)
        );
    }
}
