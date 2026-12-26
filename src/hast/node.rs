//! HAST node tree — structural document elements plus token-annotated spans.
//!
//! A [`HastNode`] is a hypertext abstract syntax tree: like [`TextNode`] it
//! carries DOM-like structure (headings, paragraphs, emphasis), but it can
//! additionally hold *language annotations* — code spans tagged with a
//! [`TokenKind`] produced by the existing tokenizer. That annotation is what
//! lets [`HastRenderer`](crate::hast::HastRenderer) map syntax to terminal
//! styles, so the same tree drives both prose layout and syntax highlighting.
//!
//! This formalizes the pattern proven by the `40_hast_syntax` demo and is the
//! syntax-tree → styled-text foundation for downstream AST pipelines.
//!
//! [`TextNode`]: crate::text::node::TextNode

use crate::highlight::{Token, TokenKind};

/// A node in a hypertext abstract syntax tree.
#[derive(Clone, Debug, PartialEq)]
pub enum HastNode {
    /// Document root holding block-level children.
    Root(Vec<HastNode>),
    /// A heading; `level` 1–6 selects the style.
    Heading {
        /// Number of `#` characters drawn before the children; 1 and 2
        /// select their own colors and every other value shares a third.
        level: u8,
        /// Inline children, drawn on the heading row in the heading style.
        children: Vec<HastNode>,
    },
    /// A block of inline children, terminated by a blank line.
    Paragraph(Vec<HastNode>),
    /// A fenced code block whose `spans` are token-annotated source pieces.
    Code {
        /// Language name drawn after the opening fence.
        language: String,
        /// Source pieces, normally `Span` nodes, drawn between the fences.
        spans: Vec<HastNode>,
    },
    /// Emphasised inline children.
    Emphasis(Vec<HastNode>),
    /// Plain inline text with no language annotation.
    Text(String),
    /// A token-annotated inline span produced from a tokenizer.
    Span {
        /// Token class; the renderer's theme maps it to a style.
        kind: TokenKind,
        /// Source text of the token, which may contain newlines.
        value: String,
    },
}

impl HastNode {
    /// Construct a document root.
    #[must_use]
    pub fn root(children: Vec<HastNode>) -> Self {
        HastNode::Root(children)
    }

    /// Construct a heading at `level`.
    #[must_use]
    pub fn heading(level: u8, children: Vec<HastNode>) -> Self {
        HastNode::Heading { level, children }
    }

    /// Construct a paragraph.
    #[must_use]
    pub fn paragraph(children: Vec<HastNode>) -> Self {
        HastNode::Paragraph(children)
    }

    /// Construct an emphasised inline run.
    #[must_use]
    pub fn emphasis(children: Vec<HastNode>) -> Self {
        HastNode::Emphasis(children)
    }

    /// Construct a plain text leaf.
    #[must_use]
    pub fn text(s: impl Into<String>) -> Self {
        HastNode::Text(s.into())
    }

    /// Build a token-annotated code block from raw `source` and the `tokens`
    /// a [`Tokenizer`] produced for it.
    ///
    /// Each [`Token`] is a byte range over `source`; the slice it covers
    /// becomes a [`HastNode::Span`] carrying its [`TokenKind`]. Any bytes the
    /// tokenizer left unclassified (gaps between tokens, or a trailing
    /// remainder) become `Span`s tagged [`TokenKind::Text`], so the rendered
    /// output always reproduces `source` verbatim.
    ///
    /// [`Tokenizer`]: crate::highlight::Tokenizer
    #[must_use]
    pub fn code_from_tokens(language: impl Into<String>, source: &str, tokens: &[Token]) -> Self {
        let mut spans = Vec::new();
        let mut cursor = 0usize;
        for tok in tokens {
            // Preserve any unclassified gap before this token.
            if tok.start > cursor {
                if let Some(gap) = source.get(cursor..tok.start) {
                    if !gap.is_empty() {
                        spans.push(HastNode::Span {
                            kind: TokenKind::Text,
                            value: gap.to_string(),
                        });
                    }
                }
            }
            if let Some(text) = source.get(tok.start..tok.end) {
                if !text.is_empty() {
                    spans.push(HastNode::Span {
                        kind: tok.kind,
                        value: text.to_string(),
                    });
                }
            }
            cursor = tok.end.max(cursor);
        }
        // Preserve any trailing remainder after the last token.
        if let Some(rest) = source.get(cursor..) {
            if !rest.is_empty() {
                spans.push(HastNode::Span {
                    kind: TokenKind::Text,
                    value: rest.to_string(),
                });
            }
        }
        HastNode::Code {
            language: language.into(),
            spans,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_from_tokens_annotates_spans() {
        let source = "let x = 1;";
        let tokens = vec![
            Token::new(TokenKind::Keyword, 0, 3),    // "let"
            Token::new(TokenKind::Identifier, 4, 5), // "x"
            Token::new(TokenKind::Number, 8, 9),     // "1"
        ];
        let node = HastNode::code_from_tokens("rust", source, &tokens);
        let HastNode::Code { language, spans } = node else {
            panic!("expected Code node");
        };
        assert_eq!(language, "rust");
        // Keyword "let", gap " ", ident "x", gap " = ", number "1", remainder ";"
        let reconstructed: String = spans
            .iter()
            .map(|s| match s {
                HastNode::Span { value, .. } => value.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(
            reconstructed, source,
            "spans must reproduce source verbatim"
        );
        // The keyword span keeps its annotation; gaps fall back to Text.
        assert!(matches!(
            spans[0],
            HastNode::Span {
                kind: TokenKind::Keyword,
                ..
            }
        ));
        assert!(
            spans.iter().any(
                |s| matches!(s, HastNode::Span { kind: TokenKind::Text, value } if value == " ")
            )
        );
    }

    #[test]
    fn code_from_tokens_handles_empty() {
        let node = HastNode::code_from_tokens("rust", "", &[]);
        assert_eq!(
            node,
            HastNode::Code {
                language: "rust".into(),
                spans: vec![]
            }
        );
    }
}
