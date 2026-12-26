//! Link ID allocation for [`crate::StyledText`] chunks.
//!
//! Upstream OpenTUI passes each chunk's `link` URL to its native text buffer,
//! which assigns the ID; that step is not in the TypeScript source. Retained
//! text here has no link pool, so callers resolve links explicitly with
//! [`allocate_styled_text_links`] before handing the text to a renderable.

use crate::link::LinkPool;
use crate::style::TextAttributes;
use crate::text::styled_text::StyledText;

/// Bounds applied by [`allocate_styled_text_links`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct StyledLinkLimits {
    /// Longest URL, in bytes, that gets an ID. The default, 512, is the size
    /// upstream uses to read a link URL back; Rust applies it when allocating.
    pub max_url_bytes: usize,
    /// Pool size at which no new URL is allocated. The count includes freed
    /// slots, as [`crate::LinkPool::len`] does.
    pub max_pool_slots: usize,
}

impl StyledLinkLimits {
    /// Limits of 512 bytes per URL and 4096 pool slots.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_url_bytes: 512,
            max_pool_slots: 4096,
        }
    }

    /// Set the longest URL, in bytes, that gets an ID.
    #[must_use]
    pub const fn with_max_url_bytes(mut self, max_url_bytes: usize) -> Self {
        self.max_url_bytes = max_url_bytes;
        self
    }

    /// Set the pool size at which no new URL is allocated.
    #[must_use]
    pub const fn with_max_pool_slots(mut self, max_pool_slots: usize) -> Self {
        self.max_pool_slots = max_pool_slots;
        self
    }
}

impl Default for StyledLinkLimits {
    fn default() -> Self {
        Self::new()
    }
}

/// Return a copy of `text` whose linked chunks carry a link ID from `pool`.
///
/// For each chunk with a `link`, the URL's ID is written into the upper bits
/// of the chunk's attributes with [`TextAttributes::with_link_id`], so style
/// flags survive and an explicit link replaces an ID already present. A URL
/// already in the pool reuses its ID; no reference is added for the reuse.
///
/// A chunk comes back unchanged when the pool's [`crate::LinkPolicy`] rejects
/// its URL, when the URL is longer than
/// [`max_url_bytes`](StyledLinkLimits::max_url_bytes), or when the URL is new
/// and the pool already holds
/// [`max_pool_slots`](StyledLinkLimits::max_pool_slots) slots. The search for
/// an existing URL covers at most `max_pool_slots` slots, so one call costs at
/// most the number of chunks times `max_pool_slots` string compares.
#[must_use]
pub fn allocate_styled_text_links(
    text: &StyledText,
    pool: &mut LinkPool,
    limits: &StyledLinkLimits,
) -> StyledText {
    let chunks = text
        .chunks
        .iter()
        .map(|chunk| {
            let mut resolved = chunk.clone();
            if let Some(id) = chunk
                .link
                .as_ref()
                .and_then(|link| resolve_link_id(&link.url, pool, limits))
            {
                resolved.attributes = Some(chunk.attributes.unwrap_or_default().with_link_id(id));
            }
            resolved
        })
        .collect();
    StyledText::new(chunks)
}

/// The ID for `url`, or `None` when policy or limits refuse it.
fn resolve_link_id(url: &str, pool: &mut LinkPool, limits: &StyledLinkLimits) -> Option<u32> {
    if !pool.policy().allows(url) || url.len() > limits.max_url_bytes {
        return None;
    }
    let max_id = usize::try_from(TextAttributes::MAX_LINK_ID).unwrap_or(usize::MAX);
    let slot_cap = limits.max_pool_slots.min(max_id);
    let searched = u32::try_from(pool.len().min(slot_cap)).unwrap_or(TextAttributes::MAX_LINK_ID);
    if let Some(id) = (1..=searched).find(|&id| pool.stored_url(id) == Some(url)) {
        return Some(id);
    }
    if pool.len() >= slot_cap {
        return None;
    }
    Some(pool.alloc(url))
}

#[cfg(test)]
mod tests {
    use super::{StyledLinkLimits, allocate_styled_text_links};
    use crate::color::Rgba;
    use crate::link::{LinkPolicy, LinkPool};
    use crate::style::TextAttributes;
    use crate::text::styled_text::{StyledText, TextChunk, TextChunkLink};

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn chunk(text: &str, attributes: Option<TextAttributes>, url: Option<&str>) -> TextChunk {
        TextChunk {
            text: text.to_owned(),
            fg: Some(Rgba::RED),
            bg: None,
            attributes,
            link: url.map(|url| TextChunkLink {
                url: url.to_owned(),
            }),
        }
    }

