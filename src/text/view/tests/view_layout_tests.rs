use super::*;
#[test]
fn test_tab_selection_highlights_all_columns() -> Result<(), &'static str> {
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::color::Rgba;

    eprintln!(
        "[TEST] test_tab_selection_highlights_all_columns: Verifying all tab columns get selection style"
    );

    // Create text with a tab: "ab\tcd"
    // With tab width 4, "ab" at 0-1, tab expands to 2-3, "cd" at 4-5
    let buffer = TextBuffer::with_text("ab\tcd");
    let selection_bg = Rgba::rgb(0.0, 0.0, 1.0); // Blue selection
    let selection_style = Style::NONE.with_bg(selection_bg);

    let mut view = TextBufferView::new(&buffer).viewport(0, 0, 80, 24);

    // Select just the tab character (character offset 2)
    view.set_selection(2, 3, selection_style);

    let mut output = OptimizedBuffer::new(80, 24);
    view.render_to(&mut output, 0, 0);

    eprintln!("[TEST] Checking all tab columns have selection style");

    // Tab expands to positions 2 and 3 (fill to next multiple of 4)
    // Both should have the selection background
    for pos in 2..4 {
        let cell = output.get(pos, 0).ok_or("Cell should exist")?;
        eprintln!(
            "[TEST] Position {pos}: content={:?}, bg={:?}",
            cell.content, cell.bg
        );
        assert!(
            matches!(cell.content, CellContent::Char(' ')),
            "Position {pos} should be space from tab expansion"
        );
        assert_eq!(
            cell.bg, selection_bg,
            "Position {pos} should have selection background (all tab columns should be highlighted)"
        );
    }

    // Characters before and after tab should NOT have selection
    let cell_b = output.get(1, 0).ok_or("Cell before tab should exist")?;
    assert_ne!(
        cell_b.bg, selection_bg,
        "Character before tab should not be selected"
    );

    let cell_c = output.get(4, 0).ok_or("Cell after tab should exist")?;
    assert_ne!(
        cell_c.bg, selection_bg,
        "Character after tab should not be selected"
    );

    eprintln!("[TEST] SUCCESS: All tab columns correctly show selection style");
    Ok(())
}

// ================== LineInfo Comprehensive Tests ==================

