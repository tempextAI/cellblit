//! Zero-dependency, strictly linear-time `O(n)` universal lexical fallback
//! tokenizer (`name = "auto"`).
//!
//! Covers languages without a dedicated built-in tokenizer (such as Zig, SQL,
//! Nix, C/C++, Go, Java, Swift, Kotlin, Haskell, Lua, and HCL) while
//! guaranteeing bounded single-pass work per line on arbitrary input.

use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{CommentKind, LineState, StringKind, Tokenizer};

/// Universal lexical fallback tokenizer (`name = "auto"`).
///
/// Produces semantic [`TokenKind`] spans for comments (`//`, `#`, `--`, and
/// nested `/* ... */`), strings (double, single, backtick, triple-quoted, and
/// Rust raw strings), lifetimes, attributes/decorators, preprocessor
/// directives, numbers, common cross-language keywords, types, constants,
/// function names, macros, and operators in strictly `O(n)` time per line.
#[derive(Clone, Copy, Debug, Default)]
pub struct UniversalTokenizer;

impl UniversalTokenizer {
    /// Create a universal lexical fallback tokenizer.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanStep {
    NoMatch,
    Continue,
    FinishLine(LineState),
}

struct ScanCursor<'a> {
    line: &'a str,
    bytes: &'a [u8],
    pos: usize,
    prev_sig_byte: Option<u8>,
    prev_was_fn_kw: bool,
    at_line_start: bool,
    unclosed_single_quote: bool,
    tokens: Vec<Token>,
}

impl<'a> ScanCursor<'a> {
    fn new(line: &'a str, start_pos: usize, tokens: Vec<Token>) -> Self {
        Self {
            line,
            bytes: line.as_bytes(),
            pos: start_pos,
            prev_sig_byte: None,
            prev_was_fn_kw: false,
            at_line_start: start_pos == 0,
            unclosed_single_quote: false,
            tokens,
        }
    }

    fn advance_to(&mut self, next: usize, sig: Option<u8>, fn_kw: bool) {
        self.pos = next;
        self.prev_sig_byte = sig;
        self.prev_was_fn_kw = fn_kw;
        self.at_line_start = false;
    }

    fn try_comment_or_hash(&mut self) -> ScanStep {
        let i = self.pos;
        let len = self.bytes.len();
        let b = self.bytes[i];

        if b == b'/' && i + 1 < len {
            return self.scan_slash_comment(i);
        }
        if b == b'-' && is_double_dash_comment(self.bytes, i) {
            let kind = if i + 2 < len && matches!(self.bytes[i + 2], b'-' | b'!') {
                TokenKind::CommentDoc
            } else {
                TokenKind::Comment
            };
            self.tokens.push(Token::new(kind, i, len));
            return ScanStep::FinishLine(LineState::Normal);
        }
        if b == b'#' {
            return self.scan_hash_construct(i);
        }
        ScanStep::NoMatch
    }

    fn scan_slash_comment(&mut self, i: usize) -> ScanStep {
        let len = self.bytes.len();
        if self.bytes[i + 1] == b'/' {
            let kind = if i + 2 < len && matches!(self.bytes[i + 2], b'/' | b'!') {
                TokenKind::CommentDoc
            } else {
                TokenKind::Comment
            };
            self.tokens.push(Token::new(kind, i, len));
            return ScanStep::FinishLine(LineState::Normal);
        }
        if self.bytes[i + 1] != b'*' {
            return ScanStep::NoMatch;
        }
        let comment_kind = if i + 2 < len
            && matches!(self.bytes[i + 2], b'*' | b'!')
            && !(i + 3 < len && self.bytes[i + 2] == b'*' && self.bytes[i + 3] == b'/')
        {
            CommentKind::Doc
        } else {
            CommentKind::Block
        };
        let (end, next_state) = scan_block_comment(self.bytes, i + 2, comment_kind);
        self.tokens
            .push(Token::new(comment_token_kind(comment_kind), i, end));
        if next_state != LineState::Normal {
            return ScanStep::FinishLine(next_state);
        }
        self.pos = end;
        self.at_line_start = false;
        ScanStep::Continue
    }

