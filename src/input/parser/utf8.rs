use super::{InputParser, KeyEvent, ParseError, ParseResult};

impl InputParser {
    /// Parse a UTF-8 character sequence.
    pub(super) fn parse_utf8(&self, input: &[u8]) -> ParseResult {
        let first = input[0];

        // Determine expected byte length
        let expected_len = if first & 0b1110_0000 == 0b1100_0000 {
            2
        } else if first & 0b1111_0000 == 0b1110_0000 {
            3
        } else if first & 0b1111_1000 == 0b1111_0000 {
            4
        } else {
            return Err(ParseError::InvalidUtf8);
        };

        if input.len() < expected_len {
            return Err(ParseError::Incomplete);
        }

        let s = std::str::from_utf8(&input[..expected_len]).map_err(|_| ParseError::InvalidUtf8)?;
        let c = s.chars().next().ok_or(ParseError::InvalidUtf8)?;

        Ok((KeyEvent::char(c).into(), expected_len))
    }

    /// Whether a bracketed paste is being accumulated or discarded, so that
    /// held bytes belong to the paste rather than to a key sequence.
    pub(crate) fn is_pasting(&self) -> bool {
        self.in_paste || self.paste_discard
    }
}
