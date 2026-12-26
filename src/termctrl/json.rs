//! Just enough JSON for this protocol, and no more.
//!
//! The crate takes no serialization dependency, the same call it made for WAV
//! decoding and the FFT. What arrives here is four message shapes from a local
//! tool, so a general parser would be a large surface to defend for no gain.
//!
//! What *is* defended: the reader takes bytes off a socket, and a parser that
//! can panic on hostile input is how this crate previously aborted a process
//! with the terminal in raw mode. Nothing here indexes without checking, every
//! loop is bounded by the input length, and slicing is by byte with explicit
//! UTF-8 validation at the end rather than by character.

use std::fmt::Write as _;

/// Builds a JSON object or array with no intermediate allocation per field.
pub struct JsonWriter {
    out: String,
    needs_comma: bool,
}

impl Default for JsonWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonWriter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            out: String::new(),
            needs_comma: false,
        }
    }

    fn separate(&mut self) {
        if self.needs_comma {
            self.out.push(',');
        }
        self.needs_comma = true;
    }

    pub fn begin_object(&mut self) {
        self.separate();
        self.out.push('{');
        self.needs_comma = false;
    }

    pub fn end_object(&mut self) {
        self.out.push('}');
        self.needs_comma = true;
    }

    pub fn begin_array(&mut self) {
        self.out.push('[');
        self.needs_comma = false;
    }

    pub fn end_array(&mut self) {
        self.out.push(']');
        self.needs_comma = true;
    }

    pub fn key(&mut self, key: &str) {
        self.separate();
        write_escaped(&mut self.out, key);
        self.out.push(':');
        self.needs_comma = false;
    }

    pub fn field_str(&mut self, key: &str, value: &str) {
        self.key(key);
        write_escaped(&mut self.out, value);
        self.needs_comma = true;
    }

    pub fn field_u64(&mut self, key: &str, value: u64) {
        self.key(key);
        let _ = write!(self.out, "{value}");
        self.needs_comma = true;
    }

    pub fn field_i64(&mut self, key: &str, value: i64) {
        self.key(key);
        let _ = write!(self.out, "{value}");
        self.needs_comma = true;
    }

    pub fn field_bool(&mut self, key: &str, value: bool) {
        self.key(key);
        self.out.push_str(if value { "true" } else { "false" });
        self.needs_comma = true;
    }

    /// Splice in an already-serialized value.
    pub fn field_raw(&mut self, key: &str, value: &str) {
        self.key(key);
        self.out.push_str(value);
        self.needs_comma = true;
    }

    pub fn finish(self) -> String {
        self.out
    }
}

/// Write `value` as a JSON string, escaping what the grammar requires.
///
/// Control characters below 0x20 must be escaped or the result is invalid
/// JSON; the named escapes cover the common ones and `\u00XX` covers the rest.
fn write_escaped(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// A message from the driver, reduced to what this protocol acts on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incoming {
    /// The handshake was accepted at the given protocol version.
    Ready { protocol_version: i64 },
    /// A snapshot is wanted; the reply must carry this id back.
    SnapshotRequest { id: i64 },
    /// Well-formed JSON, but not a message this protocol knows. Ignoring it is
    /// deliberate: a newer driver may send message kinds we predate, and
    /// failing the connection over one would be worse than skipping it.
    Other,
}

/// Parse one line of the protocol.
///
/// Returns `None` when the line is not usable JSON. The caller decides what a
/// malformed line means; this function never panics and never allocates beyond
/// the strings it returns.
pub fn parse_incoming(line: &[u8]) -> Option<Incoming> {
    let kind = string_field(line, b"type")?;
    match kind.as_str() {
        "ready" => Some(Incoming::Ready {
            protocol_version: int_field(line, b"protocolVersion").unwrap_or(-1),
        }),
        "semantic.snapshot" => Some(Incoming::SnapshotRequest {
            id: int_field(line, b"id")?,
        }),
        _ => Some(Incoming::Other),
    }
}