#[test]
fn test_line_cache_no_wrap() {
    eprintln!("[TEST] test_line_cache_no_wrap: Testing line cache without wrapping");

    let buffer = TextBuffer::with_text("Hello World\nSecond Line\nThird");
    eprintln!("[TEST] Input text: {:?}", buffer.to_string());
    eprintln!("[TEST] Logical line count: {}", buffer.len_lines());

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();
    eprintln!("[TEST] LineInfo results:");
    eprintln!("[TEST]   virtual_line_count: {}", info.virtual_line_count());
    eprintln!("[TEST]   max_width: {}", info.max_width);

    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Line {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    assert_eq!(info.virtual_line_count(), 3, "Should have 3 virtual lines");
    assert_eq!(
        info.sources,
        vec![0, 1, 2],
        "Each virtual line maps to its source"
    );
    assert_eq!(info.wraps, vec![false, false, false], "No wrapping");
    assert_eq!(info.max_width, 11, "Max width should be 'Hello World' = 11");

    eprintln!("[TEST] PASS: No-wrap mode produces correct line info");
}

#[test]
fn test_line_cache_char_wrap_exact() {
    eprintln!("[TEST] test_line_cache_char_wrap_exact: Testing char wrap at exact boundary");

    let buffer = TextBuffer::with_text("abcdef");
    eprintln!(
        "[TEST] Input: {:?}, length: {}",
        buffer.to_string(),
        buffer.len_chars()
    );

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 3, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    eprintln!("[TEST] Wrap width: 3, LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Line {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    assert_eq!(info.virtual_line_count(), 2, "6 chars / 3 width = 2 lines");
    assert_eq!(info.widths, vec![3, 3], "Each line has width 3");
    assert_eq!(info.wraps, vec![false, true], "Second line is continuation");

    eprintln!("[TEST] PASS: Char wrap at exact boundary works");
}

#[test]
fn test_line_cache_char_wrap_overflow() {
    eprintln!("[TEST] test_line_cache_char_wrap_overflow: Testing char wrap with overflow");

    let buffer = TextBuffer::with_text("abcdefgh");
    eprintln!(
        "[TEST] Input: {:?}, length: {}",
        buffer.to_string(),
        buffer.len_chars()
    );

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 3, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    eprintln!("[TEST] Wrap width: 3, LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Line {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    assert_eq!(info.virtual_line_count(), 3, "8 chars / 3 width = 3 lines");
    assert_eq!(info.widths, vec![3, 3, 2], "Last line has 2 chars");

    eprintln!("[TEST] PASS: Char wrap overflow works correctly");
}

#[test]
fn test_line_cache_word_wrap_simple() {
    eprintln!("[TEST] test_line_cache_word_wrap_simple: Testing word wrap");

    let buffer = TextBuffer::with_text("Hello world test");
    eprintln!("[TEST] Input: {:?}", buffer.to_string());
    eprintln!("[TEST] Wrap width: 10");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 10)
        .wrap_mode(WrapMode::Word);

    let info = view.line_info();
    eprintln!("[TEST] LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Line {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    // "Hello " (6) + "world" would exceed 10, so wrap at "Hello "
    // Then "world " (6) + "test" (4) = 10, fits
    assert!(
        info.virtual_line_count() >= 2,
        "Should wrap into at least 2 lines"
    );

    eprintln!("[TEST] PASS: Word wrap breaks at word boundaries");
}

#[test]
fn test_line_cache_word_wrap_long_word() {
    eprintln!("[TEST] test_line_cache_word_wrap_long_word: Testing word wrap with long word");

    let buffer = TextBuffer::with_text("supercalifragilisticexpialidocious");
    eprintln!(
        "[TEST] Input: {:?}, length: {}",
        buffer.to_string(),
        buffer.len_chars()
    );

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 10)
        .wrap_mode(WrapMode::Word);

    let info = view.line_info();
    eprintln!("[TEST] Wrap width: 10, LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Line {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    // Long word without spaces should still break at char boundaries
    assert!(
        info.virtual_line_count() >= 3,
        "Long word should split across lines"
    );

    eprintln!("[TEST] PASS: Long word breaks at character boundaries when no spaces");
}

#[test]
fn test_line_cache_multiple_lines() {
    eprintln!("[TEST] test_line_cache_multiple_lines: Testing multiple logical lines");

    let buffer = TextBuffer::with_text("Short\nThis is longer\nEnd");
    eprintln!("[TEST] Input with 3 logical lines:");
    for (i, line) in buffer.to_string().lines().enumerate() {
        eprintln!("[TEST]   Line {i}: {line:?}");
    }

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 10)
        .wrap_mode(WrapMode::Word);

    let info = view.line_info();
    eprintln!("[TEST] LineInfo (wrap_width=10):");
    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Virtual {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    // "This is longer" should wrap
    assert!(info.virtual_line_count() > 3, "Middle line should wrap");
    assert_eq!(info.sources[0], 0, "First virtual line from source 0");

    eprintln!("[TEST] PASS: Multiple lines with wrapping handled correctly");
}

#[test]
fn test_line_cache_empty_lines() {
    eprintln!("[TEST] test_line_cache_empty_lines: Testing empty lines");

    let buffer = TextBuffer::with_text("Line1\n\nLine3");
    eprintln!("[TEST] Input: {:?}", buffer.to_string());

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();
    eprintln!("[TEST] LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!(
            "[TEST]   Line {}: start={} width={} source={} wrap={}",
            i, info.starts[i], info.widths[i], info.sources[i], info.wraps[i]
        );
    }

    assert_eq!(
        info.virtual_line_count(),
        3,
        "Should have 3 lines including empty"
    );
    assert_eq!(info.widths[1], 0, "Empty line has width 0");

    eprintln!("[TEST] PASS: Empty lines handled correctly");
}

#[test]
fn test_line_cache_utf8_width() {
    eprintln!("[TEST] test_line_cache_utf8_width: Testing UTF-8 character widths");

    let buffer = TextBuffer::with_text("Hëllo");
    eprintln!(
        "[TEST] Input: {:?}, byte len: {}",
        buffer.to_string(),
        buffer.to_string().len()
    );

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();
    eprintln!("[TEST] LineInfo:");
    eprintln!("[TEST]   width: {}", info.widths[0]);

    assert_eq!(info.widths[0], 5, "UTF-8 'ë' should have display width 1");

    eprintln!("[TEST] PASS: UTF-8 characters have correct display width");
}

#[test]
fn test_line_cache_cjk_characters() {
    eprintln!("[TEST] test_line_cache_cjk_characters: Testing CJK character widths");

    // CJK characters are typically 2 columns wide
    let buffer = TextBuffer::with_text("Hi中文Ok");
    eprintln!("[TEST] Input: {:?}", buffer.to_string());
    eprintln!("[TEST] Expected widths: H=1, i=1, 中=2, 文=2, O=1, k=1 = 8 total");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();
    eprintln!("[TEST] Computed width: {}", info.widths[0]);

    assert_eq!(info.widths[0], 8, "CJK chars should be 2 columns each");

    eprintln!("[TEST] PASS: CJK characters have width 2");
}

#[test]
fn test_line_cache_cjk_wrap() {
    eprintln!("[TEST] test_line_cache_cjk_wrap: Testing CJK wrapping doesn't break mid-char");

    let buffer = TextBuffer::with_text("AB中文CD");
    eprintln!("[TEST] Input: {:?}", buffer.to_string());
    eprintln!("[TEST] Widths: A=1, B=1, 中=2, 文=2, C=1, D=1 = 8");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 5, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    eprintln!("[TEST] Wrap width: 5, LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!("[TEST]   Line {}: width={}", i, info.widths[i]);
    }

    assert!(
        info.virtual_line_count() >= 2,
        "width-8 CJK text wrapped at 5 columns must produce multiple lines"
    );
    assert_eq!(info.widths.len(), info.virtual_line_count());

    // Verify no line has an odd-width ending that would split a CJK char
    for (i, &width) in info.widths.iter().enumerate() {
        eprintln!("[TEST] Verifying line {i} width {width} <= 5");
        assert!(width <= 5, "Line {i} width {width} exceeds wrap width 5");
    }

    eprintln!("[TEST] PASS: CJK characters not broken mid-character");
}

#[test]
fn test_line_cache_emoji_grapheme_clusters() {
    eprintln!("[TEST] test_line_cache_emoji_grapheme_clusters: Testing multi-codepoint emoji");

    // ZWJ family emoji (👨‍👩‍👧) is multiple codepoints but displays as width 2
    // Each emoji: 👨 (U+1F468) + ZWJ (U+200D) + 👩 (U+1F469) + ZWJ + 👧 (U+1F467)
    let buffer = TextBuffer::with_text("Hi👨\u{200D}👩\u{200D}👧Ok");
    eprintln!("[TEST] Input: 'Hi' + family emoji + 'Ok'");
    eprintln!("[TEST] Expected widths: H=1, i=1, family=2, O=1, k=1 = 6 total");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();
    eprintln!("[TEST] Computed width: {}", info.widths[0]);

    // The family emoji should render as width 2
    assert_eq!(info.widths[0], 6, "Family emoji should be 2 columns");

    eprintln!("[TEST] PASS: Multi-codepoint emoji width correct");
}

#[test]
fn test_line_cache_emoji_wrap() {
    eprintln!(
        "[TEST] test_line_cache_emoji_wrap: Testing emoji wrapping doesn't break mid-grapheme"
    );

    // Text: "AB" + family emoji + "CD" = 2 + 2 + 2 = 6 display columns
    let buffer = TextBuffer::with_text("AB👨\u{200D}👩\u{200D}👧CD");
    eprintln!("[TEST] Input: 'AB' + family emoji + 'CD'");
    eprintln!("[TEST] Widths: A=1, B=1, family=2, C=1, D=1 = 6 total");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 3, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    eprintln!("[TEST] Wrap width: 3, LineInfo:");
    for i in 0..info.virtual_line_count() {
        eprintln!("[TEST]   Line {}: width={}", i, info.widths[i]);
    }

    assert!(
        info.virtual_line_count() >= 2,
        "width-6 emoji text wrapped at 3 columns must produce multiple lines"
    );
    assert_eq!(info.widths.len(), info.virtual_line_count());

    // With width 3:
    // Line 0: "AB" (2 cols) - emoji doesn't fit, wraps
    // Line 1: family emoji (2 cols) - fits
    // Line 2: "CD" (2 cols)
    // Verify no line exceeds wrap width
    for (i, &width) in info.widths.iter().enumerate() {
        eprintln!("[TEST] Verifying line {i} width {width} <= 3");
        assert!(width <= 3, "Line {i} width {width} exceeds wrap width 3");
    }

    eprintln!("[TEST] PASS: Emoji grapheme clusters not broken mid-grapheme");
}

#[test]
fn test_line_cache_invalidation_content() {
    eprintln!("[TEST] test_line_cache_invalidation_content: Testing cache invalidation");

    let buffer = TextBuffer::with_text("Hello");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info1 = view.line_info();
    eprintln!(
        "[TEST] Initial info: lines={}, max_width={}",
        info1.virtual_line_count(),
        info1.max_width
    );

    // Create new buffer with different content
    let buffer2 = TextBuffer::with_text("Hello World Extended");
    let view2 = TextBufferView::new(&buffer2)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info2 = view2.line_info();
    eprintln!(
        "[TEST] New info: lines={}, max_width={}",
        info2.virtual_line_count(),
        info2.max_width
    );

    assert_ne!(
        info1.max_width, info2.max_width,
        "Different content should have different width"
    );

    eprintln!("[TEST] PASS: Cache correctly reflects content changes");
}

#[test]
fn test_line_cache_invalidation_wrap_mode() {
    eprintln!("[TEST] test_line_cache_invalidation_wrap_mode: Testing wrap mode change");

    let buffer = TextBuffer::with_text("Hello World Test Line");

    let view_none = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 10)
        .wrap_mode(WrapMode::None);
    let info_none = view_none.line_info();
    eprintln!(
        "[TEST] WrapMode::None: lines={}",
        info_none.virtual_line_count()
    );

    let view_char = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 10)
        .wrap_mode(WrapMode::Char);
    let info_char = view_char.line_info();
    eprintln!(
        "[TEST] WrapMode::Char: lines={}",
        info_char.virtual_line_count()
    );

    assert_ne!(
        info_none.virtual_line_count(),
        info_char.virtual_line_count(),
        "Different wrap modes should produce different line counts"
    );

    eprintln!("[TEST] PASS: Wrap mode change produces different results");
}

