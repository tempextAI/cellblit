//! Styled content with link IDs for [`TextRenderable`].
//!
//! Upstream OpenTUI passes each chunk's `link` URL to its native text buffer,
//! which assigns the ID; that step is not in the TypeScript source. Retained
//! text here has no link pool of its own, so the caller passes the pool that
//! the renderer presents with.

use super::TextRenderable;
use crate::link::LinkPool;
use crate::text::{StyledLinkLimits, StyledText, allocate_styled_text_links};

impl TextRenderable {
    /// Replace the content with styled chunks whose links carry IDs from
    /// `pool`.
    ///
    /// Each linked chunk gets its ID from
    /// [`allocate_styled_text_links`], and
    /// the result is stored with [`set_styled_content`](Self::set_styled_content).
    /// A chunk whose link the pool's [`crate::LinkPolicy`] or `limits` refuse
    /// is stored unchanged and draws with no link.
    pub fn set_styled_content_with_links(
        &mut self,
        content: &StyledText,
        pool: &mut LinkPool,
        limits: &StyledLinkLimits,
    ) {
        let resolved = allocate_styled_text_links(content, pool, limits);
        self.set_styled_content(resolved);
    }
}

#[cfg(test)]
mod tests {
    use super::TextRenderable;
    use crate::buffer::OptimizedBuffer;
    use crate::cell::{Cell, CellContent};
    use crate::color::Rgba;
    use crate::link::{LinkPolicy, LinkPool};
    use crate::retained::base::{Renderable, RenderableOptions};
    use crate::style::TextAttributes;
    use crate::text::{StyledLinkLimits, StyledText, TextChunk, TextChunkLink};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    const URL: &str = "https://a.example";

    fn linked(text: &str, fg: Option<Rgba>, attributes: Option<TextAttributes>) -> StyledText {
        StyledText::new(vec![TextChunk {
            text: text.to_owned(),
            fg,
            bg: None,
            attributes,
            link: Some(TextChunkLink {
                url: URL.to_owned(),
            }),
        }])
    }

    fn draw(content: &StyledText, pool: &mut LinkPool) -> OptimizedBuffer {
        let mut text = TextRenderable::new("text", "", RenderableOptions::default());
        text.set_styled_content_with_links(content, pool, &StyledLinkLimits::default());
        let mut buffer = OptimizedBuffer::new(10, 1);
        text.render(&mut buffer, 0.0);
        buffer
    }

    fn cell(buffer: &OptimizedBuffer, x: u32) -> Result<&Cell, &'static str> {
        buffer.get(x, 0).ok_or("missing cell")
    }

    #[test]
    fn linked_chunk_draws_cells_with_link_id() -> TestResult {
        let mut pool = LinkPool::new();
        let buffer = draw(&linked("ab", None, None), &mut pool);

        let first = cell(&buffer, 0)?;
        let second = cell(&buffer, 1)?;
        assert_eq!(first.content, CellContent::Char('a'));
        assert_eq!(first.attributes.link_id(), Some(1));
        assert_eq!(second.content, CellContent::Char('b'));
        assert_eq!(second.attributes.link_id(), Some(1));
        assert_eq!(cell(&buffer, 2)?.attributes.link_id(), None);
        assert_eq!(pool.get(1), Some(URL));
        Ok(())
    }

    #[test]
    fn disabled_policy_draws_text_without_link_id() -> TestResult {
        let mut pool = LinkPool::with_policy(LinkPolicy::disabled());
        let content = linked("ab", None, None);
        let mut text = TextRenderable::new("text", "", RenderableOptions::default());
        text.set_styled_content_with_links(&content, &mut pool, &StyledLinkLimits::default());
        let mut buffer = OptimizedBuffer::new(10, 1);
        text.render(&mut buffer, 0.0);

        let first = cell(&buffer, 0)?;
        let second = cell(&buffer, 1)?;
        assert_eq!(first.content, CellContent::Char('a'));
        assert_eq!(first.attributes.link_id(), None);
        assert_eq!(second.content, CellContent::Char('b'));
        assert_eq!(second.attributes.link_id(), None);
        assert_eq!(pool.len(), 0);
        assert_eq!(text.styled_content(), &content);
        assert_eq!(text.content(), "ab");
        Ok(())
    }

    #[test]
    fn link_keeps_chunk_style_with_policy_on_and_off() -> TestResult {
        let content = linked("ab", Some(Rgba::RED), Some(TextAttributes::BOLD));

        let mut enabled = LinkPool::new();
        let buffer = draw(&content, &mut enabled);
        let first = cell(&buffer, 0)?;
        assert_eq!(first.fg, Rgba::RED);
        assert!(first.attributes.contains(TextAttributes::BOLD));
        assert_eq!(first.attributes.link_id(), Some(1));

        let mut disabled = LinkPool::with_policy(LinkPolicy::disabled());
        let buffer = draw(&content, &mut disabled);
        let first = cell(&buffer, 0)?;
        assert_eq!(first.fg, Rgba::RED);
        assert!(first.attributes.contains(TextAttributes::BOLD));
        assert_eq!(first.attributes.link_id(), None);
        assert_eq!(disabled.len(), 0);
        Ok(())
    }

    #[test]
    fn disabling_pool_policy_removes_link_on_next_call() -> TestResult {
        let mut pool = LinkPool::new();
        let content = linked("ab", None, None);
        let mut text = TextRenderable::new("text", "", RenderableOptions::default());
        text.set_styled_content_with_links(&content, &mut pool, &StyledLinkLimits::default());
        let mut before = OptimizedBuffer::new(10, 1);
        text.render(&mut before, 0.0);
        assert_eq!(cell(&before, 0)?.attributes.link_id(), Some(1));

        pool.policy_mut().set_enabled(false);
        text.set_styled_content_with_links(&content, &mut pool, &StyledLinkLimits::default());
        let mut after = OptimizedBuffer::new(10, 1);
        text.render(&mut after, 0.0);

        assert_eq!(cell(&after, 0)?.content, CellContent::Char('a'));
        assert_eq!(cell(&after, 0)?.attributes.link_id(), None);
        assert_eq!(cell(&after, 1)?.attributes.link_id(), None);
        assert_eq!(pool.get(1), None);
        assert_eq!(pool.stored_url(1), Some(URL));
        Ok(())
    }
}