/// Find `"key":"value"` at the top level and return the decoded value.
///
/// This is a scanner, not a parser: it looks for the quoted key followed by a
/// colon and a quoted value. That is sound for the messages this protocol
/// receives, all of which are flat objects of scalars. It is documented as a
/// scanner so nobody later mistakes it for something that understands nesting.
fn string_field(input: &[u8], key: &[u8]) -> Option<String> {
    let value_start = field_value_start(input, key)?;
    if *input.get(value_start)? != b'"' {
        return None;
    }
    let mut out = Vec::new();
    let mut i = value_start + 1;
    while i < input.len() {
        match input[i] {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
                let escape = *input.get(i + 1)?;
                match escape {
                    b'"' => out.push(b'"'),
                    b'\\' => out.push(b'\\'),
                    b'/' => out.push(b'/'),
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(0x08),
                    b'f' => out.push(0x0c),
                    b'u' => {
                        // Only the escapes this protocol's senders produce are
                        // decoded; a surrogate pair would need more care than
                        // is warranted for fields we only compare against
                        // fixed strings.
                        let hex = input.get(i + 2..i + 6)?;
                        let text = std::str::from_utf8(hex).ok()?;
                        let code = u32::from_str_radix(text, 16).ok()?;
                        out.extend_from_slice(char::from_u32(code)?.to_string().as_bytes());
                        i += 6;
                        continue;
                    }
                    _ => return None,
                }
                i += 2;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    None
}

/// Find `"key":<integer>` at the top level.
fn int_field(input: &[u8], key: &[u8]) -> Option<i64> {
    let start = field_value_start(input, key)?;
    let mut i = start;
    let negative = if input.get(i) == Some(&b'-') {
        i += 1;
        true
    } else {
        false
    };
    let digits_start = i;
    while i < input.len() && input[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits_start {
        return None;
    }
    let text = std::str::from_utf8(input.get(digits_start..i)?).ok()?;
    let magnitude: i64 = text.parse().ok()?;
    Some(if negative { -magnitude } else { magnitude })
}

/// Index of the first byte of the value for `key`, skipping whitespace.
fn field_value_start(input: &[u8], key: &[u8]) -> Option<usize> {
    let mut needle = Vec::with_capacity(key.len() + 2);
    needle.push(b'"');
    needle.extend_from_slice(key);
    needle.push(b'"');

    let mut from = 0;
    while let Some(offset) = find(input.get(from..)?, &needle) {
        let mut i = from + offset + needle.len();
        while i < input.len() && input[i].is_ascii_whitespace() {
            i += 1;
        }
        if input.get(i) == Some(&b':') {
            i += 1;
            while i < input.len() && input[i].is_ascii_whitespace() {
                i += 1;
            }
            return Some(i);
        }
        from = from + offset + 1;
    }
    None
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_ready_handshake() {
        let line = br#"{"type":"ready","protocolVersion":1}"#;
        assert_eq!(
            parse_incoming(line),
            Some(Incoming::Ready {
                protocol_version: 1
            })
        );
    }

    #[test]
    fn parses_a_snapshot_request_and_keeps_its_id() {
        // The id has to come back unchanged or the driver cannot match the
        // reply to its request.
        let line = br#"{"type":"semantic.snapshot","id":42}"#;
        assert_eq!(
            parse_incoming(line),
            Some(Incoming::SnapshotRequest { id: 42 })
        );
    }

    #[test]
    fn an_unknown_message_kind_is_skipped_not_fatal() {
        // A newer driver may send message kinds this predates. Failing the
        // connection over one would break a pairing that would otherwise work.
        let line = br#"{"type":"something.new","id":1}"#;
        assert_eq!(parse_incoming(line), Some(Incoming::Other));
    }

    #[test]
    fn a_snapshot_request_without_an_id_is_rejected() {
        // Answering it is impossible: the reply must carry the id back.
        let line = br#"{"type":"semantic.snapshot"}"#;
        assert_eq!(parse_incoming(line), None);
    }

    #[test]
    fn field_order_does_not_matter() {
        let line = br#"{"id":9,"type":"semantic.snapshot"}"#;
        assert_eq!(
            parse_incoming(line),
            Some(Incoming::SnapshotRequest { id: 9 })
        );
    }

    #[test]
    fn a_key_appearing_inside_a_string_value_is_not_mistaken_for_the_field() {
        // The scanner requires a colon after the quoted key, so `"type"` inside
        // a label cannot hijack the lookup.
        let line = br#"{"label":"\"type\": \"ready\"","type":"semantic.snapshot","id":3}"#;
        assert_eq!(
            parse_incoming(line),
            Some(Incoming::SnapshotRequest { id: 3 })
        );
    }

    #[test]
    fn hostile_input_returns_none_rather_than_panicking() {
        // This is the property that matters most. The audit that preceded this
        // module found a parser that aborted the process on a stray ESC before
        // a multi-byte character, with the terminal left in raw mode.
        let cases: &[&[u8]] = &[
            b"",
            b"{",
            b"\"",
            br#"{"type""#,
            br#"{"type":"#,
            br#"{"type":""#,
            br#"{"type":"semantic.snapshot","id":"#,
            br#"{"type":"semantic.snapshot","id":-"#,
            br#"{"type":"\u"#,
            br#"{"type":"\uZZZZ"}"#,
            br#"{"type":"\q"}"#,
            b"{\"type\":\"\xff\xfe\"}",
            b"\xff\xff\xff",
            br#"{"id":99999999999999999999999}"#,
        ];
        for case in cases {
            assert_eq!(
                parse_incoming(case),
                None,
                "{:?}",
                String::from_utf8_lossy(case)
            );
        }
    }

    #[test]
    fn a_multibyte_label_survives_the_byte_scanner() {
        // The scanner works in bytes; the value must still decode as UTF-8.
        let line = "{\"type\":\"semantic.snapshot\",\"label\":\"日本語\",\"id\":5}".as_bytes();
        assert_eq!(
            parse_incoming(line),
            Some(Incoming::SnapshotRequest { id: 5 })
        );
    }

    #[test]
    fn control_characters_are_escaped_so_the_line_stays_one_line() {
        // A raw newline in a label would end the message early: the framing is
        // newline-delimited.
        let mut out = JsonWriter::new();
        out.begin_object();
        out.field_str("label", "a\nb\u{1}c");
        out.end_object();
        let json = out.finish();
        assert_eq!(json, r#"{"label":"a\nb\u0001c"}"#);
        assert!(!json.contains('\n'));
    }
}
