//! Style-id highlights by character range, and the registry getter.
//!
//! These mirror upstream `addHighlightByCharRange` and `getSyntaxStyle` of
//! `src/text-buffer.ts` in `anomalyco/opentui`. They live here because
//! `buffer.rs` is at its size limit.

use super::TextBuffer;
use crate::highlight::SyntaxStyleRegistry;
use crate::text::segment::StyledSegment;
use std::sync::Arc;

impl TextBuffer {
    /// Add a highlight by character range using a syntax style ID.
    ///
    /// `char_start` and `char_end` are character offsets into the whole
    /// buffer. The style comes from the registry set with
    /// [`set_syntax_styles`](Self::set_syntax_styles); without a registry, or
    /// when the registry has no style for `style_id`, nothing is added. The
    /// buffer keeps `style_id` next to the segment, as
    /// [`add_highlight_with_style_id`](Self::add_highlight_with_style_id)
    /// does. An absent `ref_id` is stored as `0`.
    ///
    /// The segment is not tied to a line, as with
    /// [`add_highlight_by_char_range`](Self::add_highlight_by_char_range), so
    /// [`line_highlights`](Self::line_highlights) does not report it and
    /// [`clear_line_highlights`](Self::clear_line_highlights) does not remove
    /// it. [`remove_highlights_by_ref`](Self::remove_highlights_by_ref) and
    /// [`clear_highlights`](Self::clear_highlights) do remove it.
    pub fn add_highlight_by_char_range_with_style_id(
        &mut self,
        char_start: usize,
        char_end: usize,
        style_id: u32,
        priority: u8,
        ref_id: Option<u16>,
    ) {
        let Some(style) = self
            .syntax_styles
            .as_ref()
            .and_then(|registry| registry.style(style_id))
        else {
            return;
        };
        let start = self.rope.char_to_byte(char_start);
        let end = self.rope.char_to_byte(char_end);
        let segment = StyledSegment::new(start..end, style)
            .with_priority(priority)
            .with_ref(ref_id.unwrap_or(0));
        self.push_segment(segment, Some(style_id));
        self.bump_revision();
    }

    /// The syntax style registry set on this buffer, if any.
    ///
    /// This is upstream `getSyntaxStyle`.
    #[must_use]
    pub fn syntax_styles(&self) -> Option<&Arc<SyntaxStyleRegistry>> {
        self.syntax_styles.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;
    use crate::style::Style;
    use std::error::Error;

    type TestResult = Result<(), Box<dyn Error>>;

    #[test]
    fn char_range_style_id_reads_back() -> TestResult {
        let mut registry = SyntaxStyleRegistry::new();
        let style = Style::fg(Rgba::WHITE);
        let style_id = registry.register("keyword", style);
        let mut buffer = TextBuffer::with_text("éa bc");
        buffer.set_syntax_styles(Arc::new(registry));

        // Characters 3..5 are "bc"; "é" is two bytes, so the bytes are 4..6.
        buffer.add_highlight_by_char_range_with_style_id(3, 5, style_id, 7, Some(9));

        let segment = buffer.segments.first().ok_or("no segment was stored")?;
        assert_eq!(buffer.segments.len(), 1);
        assert_eq!(segment.range, 4..6);
        assert_eq!(
            buffer.segment_style_ids.first().copied(),
            Some(Some(style_id))
        );
        assert_eq!(segment.ref_id, Some(9));
        assert_eq!(segment.priority, 7);
        assert_eq!(segment.style, style);
        Ok(())
    }

    #[test]
    fn char_range_style_id_without_a_known_style_adds_nothing() -> TestResult {
        let mut buffer = TextBuffer::with_text("abc");
        buffer.add_highlight_by_char_range_with_style_id(0, 2, 1, 0, None);
        assert!(
            buffer.segments.is_empty(),
            "expected empty, got {:?}",
            buffer.segments
        );
        assert!(
            buffer.segment_style_ids.is_empty(),
            "expected empty, got {:?}",
            buffer.segment_style_ids
        );
        assert!(
            buffer.line_highlights(0).is_empty(),
            "expected empty, got {:?}",
            buffer.line_highlights(0)
        );

        // With a registry that has no style 999, the call adds nothing too.
        buffer.set_syntax_styles(Arc::new(SyntaxStyleRegistry::new()));
        buffer.add_highlight_by_char_range_with_style_id(0, 2, 999, 0, None);
        buffer.syntax_styles().ok_or("the registry was not kept")?;
        assert!(
            buffer.segments.is_empty(),
            "expected empty, got {:?}",
            buffer.segments
        );
        assert!(
            buffer.segment_style_ids.is_empty(),
            "expected empty, got {:?}",
            buffer.segment_style_ids
        );
        Ok(())
    }

    #[test]
    fn syntax_styles_getter() -> TestResult {
        let mut buffer = TextBuffer::with_text("abc");
        assert!(buffer.syntax_styles().is_none());

        let registry = Arc::new(SyntaxStyleRegistry::new());
        buffer.set_syntax_styles(Arc::clone(&registry));
        let got = buffer.syntax_styles().ok_or("the registry was not kept")?;
        assert!(Arc::ptr_eq(got, &registry));

        buffer.clear_syntax_styles();
        assert!(buffer.syntax_styles().is_none());
        Ok(())
    }
}