    fn scan_hash_construct(&mut self, i: usize) -> ScanStep {
        let len = self.bytes.len();
        let is_attr = (i + 1 < len && self.bytes[i + 1] == b'[')
            || (i + 2 < len && self.bytes[i + 1] == b'!' && self.bytes[i + 2] == b'[');
        if is_attr {
            let end = scan_rust_attribute(self.bytes, i);
            self.tokens.push(Token::new(TokenKind::Attribute, i, end));
            self.advance_to(end, Some(b']'), false);
            return ScanStep::Continue;
        }
        if self.at_line_start
            && let Some(dir_end) = match_preprocessor_directive(self.bytes, i)
        {
            self.tokens.push(Token::new(TokenKind::Macro, i, dir_end));
            self.advance_to(dir_end, Some(b'#'), false);
            return ScanStep::Continue;
        }
        self.tokens.push(Token::new(TokenKind::Comment, i, len));
        ScanStep::FinishLine(LineState::Normal)
    }

    fn try_string_or_decorator(&mut self) -> ScanStep {
        let i = self.pos;
        let len = self.bytes.len();
        let b = self.bytes[i];

        if b == b'@' && i + 1 < len && is_ident_start(self.bytes[i + 1]) {
            let mut end = i + 2;
            while end < len && is_ident_continue(self.bytes[end]) {
                end += 1;
            }
            self.tokens.push(Token::new(TokenKind::Attribute, i, end));
            self.advance_to(end, Some(b'@'), false);
            return ScanStep::Continue;
        }
        if let Some((body_start, hashes)) = match_raw_string_open(self.bytes, i) {
            let (end, closed) = scan_raw_string_body(self.bytes, body_start, hashes);
            self.tokens.push(Token::new(TokenKind::String, i, end));
            if !closed {
                return ScanStep::FinishLine(LineState::InRawString(hashes));
            }
            self.advance_to(end, Some(b'"'), false);
            return ScanStep::Continue;
        }
        if b == b'"' && i + 2 < len && self.bytes[i + 1] == b'"' && self.bytes[i + 2] == b'"' {
            let (end, closed) = scan_triple_double_string(self.bytes, i + 3);
            self.tokens.push(Token::new(TokenKind::String, i, end));
            if !closed {
                return ScanStep::FinishLine(LineState::InString(StringKind::Triple));
            }
            self.advance_to(end, Some(b'"'), false);
            return ScanStep::Continue;
        }
        if b == b'"' {
            let end = scan_double_quoted_string(self.bytes, i, &mut self.tokens);
            self.advance_to(end, Some(b'"'), false);
            return ScanStep::Continue;
        }
        if b == b'`' {
            let (end, closed) = scan_backtick_string(self.bytes, i + 1, i, &mut self.tokens);
            if !closed {
                return ScanStep::FinishLine(LineState::InString(StringKind::Backtick));
            }
            self.advance_to(end, Some(b'`'), false);
            return ScanStep::Continue;
        }
        if b == b'\'' {
            let end = scan_single_quote_or_lifetime(
                self.bytes,
                i,
                self.prev_sig_byte,
                &mut self.unclosed_single_quote,
                &mut self.tokens,
            );
            self.advance_to(end, Some(b'\''), false);
            return ScanStep::Continue;
        }
        ScanStep::NoMatch
    }

