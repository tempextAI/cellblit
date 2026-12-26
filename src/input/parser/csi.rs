use super::helpers::{
    KITTY_FUNCTIONAL_FIRST, KITTY_FUNCTIONAL_LAST, decode_modify_other_keys_codepoint,
};
use super::{
    ColorScheme, Event, InputParser, KeyCode, KeyEvent, KeyEventType, KeyModifiers, MAX_CSI_LENGTH,
    MAX_DCS_LENGTH, ParseError, ParseResult, decode_extended_key, is_key_parameters,
    kitty_event_type, kitty_modifier_flags, parse_decimal_field_alternate,
    parse_decimal_field_prefix,
};

impl InputParser {
    /// Parse a CSI sequence (`ESC [` ...).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::SequenceTooLong`] once the parameter bytes after
    /// `ESC [` reach [`MAX_CSI_LENGTH`] without a final byte (accepting up to
    /// `MAX_CSI_LENGTH - 1` parameter bytes).
    pub(super) fn parse_csi(&mut self, input: &[u8]) -> ParseResult {
        if input.len() < 3 {
            return Err(ParseError::Incomplete);
        }

        // Find the final byte (0x40-0x7e), with length limit
        let mut end = 2;
        while end < input.len() {
            // Check for DoS: sequence too long without terminator
            // Use >= to enforce exact limit (end-2 is the param length so far)
            if end - 2 >= MAX_CSI_LENGTH {
                return Err(ParseError::SequenceTooLong);
            }
            let b = input[end];
            if (0x40..=0x7e).contains(&b) {
                break;
            }
            end += 1;
        }

        if end >= input.len() {
            // Check if we've already exceeded the limit before returning Incomplete
            if end - 2 >= MAX_CSI_LENGTH {
                return Err(ParseError::SequenceTooLong);
            }
            return Err(ParseError::Incomplete);
        }

        let final_byte = input[end];
        let params = &input[2..end];

        match final_byte {
            // Arrow keys and navigation
            b'A' => self.parse_modified_key(params, KeyCode::Up, end + 1),
            b'B' => self.parse_modified_key(params, KeyCode::Down, end + 1),
            b'C' => self.parse_modified_key(params, KeyCode::Right, end + 1),
            b'D' => self.parse_modified_key(params, KeyCode::Left, end + 1),
            b'H' => self.parse_modified_key(params, KeyCode::Home, end + 1),
            b'F' => self.parse_modified_key(params, KeyCode::End, end + 1),
            b'E' => self.parse_modified_key(params, KeyCode::KeypadBegin, end + 1),
            b'Z' if params.is_empty() => Ok((KeyEvent::key(KeyCode::BackTab).into(), end + 1)),
            // Kitty keyboard protocol F1, F2 and F4 (`CSI 1 ; mods P`). F3 is
            // `CSI 13 ~` there, because `CSI R` is a cursor position report.
            // A private reply such as XTSMGRAPHICS (`CSI ? ... S`) is not a key.
            b'P' | b'Q' | b'S' if is_key_parameters(params) => {
                let number = match final_byte {
                    b'P' => 1,
                    b'Q' => 2,
                    _ => 4,
                };
                self.parse_modified_key(params, KeyCode::F(number), end + 1)
            }

            // Tilde sequences: ESC [ <number> ~
            // Bracketed paste start. The whole paste may already be in this
            // buffer (one read delivered it all), so hand the buffer to the
            // paste parser now instead of returning `Incomplete` and waiting
            // for a read that may never come. `parse_paste` recognises the
            // leading start marker, enters paste mode, and returns
            // `Incomplete` itself when the end marker is absent.
            b'~' if params == b"200" => self.parse_paste(input),
            b'~' => self.parse_tilde_key(params, end + 1, &input[..=end]),

            // Kitty keyboard protocol: ESC [ <codepoint> ; <modifiers> u
            b'u' => self.parse_kitty_key(params, end + 1, &input[..=end]),

            // Theme-mode report: ESC [ ? 997 ; Ps n, Ps 1 dark and 2 light.
            // Other DSR replies keep completing as opaque sequences.
            b'n' if params.starts_with(b"?997;") => match &params[5..] {
                b"1" => Ok((Event::ColorScheme(ColorScheme::Dark), end + 1)),
                b"2" => Ok((Event::ColorScheme(ColorScheme::Light), end + 1)),
                _ => Err(ParseError::UnrecognizedSequence(input[..=end].to_vec())),
            },

            // Mouse events and modified keypad Enter
            b'M' => {
                if params.first() == Some(&b'<') {
                    // SGR mouse: ESC [ < ... M
                    self.parse_sgr_mouse_parts(params, false, &input[..=end])
                } else if params.is_empty() {
                    // X11 mouse is always exactly ESC [ M followed by the
                    // three payload bytes; it never carries CSI parameters.
                    self.parse_x11_mouse(input, end + 1)
                } else {
                    // ESC [ 1 ; <mod> M: keypad Enter (SS3 M) promoted to CSI
                    // form when modifiers are held. Without this branch the
                    // sequence would misparse as an X11 mouse report and eat
                    // the next three bytes (upstream issue #434 class).
                    self.parse_modified_key(params, KeyCode::Enter, end + 1)
                }
            }
            b'm' => self.parse_sgr_mouse_parts(params, true, &input[..=end]),

            // Focus events
            b'I' => Ok((Event::FocusGained, end + 1)),
            b'O' => Ok((Event::FocusLost, end + 1)),

            // Resize (some terminals)
            b't' => self.parse_resize(params, end + 1, &input[..=end]),

            _ => Err(ParseError::UnrecognizedSequence(input[..=end].to_vec())),
        }
    }