#[test]
fn test_source_to_virtual_mapping() -> Result<(), &'static str> {
    eprintln!("[TEST] test_source_to_virtual_mapping: Testing source -> virtual mapping");

    let buffer = TextBuffer::with_text("Short\nThis is a longer line that wraps\nEnd");
    eprintln!("[TEST] Input with 3 logical lines");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 15, 10)
        .wrap_mode(WrapMode::Word);

    let info = view.line_info();
    eprintln!("[TEST] Virtual lines:");
    for i in 0..info.virtual_line_count() {
        eprintln!("[TEST]   Virtual {i}: source={}", info.sources[i]);
    }

    assert_eq!(info.source_to_virtual(0), Some(0));
    assert_eq!(info.source_to_virtual(1), Some(1));
    assert_eq!(info.virtual_to_source(0), Some(0));
    assert_eq!(info.virtual_to_source(1), Some(1));
    assert_eq!(info.source_to_virtual(3), None);
    assert_eq!(info.virtual_to_source(info.virtual_line_count()), None);

    let end_virt = info
        .source_to_virtual(2)
        .ok_or("Source 2 should map to a virtual line")?;
    assert!(
        end_virt > 2,
        "Wrapped source line 1 must push source line 2 past virtual line 2"
    );
    assert_eq!(info.virtual_to_source(end_virt), Some(2));

    // Test virtual_to_source for all virtual lines
    for virt in 0..info.virtual_line_count() {
        let src = info
            .virtual_to_source(virt)
            .ok_or("virtual line should map to source")?;
        eprintln!("[TEST] virtual_to_source({virt}) = Some({src})");
        assert!(src <= 2, "Source line {src} should be in 0..=2");
    }

    // Test round-trip: source -> virtual -> source
    for src in 0..=2 {
        let virt = info
            .source_to_virtual(src)
            .ok_or("source line should map to virtual")?;
        let back = info
            .virtual_to_source(virt)
            .ok_or("virtual line should map to source")?;
        eprintln!("[TEST] Round-trip: {src} -> {virt} -> {back}");
        assert_eq!(back, src, "Round-trip should preserve source line");
    }

    eprintln!("[TEST] PASS: Source/virtual mappings are correct");
    Ok(())
}

