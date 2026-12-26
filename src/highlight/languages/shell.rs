//! Tokenizer for shell scripts (`sh`, `bash`, `zsh`, `ksh`) and for shell
//! sessions (`console`).
//!
//! Token kinds:
//!
//! - [`TokenKind::Function`]: the command name (`cargo`, `./run.sh`).
//! - [`TokenKind::KeywordControl`]: `if`, `then`, `for`, `do`, `case`,
//!   `return`, and the other reserved words of control flow.
//! - [`TokenKind::Keyword`]: `function`, `time`, and the declaration
//!   builtins `export`, `local`, `declare`, `typeset`, `readonly`, `unset`.
//! - [`TokenKind::Identifier`]: `$name`, `${name}`, `$1`, and assigned names.
//! - [`TokenKind::String`]: quoted text and here-document bodies.
//! - [`TokenKind::StringEscape`]: `\$` in double quotes, `\n` in `$'...'`.
//! - [`TokenKind::Operator`]: pipes, lists, redirections, the `=` of an
//!   assignment, and `<<`, `<`, `&&`, and the like inside `$((`...`))` and
//!   `((`...`))`, where they are arithmetic, not here-documents.
//! - [`TokenKind::Punctuation`]: `$(`, `(`, `[[`, `{`, and a session prompt.
//! - [`TokenKind::Label`]: a here-document delimiter (`EOF`).
//! - [`TokenKind::Number`]: numeric arguments and file descriptors (`2>`).
//! - [`TokenKind::Comment`]: `# comment`.
//!
//! Options (`-f`, `--release`) and other arguments are left unstyled.
//!
//! Two constructs continue across lines. A single- or double-quoted string
//! left open carries [`LineState::InString`]. A here-document carries
//! [`LineState::InHeredoc`] with [`HeredocKind::ShellDelimiter`], a key made
//! from its delimiter after quote removal (`EOF`, `'EOF'`, `"EOF"`, `\EOF`,
//! and `E"OF"` all give `EOF`), and its body ends only at a line that holds
//! that delimiter, with any blanks around it. When one line opens several
//! here-documents, their bodies run to the delimiter of the last one and are
//! drawn as one body. A `$(`...`)` substitution, a `\` line continuation,
//! and a quote opened inside a double-quoted string are not tracked across
//! lines, so the words on a continued line can be drawn as a command (an
//! option such as `--release` never is). In a `case` pattern list such as
//! `start|stop)`, the first pattern is drawn as a command.
//!
//! The session variant reads a transcript: a line that starts with a prompt
//! (`$ `, `% `, `user@host:~$ `) is a command, and a line inside an open
//! string or here-document continues it. Every other line is program output:
//! a line that starts with `#` is drawn as a comment (it is a comment or a
//! command after a root prompt, and either reads well that way), and the
//! rest are left unstyled. On a continuing line, a continuation prompt as an
//! interactive shell prints it (`> `, or zsh's `heredoc> ` and `dquote> `)
//! is drawn as a prompt and is not part of the string or of the delimiter
//! that ends the here-document. A continuing line that starts with a primary
//! prompt ends the open string or here-document instead and is read as a new
//! command: the shell dropped the construct, as it does when the user
//! presses Ctrl-C at the continuation prompt. A line that continues a command
//! after a `\` or an open `if` is not tracked and reads as output.

mod scan;

use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{HeredocKind, LineState, StringKind, Tokenizer};
use scan::Scan;

/// Tokenizer for shell scripts (`Shell`: `sh`, `bash`, `zsh`, `ksh`) or for
/// shell session transcripts (`ShellSession`: `sh-session`). The
/// constructor chooses the mode.
pub struct ShellTokenizer {
    session: bool,
}

impl Default for ShellTokenizer {
    fn default() -> Self {
        Self::new()
    }
}

impl ShellTokenizer {
    /// A tokenizer for shell scripts.
    #[must_use]
    pub fn new() -> Self {
        Self { session: false }
    }

    /// A tokenizer for shell session transcripts: prompted command lines
    /// and the output they print.
    #[must_use]
    pub fn session() -> Self {
        Self { session: true }
    }
}

impl Tokenizer for ShellTokenizer {
    fn name(&self) -> &'static str {
        if self.session {
            "ShellSession"
        } else {
            "Shell"
        }
    }

    fn extensions(&self) -> &'static [&'static str] {
        if self.session {
            &["sh-session"]
        } else {
            &["sh", "bash", "zsh", "ksh"]
        }
    }

    fn tokenize_line(&self, line: &str, mut state: LineState) -> (Vec<Token>, LineState) {
        let mut scan = Scan::new(line);
        let continues = matches!(
            state,
            LineState::InHeredoc(_) | LineState::InString(StringKind::Double | StringKind::Single)
        );
        if self.session && continues {
            if let Some(end) = continuation_prompt_end(line) {
                scan.push(TokenKind::Punctuation, 0, line[..end].trim_end().len());
                scan.pos = end;
            } else if prompt_end(line).is_some() {
                // The shell dropped the open string or here-document (Ctrl-C
                // at the continuation prompt); this line is a new command.
                state = LineState::Normal;
            }
        }
        let from = scan.pos;
        match state {
            LineState::InHeredoc(kind) => return heredoc_line(scan, line, from, kind),
            LineState::InString(StringKind::Double) => {
                if !scan.double_body(from, from) {
                    return (scan.tokens, state);
                }
                scan.command_pos = false;
            }
            LineState::InString(StringKind::Single) => {
                if !scan.single_body(from, from) {
                    return (scan.tokens, state);
                }
                scan.command_pos = false;
            }
            _ if self.session => {
                let Some(end) = prompt_end(line) else {
                    return (session_output_line(line), LineState::Normal);
                };
                scan.push(TokenKind::Punctuation, 0, line[..end].trim_end().len());
                scan.pos = end;
            }
            _ => {}
        }
        scan.run()
    }
}

