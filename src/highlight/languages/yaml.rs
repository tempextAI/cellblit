//! Tokenizer for YAML (`yaml`, `yml`).
//!
//! Token kinds follow the JSON tokenizer where the two languages overlap:
//! mapping keys are [`TokenKind::Identifier`], `:` and `,` are
//! [`TokenKind::Delimiter`], brackets and braces are
//! [`TokenKind::Punctuation`], and `null` is [`TokenKind::Constant`]. Plain
//! (unquoted) values are [`TokenKind::String`], as in the common editor
//! grammars, unless they read as a boolean, null, or number under the YAML
//! 1.2 core schema. Anchors and aliases are [`TokenKind::Label`], tags are
//! [`TokenKind::Type`], and block scalar headers (`|`, `>-`) are
//! [`TokenKind::Operator`].
//!
//! Two constructs continue across lines. A quoted scalar left open at the end
//! of a line carries [`LineState::InString`]. A block scalar (`key: |`)
//! carries [`LineState::InRawString`] holding the indentation its content
//! lines must reach; the first non-blank line indented less than that, or a
//! document marker, ends it. Flow collections (`[`, `{`) do not carry state:
//! a collection split over several lines is read line by line.

use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{LineState, StringKind, Tokenizer};

/// Tokenizer for YAML, registered as `YAML` for the `yaml` and `yml`
/// extensions. The module documentation lists the token kinds it emits.
pub struct YamlTokenizer;

impl Default for YamlTokenizer {
    fn default() -> Self {
        Self
    }
}

impl YamlTokenizer {
    /// Create a YAML tokenizer; the same value as `YamlTokenizer::default()`.
    #[must_use]
    pub fn new() -> Self {
        Self
    }
}

impl Tokenizer for YamlTokenizer {
    fn name(&self) -> &'static str {
        "YAML"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["yaml", "yml"]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        if let LineState::InRawString(min_indent) = state
            && let Some(tokens) = block_scalar_line(line, min_indent)
        {
            return (tokens, state);
        }
        let open_quote = match state {
            LineState::InString(StringKind::Double) => Some(b'"'),
            LineState::InString(StringKind::Single) => Some(b'\''),
            _ => None,
        };
        let mut scan = LineScan::new(line);
        if let Some(quote) = open_quote
            && !scan.quoted_body(0, 0, quote)
        {
            return (scan.tokens, state);
        }
        scan.run()
    }
}

/// Tokens for a line inside a block scalar, or `None` when the line ends it.
///
/// Blank lines belong to the scalar whatever their indentation. Tabs are not
/// YAML indentation, so only leading spaces count.
fn block_scalar_line(line: &str, min_indent: u8) -> Option<Vec<Token>> {
    let indent = leading_spaces(line);
    if line[indent..].trim().is_empty() {
        return Some(Vec::new());
    }
    if is_document_marker(line) || indent < usize::from(min_indent) {
        return None;
    }
    Some(vec![Token::new(TokenKind::String, indent, line.len())])
}

fn leading_spaces(line: &str) -> usize {
    line.bytes().take_while(|&b| b == b' ').count()
}

/// `---` or `...` in column 0, followed by whitespace or the end of the line.
fn is_document_marker(line: &str) -> bool {
    (line.starts_with("---") || line.starts_with("...")) && is_blank_at(line.as_bytes(), 3)
}

/// True at the end of the line or on a space or tab.
fn is_blank_at(bytes: &[u8], index: usize) -> bool {
    bytes.get(index).is_none_or(|&b| b == b' ' || b == b'\t')
}

fn is_flow_indicator(byte: u8) -> bool {
    matches!(byte, b',' | b'[' | b']' | b'{' | b'}')
}

/// Kind of a plain (unquoted) scalar in value position, by the YAML 1.2 core
/// schema.
fn plain_value_kind(text: &str) -> TokenKind {
    match text {
        "true" | "True" | "TRUE" | "false" | "False" | "FALSE" => TokenKind::Boolean,
        "null" | "Null" | "NULL" | "~" => TokenKind::Constant,
        _ if is_number(text) => TokenKind::Number,
        _ => TokenKind::String,
    }
}

