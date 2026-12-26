//! The line scanner behind [`super::ShellTokenizer`]: words, quotes,
//! expansions, operators, and the command position they move through.

use super::DelimiterKey;
use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{HeredocKind, LineState, StringKind};

fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

/// Bytes that end a shell word without being part of it.
fn is_meta(byte: u8) -> bool {
    matches!(byte, b'|' | b'&' | b';' | b'(' | b')' | b'<' | b'>')
}

/// What the scanner does after an operator.
#[derive(Clone, Copy)]
enum After {
    /// A new command starts.
    Command,
    /// A redirection target follows.
    Target,
    /// A `case` pattern follows `;;`.
    Pattern,
    /// A here-document delimiter follows `<<`.
    Heredoc,
    /// A command starts inside `<(` or `>(`.
    Substitution,
}

/// Operators, longest first so that `<<-` wins over `<<` and `<`.
const OPERATORS: &[(&str, After)] = &[
    ("<<<", After::Target),
    ("<<-", After::Heredoc),
    ("&>>", After::Target),
    (";;&", After::Pattern),
    ("<<", After::Heredoc),
    ("&&", After::Command),
    ("||", After::Command),
    ("|&", After::Command),
    (";;", After::Pattern),
    (";&", After::Pattern),
    ("&>", After::Target),
    (">>", After::Target),
    (">&", After::Target),
    ("<&", After::Target),
    (">|", After::Target),
    ("<>", After::Target),
    ("<(", After::Substitution),
    (">(", After::Substitution),
    ("|", After::Command),
    ("&", After::Command),
    (";", After::Command),
    (">", After::Target),
    ("<", After::Target),
];

/// The part a word plays in its command.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    /// The rest of a word already started, such as `"x"` in `--name="x"`.
    Continuation,
    /// The word after a redirection operator.
    Target,
    /// The first word of a command.
    Command,
    /// Any other word.
    Argument,
}

/// Scanner over one line.
///
/// Every stopping point is an ASCII byte or the end of the line, so every
/// token boundary falls on a character boundary.
pub(super) struct Scan<'a> {
    line: &'a str,
    bytes: &'a [u8],
    pub(super) pos: usize,
    pub(super) tokens: Vec<Token>,
    /// The next word names a command.
    pub(super) command_pos: bool,
    /// The next word is the target of a redirection.
    redirect_target: bool,
    /// Inside `export`, `local`, and the like: `NAME=value` arguments.
    declaration: bool,
    /// The next word is the variable of a `for` or `select` loop.
    loop_variable: bool,
    /// An `in` keyword may follow (`for`, `select`, `case`).
    pending_in: bool,
    /// The next word is the name after `function`.
    function_name: bool,
    /// Inside a backtick command substitution.
    in_backtick: bool,
    /// Parentheses opened and not yet closed on this line: `$(`, `<(`,
    /// subshells, groups, and arrays. A `)` with none open ends a `case`
    /// pattern.
    open_parens: usize,
    /// Inside `$((` or `((`: the value of `open_parens` just after the
    /// outermost arithmetic opened. The arithmetic ends when a `)` takes
    /// `open_parens` below it. In arithmetic, `<<`, `<`, `&&`, and `;` are
    /// operators on numbers, not here-documents, redirections, or command
    /// separators.
    arithmetic: Option<usize>,
    /// The delimiter key of the last here-document opened on this line; its
    /// body starts on the next. The bodies of several here-documents follow
    /// one another, so the last delimiter ends them all.
    heredoc: Option<u32>,
}

impl<'a> Scan<'a> {
    pub(super) fn new(line: &'a str) -> Self {
        Self {
            line,
            bytes: line.as_bytes(),
            pos: 0,
            tokens: Vec::new(),
            command_pos: true,
            redirect_target: false,
            declaration: false,
            loop_variable: false,
            pending_in: false,
            function_name: false,
            in_backtick: false,
            open_parens: 0,
            arithmetic: None,
            heredoc: None,
        }
    }

    pub(super) fn push(&mut self, kind: TokenKind, start: usize, end: usize) {
        if start < end {
            self.tokens.push(Token::new(kind, start, end));
        }
    }