    fn link_id_of(text: &StyledText, index: usize) -> Result<Option<u32>, &'static str> {
        let chunk = text.chunks.get(index).ok_or("missing chunk")?;
        Ok(chunk.attributes.and_then(TextAttributes::link_id))
    }

    #[test]
    fn allocates_link_id_and_keeps_style() -> TestResult {
        let mut pool = LinkPool::new();
        let input = StyledText::new(vec![chunk(
            "hi",
            Some(TextAttributes::BOLD),
            Some("https://a.example"),
        )]);

        let output = allocate_styled_text_links(&input, &mut pool, &StyledLinkLimits::default());

        let first = output.chunks.first().ok_or("missing chunk")?;
        let attributes = first.attributes.ok_or("missing attributes")?;
        assert_eq!(first.text, "hi");
        assert_eq!(first.fg, Some(Rgba::RED));
        assert_eq!(attributes.flags_only(), TextAttributes::BOLD);
        assert_eq!(attributes.link_id(), Some(1));
        assert_eq!(
            first.link.as_ref().map(|link| link.url.as_str()),
            Some("https://a.example")
        );
        assert_eq!(pool.get(1), Some("https://a.example"));
        assert_eq!(pool.len(), 1);
        Ok(())
    }

    #[test]
    fn reuses_link_id_for_repeated_url() -> TestResult {
        let mut pool = LinkPool::new();
        let unlinked = chunk("plain", Some(TextAttributes::ITALIC), None);
        let input = StyledText::new(vec![
            chunk("a", None, Some("https://a.example")),
            chunk("b", None, Some("https://b.example")),
            chunk("c", None, Some("https://a.example")),
            unlinked.clone(),
        ]);

        let output = allocate_styled_text_links(&input, &mut pool, &StyledLinkLimits::default());

        assert_eq!(link_id_of(&output, 0)?, Some(1));
        assert_eq!(link_id_of(&output, 1)?, Some(2));
        assert_eq!(link_id_of(&output, 2)?, Some(1));
        assert_eq!(pool.len(), 2);
        assert_eq!(output.chunks.get(3).ok_or("missing chunk")?, &unlinked);
        Ok(())
    }

    #[test]
    fn disabled_policy_returns_input_unchanged() -> TestResult {
        let mut pool = LinkPool::with_policy(LinkPolicy::disabled());
        let input = StyledText::new(vec![chunk(
            "x",
            Some(TextAttributes::BOLD),
            Some("https://a.example"),
        )]);

        let output = allocate_styled_text_links(&input, &mut pool, &StyledLinkLimits::default());

        assert_eq!(output, input);
        assert_eq!(pool.len(), 0);
        assert!(pool.is_empty());
        assert_eq!(output.plain_text(), "x");
        Ok(())
    }

    #[test]
    fn rejected_schemes_get_no_link_id() -> TestResult {
        let mut pool = LinkPool::new();
        let input = StyledText::new(vec![
            chunk(
                "js",
                Some(TextAttributes::UNDERLINE),
                Some("javascript:alert(1)"),
            ),
            chunk(
                "data",
                Some(TextAttributes::UNDERLINE),
                Some("data:text/html,x"),
            ),
            chunk("empty", Some(TextAttributes::UNDERLINE), Some("")),
            chunk(
                "ok",
                Some(TextAttributes::UNDERLINE),
                Some("https://ok.example"),
            ),
        ]);

        let output = allocate_styled_text_links(&input, &mut pool, &StyledLinkLimits::default());

        for index in 0..3 {
            assert_eq!(output.chunks.get(index), input.chunks.get(index));
            assert_eq!(link_id_of(&output, index)?, None);
        }
        assert_eq!(link_id_of(&output, 3)?, Some(1));
        assert_eq!(pool.len(), 1);
        Ok(())
    }

    #[test]
    fn url_length_and_pool_size_limits_refuse_allocation() -> TestResult {
        let mut pool = LinkPool::new();
        let short_limit = StyledLinkLimits::default().with_max_url_bytes(20);
        let input = StyledText::new(vec![
            chunk("fits", None, Some("https://example.com/")),
            chunk("long", None, Some("https://example.com/x")),
        ]);
        let output = allocate_styled_text_links(&input, &mut pool, &short_limit);
        assert_eq!(link_id_of(&output, 0)?, Some(1));
        assert_eq!(output.chunks.get(1), input.chunks.get(1));
        assert_eq!(pool.len(), 1);

        let mut capped_pool = LinkPool::new();
        let two_slots = StyledLinkLimits::default().with_max_pool_slots(2);
        let input = StyledText::new(vec![
            chunk("1", None, Some("https://1.example")),
            chunk("2", None, Some("https://2.example")),
            chunk("3", None, Some("https://3.example")),
        ]);
        let output = allocate_styled_text_links(&input, &mut capped_pool, &two_slots);
        assert_eq!(link_id_of(&output, 0)?, Some(1));
        assert_eq!(link_id_of(&output, 1)?, Some(2));
        assert_eq!(link_id_of(&output, 2)?, None);

        let again = StyledText::new(vec![chunk("1", None, Some("https://1.example"))]);
        let output = allocate_styled_text_links(&again, &mut capped_pool, &two_slots);
        assert_eq!(link_id_of(&output, 0)?, Some(1));
        assert_eq!(capped_pool.len(), 2);
        Ok(())
    }

    #[test]
    fn existing_link_id_kept_without_link_and_replaced_with_link() -> TestResult {
        let mut pool = LinkPool::new();
        let with_nine = TextAttributes::BOLD.with_link_id(9);
        let input = StyledText::new(vec![
            chunk("kept", Some(with_nine), None),
            chunk("replaced", Some(with_nine), Some("https://a.example")),
            chunk("bare", None, Some("https://a.example")),
        ]);

        let output = allocate_styled_text_links(&input, &mut pool, &StyledLinkLimits::default());

        assert_eq!(link_id_of(&output, 0)?, Some(9));
        let replaced = output
            .chunks
            .get(1)
            .and_then(|chunk| chunk.attributes)
            .ok_or("missing attributes")?;
        assert_eq!(replaced.link_id(), Some(1));
        assert_eq!(replaced.flags_only(), TextAttributes::BOLD);
        assert_eq!(
            output.chunks.get(2).and_then(|chunk| chunk.attributes),
            Some(TextAttributes::empty().with_link_id(1))
        );
        Ok(())
    }
}