    fn scan_atom(&mut self) {
        let i = self.pos;
        let len = self.bytes.len();
        let b = self.bytes[i];

        if b.is_ascii_digit() || (b == b'.' && i + 1 < len && self.bytes[i + 1].is_ascii_digit()) {
            let end = scan_number(self.bytes, i);
            self.tokens.push(Token::new(TokenKind::Number, i, end));
            self.advance_to(end, Some(b'0'), false);
            return;
        }
        if is_ident_start(b) {
            let mut end = i + 1;
            while end < len && is_ident_continue(self.bytes[end]) {
                end += 1;
            }
            let word = &self.line[i..end];
            let (kind, consumed_end, sets_fn_kw) =
                classify_identifier(self.bytes, end, word, self.prev_was_fn_kw);
            self.tokens.push(Token::new(kind, i, consumed_end));
            let sig = self.bytes.get(consumed_end.saturating_sub(1)).copied();
            self.advance_to(consumed_end, sig, sets_fn_kw);
            return;
        }
        if matches!(b, b'(' | b')' | b'[' | b']' | b'{' | b'}') {
            self.tokens
                .push(Token::new(TokenKind::Punctuation, i, i + 1));
            self.advance_to(i + 1, Some(b), false);
            return;
        }
        if matches!(b, b',' | b';' | b':' | b'.') {
            self.scan_delimiter(i, b);
            return;
        }
        if is_operator_byte(b) {
            let end = scan_operator(self.bytes, i);
            self.tokens.push(Token::new(TokenKind::Operator, i, end));
            let sig = self.bytes.get(end.saturating_sub(1)).copied();
            self.advance_to(end, sig, false);
            return;
        }
        let step = utf8_char_len(self.bytes, i);
        self.advance_to(i + step, Some(b), false);
    }

    fn scan_delimiter(&mut self, i: usize, b: u8) {
        let len = self.bytes.len();
        if b == b':' && i + 1 < len && self.bytes[i + 1] == b':' {
            self.tokens.push(Token::new(TokenKind::Operator, i, i + 2));
            self.advance_to(i + 2, Some(b':'), false);
            return;
        }
        if b == b'.' && i + 1 < len && self.bytes[i + 1] == b'.' {
            let end = if i + 2 < len && matches!(self.bytes[i + 2], b'.' | b'=') {
                i + 3
            } else {
                i + 2
            };
            self.tokens.push(Token::new(TokenKind::Operator, i, end));
            self.advance_to(end, Some(b'.'), false);
            return;
        }
        self.tokens.push(Token::new(TokenKind::Delimiter, i, i + 1));
        self.advance_to(i + 1, Some(b), false);
    }
}

fn resume_multiline_state(
    bytes: &[u8],
    state: LineState,
    tokens: &mut Vec<Token>,
) -> Result<usize, LineState> {
    match state {
        LineState::InComment(kind) => {
            let (end, next_state) = scan_block_comment(bytes, 0, kind);
            if end > 0 {
                tokens.push(Token::new(comment_token_kind(kind), 0, end));
            }
            if next_state != LineState::Normal {
                return Err(next_state);
            }
            Ok(end)
        }
        LineState::InString(StringKind::Triple) => {
            let (end, closed) = scan_triple_double_string(bytes, 0);
            if end > 0 {
                tokens.push(Token::new(TokenKind::String, 0, end));
            }
            if !closed {
                return Err(LineState::InString(StringKind::Triple));
            }
            Ok(end)
        }
        LineState::InString(StringKind::Backtick) => {
            let (end, closed) = scan_backtick_string(bytes, 0, 0, tokens);
            if !closed {
                return Err(LineState::InString(StringKind::Backtick));
            }
            Ok(end)
        }
        LineState::InRawString(hashes) => {
            let (end, closed) = scan_raw_string_body(bytes, 0, hashes);
            if end > 0 {
                tokens.push(Token::new(TokenKind::String, 0, end));
            }
            if !closed {
                return Err(LineState::InRawString(hashes));
            }
            Ok(end)
        }
        LineState::Normal | LineState::InString(_) | LineState::InHeredoc(_) => Ok(0),
    }
}

impl Tokenizer for UniversalTokenizer {
    fn name(&self) -> &'static str {
        "auto"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &[]
    }

    fn tokenize_line(&self, line: &str, state: LineState) -> (Vec<Token>, LineState) {
        let mut tokens = Vec::new();
        let start_pos = match resume_multiline_state(line.as_bytes(), state, &mut tokens) {
            Ok(pos) => pos,
            Err(still_open) => return (tokens, still_open),
        };
        let mut cursor = ScanCursor::new(line, start_pos, tokens);
        while cursor.pos < cursor.bytes.len() {
            if cursor.bytes[cursor.pos].is_ascii_whitespace() {
                cursor.pos += 1;
                continue;
            }
            match cursor.try_comment_or_hash() {
                ScanStep::FinishLine(end_state) => return (cursor.tokens, end_state),
                ScanStep::Continue => continue,
                ScanStep::NoMatch => {}
            }
            match cursor.try_string_or_decorator() {
                ScanStep::FinishLine(end_state) => return (cursor.tokens, end_state),
                ScanStep::Continue => continue,
                ScanStep::NoMatch => {}
            }
            cursor.scan_atom();
        }
        (cursor.tokens, LineState::Normal)
    }
}

