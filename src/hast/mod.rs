//! HAST — hypertext abstract syntax tree → styled terminal text.
//!
//! [`HastNode`] holds the tree (structure plus token annotations);
//! [`HastRenderer`] maps each node to a [`Style`] and walks the tree onto an
//! [`OptimizedBuffer`]. Structural nodes (headings, emphasis) carry intrinsic
//! styles, while token-annotated [`HastNode::Span`]s resolve through a
//! [`Theme`], so code blocks inherit the same syntax highlighting the editor
//! uses.

pub mod node;
pub mod record;

pub use node::HastNode;
pub use record::{HastElement, HastProperties, HastRecord, HastText, hast_to_styled_text};

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::highlight::{Theme, TokenKind};
use crate::style::Style;

/// Renders a [`HastNode`] tree onto a buffer, resolving token spans through a
/// [`Theme`].
pub struct HastRenderer {
    theme: Theme,
}

impl Default for HastRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl HastRenderer {
    /// Create a renderer using the default dark theme for token spans.
    #[must_use]
    pub fn new() -> Self {
        Self {
            theme: Theme::dark(),
        }
    }

    /// Create a renderer that resolves token spans through `theme`.
    #[must_use]
    pub fn with_theme(theme: Theme) -> Self {
        Self { theme }
    }

    /// The style a node contributes, layered onto `inherited`.
    ///
    /// Structural nodes carry intrinsic styles; token spans resolve through
    /// the theme; everything else passes `inherited` through unchanged.
    #[must_use]
    pub fn node_style(&self, node: &HastNode, inherited: Style) -> Style {
        match node {
            HastNode::Heading { level, .. } => {
                let color = match level {
                    1 => Rgba::from_rgb_hex(0xFFE66D),
                    2 => Rgba::from_rgb_hex(0x4ECDC4),
                    _ => Rgba::from_rgb_hex(0xFF6B6B),
                };
                inherited.with_fg(color).with_bold()
            }
            HastNode::Emphasis(_) => inherited.with_italic(),
            HastNode::Code { .. } => *self.theme.style_for(TokenKind::Text),
            HastNode::Span { kind, .. } => *self.theme.style_for(*kind),
            _ => inherited,
        }
    }

    /// Render `node` starting at `(x, y)`, returning the y after the last line
    /// drawn.
    pub fn render(&self, buffer: &mut OptimizedBuffer, node: &HastNode, x: u32, y: u32) -> u32 {
        let mut cx = x;
        let mut cy = y;
        self.render_node(buffer, node, &mut cx, &mut cy, x, Style::default());
        cy
    }

    /// Recursive walk. `left` is the column block elements return to after a
    /// line break; `inherited` is the style flowing down from ancestors.
    fn render_node(
        &self,
        buffer: &mut OptimizedBuffer,
        node: &HastNode,
        x: &mut u32,
        y: &mut u32,
        left: u32,
        inherited: Style,
    ) {
        match node {
            HastNode::Root(children) => {
                for child in children {
                    self.render_node(buffer, child, x, y, left, inherited);
                }
            }
            HastNode::Heading { level, children } => {
                let style = self.node_style(node, inherited);
                let prefix = format!("{} ", "#".repeat(*level as usize));
                buffer.draw_text(left, *y, &prefix, style);
                // `text_width` saturates at `u32::MAX` under a width
                // override, so the column saturates too.
                *x = left.saturating_add(crate::unicode::text_width(&prefix));
                for child in children {
                    self.render_node(buffer, child, x, y, left, style);
                }
                *y += 1;
                *x = left;
            }
            HastNode::Paragraph(children) => {
                for child in children {
                    self.render_node(buffer, child, x, y, left, inherited);
                }
                *y += 1;
                *x = left;
            }
            HastNode::Emphasis(children) => {
                let style = self.node_style(node, inherited);
                for child in children {
                    self.render_node(buffer, child, x, y, left, style);
                }
            }
            HastNode::Code { language, spans } => {
                let fence = self.node_style(node, inherited);
                buffer.draw_text(left, *y, &format!("```{language}"), fence);
                *y += 1;
                *x = left;
                for span in spans {
                    self.render_node(buffer, span, x, y, left, fence);
                }
                if *x != left {
                    *y += 1;
                }
                buffer.draw_text(left, *y, "```", fence);
                *y += 1;
                *x = left;
            }
            HastNode::Text(value) => {
                Self::draw_inline(buffer, value, x, y, left, inherited);
            }
            HastNode::Span { kind, value } => {
                let style = *self.theme.style_for(*kind);
                Self::draw_inline(buffer, value, x, y, left, style);
            }
        }
    }

