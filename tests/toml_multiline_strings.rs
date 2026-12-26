//! A TOML multi-line string must end at its closing triple quote.
//!
//! The tokenizer opens a multi-line string for both `"""` and `'''` and
//! carries `LineState::InString(StringKind::Triple)` to the next line. A
//! continuation line looked only for `"""`, so a `'''` string that spanned
//! lines never ended, and every later line was coloured as a string.
//! Approved tests J1-J3.

use cellblit::highlight::languages::toml::TomlTokenizer;
use cellblit::highlight::{LineState, StringKind, Token, TokenKind, Tokenizer};

/// Tokenize `lines` in order, passing each line's state to the next.
fn tokenize(lines: &[&str]) -> Vec<(Vec<Token>, LineState)> {
    let tokenizer = TomlTokenizer::new();
    let mut state = LineState::Normal;
    let mut out = Vec::new();
    for line in lines {
        let (tokens, next) = tokenizer.tokenize_line(line, state);
        out.push((tokens, next));
        state = next;
    }
    out
}

/// Assert that `b = 1` is a key and a number again, not string text.
fn assert_key_and_number(line: &str, tokens: &[Token]) {
    let at_key: Vec<_> = tokens.iter().filter(|t| t.range().contains(&0)).collect();
    assert!(!at_key.is_empty(), "no token covers `b` in {tokens:?}");
    assert!(
        at_key.iter().all(|t| t.kind != TokenKind::String),
        "`b` is string text after the string ended: {tokens:?}"
    );
    assert!(
        tokens
            .iter()
            .any(|t| t.kind == TokenKind::Number && &line[t.range()] == "1"),
        "`1` is not a number token: {tokens:?}"
    );
}

#[test]
fn literal_multiline_string_ends_at_its_closer() {
    let lines = ["a = '''", "text", "'''", "b = 1"];
    let out = tokenize(&lines);
    assert_eq!(
        out[2].1,
        LineState::Normal,
        "the ''' closer did not end the string"
    );
    assert_key_and_number(lines[3], &out[3].0);
}

#[test]
fn basic_multiline_string_still_ends_at_its_closer() {
    let lines = ["a = \"\"\"", "text", "\"\"\"", "b = 1"];
    let out = tokenize(&lines);
    assert_eq!(
        out[2].1,
        LineState::Normal,
        "the \"\"\" closer did not end the string"
    );
    assert_key_and_number(lines[3], &out[3].0);
}

#[test]
fn literal_multiline_string_keeps_double_quotes_inside() {
    let lines = ["a = '''", "say \"hi\"", "'''"];
    let out = tokenize(&lines);
    let (tokens, state) = &out[1];
    assert_eq!(
        tokens.len(),
        1,
        "a lone \" split the continuation line: {tokens:?}"
    );
    assert_eq!(tokens[0].kind, TokenKind::String);
    assert_eq!(tokens[0].range(), 0..lines[1].len());
    assert_eq!(*state, LineState::InString(StringKind::Triple));
}