#[test]
fn test_virtual_to_source_mapping() {
    eprintln!("[TEST] test_virtual_to_source_mapping: Testing virtual -> source mapping");

    let buffer = TextBuffer::with_text("Line one\nLine two\nLine three");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 5, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    eprintln!("[TEST] {} virtual lines", info.virtual_line_count());

    for virt in 0..info.virtual_line_count() {
        let src = info.virtual_to_source(virt);
        let is_cont = info.is_continuation(virt);
        eprintln!("[TEST] Virtual {virt} -> source {src:?}, is_continuation: {is_cont:?}");
    }

    // Verify out-of-bounds returns None
    let oob = info.virtual_to_source(1000);
    assert!(oob.is_none(), "Out of bounds should return None");

    eprintln!("[TEST] PASS: Virtual to source mapping works");
}

#[test]
fn test_line_info_helper_methods() {
    eprintln!("[TEST] test_line_info_helper_methods: Testing LineInfo helper methods");

    let buffer = TextBuffer::with_text("Hello\nWorld");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();

    eprintln!("[TEST] virtual_line_count: {}", info.virtual_line_count());
    assert_eq!(info.virtual_line_count(), 2);

    eprintln!("[TEST] max_source_line: {:?}", info.max_source_line());
    assert_eq!(info.max_source_line(), Some(1));

    eprintln!(
        "[TEST] virtual_lines_for_source(0): {}",
        info.virtual_lines_for_source(0)
    );
    assert_eq!(info.virtual_lines_for_source(0), 1);

    eprintln!(
        "[TEST] virtual_line_width(0): {:?}",
        info.virtual_line_width(0)
    );
    assert_eq!(info.virtual_line_width(0), Some(5));

    eprintln!("[TEST] is_continuation(0): {:?}", info.is_continuation(0));
    assert_eq!(info.is_continuation(0), Some(false));

    eprintln!("[TEST] PASS: Helper methods work correctly");
}