fn is_double_dash_comment(bytes: &[u8], i: usize) -> bool {
    i + 1 < bytes.len()
        && bytes[i + 1] == b'-'
        && (i + 2 == bytes.len()
            || bytes[i + 2].is_ascii_whitespace()
            || matches!(bytes[i + 2], b'-' | b'!' | b'/'))
}

const fn comment_token_kind(kind: CommentKind) -> TokenKind {
    match kind {
        CommentKind::Doc => TokenKind::CommentDoc,
        CommentKind::Block | CommentKind::Nested(_) => TokenKind::CommentBlock,
    }
}

fn scan_block_comment(bytes: &[u8], start: usize, kind: CommentKind) -> (usize, LineState) {
    let mut depth: u8 = match kind {
        CommentKind::Block | CommentKind::Doc => 1,
        CommentKind::Nested(d) => d.max(1),
    };
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            depth = depth.saturating_add(1);
            i += 2;
        } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
            if depth == 0 {
                return (i, LineState::Normal);
            }
        } else {
            i += 1;
        }
    }
    let next = match (depth, kind) {
        (1, CommentKind::Doc) => LineState::InComment(CommentKind::Doc),
        (1, _) => LineState::InComment(CommentKind::Block),
        (d, _) => LineState::InComment(CommentKind::Nested(d)),
    };
    (bytes.len(), next)
}

fn scan_rust_attribute(bytes: &[u8], start: usize) -> usize {
    let mut i = if start + 1 < bytes.len() && bytes[start + 1] == b'!' {
        start + 3
    } else {
        start + 2
    };
    let mut depth = 1_u32;
    let mut in_quote = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            in_quote = b != b'"';
        } else if b == b'"' {
            in_quote = true;
        } else if b == b'[' {
            depth = depth.saturating_add(1);
        } else if b == b']' {
            depth -= 1;
            if depth == 0 {
                return i + 1;
            }
        }
        i += 1;
    }
    bytes.len()
}

fn match_preprocessor_directive(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let word_start = i;
    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        i += 1;
    }
    let directive = std::str::from_utf8(bytes.get(word_start..i)?).ok()?;
    PREPROCESSOR_DIRECTIVES.contains(&directive).then_some(i)
}

fn match_raw_string_open(bytes: &[u8], start: usize) -> Option<(usize, u8)> {
    let r_pos = if bytes[start] == b'r' {
        start
    } else if bytes[start] == b'b' && start + 1 < bytes.len() && bytes[start + 1] == b'r' {
        start + 1
    } else {
        return None;
    };
    let mut i = r_pos + 1;
    let mut hashes = 0_u8;
    while i < bytes.len() && bytes[i] == b'#' {
        hashes = hashes.checked_add(1)?;
        i += 1;
    }
    (i < bytes.len() && bytes[i] == b'"').then_some((i + 1, hashes))
}

fn scan_raw_string_body(bytes: &[u8], start: usize, hashes: u8) -> (usize, bool) {
    let need = usize::from(hashes);
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let after = i + 1;
            if after + need <= bytes.len() && bytes[after..after + need].iter().all(|&b| b == b'#')
            {
                return (after + need, true);
            }
        }
        i += 1;
    }
    (bytes.len(), false)
}

fn scan_triple_double_string(bytes: &[u8], start: usize) -> (usize, bool) {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' && i + 2 < bytes.len() && bytes[i + 1] == b'"' && bytes[i + 2] == b'"' {
            return (i + 3, true);
        }
        i += 1;
    }
    (bytes.len(), false)
}

