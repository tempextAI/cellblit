use crate::highlight::token::{Token, TokenKind};
use crate::highlight::tokenizer::{CommentKind, LineState, StringKind, Tokenizer};

/// Tokenizer for JavaScript and TypeScript, with optional JSX tags. Each
/// constructor sets one of four modes, and the mode sets the tokenizer
/// name and extensions.
pub struct JavaScriptTokenizer {
    typescript_mode: bool,
    /// Recognize JSX tags (`.jsx` and `.tsx` files).
    jsx_mode: bool,
}

mod scanner;
mod tokenizer;

impl Default for JavaScriptTokenizer {
    fn default() -> Self {
        Self::javascript()
    }
}

#[cfg(test)]
mod tests;