    /// Draw inline `text`, advancing `x` and honouring embedded newlines
    /// (token spans from multi-line code carry them).
    fn draw_inline(
        buffer: &mut OptimizedBuffer,
        text: &str,
        x: &mut u32,
        y: &mut u32,
        left: u32,
        style: Style,
    ) {
        for (i, line) in text.split('\n').enumerate() {
            if i > 0 {
                *y += 1;
                *x = left;
            }
            if !line.is_empty() {
                buffer.draw_text(*x, *y, line, style);
                *x = x.saturating_add(crate::unicode::text_width(line));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::Token;

    fn line_at(buffer: &OptimizedBuffer, y: u32, width: u32) -> String {
        (0..width)
            .filter_map(|c| buffer.get(c, y).and_then(|c| c.content.as_char()))
            .collect()
    }

    #[test]
    fn renders_heading_with_prefix() {
        let mut buffer = OptimizedBuffer::new(40, 10);
        buffer.clear(Rgba::from_hex("#0D1117").unwrap());
        let renderer = HastRenderer::new();
        let tree = HastNode::heading(2, vec![HastNode::text("Section")]);
        let end_y = renderer.render(&mut buffer, &tree, 0, 0);
        assert!(line_at(&buffer, 0, 20).contains("## Section"));
        assert_eq!(end_y, 1, "heading consumes one line");
    }

    #[test]
    fn span_resolves_through_theme() {
        // A keyword span must pick up the theme's keyword foreground, distinct
        // from default text — this is the syntax-highlighting contract.
        let renderer = HastRenderer::new();
        let kw = renderer.node_style(
            &HastNode::Span {
                kind: TokenKind::Keyword,
                value: "let".into(),
            },
            Style::default(),
        );
        let txt = renderer.node_style(
            &HastNode::Span {
                kind: TokenKind::Text,
                value: "x".into(),
            },
            Style::default(),
        );
        assert_ne!(
            kw.fg, txt.fg,
            "keyword must style differently than plain text"
        );
    }

    #[test]
    fn sibling_after_cjk_text_advances_by_display_width_not_char_count() {
        // "日本語" is 3 chars but 6 display columns (each CJK char is width
        // 2). Advancing `x` by `chars().count()` would leave the sibling
        // "X" at column 3, clobbering the second half of the CJK text
        // instead of landing after it at column 6.
        let mut buffer = OptimizedBuffer::new(40, 10);
        buffer.clear(Rgba::from_hex("#0D1117").unwrap());
        let renderer = HastRenderer::new();
        let tree = HastNode::paragraph(vec![HastNode::text("日本語"), HastNode::text("X")]);
        renderer.render(&mut buffer, &tree, 0, 0);
        assert_eq!(
            buffer.get(6, 0).and_then(|c| c.content.as_char()),
            Some('X'),
            "sibling text must start after the CJK text's display width"
        );
    }

    #[test]
    fn code_block_renders_tokenized_source() {
        let mut buffer = OptimizedBuffer::new(40, 10);
        buffer.clear(Rgba::from_hex("#0D1117").unwrap());
        let renderer = HastRenderer::new();
        let source = "let x";
        let tokens = vec![Token::new(TokenKind::Keyword, 0, 3)];
        let tree = HastNode::root(vec![HastNode::code_from_tokens("rust", source, &tokens)]);
        renderer.render(&mut buffer, &tree, 0, 0);
        assert!(line_at(&buffer, 0, 20).contains("```rust"));
        assert!(line_at(&buffer, 1, 20).contains("let x"));
    }
}
