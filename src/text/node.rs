//! Recursive inline text formatting tree.
//!
//! `TextNode` provides a DOM-like tree structure for rich text. Each node
//! type maps to a terminal style, and the tree is rendered by walking
//! nodes recursively. Supports style inheritance — child nodes inherit
//! parent style attributes and can override them.
//!
//! This provides the inline formatting tree for rich terminal text and
//! AST-to-text rendering pipelines.

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::style::Style;

/// A node in a rich text formatting tree.
#[derive(Clone, Debug)]
pub enum TextNode {
    /// Top-level container for a document.
    Root(Vec<TextNode>),
    /// Heading with level (1-6) and children.
    Heading {
        /// Number of `#` characters drawn before the text; 1 and 2 select
        /// their own colors and every other value shares a third.
        level: u8,
        /// Inline children; only `Text` children are drawn.
        children: Vec<TextNode>,
    },
    /// Paragraph with inline children.
    Paragraph(Vec<TextNode>),
    /// Code block with language and literal text.
    CodeBlock {
        /// Language name drawn after the opening fence.
        language: &'static str,
        /// Source text; each line is drawn indented two cells.
        code: &'static str,
    },
    /// Inline code span.
    InlineCode(&'static str),
    /// Emphasized (italic/bold) text with children.
    Emphasis(Vec<TextNode>),
    /// Strong (bold) text with children.
    Strong(Vec<TextNode>),
    /// Unordered list of items.
    UnorderedList(Vec<TextNode>),
    /// List item.
    ListItem(Vec<TextNode>),
    /// Plain text leaf node.
    Text(&'static str),
    /// Horizontal rule.
    Rule,
}

impl TextNode {
    /// Create a root node with children.
    #[must_use]
    pub fn root(children: Vec<TextNode>) -> Self {
        Self::Root(children)
    }

    /// Create a heading node.
    #[must_use]
    pub fn heading(level: u8, children: Vec<TextNode>) -> Self {
        Self::Heading { level, children }
    }

    /// Create a paragraph node.
    #[must_use]
    pub fn paragraph(children: Vec<TextNode>) -> Self {
        Self::Paragraph(children)
    }

    /// Create a text leaf node.
    #[must_use]
    pub const fn text(s: &'static str) -> Self {
        Self::Text(s)
    }

    /// Create an emphasis node.
    #[must_use]
    pub fn emphasis(children: Vec<TextNode>) -> Self {
        Self::Emphasis(children)
    }
}

/// Style mapping for each node type.
fn node_style(node: &TextNode, inherited: Style) -> Style {
    match node {
        TextNode::Root(_)
        | TextNode::Paragraph(_)
        | TextNode::UnorderedList(_)
        | TextNode::ListItem(_)
        | TextNode::Text(_) => inherited,
        TextNode::Heading { level, .. } => {
            let color = match level {
                1 => Rgba::from_rgb_hex(0xFFE66D),
                2 => Rgba::from_rgb_hex(0x4ECDC4),
                _ => Rgba::from_rgb_hex(0xFF6B6B),
            };
            Style::fg(color).with_bold()
        }
        TextNode::CodeBlock { .. } | TextNode::InlineCode(_) => {
            Style::fg(Rgba::from_rgb_hex(0x8B949E))
        }
        TextNode::Emphasis(_) => Style::fg(Rgba::from_rgb_hex(0xFFE66D)),
        TextNode::Strong(_) => inherited.with_bold(),
        TextNode::Rule => Style::fg(Rgba::from_rgb_hex(0x484F58)),
    }
}

/// Render a TextNode tree into a buffer.
///
/// Returns the y-position after rendering (so callers can continue drawing below).
pub fn render_text_node(
    buffer: &mut OptimizedBuffer,
    node: &TextNode,
    x: u32,
    y: u32,
    width: u32,
    inherited: Style,
) -> u32 {
    let mut cy = y;
    let style = node_style(node, inherited);

    match node {
        TextNode::Root(children)
        | TextNode::Paragraph(children)
        | TextNode::Emphasis(children)
        | TextNode::Strong(children)
        | TextNode::UnorderedList(children)
        | TextNode::ListItem(children) => {
            for child in children {
                cy = render_text_node(buffer, child, x, cy, width, style);
            }
        }
        TextNode::Heading { level, children } => {
            cy += 1;
            let prefix = "#".repeat(*level as usize);
            let label = format!("{prefix} ");
            buffer.draw_text(x, cy, &label, style);
            let mut cx = x + label.len() as u32;
            for child in children {
                if let TextNode::Text(s) = child {
                    buffer.draw_text(cx, cy, s, style);
                    cx += s.len() as u32;
                }
            }
            cy += 1;
        }
        TextNode::CodeBlock { language, code } => {
            cy += 1;
            buffer.draw_text(x, cy, &format!("```{language}"), style);
            cy += 1;
            for line in code.lines() {
                buffer.draw_text(x + 2, cy, line, style);
                cy += 1;
            }
            buffer.draw_text(x, cy, "```", style);
            cy += 1;
        }
        TextNode::InlineCode(s) => {
            buffer.draw_text(x, cy, &format!("`{s}`"), style);
        }
        TextNode::Text(s) => {
            buffer.draw_text(x, cy, s, style);
        }
        TextNode::Rule => {
            for col in x..x.saturating_add(width) {
                buffer.draw_text(col, cy, "─", style);
            }
            cy += 1;
        }
    }

    cy
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_heading() -> Result<(), &'static str> {
        let mut buffer = OptimizedBuffer::new(40, 10);
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));
        let tree = TextNode::heading(2, vec![TextNode::text("Section")]);
        let next_y = render_text_node(&mut buffer, &tree, 0, 0, 40, Style::default());

        assert_eq!(next_y, 2);
        let line: String = (0..10)
            .filter_map(|c| buffer.get(c, 1).and_then(|cell| cell.content.as_char()))
            .collect();
        assert_eq!(line, "## Section");

        let heading_color = Rgba::from_rgb_hex(0x4ECDC4);
        let prefix_cell = buffer.get(0, 1).ok_or("expected prefix cell at (0, 1)")?;
        assert_eq!(prefix_cell.content.as_char(), Some('#'));
        assert_eq!(prefix_cell.fg, heading_color);
        assert_eq!(prefix_cell.attributes, crate::style::TextAttributes::BOLD);

        let text_cell = buffer.get(3, 1).ok_or("expected heading text at (3, 1)")?;
        assert_eq!(text_cell.content.as_char(), Some('S'));
        assert_eq!(text_cell.fg, heading_color);
        assert_eq!(text_cell.attributes, crate::style::TextAttributes::BOLD);

        assert_ne!(
            buffer.get(0, 0).and_then(|cell| cell.content.as_char()),
            Some('#')
        );
        Ok(())
    }
}