fn scan_double_quoted_string(bytes: &[u8], start: usize, tokens: &mut Vec<Token>) -> usize {
    let mut seg_start = start;
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if i > seg_start {
                tokens.push(Token::new(TokenKind::String, seg_start, i));
            }
            let esc_end = (i + 2).min(bytes.len());
            tokens.push(Token::new(TokenKind::StringEscape, i, esc_end));
            i = esc_end;
            seg_start = i;
            continue;
        }
        if bytes[i] == b'"' {
            tokens.push(Token::new(TokenKind::String, seg_start, i + 1));
            return i + 1;
        }
        i += 1;
    }
    if bytes.len() > seg_start {
        tokens.push(Token::new(TokenKind::String, seg_start, bytes.len()));
    }
    bytes.len()
}

fn scan_backtick_string(
    bytes: &[u8],
    scan_from: usize,
    mut seg_start: usize,
    tokens: &mut Vec<Token>,
) -> (usize, bool) {
    let mut i = scan_from;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if i > seg_start {
                tokens.push(Token::new(TokenKind::String, seg_start, i));
            }
            let esc_end = (i + 2).min(bytes.len());
            tokens.push(Token::new(TokenKind::StringEscape, i, esc_end));
            i = esc_end;
            seg_start = i;
            continue;
        }
        if bytes[i] == b'`' {
            tokens.push(Token::new(TokenKind::String, seg_start, i + 1));
            return (i + 1, true);
        }
        i += 1;
    }
    if bytes.len() > seg_start {
        tokens.push(Token::new(TokenKind::String, seg_start, bytes.len()));
    }
    (bytes.len(), false)
}

fn scan_single_quote_or_lifetime(
    bytes: &[u8],
    start: usize,
    prev_sig_byte: Option<u8>,
    unclosed_single_quote: &mut bool,
    tokens: &mut Vec<Token>,
) -> usize {
    let len = bytes.len();
    if start + 3 < len && bytes[start + 1] == b'\\' && bytes[start + 3] == b'\'' {
        tokens.push(Token::new(TokenKind::String, start, start + 4));
        return start + 4;
    }
    if start + 1 < len && bytes[start + 1] != b'\'' && bytes[start + 1] != b'\\' {
        let close = start + 1 + utf8_char_len(bytes, start + 1);
        if close < len && bytes[close] == b'\'' {
            tokens.push(Token::new(TokenKind::String, start, close + 1));
            return close + 1;
        }
    }
    if start + 1 < len && is_ident_start(bytes[start + 1]) {
        let mut ident_end = start + 2;
        while ident_end < len && is_ident_continue(bytes[ident_end]) {
            ident_end += 1;
        }
        if ident_end < len && bytes[ident_end] == b'\'' {
            tokens.push(Token::new(TokenKind::String, start, ident_end + 1));
            return ident_end + 1;
        }
        let is_lifetime = matches!(prev_sig_byte, Some(b'&' | b'<' | b'+'))
            || ident_end == len
            || matches!(
                bytes[ident_end],
                b'>' | b']' | b')' | b',' | b':' | b'+' | b';'
            );
        if is_lifetime || *unclosed_single_quote {
            tokens.push(Token::new(TokenKind::Lifetime, start, ident_end));
            return ident_end;
        }
        if let Some(close) = find_closing_single_quote(bytes, ident_end) {
            tokens.push(Token::new(TokenKind::String, start, close + 1));
            return close + 1;
        }
        *unclosed_single_quote = true;
        tokens.push(Token::new(TokenKind::Lifetime, start, ident_end));
        return ident_end;
    }
    if !*unclosed_single_quote {
        if let Some(close) = find_closing_single_quote(bytes, start + 1) {
            tokens.push(Token::new(TokenKind::String, start, close + 1));
            return close + 1;
        }
        *unclosed_single_quote = true;
    }
    tokens.push(Token::new(TokenKind::Punctuation, start, start + 1));
    start + 1
}