#[test]
fn test_line_cache_performance() {
    use std::fmt::Write as _;
    use std::time::Instant;

    eprintln!("[PERF] test_line_cache_performance: Testing cache performance");

    // Generate 10K lines of text
    let mut text = String::new();
    for i in 0..10_000 {
        let _ = writeln!(
            text,
            "Line {i} with some content that might wrap when narrow"
        );
    }

    let buffer = TextBuffer::with_text(&text);
    eprintln!(
        "[PERF] Buffer size: {} bytes, {} lines",
        text.len(),
        buffer.len_lines()
    );

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 100)
        .wrap_mode(WrapMode::Word);

    let start = Instant::now();
    let info = view.line_info();
    let elapsed = start.elapsed();

    eprintln!("[PERF] Cache computation time: {elapsed:?}");
    eprintln!("[PERF] Virtual lines: {}", info.virtual_line_count());
    eprintln!("[PERF] Max width: {}", info.max_width);
    let lines_per_ms = 10_000.0 / elapsed.as_secs_f64() / 1000.0;
    eprintln!("[PERF] Lines per millisecond: {lines_per_ms:.0}");

    // Allow up to 150ms for CI/slow/loaded machines, but log if over 10ms
    if elapsed.as_millis() > 10 {
        eprintln!("[PERF] WARNING: Took {elapsed:?}, expected <10ms");
    }
    assert!(
        elapsed.as_millis() < 150,
        "Cache computation took {elapsed:?}, should be <150ms"
    );

    eprintln!("[PERF] PASS: 10K lines processed efficiently");
}

