use super::RustTokenizer;

use crate::highlight::token::TokenKind;
use crate::highlight::tokenizer::{CommentKind, LineState, StringKind, Tokenizer};

#[test]
fn test_keywords() {
    let tokenizer = RustTokenizer::new();
    let (tokens, _) = tokenizer.tokenize_line("fn let if else match loop", LineState::Normal);

    assert_eq!(tokens.len(), 6);
    assert_eq!(tokens[0].kind, TokenKind::Keyword); // fn
    assert_eq!(tokens[1].kind, TokenKind::Keyword); // let
    assert_eq!(tokens[2].kind, TokenKind::KeywordControl); // if
    assert_eq!(tokens[3].kind, TokenKind::KeywordControl); // else
    assert_eq!(tokens[4].kind, TokenKind::KeywordControl); // match
    assert_eq!(tokens[5].kind, TokenKind::KeywordControl); // loop
}

#[test]
fn test_types() {
    let tokenizer = RustTokenizer::new();
    let (tokens, _) = tokenizer.tokenize_line("bool u8 String Option", LineState::Normal);

    assert_eq!(tokens[0].kind, TokenKind::KeywordType); // bool
    assert_eq!(tokens[1].kind, TokenKind::KeywordType); // u8
    assert_eq!(tokens[2].kind, TokenKind::KeywordType); // String
    assert_eq!(tokens[3].kind, TokenKind::KeywordType); // Option
}

#[test]
fn test_literals() {
    let tokenizer = RustTokenizer::new();
    let (tokens, _) =
        tokenizer.tokenize_line("123 0xFF 0b1010 1e-3 'a' \"hello\"", LineState::Normal);

    assert_eq!(tokens[0].kind, TokenKind::Number);
    assert_eq!(tokens[1].kind, TokenKind::Number);
    assert_eq!(tokens[2].kind, TokenKind::Number);
    assert_eq!(tokens[3].kind, TokenKind::Number);
    assert_eq!(tokens[4].kind, TokenKind::String); // 'a' char
    assert_eq!(tokens[5].kind, TokenKind::String); // "hello"
}

#[test]
fn test_comments() {
    let tokenizer = RustTokenizer::new();

    let (tokens, _) = tokenizer.tokenize_line("// line comment", LineState::Normal);
    assert_eq!(tokens[0].kind, TokenKind::Comment);

    let (tokens, _) = tokenizer.tokenize_line("/// doc comment", LineState::Normal);
    assert_eq!(tokens[0].kind, TokenKind::CommentDoc);

    let (tokens, _) = tokenizer.tokenize_line("/* block */", LineState::Normal);
    assert_eq!(tokens[0].kind, TokenKind::CommentBlock);

    let (tokens, _) = tokenizer.tokenize_line("/** doc block */", LineState::Normal);
    assert_eq!(tokens[0].kind, TokenKind::CommentDoc);
}

#[test]
fn test_nested_block_comments() {
    let tokenizer = RustTokenizer::new();

    let (tokens, state) = tokenizer.tokenize_line("/* outer /* inner", LineState::Normal);
    assert_eq!(tokens[0].kind, TokenKind::CommentBlock);
    assert_eq!(state, LineState::InComment(CommentKind::Nested(2)));

    let (tokens, state) = tokenizer.tokenize_line("still */ end */", state);
    assert_eq!(tokens[0].kind, TokenKind::CommentBlock);
    assert_eq!(state, LineState::Normal);
}

#[test]
fn test_attributes() {
    let tokenizer = RustTokenizer::new();
    let outer = "#[derive(Debug)]";
    let (tokens, state) = tokenizer.tokenize_line(outer, LineState::Normal);

    assert_eq!(state, LineState::Normal);
    assert_eq!(tokens.len(), 6);
    assert_eq!(tokens[0].kind, TokenKind::Attribute); // #[
    assert_eq!(&outer[tokens[0].range()], "#[");
    assert_eq!(tokens[1].kind, TokenKind::Identifier); // derive
    assert_eq!(&outer[tokens[1].range()], "derive");
    assert_eq!(tokens[2].kind, TokenKind::Punctuation); // (
    assert_eq!(tokens[3].kind, TokenKind::Type); // Debug
    assert_eq!(&outer[tokens[3].range()], "Debug");
    assert_eq!(tokens[4].kind, TokenKind::Punctuation); // )
    assert_eq!(tokens[5].kind, TokenKind::Punctuation); // ]

    let inner = "#![allow(dead_code)]";
    let (inner_tokens, inner_state) = tokenizer.tokenize_line(inner, LineState::Normal);
    assert_eq!(inner_state, LineState::Normal);
    assert_eq!(inner_tokens.len(), 6);
    assert_eq!(inner_tokens[0].kind, TokenKind::Attribute);
    assert_eq!(&inner[inner_tokens[0].range()], "#![");
    assert_eq!(inner_tokens[1].kind, TokenKind::Identifier);
    assert_eq!(&inner[inner_tokens[1].range()], "allow");
}