    fn peek(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn skip_blanks(&mut self) {
        while self.peek(0).is_some_and(is_blank) {
            self.pos += 1;
        }
    }

    /// Byte length of the character at `index`, or zero at the end.
    fn char_width(&self, index: usize) -> usize {
        self.line
            .get(index..)
            .and_then(|rest| rest.chars().next())
            .map_or(0, char::len_utf8)
    }

    fn is_word_start(&self, index: usize) -> bool {
        index == 0 || {
            let before = self.bytes[index - 1];
            is_blank(before) || is_meta(before) || before == b'`'
        }
    }

    /// Start a new command: the next word names a command again.
    fn separator(&mut self) {
        self.command_pos = true;
        self.redirect_target = false;
        self.declaration = false;
        self.loop_variable = false;
        self.pending_in = false;
        self.function_name = false;
    }

    /// The role of the word piece that starts at `start`, consuming the
    /// command position or redirection it fills.
    fn begin_piece(&mut self, start: usize) -> Role {
        if !self.is_word_start(start) {
            return Role::Continuation;
        }
        if self.redirect_target {
            self.redirect_target = false;
            return Role::Target;
        }
        if self.command_pos {
            self.command_pos = false;
            return Role::Command;
        }
        Role::Argument
    }

    /// Tokenize from `pos` to the end of the line.
    pub(super) fn run(mut self) -> (Vec<Token>, LineState) {
        loop {
            self.skip_blanks();
            let Some(byte) = self.peek(0) else {
                break;
            };
            let start = self.pos;
            let open = match byte {
                b'#' if self.is_word_start(start) => {
                    self.push(TokenKind::Comment, start, self.line.len());
                    break;
                }
                b'\'' | b'"' => self.quoted(byte),
                b'$' => self.dollar(),
                b'`' => {
                    self.push(TokenKind::Punctuation, start, start + 1);
                    self.pos += 1;
                    self.in_backtick = !self.in_backtick;
                    if self.in_backtick {
                        self.separator();
                    } else {
                        self.command_pos = false;
                    }
                    None
                }
                b'(' => {
                    self.open_paren();
                    None
                }
                b')' => {
                    self.push(TokenKind::Punctuation, start, start + 1);
                    self.pos += 1;
                    if self.open_parens > 0 {
                        self.open_parens -= 1;
                        self.command_pos = false;
                        if self
                            .arithmetic
                            .is_some_and(|floor| self.open_parens < floor)
                        {
                            self.arithmetic = None;
                        }
                    } else {
                        // The `)` that closes a `case` pattern; a command follows.
                        self.separator();
                    }
                    None
                }
                b'|' | b'&' | b';' | b'<' | b'>' => {
                    self.operator();
                    None
                }
                _ => {
                    self.word();
                    None
                }
            };
            if let Some(state) = open {
                return (self.tokens, state);
            }
        }
        let state = self.heredoc.map_or(LineState::Normal, |key| {
            LineState::InHeredoc(HeredocKind::ShellDelimiter(key))
        });
        (self.tokens, state)
    }

    /// A quoted string at `pos`. Returns the state to carry when it is still
    /// open at the end of the line.
    fn quoted(&mut self, quote: u8) -> Option<LineState> {
        let start = self.pos;
        self.begin_piece(start);
        if quote == b'"' {
            (!self.double_body(start, start + 1)).then_some(LineState::InString(StringKind::Double))
        } else {
            (!self.single_body(start, start + 1)).then_some(LineState::InString(StringKind::Single))
        }
    }

    /// A single-quoted body from `from`, with its token starting at
    /// `token_start`. Nothing is special inside but the closing quote.
    /// Returns whether the quote closed on this line.
    pub(super) fn single_body(&mut self, token_start: usize, from: usize) -> bool {
        let close = self.line[from..].find('\'').map(|at| from + at + 1);
        let end = close.unwrap_or(self.line.len());
        self.push(TokenKind::String, token_start, end);
        self.pos = end;
        close.is_some()
    }

    /// A double-quoted body from `from`, with its first token starting at
    /// `token_start`. Expansions inside are drawn as variables. Returns
    /// whether the quote closed on this line.
    pub(super) fn double_body(&mut self, token_start: usize, from: usize) -> bool {
        let mut segment = token_start;
        let mut index = from;
        while let Some(&byte) = self.bytes.get(index) {
            match byte {
                b'"' => {
                    self.push(TokenKind::String, segment, index + 1);
                    self.pos = index + 1;
                    return true;
                }
                b'\\' => {
                    let next = self.bytes.get(index + 1).copied();
                    if next.is_none_or(|b| matches!(b, b'$' | b'`' | b'"' | b'\\')) {
                        let end = (index + 2).min(self.line.len());
                        self.push(TokenKind::String, segment, index);
                        self.push(TokenKind::StringEscape, index, end);
                        segment = end;
                        index = end;
                    } else {
                        index += 1;
                    }
                }
                b'$' => {
                    let end = self.expansion_end(index);
                    if end > index + 1 {
                        self.push(TokenKind::String, segment, index);
                        self.push(TokenKind::Identifier, index, end);
                        segment = end;
                        index = end;
                    } else {
                        index += 1;
                    }
                }
                _ => index += 1,
            }
        }
        self.push(TokenKind::String, segment, self.line.len());
        self.pos = self.line.len();
        false
    }

    /// A `$'...'` body from `from`: backslash escapes any character.
    /// Returns whether the quote closed on this line.
    fn ansi_c_body(&mut self, token_start: usize, from: usize) -> bool {
        let mut segment = token_start;
        let mut index = from;
        while let Some(&byte) = self.bytes.get(index) {
            if byte == b'\'' {
                self.push(TokenKind::String, segment, index + 1);
                self.pos = index + 1;
                return true;
            }
            if byte == b'\\' {
                let end = index + 1 + self.char_width(index + 1);
                self.push(TokenKind::String, segment, index);
                self.push(TokenKind::StringEscape, index, end);
                segment = end;
                index = end;
                continue;
            }
            index += 1;
        }
        self.push(TokenKind::String, segment, self.line.len());
        self.pos = self.line.len();
        false
    }

    /// End of a parameter expansion that starts with the `$` at `index`:
    /// `${...}`, `$name`, or a special parameter such as `$1` or `$?`. A
    /// lone `$` ends right after itself.
    fn expansion_end(&self, index: usize) -> usize {
        let after = index + 1;
        match self.bytes.get(after).copied() {
            Some(b'{') => {
                let mut depth = 0usize;
                let mut at = after;
                while let Some(&byte) = self.bytes.get(at) {
                    if byte == b'{' {
                        depth += 1;
                    } else if byte == b'}' {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            return at + 1;
                        }
                    }
                    at += 1;
                }
                self.line.len()
            }
            Some(byte) if byte.is_ascii_alphabetic() || byte == b'_' => {
                let mut at = after + 1;
                while self
                    .bytes
                    .get(at)
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    at += 1;
                }
                at
            }
            Some(byte)
                if byte.is_ascii_digit()
                    || matches!(byte, b'@' | b'*' | b'#' | b'?' | b'$' | b'!' | b'-') =>
            {
                after + 1
            }
            _ => after,
        }
    }

    /// Everything that starts with `$` outside quotes.
    fn dollar(&mut self) -> Option<LineState> {
        let start = self.pos;
        self.begin_piece(start);
        match self.peek(1) {
            Some(b'\'') => (!self.ansi_c_body(start, start + 2))
                .then_some(LineState::InString(StringKind::Single)),
            Some(b'"') => (!self.double_body(start, start + 2))
                .then_some(LineState::InString(StringKind::Double)),
            Some(b'(') => {
                let arithmetic = self.peek(2) == Some(b'(');
                let end = start + if arithmetic { 3 } else { 2 };
                self.push(TokenKind::Punctuation, start, end);
                self.pos = end;
                self.open_parens += if arithmetic { 2 } else { 1 };
                if arithmetic {
                    self.begin_arithmetic();
                } else {
                    self.separator();
                }
                None
            }
            _ => {
                let end = self.expansion_end(start);
                if end > start + 1 {
                    self.push(TokenKind::Identifier, start, end);
                }
                self.pos = end;
                None
            }
        }
    }

    /// `(` opens a subshell or group, `((` an arithmetic command, and `(`
    /// right after `=` an array value. Inside arithmetic, `(` groups terms.
    fn open_paren(&mut self) {
        let start = self.pos;
        let array = start > 0 && self.bytes[start - 1] == b'=';
        let arithmetic = !array && self.peek(1) == Some(b'(');
        let end = start + if arithmetic { 2 } else { 1 };
        self.push(TokenKind::Punctuation, start, end);
        self.pos = end;
        // One or two `(` bytes were taken.
        self.open_parens += end - start;
        if arithmetic {
            self.begin_arithmetic();
        } else if array || self.arithmetic.is_some() {
            self.command_pos = false;
        } else {
            self.separator();
        }
    }

    /// Enter arithmetic after `$((` or `((`, whose two `(` bytes
    /// `open_parens` already counts. Nested arithmetic keeps the outer
    /// floor.
    fn begin_arithmetic(&mut self) {
        if self.arithmetic.is_none() {
            self.arithmetic = Some(self.open_parens);
        }
        self.command_pos = false;
    }

    fn operator(&mut self) {
        let start = self.pos;
        let rest = &self.line[start..];
        if self.arithmetic.is_some() {
            // `<<`, `>=`, `&&`, `|=`, or the `;` of `for ((;;))`: one
            // operator token, with no effect on the command. A `(` is left
            // for `open_paren` so that the parentheses stay counted.
            let run = rest
                .bytes()
                .take_while(|b| matches!(b, b'<' | b'>' | b'|' | b'&' | b';'))
                .count();
            let end = start + run + usize::from(self.bytes.get(start + run) == Some(&b'='));
            self.push(TokenKind::Operator, start, end);
            self.pos = end;
            return;
        }
        let Some(&(text, after)) = OPERATORS.iter().find(|(text, _)| rest.starts_with(*text))
        else {
            self.pos += 1;
            return;
        };
        let end = start + text.len();
        self.pos = end;
        match after {
            After::Command => {
                self.push(TokenKind::Operator, start, end);
                self.separator();
            }
            After::Pattern => {
                self.push(TokenKind::Operator, start, end);
                self.separator();
                self.command_pos = false;
            }
            After::Target => {
                self.push(TokenKind::Operator, start, end);
                self.redirect_target = true;
            }
            After::Substitution => {
                self.push(TokenKind::Punctuation, start, end);
                self.open_parens += 1;
                self.separator();
            }
            After::Heredoc => {
                self.push(TokenKind::Operator, start, end);
                self.heredoc_delimiter();
            }
        }
    }

    /// The delimiter word after `<<` or `<<-`, drawn as a label. Quote
    /// removal gives the text of the line that ends the body, so `EOF`,
    /// `'EOF'`, `"EOF"`, `\EOF`, and `E"OF"` all end at `EOF`. No word, or a
    /// quote left open at the end of the line, opens no body.
    fn heredoc_delimiter(&mut self) {
        self.skip_blanks();
        let start = self.pos;
        let mut key = DelimiterKey::new();
        let mut end = start;
        let mut closed = true;
        while let Some(&byte) = self.bytes.get(end) {
            match byte {
                b'\\' => {
                    // The escaped character, or nothing at the end of the line.
                    let next = end + 1 + self.char_width(end + 1);
                    key.feed(self.bytes.get(end + 1..next).unwrap_or_default());
                    end = next;
                }
                b'\'' | b'"' => {
                    let body = end + 1;
                    let rest = self.bytes.get(body..).unwrap_or_default();
                    let Some(len) = rest.iter().position(|&b| b == byte) else {
                        end = self.bytes.len();
                        closed = false;
                        break;
                    };
                    key.feed(rest.get(..len).unwrap_or_default());
                    end = body + len + 1;
                }
                _ if is_blank(byte) || is_meta(byte) => break,
                _ => {
                    let next = end + self.char_width(end).max(1);
                    key.feed(self.bytes.get(end..next).unwrap_or_default());
                    end = next;
                }
            }
        }
        self.push(TokenKind::Label, start, end);
        self.pos = end;
        if closed && end > start {
            self.heredoc = Some(key.0);
        }
    }

    /// An unquoted word piece: up to a blank, an operator, a quote, a `$`,
    /// or a backtick. A backslash takes the next character with it.
    fn word(&mut self) {
        let start = self.pos;
        let mut end = start;
        while let Some(&byte) = self.bytes.get(end) {
            if byte == b'\\' {
                end += 1 + self.char_width(end + 1);
                continue;
            }
            if is_blank(byte) || is_meta(byte) || matches!(byte, b'\'' | b'"' | b'$' | b'`') {
                break;
            }
            end += 1;
        }
        if end == start {
            // Not reachable through `run`, whose arms take every byte that
            // stops a word; step over one character so the loop advances.
            self.pos = start + self.char_width(start).max(1);
            return;
        }
        self.pos = end;
        let text = &self.line[start..end];
        let next = self.bytes.get(end).copied();
        let digits = text.bytes().all(|b| b.is_ascii_digit());
        if digits && matches!(next, Some(b'<' | b'>')) {
            // A file descriptor, as in `2>&1`.
            self.push(TokenKind::Number, start, end);
            return;
        }
        let whole = next.is_none_or(|b| is_blank(b) || is_meta(b));
        match self.begin_piece(start) {
            Role::Continuation => {}
            Role::Target => {
                if digits {
                    self.push(TokenKind::Number, start, end);
                }
            }
            Role::Command => self.command_word(start, end, whole),
            Role::Argument => self.argument_word(start, end, whole),
        }
    }

    /// Length of `NAME=` or `NAME+=` at the start of `text`, and the length
    /// of `NAME`.
    fn assignment(text: &str) -> Option<(usize, usize)> {
        let name_len = text
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        let starts_name = text
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_');
        if !starts_name {
            return None;
        }
        let rest = &text[name_len..];
        if rest.starts_with('=') {
            Some((name_len, name_len + 1))
        } else if rest.starts_with("+=") {
            Some((name_len, name_len + 2))
        } else {
            None
        }
    }

    /// Draw `NAME=value`: the name, the operator, and a numeric value.
    fn push_assignment(&mut self, start: usize, end: usize, name_len: usize, op_end: usize) {
        self.push(TokenKind::Identifier, start, start + name_len);
        self.push(TokenKind::Operator, start + name_len, start + op_end);
        let value = &self.line[start + op_end..end];
        if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) {
            self.push(TokenKind::Number, start + op_end, end);
        }
    }

    fn command_word(&mut self, start: usize, end: usize, whole: bool) {
        let text = &self.line[start..end];
        if let Some((name_len, op_end)) = Self::assignment(text) {
            self.push_assignment(start, end, name_len, op_end);
            // A command may follow the assignment: `LANG=C sort`.
            self.command_pos = true;
            return;
        }
        if whole && self.command_keyword(start, end) {
            return;
        }
        if text.starts_with('-') {
            // An option on a continued line is never a command name.
            return;
        }
        if self.bytes.get(end) == Some(&b')') && self.open_parens == 0 {
            // A `case` pattern such as `start)`.
            return;
        }
        self.push(TokenKind::Function, start, end);
    }

    /// Reserved words and declaration builtins in command position. Returns
    /// whether the word was one.
    fn command_keyword(&mut self, start: usize, end: usize) -> bool {
        let kind = match &self.line[start..end] {
            "[" | "[[" | "]" | "]]" | "}" => TokenKind::Punctuation,
            "{" => {
                self.separator();
                TokenKind::Punctuation
            }
            "!" => {
                self.command_pos = true;
                TokenKind::Operator
            }
            "if" | "then" | "else" | "elif" | "while" | "until" | "do" => {
                self.separator();
                TokenKind::KeywordControl
            }
            "fi" | "done" | "esac" | "break" | "continue" | "return" | "exit" => {
                TokenKind::KeywordControl
            }
            "for" | "select" => {
                self.loop_variable = true;
                self.pending_in = true;
                TokenKind::KeywordControl
            }
            "case" => {
                self.pending_in = true;
                TokenKind::KeywordControl
            }
            "function" => {
                self.function_name = true;
                TokenKind::Keyword
            }
            "time" | "coproc" => {
                self.command_pos = true;
                TokenKind::Keyword
            }
            "export" | "local" | "declare" | "typeset" | "readonly" | "unset" => {
                self.declaration = true;
                TokenKind::Keyword
            }
            _ => return false,
        };
        self.push(kind, start, end);
        true
    }

    fn argument_word(&mut self, start: usize, end: usize, whole: bool) {
        let text = &self.line[start..end];
        if self.function_name {
            self.function_name = false;
            self.push(TokenKind::Function, start, end);
        } else if self.loop_variable {
            self.loop_variable = false;
            self.push(TokenKind::Identifier, start, end);
        } else if self.pending_in && whole && text == "in" {
            self.pending_in = false;
            self.push(TokenKind::KeywordControl, start, end);
        } else if self.declaration && !text.starts_with('-') {
            // A bare name (`export PATH`) is drawn as a name with no operator.
            let (name_len, op_end) = Self::assignment(text).unwrap_or((text.len(), text.len()));
            self.push_assignment(start, end, name_len, op_end);
        } else if whole && matches!(text, "]" | "]]") {
            self.push(TokenKind::Punctuation, start, end);
        } else if whole && text == "{" {
            // The body of `name() {` or `function name {`: a command follows.
            self.push(TokenKind::Punctuation, start, end);
            self.separator();
        } else if whole && text.bytes().all(|b| b.is_ascii_digit()) {
            self.push(TokenKind::Number, start, end);
        }
    }
}
