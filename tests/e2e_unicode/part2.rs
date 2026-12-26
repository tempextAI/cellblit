#![allow(clippy::wildcard_imports)]
use super::*;

#[test]
fn test_unicode_width_consistency() {
    // Verify that width calculations are consistent between methods

    // Test cases with definite expected widths
    let definite_cases = [
        ("A", 1),
        ("\u{4E2D}", 2),  // 中
        ("\u{1F600}", 2), // 😀
        ("e\u{0301}", 1), // é (decomposed)
        ("\u{00E9}", 1),  // é (precomposed)
        ("\u{200D}", 0),  // ZWJ
    ];

    for (grapheme, expected_width) in definite_cases {
        let width = display_width(grapheme);
        assert_eq!(
            width, expected_width,
            "grapheme {:?} should have width {}, got {}",
            grapheme, expected_width, width
        );
    }

    // Control characters - implementation may vary but should be <=1
    let control_cases = ["\t", "\n"];
    for grapheme in control_cases {
        let width = display_width(grapheme);
        assert!(
            width <= 1,
            "control character {:?} should have width <= 1, got {}",
            grapheme,
            width
        );
    }
}

#[test]
fn test_rtl_characters() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Hebrew
    let hebrew = "\u{05E9}\u{05DC}\u{05D5}\u{05DD}"; // שלום
    buffer.draw_text(0, 0, hebrew, Style::NONE);

    // Arabic
    let arabic = "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}"; // مرحبا
    buffer.draw_text(0, 1, arabic, Style::NONE);

    // Mixed LTR and RTL
    let mixed = "Hello \u{05E9}\u{05DC}\u{05D5}\u{05DD} World";
    buffer.draw_text(0, 2, mixed, Style::NONE);

    // Characters are stored in logical order; reordering for display is
    // the terminal's job.
    for (x, glyph) in (0u32..).zip(['\u{05E9}', '\u{05DC}', '\u{05D5}', '\u{05DD}']) {
        assert_eq!(
            buffer.cell_text(x, 0, None).as_deref(),
            Some(glyph.to_string().as_str())
        );
        assert_eq!(
            buffer.cell_text(6 + x, 2, None).as_deref(),
            Some(glyph.to_string().as_str())
        );
    }
    assert_eq!(buffer.cell_text(0, 1, None).as_deref(), Some("\u{0645}"));
}