    /// Parse DCS sequence (`ESC P` ... `ST`).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::SequenceTooLong`] once the payload bytes after
    /// `ESC P` reach [`MAX_DCS_LENGTH`] without `ST` (`ESC \`), accepting up to
    /// `MAX_DCS_LENGTH - 1` payload bytes.
    pub(super) fn parse_dcs(&self, input: &[u8]) -> ParseResult {
        // Search for ST (String Terminator), `ESC \`. The 8-bit ST 0x9C is not
        // accepted: it is also a UTF-8 continuation byte, so text inside the
        // DCS would end it early and the rest would become keys. Upstream
        // accepts only `ESC \` too.
        let mut i = 2; // Skip ESC P
        while i < input.len() {
            // Check for DoS: sequence too long without terminator
            // Use >= to enforce exact limit (i-2 is the content length so far)
            if i - 2 >= MAX_DCS_LENGTH {
                return Err(ParseError::SequenceTooLong);
            }
            if input[i] == 0x1b {
                // Check for ESC \
                if i + 1 < input.len() {
                    if input[i + 1] == b'\\' {
                        // Found ESC \
                        return Err(ParseError::UnrecognizedSequence(input[..=i + 1].to_vec()));
                    }
                    // Other escape sequence inside DCS? Should not happen in valid DCS but possible in noise.
                    // Continue searching.
                } else {
                    // ESC at end of buffer, might be start of ST
                    return Err(ParseError::Incomplete);
                }
            }
            i += 1;
        }

        // Check if we've exceeded the limit before returning Incomplete
        if i - 2 >= MAX_DCS_LENGTH {
            return Err(ParseError::SequenceTooLong);
        }
        Err(ParseError::Incomplete)
    }

