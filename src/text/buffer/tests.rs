use super::*;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;

    // A buffer-stored mark is a drawing anchor until it is given a span.
    // Hit testing never returns a zero-span mark, so without set_extmark_span
    // a mark added through the buffer could never be clicked (gt idpabv).
    #[test]
    fn test_buffer_extmark_span_makes_a_mark_hit_testable() -> Result<(), &'static str> {
        let mut buffer = TextBuffer::new();
        buffer.set_text("let total = sum(values);");
        let id = buffer.add_extmark(
            0,
            4,
            "unused",
            ExtmarkKind::Info,
            Style::fg(Rgba::WHITE),
            10,
        );

        // Added with no extent, so nothing hit-tests against it.
        assert!(buffer.extmark_set().mark_at(0, 4).is_none());

        assert!(buffer.set_extmark_span(id, 5));
        let hit = buffer
            .extmark_set()
            .mark_at(0, 6)
            .ok_or("a spanned mark covers the columns inside it")?;
        assert_eq!(hit.id(), id);
        assert_eq!(hit.text(), "unused");
        assert_eq!(hit.col(), 4);
        assert_eq!(
            buffer
                .extmark_set()
                .mark_at(0, 4)
                .map(crate::text::extmark::Extmark::id),
            Some(id)
        );
        // Half-open: the column just past the span is outside.
        assert!(buffer.extmark_set().mark_at(0, 9).is_none());
        Ok(())
    }

    // Every other extmark mutator bumps the revision so views re-wrap; the
    // span setter must too, or a stale layout keeps the old hit regions.

    #[test]
    fn test_buffer_basic() {
        let mut buffer = TextBuffer::new();
        buffer.set_text("Hello, world!");
        assert_eq!(buffer.len_chars(), 13);
    }

    #[test]
    fn test_buffer_styled_text() {
        let mut buffer = TextBuffer::new();
        buffer.set_styled_text(&[
            StyledChunk::new("Hello", Style::bold()),
            StyledChunk::plain(", "),
            StyledChunk::new("world", Style::fg(Rgba::RED)),
        ]);

        assert_eq!(buffer.to_string(), "Hello, world");
    }

    #[test]
    fn test_style_swap_preserves_styling() {
        // Upstream parity (anomalyco/opentui 33197784 "preserve style on listener
        // failure"): the Zig port could drop valid styling when a style swap's
        // destroy-listener registration failed, because the old listener was
        // dropped before the new one was registered.
        //
        // The Rust port owns its style segments (no manual listener bookkeeping),
        // so a swap rebuilds segments atomically via set_styled_text. This test
        // pins the invariant: after swapping styled content, the buffer reflects
        // the NEW styling and never reverts to unstyled.
        let mut buffer = TextBuffer::new();
        buffer.set_styled_text(&[StyledChunk::new("Hello", Style::bold())]);
        assert!(
            buffer
                .style_at(0)
                .attributes
                .contains(crate::style::TextAttributes::BOLD)
        );

        // Swap to a different style for the same text.
        buffer.set_styled_text(&[StyledChunk::new("Hello", Style::fg(Rgba::RED))]);
        let swapped = buffer.style_at(0);
        // New style is applied...
        assert_eq!(swapped.fg, Some(Rgba::RED));
        // ...and stale styling from before the swap is gone (not dropped to
        // default, not retaining the old bold attribute).
        assert!(
            !swapped
                .attributes
                .contains(crate::style::TextAttributes::BOLD)
        );

        // Swapping to plain text clears styling entirely.
        buffer.set_styled_text(&[StyledChunk::plain("Hello")]);
        assert_eq!(buffer.style_at(0), Style::NONE);
    }

    #[test]
    fn test_buffer_highlight() {
        let mut buffer = TextBuffer::new();
        buffer.set_text("Hello, world!");
        buffer.add_highlight(0..5, Style::bold(), 0);

        assert_eq!(buffer.style_at(0), Style::bold());
        assert_eq!(buffer.style_at(4), Style::bold());
        assert_eq!(buffer.style_at(5), Style::NONE);
        assert_eq!(buffer.style_at(6), Style::NONE);
        assert_ne!(buffer.style_at(0), buffer.style_at(6));
        assert!(
            buffer
                .style_at(0)
                .attributes
                .contains(crate::style::TextAttributes::BOLD)
        );
        assert!(
            !buffer
                .style_at(6)
                .attributes
                .contains(crate::style::TextAttributes::BOLD)
        );
    }

    #[test]
    fn test_buffer_highlight_by_char_range_and_ref() {
        let mut buffer = TextBuffer::new();
        buffer.set_text("Hello, world!");
        buffer.add_highlight_by_char_range(7, 12, Style::underline(), 1, Some(42));
        assert!(
            buffer
                .style_at(buffer.rope().char_to_byte(8))
                .attributes
                .contains(crate::style::TextAttributes::UNDERLINE)
        );

        buffer.remove_highlights_by_ref(42);
        assert!(
            !buffer
                .style_at(buffer.rope().char_to_byte(8))
                .attributes
                .contains(crate::style::TextAttributes::UNDERLINE)
        );
    }

    #[test]
    fn test_style_at_preserves_overlapping_priority_semantics() {
        let mut buffer = TextBuffer::with_text("abcdef");
        buffer.set_default_style(Style::fg(Rgba::WHITE));
        buffer.add_highlight(0..6, Style::fg(Rgba::BLUE), 0);
        buffer.add_highlight(1..5, Style::bg(Rgba::GREEN), 1);
        buffer.add_highlight(2..4, Style::bold(), 1);

        let style = buffer.style_at(2);
        assert_eq!(style.fg, Some(Rgba::BLUE));
        assert_eq!(style.bg, Some(Rgba::GREEN));
        assert!(
            style
                .attributes
                .contains(crate::style::TextAttributes::BOLD)
        );
    }

    #[test]
    fn test_style_cache_refreshes_after_highlight_mutation() {
        let mut buffer = TextBuffer::with_text("abcdef");
        assert_eq!(buffer.style_at(2), Style::NONE);

        buffer.add_highlight_by_char_range(0, 3, Style::underline(), 0, Some(9));
        assert!(
            buffer
                .style_at(2)
                .attributes
                .contains(crate::style::TextAttributes::UNDERLINE)
        );

        buffer.remove_highlights_by_ref(9);
        assert_eq!(buffer.style_at(2), Style::NONE);
    }

    #[test]
    fn test_buffer_extmark_lifecycle() -> Result<(), &'static str> {
        let mut buffer = TextBuffer::with_text("let value = missing;\n");
        let start_revision = buffer.revision();
        let id = buffer.add_extmark(
            0,
            12,
            "undefined symbol",
            ExtmarkKind::Error,
            Style::fg(Rgba::RED),
            10,
        );

        assert!(buffer.revision() > start_revision);
        assert_eq!(buffer.extmark_count(), 1);
        let mark = buffer
            .extmarks_for_line(0)
            .next()
            .ok_or("line mark exists")?;
        assert_eq!(mark.id(), id);
        assert_eq!(mark.text(), "undefined symbol");

        assert!(buffer.move_extmark(id, 0, 4));
        assert!(buffer.update_extmark_text(id, "renamed symbol"));
        let updated = buffer.extmarks().next().ok_or("updated mark exists")?;
        assert_eq!(
            (updated.line(), updated.col(), updated.text()),
            (0, 4, "renamed symbol")
        );

        assert_eq!(buffer.remove_extmark(id).map(|mark| mark.id()), Some(id));
        assert_eq!(buffer.extmark_count(), 0);
        Ok(())
    }

    #[test]
    fn test_buffer_set_text_clears_extmarks() {
        let mut buffer = TextBuffer::with_text("old");
        buffer.add_extmark(0, 0, "mark", ExtmarkKind::Info, Style::NONE, 0);

        buffer.set_text("new");

        assert_eq!(buffer.to_string(), "new");
        assert_eq!(buffer.extmark_count(), 0);
    }

    #[test]
    fn test_mem_registry_set_text() {
        let mut buffer = TextBuffer::new();
        let id = buffer.register_text("External", true);
        buffer.set_text_from_mem_id(id);
        assert_eq!(buffer.to_string(), "External");
    }

    #[test]
    fn reset_clears_memory_registry_unlike_clear() {
        let mut buffer = TextBuffer::with_text("initial");
        let id = buffer.register_text("registered", true);
        buffer.add_highlight(0..4, Style::bold(), 1);
        buffer.add_extmark(0, 0, "m", ExtmarkKind::Info, Style::NONE, 0);

        // Negative control: clear() drops text/highlights/extmarks but keeps mem_registry.
        buffer.clear();
        assert!(buffer.is_empty(), "clear must empty text");
        assert_eq!(buffer.extmark_count(), 0);
        assert_eq!(buffer.style_at(0), Style::NONE);
        buffer.set_text_from_mem_id(id);
        assert_eq!(buffer.to_string(), "registered");

        // reset() drops text, highlights, extmarks, and the memory registry.
        buffer.add_highlight(0..4, Style::bold(), 1);
        buffer.add_extmark(0, 0, "m", ExtmarkKind::Info, Style::NONE, 0);
        buffer.reset();
        assert!(buffer.is_empty(), "reset must empty text");
        assert_eq!(buffer.extmark_count(), 0);
        assert_eq!(buffer.style_at(0), Style::NONE);
        buffer.set_text_from_mem_id(id);
        assert!(
            buffer.is_empty(),
            "reset must clear registered external text entries"
        );
    }

    #[test]
    fn set_tab_width_bumps_revision_only_on_change() {
        let mut buffer = TextBuffer::with_text("a\tb");
        let start = buffer.revision();
        buffer.set_tab_width(4);
        assert_eq!(
            buffer.revision(),
            start,
            "unchanged tab width must not bump revision"
        );
        buffer.set_tab_width(2);
        assert_eq!(buffer.tab_width(), 2);
        assert_eq!(buffer.revision(), start + 1);
    }

    #[test]
    fn test_lines_iter() {
        let buffer = TextBuffer::with_text("Line 1\nLine 2");
        let lines: Vec<String> = buffer.lines().collect();
        assert_eq!(lines, vec!["Line 1\n".to_string(), "Line 2".to_string()]);
    }

    // Reference: the original O(S^2) rescan. The swept build_style_runs
    // must produce byte-identical runs to this,
    // including the priority staircase in vector order and empty-segment
    // treatment.
    fn reference_style_runs(
        default_style: Style,
        segments: &[StyledSegment],
    ) -> Vec<(usize, usize, Style)> {
        let mut boundaries: Vec<usize> = Vec::new();
        for seg in segments.iter().filter(|seg| !seg.is_empty()) {
            boundaries.push(seg.range.start);
            boundaries.push(seg.range.end);
        }
        boundaries.sort_unstable();
        boundaries.dedup();
        let mut runs = Vec::new();
        for window in boundaries.windows(2) {
            let start = window[0];
            let end = window[1];
            if start >= end {
                continue;
            }
            let mut style = default_style;
            let mut max_priority = 0u8;
            for seg in segments {
                if seg.range.start < end && start < seg.range.end && seg.priority >= max_priority {
                    style = style.merge(seg.style);
                    max_priority = seg.priority;
                }
            }
            runs.push((start, end, style));
        }
        runs
    }

    fn tagged_seg(start: usize, end: usize, tag: u8, priority: u8) -> StyledSegment {
        // Distinct fg per tag so the fold order shows up in the merged result.
        let style = Style::NONE.with_fg(Rgba::new(f32::from(tag) / 255.0, 0.0, 0.0, 1.0));
        StyledSegment::new(start..end, style).with_priority(priority)
    }

    #[test]
    fn build_style_runs_matches_reference_rescan() {
        let cases: Vec<Vec<StyledSegment>> = vec![
            vec![
                tagged_seg(0, 5, 1, 0),
                tagged_seg(5, 10, 2, 0),
                tagged_seg(10, 15, 3, 0),
            ],
            vec![
                tagged_seg(0, 20, 1, 0),
                tagged_seg(5, 15, 2, 1),
                tagged_seg(8, 12, 3, 2),
            ],
            vec![
                tagged_seg(0, 10, 1, 2),
                tagged_seg(3, 12, 2, 1),
                tagged_seg(6, 9, 3, 3),
            ],
            vec![
                tagged_seg(0, 5, 1, 0),
                tagged_seg(0, 5, 2, 0),
                tagged_seg(0, 10, 3, 1),
            ],
            vec![tagged_seg(0, 10, 1, 1), tagged_seg(0, 10, 2, 1)],
            vec![tagged_seg(0, 10, 1, 0), tagged_seg(5, 5, 9, 5)],
            vec![
                tagged_seg(0, 10, 1, 0),
                tagged_seg(0, 0, 9, 5),
                tagged_seg(10, 10, 8, 5),
            ],
            vec![tagged_seg(2, 8, 1, 0), tagged_seg(20, 20, 9, 5)],
            vec![tagged_seg(4, 4, 9, 5)],
            vec![],
        ];
        for (i, segs) in cases.iter().enumerate() {
            let got = TextBuffer::build_style_runs(Style::NONE, segs);
            let got_tuples: Vec<(usize, usize, Style)> = got
                .iter()
                .map(|r| (r.range.start, r.range.end, r.style))
                .collect();
            let want = reference_style_runs(Style::NONE, segs);
            assert_eq!(
                got_tuples, want,
                "case {i} diverged from the reference rescan"
            );
        }
    }

    #[test]
    fn build_style_runs_scales_without_quadratic_blowup() {
        // 4000 contiguous styled segments. The old O(S^2) rescan did ~3e7
        // comparisons per rebuild here; the sweep is linear. This asserts
        // correctness under scale (run count and endpoints); timing belongs to
        // the perf review, not a unit test.
        let segs: Vec<StyledSegment> = (0..4000).map(|k| tagged_seg(k, k + 1, 1, 0)).collect();
        let runs = TextBuffer::build_style_runs(Style::NONE, &segs);
        assert_eq!(runs.len(), 4000);
        assert_eq!(
            runs.first().map(|r| (r.range.start, r.range.end)),
            Some((0, 1))
        );
        assert_eq!(
            runs.last().map(|r| (r.range.start, r.range.end)),
            Some((3999, 4000))
        );
    }

    /// GH #67: equal plain `set_text` writes (including CRLF) must skip rope
    /// rebuild and revision bumps, while styled-to-plain, extmark-to-plain,
    /// and CRLF-vs-LF writes must still replace and bump revision.
    #[test]
    fn set_text_skips_equal_plain_writes_and_replaces_when_styles_or_bytes_differ() {
        let mut buf = TextBuffer::with_text("alpha\r\nbeta");
        assert_eq!(buf.revision(), 0);
        assert!(buf.rope().equals_str("alpha\r\nbeta"));
        assert!(!buf.rope().equals_str("alpha\nbeta"));

        // Identical plain CRLF write is a no-op.
        buf.set_text("alpha\r\nbeta");
        assert_eq!(
            buf.revision(),
            0,
            "equal plain CRLF write must not bump revision"
        );

        // CRLF -> LF changes stored bytes and must replace.
        buf.set_text("alpha\nbeta");
        assert_eq!(buf.revision(), 1, "CRLF-to-LF change must bump revision");
        assert_eq!(buf.to_string(), "alpha\nbeta");

        // Equal plain LF write is a no-op.
        buf.set_text("alpha\nbeta");
        assert_eq!(
            buf.revision(),
            1,
            "equal plain LF write must not bump revision"
        );

        // Negative control 1: styled-to-plain with identical text must still clear styles.
        buf.add_highlight(0..5, Style::fg(Rgba::RED), 0);
        let after_highlight = buf.revision();
        assert_eq!(buf.style_at(0), Style::fg(Rgba::RED));
        buf.set_text("alpha\nbeta");
        assert_eq!(
            buf.revision(),
            after_highlight + 1,
            "styled-to-plain with identical text must still replace"
        );
        assert_eq!(buf.style_at(0), Style::NONE);

        // Negative control 2: extmark-bearing buffer with identical text must still clear extmarks.
        let _mark = buf.add_extmark(0, 0, "m", ExtmarkKind::default(), Style::NONE, 0);
        let after_mark = buf.revision();
        assert_eq!(buf.extmark_count(), 1);
        buf.set_text("alpha\nbeta");
        assert_eq!(
            buf.revision(),
            after_mark + 1,
            "extmark-to-plain with identical text must still replace"
        );
        assert_eq!(buf.extmark_count(), 0);
    }

    #[test]
    fn style_and_highlight_updates_preserve_text_revision() {
        let mut buf = TextBuffer::with_text("let x = 42;\nlet y = 99;");
        let initial_text_rev = buf.text_revision();
        let initial_rev = buf.revision();

        buf.add_highlight(0..3, Style::fg(Rgba::GREEN), 1);
        buf.set_highlight_layer_borrowed(HighlightLayerId::SYNTAX, 1, vec![(0, 3, "keyword", 0)]);
        buf.set_default_style(Style::fg(Rgba::WHITE));

        assert!(
            buf.revision() > initial_rev,
            "style updates must still bump overall revision for style-cache invalidation"
        );
        assert_eq!(
            buf.text_revision(),
            initial_text_rev,
            "style and highlight updates must not invalidate line-layout text_revision"
        );

        // Negative controls: text and width-affecting changes must bump text_revision.
        buf.append("\nlet z = 1;");
        let after_append = buf.text_revision();
        assert!(after_append > initial_text_rev);

        buf.set_tab_width(2);
        assert!(buf.text_revision() > after_append);
    }
}