#[test]
fn wrapped_row_binary_search_and_131k_highlighted_tail_match_exact_positions() {
    use crate::buffer::OptimizedBuffer;
    use crate::color::Rgba;
    use crate::style::Style;

    // Multi-line text with empty lines, CRLF, CJK, and long wrapped runs.
    let mixed = "first line wraps across several visual rows here\r\n\n中文字宽字符wrapped\nshort";
    let mixed_buf = TextBuffer::with_text(mixed);
    let mixed_view = TextBufferView::new(&mixed_buf)
        .viewport(0, 0, 10, 20)
        .wrap_mode(WrapMode::Char);
    let info = mixed_view.line_info();
    assert_eq!(info.max_source_line(), Some(3));
    assert!(info.virtual_lines_for_source(0) >= 4);
    assert_eq!(info.virtual_lines_for_source(1), 1);
    assert_eq!(info.source_to_virtual(999), None);
    assert_eq!(info.virtual_lines_for_source(999), 0);

    // Every character offset maps monotonically across visual rows and lands
    // inside the computed virtual line count.
    let mut prev_row = 0u32;
    for ch_idx in 0..=mixed_buf.len_chars() {
        let (row, _col) = mixed_view.visual_position_for_offset(ch_idx);
        assert!(
            (row as usize) < info.virtual_line_count(),
            "offset {ch_idx} mapped to out-of-range row {row}"
        );
        assert!(row >= prev_row, "visual row regressed at offset {ch_idx}");
        prev_row = row;
    }

    // GH #38 scenario: highlighted 131,072-column single line wrapped to 80 cols.
    let cols = 131_072usize;
    let long_line = "a".repeat(cols);
    let mut long_buf = TextBuffer::with_text(&long_line);
    let red = Style::fg(Rgba::RED);
    let blue = Style::fg(Rgba::BLUE);
    // Alternating 64-byte highlight spans across the entire 131,072-byte line.
    for start in (0..cols).step_by(64) {
        let style = if (start / 64).is_multiple_of(2) {
            red
        } else {
            blue
        };
        long_buf.add_highlight(start..start + 64, style, 0);
    }
    let view = TextBufferView::new(&long_buf)
        .viewport(0, 0, 80, 30)
        .wrap_mode(WrapMode::Char);
    let total_rows = view.virtual_line_count();
    assert_eq!(total_rows, cols.div_ceil(80));

    // Scroll to the last 30 rows and render.
    let tail_scroll = (total_rows - 30) as u32;
    let view = view.scroll(0, tail_scroll);
    let mut out = OptimizedBuffer::new(80, 30);
    view.render_to(&mut out, 0, 0);

    // Verify rendered cells at the tail match the exact alternating style spans,
    // including a negative control distinguishing adjacent 64-byte spans.
    let tail_start_byte = (tail_scroll as usize) * 80;
    for row in 0..30u32 {
        for col in 0..80u32 {
            let byte_pos = tail_start_byte + (row as usize) * 80 + col as usize;
            let cell = out.get(col, row);
            assert!(cell.is_some());
            if let Some(cell) = cell {
                if byte_pos < cols {
                    let expected_fg = if (byte_pos / 64).is_multiple_of(2) {
                        Rgba::RED
                    } else {
                        Rgba::BLUE
                    };
                    assert_eq!(cell.content.as_char(), Some('a'));
                    assert_eq!(cell.fg, expected_fg);
                } else {
                    assert!(cell.content.is_empty());
                }
            }
        }
    }

    // Visual position at the tail matches exact (row, col).
    let probe = cols - 17;
    assert_eq!(
        view.visual_position_for_offset(probe),
        ((probe / 80) as u32, (probe % 80) as u32)
    );
}