    /// Parse an OSC sequence (`ESC ]` ... `BEL` or `ESC \`).
    ///
    /// Uses [`MAX_DCS_LENGTH`] as the payload bound and does not treat `0x9C`
    /// as a string terminator because it is also a UTF-8 continuation byte.
    /// An interrupting `ESC` followed by any byte other than `\` ends the
    /// cut-short prefix before that `ESC` so the next sequence parses cleanly
    /// (upstream #1623 rows 6 and 30).
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::SequenceTooLong`] once the payload bytes after
    /// `ESC ]` reach [`MAX_DCS_LENGTH`] without a terminator,
    /// [`ParseError::Incomplete`] when more bytes are needed, or
    /// [`ParseError::UnrecognizedSequence`] carrying the complete or
    /// interrupted OSC bytes.
    pub(super) fn parse_osc(&self, input: &[u8]) -> ParseResult {
        let mut i = 2; // Skip ESC ]
        while i < input.len() {
            if i - 2 >= MAX_DCS_LENGTH {
                return Err(ParseError::SequenceTooLong);
            }
            match input[i] {
                0x07 => return Err(ParseError::UnrecognizedSequence(input[..=i].to_vec())),
                0x1b => {
                    let Some(&next) = input.get(i + 1) else {
                        // ESC at end of input may be the first byte of ST (`ESC \`).
                        return Err(ParseError::Incomplete);
                    };
                    if next == b'\\' {
                        return Err(ParseError::UnrecognizedSequence(input[..=i + 1].to_vec()));
                    }
                    // A non-ST escape interrupts the OSC before that ESC so the
                    // following sequence (for example `ESC [ A`) parses next.
                    return Err(ParseError::UnrecognizedSequence(input[..i].to_vec()));
                }
                _ => i += 1,
            }
        }

        if i - 2 >= MAX_DCS_LENGTH {
            return Err(ParseError::SequenceTooLong);
        }
        Err(ParseError::Incomplete)
    }

    /// Parse a key with modifiers from CSI params.
    pub(super) fn parse_modified_key(
        &self,
        params: &[u8],
        base_key: KeyCode,
        consumed: usize,
    ) -> ParseResult {
        let (modifiers, event_type) = if params.is_empty() {
            (KeyModifiers::empty(), KeyEventType::Press)
        } else {
            self.parse_modifiers(params)?
        };
        Ok((
            KeyEvent::new(base_key, modifiers)
                .with_event_type(event_type)
                .into(),
            consumed,
        ))
    }

    fn parse_modifier_field(field: &str) -> (KeyModifiers, KeyEventType) {
        let mut fields = field.split(':');
        let modifier = fields.next().map(str::parse::<u8>);
        let event_type = fields
            .next()
            .and_then(|value| value.parse().ok())
            .map_or(KeyEventType::Press, kitty_event_type);
        if let Some(Ok(n)) = modifier {
            let n = n.saturating_sub(1);
            let mut mods = KeyModifiers::empty();
            if n & 1 != 0 {
                mods |= KeyModifiers::SHIFT;
            }
            if n & 2 != 0 {
                mods |= KeyModifiers::ALT;
            }
            if n & 4 != 0 {
                mods |= KeyModifiers::CTRL;
            }
            return (mods, event_type);
        }
        (KeyModifiers::empty(), event_type)
    }

    /// Parse modifiers and the kitty event type from CSI parameter bytes.
    ///
    /// # Errors
    ///
    /// Returns [`ParseError::InvalidUtf8`] if the parameter bytes are not valid UTF-8.
    pub(super) fn parse_modifiers(
        &self,
        params: &[u8],
    ) -> Result<(KeyModifiers, KeyEventType), ParseError> {
        // Format: 1;N[:E] where N encodes modifiers
        // N = 1 + (shift ? 1 : 0) + (alt ? 2 : 0) + (ctrl ? 4 : 0)
        // and E, sent under the kitty event-type flag, is the event type.
        let s = std::str::from_utf8(params).map_err(|_| ParseError::InvalidUtf8)?;
        Ok(s.split(';').nth(1).map_or(
            (KeyModifiers::empty(), KeyEventType::Press),
            Self::parse_modifier_field,
        ))
    }

    /// Parse tilde key sequences (Insert, Delete, Page Up/Down, F5+).
    ///
    /// `sequence` is the complete `ESC [ ... ~` byte run; it is what
    /// [`ParseError::UnrecognizedSequence`] must carry so the caller steps
    /// over the whole sequence instead of reparsing the parameter bytes as
    /// keystrokes (a plain `ESC [ 999 ~` must not become `9`, `9`, `~`).
    pub(super) fn parse_tilde_key(
        &mut self,
        params: &[u8],
        consumed: usize,
        sequence: &[u8],
    ) -> ParseResult {
        let s = std::str::from_utf8(params).map_err(|_| ParseError::InvalidUtf8)?;
        let mut parts = s.split(';');
        let num: u8 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        let mod_part = parts.next();
        let third_part = parts.next();

        let (modifiers, event_type) = mod_part.map_or(
            (KeyModifiers::empty(), KeyEventType::Press),
            Self::parse_modifier_field,
        );

        let code = match num {
            1 => KeyCode::Home,
            2 => KeyCode::Insert,
            3 => KeyCode::Delete,
            4 => KeyCode::End,
            5 => KeyCode::PageUp,
            6 => KeyCode::PageDown,
            7 => KeyCode::Home,
            8 => KeyCode::End,
            11 => KeyCode::F(1),
            12 => KeyCode::F(2),
            13 => KeyCode::F(3),
            14 => KeyCode::F(4),
            15 => KeyCode::F(5),
            17 => KeyCode::F(6),
            18 => KeyCode::F(7),
            19 => KeyCode::F(8),
            20 => KeyCode::F(9),
            21 => KeyCode::F(10),
            23 => KeyCode::F(11),
            24 => KeyCode::F(12),
            25 => KeyCode::F(13),
            26 => KeyCode::F(14),
            28 => KeyCode::F(15),
            29 => KeyCode::F(16),
            31 => KeyCode::F(17),
            32 => KeyCode::F(18),
            33 => KeyCode::F(19),
            34 => KeyCode::F(20),
            27 => {
                // xterm modifyOtherKeys: ESC [ 27 ; <mod> ; <codepoint> ~
                // Without this branch, modified Enter (ESC [ 27 ; 2 ; 13 ~)
                // would be dropped and Shift+Enter would lose its modifier
                // (upstream issue #434).
                let codepoint: u32 = third_part
                    .and_then(|p| p.parse().ok())
                    .ok_or_else(|| ParseError::UnrecognizedSequence(sequence.to_vec()))?;
                // GH #59 (upstream PR #1919): in CSI 27 only Escape, Enter, Tab,
                // and Backspace stay functional so private-use characters
                // (U+E000..=U+E06E) decode as typed characters.
                let code = decode_modify_other_keys_codepoint(codepoint, modifiers)
                    .ok_or_else(|| ParseError::UnrecognizedSequence(sequence.to_vec()))?;
                return Ok((
                    KeyEvent::new(code, modifiers)
                        .with_event_type(event_type)
                        .into(),
                    consumed,
                ));
            }
            200 => {
                // Bracketed paste start. `parse_csi` routes this case to
                // `parse_paste` before reaching here; kept as the safe
                // fallback should another caller dispatch tilde keys.
                self.in_paste = true;
                return Err(ParseError::Incomplete);
            }
            201 => {
                // Bracketed paste end - shouldn't happen here
                return Err(ParseError::UnrecognizedSequence(sequence.to_vec()));
            }
            _ => return Err(ParseError::UnrecognizedSequence(sequence.to_vec())),
        };

        Ok((
            KeyEvent::new(code, modifiers)
                .with_event_type(event_type)
                .into(),
            consumed,
        ))
    }

    /// Parse Kitty keyboard protocol sequences (CSI ... u).
    ///
    /// The first field is `codepoint[:shifted[:base-layout]]`; the second is
    /// `modifiers[:event-type]`; the optional third field carries typed text
    /// codepoints. Functional codepoints (Enter, Tab, keypad keys) are mapped
    /// to their key codes so unassigned private-use codepoints do not leak
    /// into applications (upstream issues #412 and #434), while field-3 typed
    /// private-use glyphs (`U+E000..=U+E06E`) stay `KeyCode::Char` (GH #59).
    /// `sequence` is the complete byte run for the same step-over contract as
    /// [`Self::parse_tilde_key`].
    pub(super) fn parse_kitty_key(
        &self,
        params: &[u8],
        consumed: usize,
        sequence: &[u8],
    ) -> ParseResult {
        let mut parts = params.split(|&b| b == b';');
        let Some(first_field) = parts.next() else {
            return Err(ParseError::UnrecognizedSequence(sequence.to_vec()));
        };

        let codepoint = parse_decimal_field_prefix(first_field)
            .ok_or_else(|| ParseError::UnrecognizedSequence(sequence.to_vec()))?;
        let shifted = parse_decimal_field_alternate(first_field);

        let modifier_field = parts.next();
        let modifiers = modifier_field
            .and_then(parse_decimal_field_prefix)
            .map_or_else(KeyModifiers::empty, kitty_modifier_flags);
        let event_type = modifier_field
            .and_then(parse_decimal_field_alternate)
            .map_or(KeyEventType::Press, kitty_event_type);

        // GH #59: when Kitty field 3 carries a typed PUA glyph overlapping the
        // functional range (U+E000..=U+E06E), or when codepoint is 0 with text,
        // emit the typed character instead of a functional key.
        let typed_pua = parts
            .next()
            .filter(|field| !field.is_empty())
            .and_then(parse_decimal_field_prefix)
            .filter(|&cp| {
                codepoint == 0
                    || ((KITTY_FUNCTIONAL_FIRST..=KITTY_FUNCTIONAL_LAST).contains(&codepoint)
                        && (KITTY_FUNCTIONAL_FIRST..=KITTY_FUNCTIONAL_LAST).contains(&cp))
            })
            .and_then(char::from_u32);

        let (code, is_typed_pua) = if let Some(ch) = typed_pua {
            (KeyCode::Char(ch), true)
        } else {
            let code = decode_extended_key(codepoint, shifted, modifiers)
                .ok_or_else(|| ParseError::UnrecognizedSequence(sequence.to_vec()))?;
            (code, false)
        };
        let mut modifiers = modifiers;
        if !is_typed_pua && self.report_keypad && (57399..=57416).contains(&codepoint) {
            modifiers |= KeyModifiers::KEYPAD;
        }

        Ok((
            KeyEvent::new(code, modifiers)
                .with_event_type(event_type)
                .into(),
            consumed,
        ))
    }
}