fn find_closing_single_quote(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            i += 2;
            continue;
        }
        if bytes[i] == b'\'' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn scan_number(bytes: &[u8], start: usize) -> usize {
    let len = bytes.len();
    let mut i = start;
    if bytes[i] == b'0' && i + 1 < len {
        let base_pred: Option<fn(u8) -> bool> = match bytes[i + 1] {
            b'x' | b'X' => Some(|b| b.is_ascii_hexdigit() || b == b'_'),
            b'b' | b'B' => Some(|b| matches!(b, b'0' | b'1' | b'_')),
            b'o' | b'O' => Some(|b| matches!(b, b'0'..=b'7' | b'_')),
            _ => None,
        };
        if let Some(pred) = base_pred {
            i += 2;
            while i < len && pred(bytes[i]) {
                i += 1;
            }
            return consume_numeric_suffix(bytes, i);
        }
    }
    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    if i < len && bytes[i] == b'.' && i + 1 < len && bytes[i + 1].is_ascii_digit() {
        i += 1;
        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
    }
    if i < len && matches!(bytes[i], b'e' | b'E') {
        let mut exp = i + 1;
        if exp < len && matches!(bytes[exp], b'+' | b'-') {
            exp += 1;
        }
        if exp < len && bytes[exp].is_ascii_digit() {
            i = exp + 1;
            while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                i += 1;
            }
        }
    }
    consume_numeric_suffix(bytes, i)
}

fn consume_numeric_suffix(bytes: &[u8], mut i: usize) -> usize {
    if i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
    }
    i
}

fn classify_identifier(
    bytes: &[u8],
    end: usize,
    word: &str,
    prev_was_fn_kw: bool,
) -> (TokenKind, usize, bool) {
    if KEYWORDS_CONTROL.contains(&word) {
        return (TokenKind::KeywordControl, end, false);
    }
    if KEYWORDS_MODIFIER.contains(&word) {
        return (TokenKind::KeywordModifier, end, false);
    }
    if KEYWORDS_TYPE.contains(&word) {
        return (TokenKind::KeywordType, end, false);
    }
    if KEYWORDS_GENERAL.contains(&word) {
        let defines_fn = matches!(
            word,
            "fn" | "func" | "function" | "def" | "defn" | "sub" | "proc"
        );
        return (TokenKind::Keyword, end, defines_fn);
    }
    if matches!(word, "true" | "false" | "True" | "False" | "TRUE" | "FALSE") {
        return (TokenKind::Boolean, end, false);
    }
    if CONSTANTS.contains(&word) {
        return (TokenKind::Constant, end, false);
    }
    if end < bytes.len() && bytes[end] == b'!' && !(end + 1 < bytes.len() && bytes[end + 1] == b'=')
    {
        return (TokenKind::Macro, end + 1, false);
    }
    if prev_was_fn_kw || followed_by_call_paren(bytes, end) {
        return (TokenKind::Function, end, false);
    }
    if is_screaming_snake(word) {
        return (TokenKind::Constant, end, false);
    }
    if is_pascal_case(word) {
        return (TokenKind::Type, end, false);
    }
    (TokenKind::Identifier, end, false)
}

fn followed_by_call_paren(bytes: &[u8], mut i: usize) -> bool {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i < bytes.len() && bytes[i] == b'('
}