#[test]
fn test_e2e_bidi_reorder_and_render() {
    let mut harness = E2EHarness::new("unicode", "bidi_reorder", 20, 2);
    harness
        .log()
        .info("init", "Starting BiDi reorder + render test");

    let logical = "abc אבג";
    let visual = reorder_for_display(logical);
    assert_eq!(visual, "abc גבא", "BiDi reorder should flip RTL run");

    let mut buffer = OptimizedBuffer::new(20, 2);
    buffer.clear(Rgba::BLACK);
    buffer.draw_text(0, 0, &visual, Style::NONE);

    for (idx, ch) in visual.chars().enumerate() {
        let idx_u32 = u32::try_from(idx).expect("index fits u32");
        let cell = buffer
            .get(idx_u32, 0)
            .unwrap_or_else(|| unreachable!("No cell at ({}, 0)", idx));
        assert_eq!(
            cell.content.as_char(),
            Some(ch),
            "Visual order char mismatch at index {idx}"
        );
    }

    let mirrored = reorder_for_display("\u{05D0}(ב)ג.");
    assert_eq!(
        mirrored, ".ג(ב)א",
        "BiDi mirroring should flip parentheses in RTL run"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E BiDi reorder + render works");
}

#[test]
fn test_e2e_bidi_editor_selection_render() {
    let mut harness = E2EHarness::new("unicode", "bidi_editor_selection", 40, 3);
    harness
        .log()
        .info("init", "Starting BiDi editor selection render test");

    let text = "Hello שלום World";
    let rtl = "שלום";
    let byte_start = text.find(rtl).expect("RTL substring should exist");
    let rtl_start = text[..byte_start].chars().count();
    let rtl_end = rtl_start + rtl.chars().count();

    let edit_buffer = EditBuffer::with_text(text);
    let mut view = EditorView::new(edit_buffer);
    let selection_bg = Rgba::from_rgb_u8(60, 60, 120);
    view.set_selection_style(Style::builder().bg(selection_bg).build());
    view.set_selection(rtl_start, rtl_end);

    let mut buffer = OptimizedBuffer::new(40, 3);
    buffer.clear(Rgba::BLACK);
    view.render_to(&mut buffer, 0, 0, 40, 3);

    for (i, ch) in rtl.chars().enumerate() {
        let col = u32::try_from(rtl_start + i).expect("selection index fits u32");
        let cell = buffer
            .get(col, 0)
            .unwrap_or_else(|| unreachable!("No cell at ({col}, 0)"));
        let color_close = |a: Rgba, b: Rgba| {
            const EPS: f32 = 0.01;
            (a.r - b.r).abs() < EPS
                && (a.g - b.g).abs() < EPS
                && (a.b - b.b).abs() < EPS
                && (a.a - b.a).abs() < EPS
        };
        let is_expected_char = cell.content.as_char().is_some_and(|c| c.eq(&ch));
        assert!(
            is_expected_char && color_close(cell.bg, selection_bg),
            "Selected RTL cell should have selection background"
        );
    }

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E BiDi editor selection render works");
}

#[test]
fn test_e2e_grapheme_pool_stress_and_compaction() {
    let mut harness = E2EHarness::new("unicode", "grapheme_pool_stress", 40, 4);
    harness
        .log()
        .info("init", "Starting grapheme pool stress + compaction test");

    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(40, 4);
    let emoji = "👨‍👩‍👧‍👦 Family 🎉 Party 🚀 Rocket";

    for _ in 0..200 {
        buffer.draw_text_with_pool(&mut pool, 0, 0, emoji, Style::NONE);
        buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    }

    let stats = pool.stats();
    harness
        .log()
        .info("stats", format!("Pool stats after clears: {stats:?}"));
    assert!(
        stats.active_slots <= 2,
        "Pool should not leak active slots after clear: {stats:?}"
    );

    let mut ids = Vec::with_capacity(1200);
    for i in 0..1200 {
        let id = pool.alloc(&format!("g{i}"));
        ids.push(id);
    }

    for (i, id) in ids.iter().enumerate() {
        if !matches!(i % 3, 0) {
            pool.decref(*id);
        }
    }

    assert!(pool.should_compact(), "Pool should recommend compaction");
    let result = pool.compact();
    harness
        .log()
        .info("compact", format!("Compaction result: {result:?}"));
    assert!(
        result.slots_freed > 0,
        "Compaction should free slots: {result:?}"
    );

    harness.finish(true);
    eprintln!("[TEST] PASS: E2E grapheme pool stress + compaction works");
}

#[test]
fn test_private_use_area() {
    // Private Use Area characters (U+E000-U+F8FF)
    // These are often used for custom symbols/icons (e.g., Nerd Fonts)
    let pua_char = '\u{E000}';
    let width = display_width_char(pua_char);

    // PUA width is implementation-dependent, but shouldn't panic
    assert!(width <= 2, "PUA character width should be reasonable");
}

#[test]
fn test_surrogates_and_noncharacters() {
    // These shouldn't appear in valid UTF-8, but verify width function handles them
    // Note: Rust strings can't contain unpaired surrogates (they're invalid UTF-8)

    // Noncharacter: U+FFFE
    let nonchar = '\u{FFFE}';
    let width = display_width_char(nonchar);
    assert!(width <= 2);

    // Replacement character: U+FFFD
    let replacement = '\u{FFFD}';
    let width = display_width_char(replacement);
    assert!(width <= 2);
}

// ============================================================================
// Zero-width prefix at a line start (upstream 64fd506e)
// ============================================================================

/// Place the cursor, press Delete once, and return the text and cursor offset.
fn delete_at(text: &str, start: usize) -> (String, usize) {
    let mut editor = EditBuffer::with_text(text);
    editor.set_cursor_by_offset(start);
    editor.delete_forward();
    (editor.text(), editor.cursor().offset)
}

/// A selection range as `selection_range_for` returns it.
type Range = Option<(usize, usize)>;

/// Word and line selection at offset 0, as a double and a triple click make it.
fn word_and_line_at_zero(text: &str) -> (Range, Range) {
    let buffer = opentui::TextBuffer::with_text(text);
    let view = opentui::TextBufferView::new(&buffer);
    (
        view.selection_range_for(0, 0, opentui::SelectionBehavior::Word),
        view.selection_range_for(0, 0, opentui::SelectionBehavior::Line),
    )
}

/// Corpus row `cursor/right-over-zero-width-line-start`.
#[test]
fn right_at_line_start_steps_over_zero_width_prefix() {
    let mut editor = EditBuffer::with_text("\u{200B}ab");
    editor.set_cursor_by_offset(0);
    editor.move_right();
    assert_eq!(editor.cursor().offset, 2);
    editor.move_right();
    assert_eq!(editor.cursor().offset, 3);
}

/// Editor-view row: a joiner and a bare combining mark, then a wide character.
#[test]
fn right_at_line_start_steps_over_joined_prefix_and_wide_char() {
    let mut editor = EditBuffer::with_text("\u{200D}\u{0301}\u{65E5}b");
    editor.set_cursor_by_offset(0);
    editor.move_right();
    assert_eq!(editor.cursor().offset, 3);
}

/// The rule applies at the start of every line, not only offset 0.
#[test]
fn right_at_second_line_start_steps_over_prefix() {
    let mut editor = EditBuffer::with_text("x\n\u{200B}ab");
    editor.set_cursor_by_offset(2);
    editor.move_right();
    assert_eq!(editor.cursor().offset, 4);
}

/// Left lands on the line start, a stop that Right no longer visits.
#[test]
fn left_to_line_start_steps_over_zero_width_prefix() {
    let mut editor = EditBuffer::with_text("\u{200B}ab");
    editor.set_cursor_by_offset(2);
    editor.move_left();
    assert_eq!(editor.cursor().offset, 0);
}

/// Editor-view row and upstream commit message: Delete takes the prefix too.
#[test]
fn delete_at_line_start_takes_prefix_with_next_char() {
    let (text, offset) = delete_at("\u{200B}ab", 0);
    assert_eq!(text, "b");
    assert_eq!(offset, 0);
}

/// Editor-view row: the prefix goes together with the wide character.
#[test]
fn delete_at_line_start_takes_joined_prefix_with_wide_char() {
    let (text, offset) = delete_at("\u{200D}\u{0301}\u{65E5}b", 0);
    assert_eq!(text, "b");
    assert_eq!(offset, 0);
}

/// Corpus row `edit/delete-zero-width-only-text-1`.
#[test]
fn delete_of_zero_width_only_text_empties_it() {
    let (text, offset) = delete_at("\u{200B}", 0);
    assert_eq!(text, "");
    assert_eq!(offset, 0);
}

/// Our rule: a line break is never taken with the prefix.
#[test]
fn delete_of_prefix_before_line_break_keeps_the_break() {
    let (text, offset) = delete_at("\u{200B}\nb", 0);
    assert_eq!(text, "\nb");
    assert_eq!(offset, 0);
}

/// Our rule: only a line start takes the next character; mid-line does not.
#[test]
fn delete_of_mid_line_zero_width_char_takes_it_alone() {
    let (text, offset) = delete_at("a\u{200B}b", 1);
    assert_eq!(text, "ab");
    assert_eq!(offset, 1);
}

#[test]
fn delete_at_line_start_without_prefix_takes_one_grapheme() {
    let (text, offset) = delete_at("e\u{0301}b", 0);
    assert_eq!(text, "b");
    assert_eq!(offset, 0);
}

/// Selection-gesture row: a double click classifies by the first cell-taking
/// character, so the word covers the prefix and both spaces.
#[test]
fn word_selection_after_zero_width_prefix_takes_both_spaces() {
    let (word, _) = word_and_line_at_zero("\u{200B}  hello");
    assert_eq!(word.map(|(start, _)| start), Some(0));
    assert_eq!(word.map(|(_, end)| end), Some(3));
}

/// Selection-gesture row: a triple click skips the prefix before trimming.
#[test]
fn line_selection_after_zero_width_prefix_trims_spaces() {
    let (_, line) = word_and_line_at_zero("\u{200B}  hello");
    assert_eq!(line.map(|(start, _)| start), Some(3));
    assert_eq!(line.map(|(_, end)| end), Some(8));
}

/// Selection-gesture row (before the upstream change): the prefix stays when
/// content follows at once.
#[test]
fn line_selection_keeps_prefix_before_content() {
    let (word, line) = word_and_line_at_zero("\u{200B}hello");
    assert_eq!(word, Some((0, 6)));
    assert_eq!(line, Some((0, 6)));
}