/// Integer, octal, hexadecimal, float, `.inf`, or `.nan` in the core schema.
fn is_number(text: &str) -> bool {
    if matches!(text, ".nan" | ".NaN" | ".NAN") {
        return true;
    }
    if let Some(hex) = text.strip_prefix("0x") {
        return !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    if let Some(octal) = text.strip_prefix("0o") {
        return !octal.is_empty() && octal.bytes().all(|b| (b'0'..=b'7').contains(&b));
    }
    let body = text.strip_prefix(['-', '+']).unwrap_or(text);
    if matches!(body, ".inf" | ".Inf" | ".INF") {
        return true;
    }
    let all_digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    let (mantissa, exponent) = body
        .find(['e', 'E'])
        .map_or((body, None), |at| (&body[..at], Some(&body[at + 1..])));
    let (whole, fraction) = mantissa
        .split_once('.')
        .map_or((mantissa, None), |(whole, fraction)| {
            (whole, Some(fraction))
        });
    let has_digit = !whole.is_empty() || fraction.is_some_and(|f| !f.is_empty());
    has_digit
        && all_digits(whole)
        && fraction.is_none_or(all_digits)
        && exponent.is_none_or(|e| {
            let digits = e.strip_prefix(['-', '+']).unwrap_or(e);
            !digits.is_empty() && all_digits(digits)
        })
}

/// Scanner over one line.
///
/// Every stopping point is an ASCII byte or the end of the line, so every
/// token boundary falls on a character boundary.
struct LineScan<'a> {
    line: &'a str,
    bytes: &'a [u8],
    pos: usize,
    tokens: Vec<Token>,
    /// Depth of `[` and `{` flow collections opened on this line.
    flow_depth: usize,
    /// Column of the innermost block node seen on this line: the start of
    /// the last mapping key, or the last `-` sequence entry.
    node_column: Option<usize>,
    /// Indentation the content of a block scalar opened on this line must
    /// reach.
    block_scalar: Option<u8>,
}

impl<'a> LineScan<'a> {
    fn new(line: &'a str) -> Self {
        Self {
            line,
            bytes: line.as_bytes(),
            pos: 0,
            tokens: Vec::new(),
            flow_depth: 0,
            node_column: None,
            block_scalar: None,
        }
    }

    fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        if start < end {
            self.tokens.push(Token::new(kind, start, end));
        }
    }

    fn peek(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn skip_blanks(&mut self) {
        while matches!(self.peek(0), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }

    /// Tokenize from `pos` to the end of the line.
    fn run(mut self) -> (Vec<Token>, LineState) {
        let indent = leading_spaces(self.line);
        if self.pos == 0 {
            if is_document_marker(self.line) {
                self.push(TokenKind::Punctuation, 0, 3);
                self.pos = 3;
            } else if self.line.starts_with('%') {
                self.directive();
                return (self.tokens, LineState::Normal);
            }
        }

        loop {
            self.skip_blanks();
            let Some(byte) = self.peek(0) else {
                break;
            };
            let start = self.pos;
            match byte {
                b'#' if start == 0 || matches!(self.bytes[start - 1], b' ' | b'\t') => {
                    self.push(TokenKind::Comment, start, self.line.len());
                    break;
                }
                b'-' if self.flow_depth == 0 && is_blank_at(self.bytes, start + 1) => {
                    self.push(TokenKind::Punctuation, start, start + 1);
                    self.node_column = Some(start);
                    self.pos += 1;
                }
                b'?' | b':' if self.is_indicator_end(start + 1) => {
                    self.push(TokenKind::Delimiter, start, start + 1);
                    self.pos += 1;
                }
                b'[' | b'{' => {
                    self.push(TokenKind::Punctuation, start, start + 1);
                    self.flow_depth += 1;
                    self.pos += 1;
                }
                b']' | b'}' => {
                    self.push(TokenKind::Punctuation, start, start + 1);
                    self.flow_depth = self.flow_depth.saturating_sub(1);
                    self.pos += 1;
                }
                b',' if self.flow_depth > 0 => {
                    self.push(TokenKind::Delimiter, start, start + 1);
                    self.pos += 1;
                }
                b'&' | b'*' => self.node_property(TokenKind::Label),
                b'!' => self.node_property(TokenKind::Type),
                b'"' | b'\'' => {
                    if !self.quoted_body(start, start + 1, byte) {
                        let kind = if byte == b'"' {
                            StringKind::Double
                        } else {
                            StringKind::Single
                        };
                        return (self.tokens, LineState::InString(kind));
                    }
                    self.mark_key(start);
                }
                b'|' | b'>' if self.flow_depth == 0 => {
                    self.block_scalar_header(indent);
                    break;
                }
                _ => self.plain_scalar(),
            }
        }

        let state = self
            .block_scalar
            .map_or(LineState::Normal, LineState::InRawString);
        (self.tokens, state)
    }

    /// A `?` or `:` indicator must be followed by a blank, the end of the
    /// line, or (inside a flow collection) a flow indicator.
    fn is_indicator_end(&self, index: usize) -> bool {
        is_blank_at(self.bytes, index)
            || (self.flow_depth > 0
                && self
                    .bytes
                    .get(index)
                    .copied()
                    .is_some_and(is_flow_indicator))
    }

    /// `%YAML 1.2` or `%TAG ! tag:example.com,2000:`, up to any comment.
    fn directive(&mut self) {
        let comment = self.line.find(" #").map(|at| at + 1);
        let end = comment.unwrap_or(self.line.len());
        self.push(TokenKind::Attribute, 0, end);
        if let Some(at) = comment {
            self.push(TokenKind::Comment, at, self.line.len());
        }
        self.pos = self.line.len();
    }

    /// An anchor (`&name`), alias (`*name`), or tag (`!tag`): up to the next
    /// blank, or flow indicator inside a flow collection.
    fn node_property(&mut self, kind: TokenKind) {
        let start = self.pos;
        let mut end = start + 1;
        while let Some(&byte) = self.bytes.get(end) {
            if byte == b' ' || byte == b'\t' || (self.flow_depth > 0 && is_flow_indicator(byte)) {
                break;
            }
            end += 1;
        }
        self.push(kind, start, end);
        self.pos = end;
    }

    /// Scan a quoted scalar body from `from`, starting its first token at
    /// `token_start`. Returns whether the closing quote was found on this
    /// line; `pos` is left after it, or at the end of the line.
    fn quoted_body(&mut self, token_start: usize, from: usize, quote: u8) -> bool {
        let mut segment = token_start;
        let mut index = from;
        while let Some(&byte) = self.bytes.get(index) {
            if quote == b'\'' && byte == b'\'' {
                if self.bytes.get(index + 1) == Some(&b'\'') {
                    // `''` is an escaped quote inside a single-quoted scalar.
                    index += 2;
                    continue;
                }
                self.push(TokenKind::String, segment, index + 1);
                self.pos = index + 1;
                return true;
            }
            if quote == b'"' && byte == b'"' {
                self.push(TokenKind::String, segment, index + 1);
                self.pos = index + 1;
                return true;
            }
            if quote == b'"' && byte == b'\\' {
                let escaped = self.line[index + 1..]
                    .chars()
                    .next()
                    .map_or(0, char::len_utf8);
                let escape_end = index + 1 + escaped;
                self.push(TokenKind::String, segment, index);
                self.push(TokenKind::StringEscape, index, escape_end);
                segment = escape_end;
                index = escape_end;
                continue;
            }
            index += 1;
        }
        self.push(TokenKind::String, segment, self.line.len());
        self.pos = self.line.len();
        false
    }

    /// When the quoted scalar that started at `start` is followed by a `:`
    /// indicator, it was a mapping key: replace its tokens with one key token.
    /// Inside a flow collection a quoted key is JSON-like, so its `:` needs
    /// no blank after it (`{"a":1}`); that `:` is taken here, since `run`
    /// would read it as the start of a plain scalar.
    fn mark_key(&mut self, start: usize) {
        let end = self.pos;
        let mut next = end;
        while matches!(self.bytes.get(next), Some(b' ' | b'\t')) {
            next += 1;
        }
        if self.bytes.get(next) != Some(&b':') {
            return;
        }
        let adjacent_value = !self.is_indicator_end(next + 1);
        if adjacent_value && self.flow_depth == 0 {
            return;
        }
        let before_key = self.tokens.partition_point(|token| token.start < start);
        self.tokens.truncate(before_key);
        self.push(TokenKind::Identifier, start, end);
        if self.flow_depth == 0 {
            self.node_column = Some(start);
        }
        if adjacent_value {
            self.push(TokenKind::Delimiter, next, next + 1);
            self.pos = next + 1;
        }
    }

    /// `|` or `>` with optional indentation and chomping indicators. The
    /// content starts on the next line.
    fn block_scalar_header(&mut self, indent: usize) {
        let start = self.pos;
        let mut end = start + 1;
        while matches!(self.bytes.get(end), Some(b'0'..=b'9' | b'+' | b'-')) {
            end += 1;
        }
        self.push(TokenKind::Operator, start, end);
        self.pos = end;
        self.skip_blanks();
        if self.peek(0) == Some(b'#') {
            self.push(TokenKind::Comment, self.pos, self.line.len());
        }
        let min_indent = self.node_column.map_or(indent, |column| column + 1);
        self.block_scalar = u8::try_from(min_indent).ok();
    }

    /// An unquoted scalar: up to a `: ` mapping indicator, a ` #` comment,
    /// or (inside a flow collection) a flow indicator. Trailing blanks are
    /// not part of it.
    fn plain_scalar(&mut self) {
        let start = self.pos;
        let mut end = start;
        while let Some(&byte) = self.bytes.get(end) {
            let stops = (byte == b':' && self.is_indicator_end(end + 1))
                || (byte == b'#' && end > start && matches!(self.bytes[end - 1], b' ' | b'\t'))
                || (self.flow_depth > 0 && is_flow_indicator(byte));
            if stops {
                break;
            }
            end += 1;
        }
        if end == start {
            // Not reachable through `run`, whose arms take every indicator
            // that can stop a scalar at its first byte; step over one
            // character so the loop always advances.
            let width = self.line[start..].chars().next().map_or(1, char::len_utf8);
            self.pos = start + width;
            return;
        }
        let text_end = start + self.line[start..end].trim_end().len();
        self.pos = end;
        let text = &self.line[start..text_end];
        let mut after = end;
        while matches!(self.bytes.get(after), Some(b' ' | b'\t')) {
            after += 1;
        }
        let is_key = self.bytes.get(after) == Some(&b':') && self.is_indicator_end(after + 1);
        if is_key {
            self.push(TokenKind::Identifier, start, text_end);
            if self.flow_depth == 0 {
                self.node_column = Some(start);
            }
        } else {
            self.push(plain_value_kind(text), start, text_end);
        }
    }
}
