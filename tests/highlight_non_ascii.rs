//! Non-ASCII identifiers must not abort the process.
//!
//! Every word tokenizer accepted `char::is_alphabetic` — true for `é`, `π`,
//! and CJK — while advancing the end index by one *byte*, so the resulting
//! slice landed inside a character and panicked. The release profile sets
//! `panic = "abort"`, so that killed the process with the terminal in raw
//! mode, and markdown is a default feature: one accented word inside a fenced
//! code block was enough.

use cellblit::highlight::languages::javascript::JavaScriptTokenizer;
use cellblit::highlight::languages::python::PythonTokenizer;
use cellblit::highlight::languages::rust::RustTokenizer;
use cellblit::highlight::tokenizer::{LineState, Tokenizer};

/// Accented Latin, Greek, CJK, and an emoji that is not alphabetic, each in a
/// position where the tokenizer has to decide where the word ends.
const SAMPLES: &[&str] = &[
    "let café = 1;",
    "let π = 3;",
    "let 世界 = 1;",
    "café",
    "aé",
    "éa",
    "é",
    "let x = \"héllo wörld\";",
    "// comment with é and 世界",
    "let mixed_café_世界 = 1;",
];

#[test]
fn rust_tokenizer_survives_non_ascii_identifiers() {
    let tokenizer = RustTokenizer::new();
    let mut checked_lines = 0usize;
    let mut total_tokens = 0usize;
    for line in SAMPLES {
        let (tokens, _state) = tokenizer.tokenize_line(line, LineState::default());
        for token in &tokens {
            assert!(
                line.get(token.start..token.end).is_some(),
                "token {}..{} is not a char boundary in {line:?}",
                token.start,
                token.end
            );
        }
        total_tokens += tokens.len();
        checked_lines += 1;
    }
    assert_eq!(checked_lines, SAMPLES.len());
    assert!(total_tokens > 0, "Rust tokenizer should emit tokens");
}

#[test]
fn python_tokenizer_survives_non_ascii_identifiers() {
    let tokenizer = PythonTokenizer::new();
    let mut checked_lines = 0usize;
    let mut total_tokens = 0usize;
    for line in SAMPLES {
        let (tokens, _state) = tokenizer.tokenize_line(line, LineState::default());
        for token in &tokens {
            assert!(
                line.get(token.start..token.end).is_some(),
                "token {}..{} is not a char boundary in {line:?}",
                token.start,
                token.end
            );
        }
        total_tokens += tokens.len();
        checked_lines += 1;
    }
    assert_eq!(checked_lines, SAMPLES.len());
    assert!(total_tokens > 0, "Python tokenizer should emit tokens");
}

#[test]
fn javascript_tokenizer_survives_non_ascii_identifiers() {
    let tokenizer = JavaScriptTokenizer::default();
    let mut checked_lines = 0usize;
    let mut total_tokens = 0usize;
    for line in SAMPLES {
        let (tokens, _state) = tokenizer.tokenize_line(line, LineState::default());
        for token in &tokens {
            assert!(
                line.get(token.start..token.end).is_some(),
                "token {}..{} is not a char boundary in {line:?}",
                token.start,
                token.end
            );
        }
        total_tokens += tokens.len();
        checked_lines += 1;
    }
    assert_eq!(checked_lines, SAMPLES.len());
    assert!(total_tokens > 0, "JavaScript tokenizer should emit tokens");
}

#[cfg(feature = "markdown")]
#[test]
fn a_fenced_block_with_an_accented_word_renders() {
    // The reachable path: markdown is a default feature, so this is what a
    // consumer hits without opting into anything.
    use cellblit::markdown::{MarkdownStyle, render_markdown};
    for fence in ["rust", "python", "javascript"] {
        let source = format!("```{fence}\nlet café = 1;\n```\n");
        let rendered = render_markdown(40, &source, &MarkdownStyle::default());
        assert!(!rendered.is_empty(), "{fence} block rendered nothing");
    }
}