fn is_screaming_snake(word: &str) -> bool {
    let mut bytes = word.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    word.len() >= 2
        && first.is_ascii_uppercase()
        && bytes.all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

fn is_pascal_case(word: &str) -> bool {
    let mut bytes = word.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_uppercase() && bytes.any(|b| b.is_ascii_lowercase())
}

const fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

const fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

const fn is_operator_byte(b: u8) -> bool {
    matches!(
        b,
        b'+' | b'-'
            | b'*'
            | b'/'
            | b'%'
            | b'='
            | b'<'
            | b'>'
            | b'!'
            | b'&'
            | b'|'
            | b'^'
            | b'~'
            | b'?'
    )
}

fn scan_operator(bytes: &[u8], start: usize) -> usize {
    if start + 1 < bytes.len() {
        let pair = [bytes[start], bytes[start + 1]];
        if TWO_BYTE_OPERATORS.contains(&pair) {
            return start + 2;
        }
    }
    start + 1
}

fn utf8_char_len(bytes: &[u8], index: usize) -> usize {
    let b = bytes[index];
    let width = if b < 0x80 {
        1
    } else if b & 0xE0 == 0xC0 {
        2
    } else if b & 0xF0 == 0xE0 {
        3
    } else if b & 0xF8 == 0xF0 {
        4
    } else {
        1
    };
    width.min(bytes.len().saturating_sub(index)).max(1)
}

const TWO_BYTE_OPERATORS: &[[u8; 2]] = &[
    *b"==", *b"!=", *b"<=", *b">=", *b"&&", *b"||", *b"->", *b"=>", *b"<<", *b">>", *b"+=", *b"-=",
    *b"*=", *b"/=", *b"%=", *b"&=", *b"|=", *b"^=", *b"++", *b"--", *b"**", *b"??",
];

const PREPROCESSOR_DIRECTIVES: &[&str] = &[
    "include",
    "define",
    "ifdef",
    "ifndef",
    "if",
    "elif",
    "else",
    "endif",
    "pragma",
    "undef",
    "error",
    "warning",
    "import",
    "line",
    "region",
    "endregion",
];

const CONSTANTS: &[&str] = &[
    "null",
    "nil",
    "none",
    "None",
    "NULL",
    "NIL",
    "undefined",
    "NaN",
    "Infinity",
    "Some",
    "Ok",
    "Err",
];

const KEYWORDS_CONTROL: &[&str] = &[
    "if", "else", "elif", "elsif", "then", "fi", "match", "switch", "case", "default", "when",
    "for", "while", "loop", "do", "until", "break", "continue", "return", "yield", "await", "try",
    "catch", "except", "finally", "throw", "raise", "defer", "errdefer", "goto", "in", "where",
    "select", "begin", "end", "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE",
    "SET", "DELETE", "CREATE", "TABLE", "DROP", "ALTER", "JOIN", "LEFT", "RIGHT", "INNER", "OUTER",
    "ON", "ORDER", "GROUP", "BY", "HAVING", "LIMIT", "AND", "OR", "NOT", "IN", "AS", "DISTINCT",
    "UNION", "CASE", "WHEN", "THEN", "ELSE", "END",
];

const KEYWORDS_MODIFIER: &[&str] = &[
    "pub",
    "public",
    "private",
    "protected",
    "internal",
    "static",
    "const",
    "mut",
    "mutable",
    "async",
    "unsafe",
    "extern",
    "inline",
    "comptime",
    "volatile",
    "readonly",
    "final",
    "abstract",
    "virtual",
    "override",
    "export",
    "ref",
    "move",
    "dyn",
    "packed",
    "threadlocal",
];

const KEYWORDS_TYPE: &[&str] = &[
    "struct",
    "enum",
    "union",
    "trait",
    "interface",
    "class",
    "type",
    "typedef",
    "record",
    "protocol",
    "object",
    "impl",
    "extends",
    "implements",
    "void",
    "bool",
    "char",
    "str",
    "string",
    "int",
    "uint",
    "float",
    "double",
    "byte",
    "i8",
    "i16",
    "i32",
    "i64",
    "i128",
    "isize",
    "u8",
    "u16",
    "u32",
    "u64",
    "u128",
    "usize",
    "f16",
    "f32",
    "f64",
    "anytype",
    "never",
    "unknown",
    "any",
    "self",
    "Self",
    "INTEGER",
    "TEXT",
    "VARCHAR",
    "BOOLEAN",
    "TIMESTAMP",
    "BIGINT",
    "FLOAT",
    "NUMERIC",
];

const KEYWORDS_GENERAL: &[&str] = &[
    "fn",
    "func",
    "function",
    "def",
    "defn",
    "sub",
    "proc",
    "let",
    "var",
    "val",
    "auto",
    "local",
    "import",
    "use",
    "include",
    "require",
    "package",
    "module",
    "mod",
    "namespace",
    "using",
    "from",
    "as",
    "with",
    "new",
    "delete",
    "sizeof",
    "typeof",
    "alignof",
    "and",
    "or",
    "not",
    "is",
    "xor",
    "lambda",
    "rec",
    "inherit",
];