#[test]
fn test_lifetimes() {
    let tokenizer = RustTokenizer::new();
    let line = "'a 'static";
    let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

    assert_eq!(state, LineState::Normal);
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].kind, TokenKind::Lifetime);
    assert_eq!(&line[tokens[0].range()], "'a");
    assert_eq!(tokens[1].kind, TokenKind::Lifetime);
    assert_eq!(&line[tokens[1].range()], "'static");

    // Differential control: a closed char literal is tokenized as a string, not a lifetime.
    let (char_tokens, char_state) = tokenizer.tokenize_line("'a'", LineState::Normal);
    assert_eq!(char_state, LineState::Normal);
    assert_eq!(char_tokens.len(), 1);
    assert_eq!(char_tokens[0].kind, TokenKind::String);
    assert_ne!(char_tokens[0].kind, tokens[0].kind);
}

#[test]
fn test_labels_and_macro_vars() {
    let tokenizer = RustTokenizer::new();
    let line = "'label: $var";
    let (tokens, state) = tokenizer.tokenize_line(line, LineState::Normal);

    assert_eq!(state, LineState::Normal);
    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0].kind, TokenKind::Label);
    assert_eq!(&line[tokens[0].range()], "'label");
    assert_eq!(tokens[1].kind, TokenKind::Punctuation);
    assert_eq!(&line[tokens[1].range()], ":");
    assert_eq!(tokens[2].kind, TokenKind::Macro);
    assert_eq!(&line[tokens[2].range()], "$var");

    // Differential control: a bare `$` without an identifier is an operator, not a macro var.
    let (bare_tokens, bare_state) = tokenizer.tokenize_line("$", LineState::Normal);
    assert_eq!(bare_state, LineState::Normal);
    assert_eq!(bare_tokens.len(), 1);
    assert_eq!(bare_tokens[0].kind, TokenKind::Operator);
    assert_ne!(bare_tokens[0].kind, tokens[2].kind);
}

#[test]
fn test_byte_strings() {
    let tokenizer = RustTokenizer::new();
    let (tokens, _) = tokenizer.tokenize_line("b\"hi\" b'a' br#\"raw\"#", LineState::Normal);

    assert_eq!(tokens.len(), 3);
    assert_eq!(tokens[0].kind, TokenKind::String);
    assert_eq!(tokens[1].kind, TokenKind::String);
    assert_eq!(tokens[2].kind, TokenKind::String);
}

#[test]
fn test_multi_line_string() -> Result<(), &'static str> {
    let tokenizer = RustTokenizer::new();

    let open = "let x = \"start";
    let (tokens, state) = tokenizer.tokenize_line(open, LineState::Normal);
    let last = tokens
        .last()
        .ok_or("expected opening multi-line string token")?;
    assert_eq!(last.kind, TokenKind::String);
    assert_eq!(&open[last.range()], "\"start");
    assert_eq!(state, LineState::InString(StringKind::Double));

    let mid = "middle";
    let (tokens, state) = tokenizer.tokenize_line(mid, state);
    assert_eq!(tokens.len(), 1);
    assert_eq!(tokens[0].kind, TokenKind::String);
    assert_eq!(&mid[tokens[0].range()], "middle");
    assert_eq!(state, LineState::InString(StringKind::Double));

    let close = "end\";";
    let (tokens, state) = tokenizer.tokenize_line(close, state);
    assert_eq!(tokens.len(), 2);
    assert_eq!(tokens[0].kind, TokenKind::String);
    assert_eq!(&close[tokens[0].range()], "end\"");
    assert_eq!(tokens[1].kind, TokenKind::Punctuation);
    assert_eq!(&close[tokens[1].range()], ";");
    assert_eq!(state, LineState::Normal);
    Ok(())
}

#[test]
fn test_raw_string() {
    let tokenizer = RustTokenizer::new();

    let (tokens, state) = tokenizer.tokenize_line("r#\"raw string\"#", LineState::Normal);
    assert_eq!(tokens[0].kind, TokenKind::String);
    assert_eq!(state, LineState::Normal);

    let (_tokens, state) = tokenizer.tokenize_line("r##\"multi", LineState::Normal);
    assert_eq!(state, LineState::InRawString(2));

    let (_tokens, state) = tokenizer.tokenize_line("line\"##", state);
    assert_eq!(state, LineState::Normal);
}