/// A session line with no prompt: program output, left unstyled, or a `#`
/// line, drawn as a comment (see the module documentation).
fn session_output_line(line: &str) -> Vec<Token> {
    if line.starts_with('#') {
        vec![Token::new(TokenKind::Comment, 0, line.len())]
    } else {
        Vec::new()
    }
}

/// One line of a here-document body from byte `from`, after any
/// continuation prompt `scan` already holds: a string, or the delimiter that
/// ends the body. With [`HeredocKind::ShellDelimiter`] only the line that
/// holds the delimiter ends it; a state made elsewhere with another kind
/// ends at the first line that is a single upper-case word.
fn heredoc_line(
    mut scan: Scan<'_>,
    line: &str,
    from: usize,
    kind: HeredocKind,
) -> (Vec<Token>, LineState) {
    let body = &line[from..];
    let word = body.trim();
    let ends = match kind {
        HeredocKind::ShellDelimiter(key) => DelimiterKey::of(word.as_bytes()) == key,
        HeredocKind::Shell | HeredocKind::Ruby => is_heredoc_word(word),
    };
    if ends {
        let start = from + (body.len() - body.trim_start().len());
        scan.push(TokenKind::Label, start, start + word.len());
        return (scan.tokens, LineState::Normal);
    }
    scan.push(TokenKind::String, from, line.len());
    (scan.tokens, LineState::InHeredoc(kind))
}

/// The key of a here-document delimiter in [`HeredocKind::ShellDelimiter`]:
/// the 32-bit FNV-1a hash of the delimiter text, fed in pieces as quote
/// removal yields them.
#[derive(Clone, Copy)]
struct DelimiterKey(u32);

impl DelimiterKey {
    const fn new() -> Self {
        Self(0x811c_9dc5)
    }

    fn feed(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u32::from(byte)).wrapping_mul(0x0100_0193);
        }
    }

    fn of(bytes: &[u8]) -> u32 {
        let mut key = Self::new();
        key.feed(bytes);
        key.0
    }
}

/// Byte offset just past a continuation prompt (PS2) and the space after
/// it, or `None` when the line does not start with one. Accepted prompts:
/// `>` alone, as bash and sh print it, and lower-case words before the `>`,
/// as zsh prints it (`heredoc>`, `dquote>`, `cmdsubst quote>`).
fn continuation_prompt_end(line: &str) -> Option<usize> {
    let at = line.find('>')?;
    let words = &line[..at];
    let is_prompt = words.is_empty()
        || (!words.starts_with(' ')
            && !words.ends_with(' ')
            && words.bytes().all(|b| b.is_ascii_lowercase() || b == b' '));
    let after = &line[at + 1..];
    (is_prompt && (after.is_empty() || after.starts_with(' ')))
        .then_some(at + 1 + usize::from(!after.is_empty()))
}

/// The line that ends a here-document whose delimiter is not known
/// ([`HeredocKind::Shell`]): upper-case letters, digits, and underscores,
/// starting with a letter or underscore and holding at least one letter.
fn is_heredoc_word(word: &str) -> bool {
    word.bytes()
        .next()
        .is_some_and(|b| b.is_ascii_uppercase() || b == b'_')
        && word.bytes().any(|b| b.is_ascii_uppercase())
        && word
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Byte offset just past a session prompt and the space after it, or `None`
/// when the line does not start with a prompt. Accepted prompts, each
/// optionally after a `(venv) ` prefix: `$`, `%`, `❯`, or `➜` alone or
/// followed by a space; the oh-my-zsh default `➜  dir git:(main) ✗ `;
/// `user@host:~/dir$ `; and `[user@host dir]$ `.
fn prompt_end(line: &str) -> Option<usize> {
    let offset = if line.starts_with('(') {
        line.find(") ").map_or(0, |at| at + 2)
    } else {
        0
    };
    let rest = &line[offset..];
    if let Some(after) = rest.strip_prefix('➜')
        && let Some(len) = oh_my_zsh_prompt_len(after)
    {
        return Some(offset + '➜'.len_utf8() + len);
    }
    for marker in ["$", "%", "❯", "➜"] {
        if let Some(after) = rest.strip_prefix(marker)
            && (after.is_empty() || after.starts_with(' '))
        {
            return Some(offset + marker.len() + usize::from(!after.is_empty()));
        }
    }
    if rest.starts_with('[') {
        return ["]$ ", "]# ", "]% "]
            .iter()
            .find_map(|close| rest.find(close).map(|at| offset + at + close.len()));
    }
    let word = rest.split(' ').next()?;
    let is_prompt = word.len() > 1
        && rest.len() > word.len()
        && word.ends_with(['$', '#', '%'])
        && word.contains(['@', ':']);
    is_prompt.then_some(offset + word.len() + 1)
}

/// Length of the rest of the oh-my-zsh default prompt after its `➜`: two
/// spaces, the directory, an optional ` git:(branch)` and ` ✗`, and the
/// space before the command. `None` when `after` does not have that shape.
fn oh_my_zsh_prompt_len(after: &str) -> Option<usize> {
    let rest = after.strip_prefix("  ")?;
    let mut tail = &rest[rest.find(' ')?..];
    if let Some(git) = tail.strip_prefix(" git:(") {
        tail = &git[git.find(')')? + 1..];
    }
    tail = tail.strip_prefix(" ✗").unwrap_or(tail);
    let command = tail.strip_prefix(' ')?;
    Some(after.len() - command.len())
}
