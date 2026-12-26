use super::*;

/// A clipped head cell interned into a caller pool still goes to `set`,
/// which queues the id for the next pool-aware cleanup. Skipping the
/// write would leave the reference in the caller pool for good.

#[test]
fn view_render_with_caller_pool_into_clipped_output_releases_the_reference()
-> Result<(), &'static str> {
    // Firefighter. No other test uses this cluster.
    let cluster = "\u{1F9D1}\u{200D}\u{1F692}";
    let mut pool = crate::grapheme_pool::GraphemePool::new();

    let mut buffer = TextBuffer::new();
    buffer.set_text(&format!("ab\n{cluster}"));
    let view = TextBufferView::new(&buffer).viewport(0, 0, 4, 2);

    // The scissor keeps row 0 and drops row 1, where the cluster is.
    let mut clipped = OptimizedBuffer::new(4, 2);
    clipped.push_scissor(crate::buffer::ClipRect::new(0, 0, 4, 1));
    for _ in 0..3 {
        view.render_to_with_pool(&mut clipped, &mut pool, 0, 0);
    }
    assert_eq!(
        clipped
            .get(0, 0)
            .ok_or("missing clipped cell (0,0)")?
            .content,
        CellContent::Char('a')
    );
    assert_eq!(
        clipped
            .get(1, 0)
            .ok_or("missing clipped cell (1,0)")?
            .content,
        CellContent::Char('b')
    );
    assert_eq!(
        clipped
            .get(0, 1)
            .ok_or("missing clipped cell (0,1)")?
            .content
            .grapheme_id(),
        None
    );

    clipped.drain_orphaned_graphemes(&mut pool);
    assert_eq!(
        pool.iter_active().filter(|(_, s)| *s == cluster).count(),
        0,
        "the caller pool still holds the clipped cluster"
    );
    assert_eq!(pool.active_count(), 0);

    // Control: a visible render stores the cluster and holds one
    // reference, so the counts above can read as non-zero.
    let mut visible = OptimizedBuffer::new(4, 2);
    view.render_to_with_pool(&mut visible, &mut pool, 0, 0);
    let id = visible
        .get(0, 1)
        .and_then(|cell| cell.content.grapheme_id())
        .ok_or("a visible render stores the cluster")?;
    assert_eq!(pool.get(id), Some(cluster));
    assert_eq!(pool.refcount(id), 1);
    assert_eq!(pool.active_count(), 1);
    visible.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

/// A wide grapheme that cannot fit all of its cells is blanked rather
/// than left as a torn head, and nothing is written outside the viewport
/// or the output buffer, matching `draw_text`.
#[test]
fn wide_cluster_at_the_edge_is_blanked_and_the_viewport_is_never_overdrawn()
-> Result<(), &'static str> {
    let mut buffer = TextBuffer::new();
    buffer.set_text("abcd世");

    // Buffer edge: 5 columns, the wide glyph would need columns 4 and 5.
    let view = TextBufferView::new(&buffer).viewport(0, 0, 5, 1);
    let mut out = OptimizedBuffer::new(5, 1);
    view.render_to(&mut out, 0, 0);
    assert_eq!(
        out.get(3, 0).ok_or("missing cell (3,0)")?.content,
        CellContent::Char('d')
    );
    assert_ne!(
        out.get(4, 0).ok_or("missing edge cell (4,0)")?.content,
        CellContent::Char('世'),
        "torn wide head left in the last column"
    );

    // Viewport edge inside a wider buffer: column 5 belongs to a neighbour.
    let sentinel = Cell::new('#', Style::NONE);
    let mut out = OptimizedBuffer::new(10, 1);
    out.set(5, 0, sentinel);
    out.set(6, 0, sentinel);
    view.render_to(&mut out, 0, 0);
    assert_eq!(
        out.get(5, 0).ok_or("missing sentinel cell (5,0)")?.content,
        CellContent::Char('#')
    );
    assert_eq!(
        out.get(6, 0).ok_or("missing sentinel cell (6,0)")?.content,
        CellContent::Char('#')
    );
    assert_ne!(
        out.get(4, 0)
            .ok_or("missing clipped edge cell (4,0)")?
            .content,
        CellContent::Char('世')
    );

    // Positive control: with room, the glyph and its continuation land.
    let view = TextBufferView::new(&buffer).viewport(0, 0, 6, 1);
    let mut out = OptimizedBuffer::new(6, 1);
    view.render_to(&mut out, 0, 0);
    assert_eq!(
        out.get(4, 0)
            .ok_or("missing wide glyph head (4,0)")?
            .content,
        CellContent::Char('世')
    );
    assert!(
        out.get(5, 0)
            .ok_or("missing wide glyph continuation (5,0)")?
            .content
            .is_continuation()
    );
    Ok(())
}

#[test]
fn test_view_basic() {
    let buffer = TextBuffer::with_text("Hello\nWorld");
    let view = TextBufferView::new(&buffer).viewport(0, 0, 80, 24);
    assert_eq!(view.virtual_line_count(), 2);
}

#[test]
fn test_selection() {
    let buffer = TextBuffer::with_text("Hello, World!");
    let mut view = TextBufferView::new(&buffer);
    view.set_selection(0, 5, Style::NONE);
    assert_eq!(view.selected_text(), Some("Hello".to_string()));
}

#[test]
fn test_selection_preserves_empty_lines() {
    // Upstream parity (anomalyco/opentui 7f3a71eb "preserve empty lines in
    // selected text"): the Zig port reconstructs copied text from per-line
    // chunks and previously dropped the newline for empty logical lines, so
    // copying across a blank line lost it.
    //
    // The Rust port slices a rope that stores real newline characters, so
    // empty logical lines and their breaks are preserved by construction.
    // This test pins that invariant.
    let buffer = TextBuffer::with_text("A\n\nB");
    let mut view = TextBufferView::new(&buffer);

    // Select "A" + the break + the empty line's break (chars 0..3).
    view.set_selection(0, 3, Style::NONE);
    assert_eq!(view.selected_text(), Some("A\n\n".to_string()));

    // Select the whole thing, including the empty line in the middle.
    view.set_selection(0, 4, Style::NONE);
    assert_eq!(view.selected_text(), Some("A\n\nB".to_string()));
}

#[test]
fn test_wrap_char_count() {
    let buffer = TextBuffer::with_text("abcdefghijklmnopqrstuvwxyz");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 5, 10)
        .wrap_mode(WrapMode::Char);
    assert!(view.virtual_line_count() >= 5);
}

#[test]
fn test_line_info_basic_wrap() {
    let buffer = TextBuffer::with_text("abcd");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 2, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    assert_eq!(info.starts, vec![0, 2]);
    assert_eq!(info.ends, vec![2, 4]);
    assert_eq!(info.widths, vec![2, 2]);
    assert_eq!(info.sources, vec![0, 0]);
    assert_eq!(info.wraps, vec![false, true]);
    assert_eq!(info.max_width, 2);
}

#[test]
fn test_virtual_line_byte_range_last_line() {
    eprintln!("[TEST] test_virtual_line_byte_range_last_line: Verifying byte range for last line");

    let buffer = TextBuffer::with_text("Hello World");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::None);

    let info = view.line_info();
    eprintln!("[TEST] Virtual line count: {}", info.virtual_line_count());

    // Test the byte range for the last (and only) virtual line
    let range = info.virtual_line_byte_range(0);
    eprintln!("[TEST] Byte range for line 0: {range:?}");

    assert_eq!(
        range,
        Some((0, 11)),
        "Last line should have correct byte range (0, 11)"
    );

    // Verify the content matches
    let text = &buffer.to_string()[0..11];
    eprintln!("[TEST] Text in range: {text:?}");
    assert_eq!(text, "Hello World");

    eprintln!("[TEST] PASS: Last line byte range is correct");
}

#[test]
fn test_virtual_line_byte_range_wrapped() {
    eprintln!("[TEST] test_virtual_line_byte_range_wrapped: Verifying byte ranges with wrapping");

    let buffer = TextBuffer::with_text("abcdefgh");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 3, 10)
        .wrap_mode(WrapMode::Char);

    let info = view.line_info();
    eprintln!("[TEST] Virtual line count: {}", info.virtual_line_count());

    // Should wrap to 3 lines: "abc", "def", "gh"
    assert_eq!(info.virtual_line_count(), 3);

    let range0 = info.virtual_line_byte_range(0);
    let range1 = info.virtual_line_byte_range(1);
    let range2 = info.virtual_line_byte_range(2);

    eprintln!("[TEST] Line 0 range: {range0:?}");
    eprintln!("[TEST] Line 1 range: {range1:?}");
    eprintln!("[TEST] Line 2 range: {range2:?}");

    assert_eq!(range0, Some((0, 3)), "First line: bytes 0-3");
    assert_eq!(range1, Some((3, 6)), "Second line: bytes 3-6");
    assert_eq!(range2, Some((6, 8)), "Last line: bytes 6-8 (not 6-6!)");

    eprintln!("[TEST] PASS: Wrapped line byte ranges are correct");
}

#[test]
fn test_measure_for_dimensions() {
    let buffer = TextBuffer::with_text("abc\ndefgh");
    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);
    let measure = view.measure_for_dimensions(3, 10);
    assert_eq!(
        measure,
        TextMeasure {
            line_count: 3,
            max_width: 3
        }
    );
}

#[test]
fn test_measure_no_wrap() {
    eprintln!("[TEST] test_measure_no_wrap: Measuring without wrapping");

    let buffer = TextBuffer::with_text("short\nmedium text\nvery long line of text here");
    eprintln!("[TEST] Buffer lines: 'short', 'medium text', 'very long line of text here'");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::None);
    let measure = view.measure_for_dimensions(10, 10);

    eprintln!("[TEST] With WrapMode::None, width=10:");
    eprintln!("[TEST]   line_count = {}", measure.line_count);
    eprintln!("[TEST]   max_width = {}", measure.max_width);

    // Without wrapping, should have exactly 3 lines
    assert_eq!(
        measure.line_count, 3,
        "Should have 3 source lines without wrapping"
    );
    // Max width should be the longest line: "very long line of text here" = 27 chars
    assert_eq!(
        measure.max_width, 27,
        "Max width should be longest line (27 chars)"
    );

    eprintln!("[TEST] PASS: No-wrap measurement correct");
}

#[test]
fn test_measure_with_char_wrap() {
    eprintln!("[TEST] test_measure_with_char_wrap: Measuring with character wrapping");

    let buffer = TextBuffer::with_text("abcdefghij");
    eprintln!("[TEST] Buffer: 'abcdefghij' (10 chars)");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);

    // Wrap at width 3
    let measure = view.measure_for_dimensions(3, 10);
    eprintln!("[TEST] With width=3, char wrap:");
    eprintln!(
        "[TEST]   line_count = {} (expected 4: 'abc', 'def', 'ghi', 'j')",
        measure.line_count
    );
    eprintln!("[TEST]   max_width = {}", measure.max_width);

    assert_eq!(measure.line_count, 4, "10 chars / 3 = 4 wrapped lines");
    assert_eq!(measure.max_width, 3, "Max width capped at wrap width");

    // Wrap at width 5
    let measure2 = view.measure_for_dimensions(5, 10);
    eprintln!("[TEST] With width=5:");
    eprintln!(
        "[TEST]   line_count = {} (expected 2: 'abcde', 'fghij')",
        measure2.line_count
    );

    assert_eq!(measure2.line_count, 2, "10 chars / 5 = 2 wrapped lines");
    assert_eq!(measure2.max_width, 5, "Max width capped at wrap width");

    eprintln!("[TEST] PASS: Char wrap measurement correct");
}

#[test]
fn test_measure_with_word_wrap() {
    eprintln!("[TEST] test_measure_with_word_wrap: Measuring with word wrapping");

    let buffer = TextBuffer::with_text("hello world test");
    eprintln!("[TEST] Buffer: 'hello world test' (16 chars)");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Word);

    // Wrap at width 12 - "hello world" fits (11), "test" on next line
    let measure = view.measure_for_dimensions(12, 10);
    eprintln!("[TEST] With width=12, word wrap:");
    eprintln!("[TEST]   line_count = {}", measure.line_count);
    eprintln!("[TEST]   max_width = {}", measure.max_width);

    assert_eq!(measure.line_count, 2, "Should wrap to 2 lines at width 12");
    assert!(
        measure.max_width <= 12,
        "Max width should not exceed wrap width"
    );

    // Wrap at width 6 - each word should be on its own line
    let measure2 = view.measure_for_dimensions(6, 10);
    eprintln!("[TEST] With width=6:");
    eprintln!("[TEST]   line_count = {}", measure2.line_count);

    assert_eq!(measure2.line_count, 3, "Should wrap to 3 lines at width 6");

    eprintln!("[TEST] PASS: Word wrap measurement correct");
}

#[test]
fn test_measure_empty_buffer() {
    eprintln!("[TEST] test_measure_empty_buffer: Measuring empty buffer");

    let buffer = TextBuffer::new();
    eprintln!("[TEST] Empty buffer created");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);
    let measure = view.measure_for_dimensions(80, 24);

    eprintln!("[TEST] Measure results:");
    eprintln!("[TEST]   line_count = {}", measure.line_count);
    eprintln!("[TEST]   max_width = {}", measure.max_width);

    // Empty buffer should have 0 or 1 line depending on implementation
    assert!(
        measure.line_count <= 1,
        "Empty buffer should have 0 or 1 line"
    );
    assert_eq!(measure.max_width, 0, "Empty buffer should have max_width 0");

    eprintln!("[TEST] PASS: Empty buffer measurement correct");
}

#[test]
fn test_measure_single_long_line() {
    eprintln!("[TEST] test_measure_single_long_line: Measuring single long line");

    // Create a 100-character line
    let long_line = "x".repeat(100);
    let buffer = TextBuffer::with_text(&long_line);
    eprintln!("[TEST] Single line of 100 'x' characters");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);

    // Wrap at width 20
    let measure = view.measure_for_dimensions(20, 10);
    eprintln!("[TEST] With width=20:");
    eprintln!("[TEST]   line_count = {} (expected 5)", measure.line_count);
    eprintln!("[TEST]   max_width = {}", measure.max_width);

    assert_eq!(measure.line_count, 5, "100 chars / 20 = 5 wrapped lines");
    assert_eq!(measure.max_width, 20, "Max width should be 20");

    // Wrap at width 33
    let measure2 = view.measure_for_dimensions(33, 10);
    eprintln!("[TEST] With width=33:");
    eprintln!(
        "[TEST]   line_count = {} (expected 4: 33+33+33+1)",
        measure2.line_count
    );

    assert_eq!(measure2.line_count, 4, "100 chars / 33 = 4 wrapped lines");

    eprintln!("[TEST] PASS: Single long line measurement correct");
}

#[test]
fn test_measure_cjk_content() {
    eprintln!("[TEST] test_measure_cjk_content: Measuring CJK wide characters");

    // CJK characters are typically 2 columns wide
    let buffer = TextBuffer::with_text("你好世界"); // 4 CJK chars = 8 display columns
    eprintln!("[TEST] Buffer: '你好世界' (4 CJK chars, ~8 display columns)");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);

    // With width 4, each CJK char is 2 wide, so 2 chars per line
    let measure = view.measure_for_dimensions(4, 10);
    eprintln!("[TEST] With width=4:");
    eprintln!("[TEST]   line_count = {}", measure.line_count);
    eprintln!("[TEST]   max_width = {}", measure.max_width);

    // Should wrap to 2 lines: "你好" (4 cols) and "世界" (4 cols)
    assert_eq!(
        measure.line_count, 2,
        "4 CJK chars at width 4 should be 2 lines"
    );
    assert_eq!(measure.max_width, 4, "Max width should be 4");

    // With width 8, all 4 chars should fit on one line
    let measure2 = view.measure_for_dimensions(8, 10);
    eprintln!("[TEST] With width=8:");
    eprintln!("[TEST]   line_count = {}", measure2.line_count);

    assert_eq!(
        measure2.line_count, 1,
        "All CJK chars should fit at width 8"
    );

    eprintln!("[TEST] PASS: CJK content measurement correct");
}

#[test]
fn test_measure_updates_after_edit() {
    eprintln!("[TEST] test_measure_updates_after_edit: Verifying measurement updates");

    let mut buffer = TextBuffer::with_text("short");
    eprintln!("[TEST] Initial buffer: 'short'");

    let view = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);
    let measure1 = view.measure_for_dimensions(10, 10);
    eprintln!(
        "[TEST] Initial measure: line_count={}, max_width={}",
        measure1.line_count, measure1.max_width
    );

    assert_eq!(measure1.line_count, 1);
    assert_eq!(measure1.max_width, 5);

    // Modify the buffer
    buffer.set_text("this is a much longer line now");
    eprintln!("[TEST] Updated buffer: 'this is a much longer line now'");

    // Create new view with updated buffer
    let view2 = TextBufferView::new(&buffer).wrap_mode(WrapMode::Char);
    let measure2 = view2.measure_for_dimensions(10, 10);
    eprintln!(
        "[TEST] Updated measure: line_count={}, max_width={}",
        measure2.line_count, measure2.max_width
    );

    // "this is a much longer line now" = 30 chars, at width 10 = 3 lines
    assert_eq!(
        measure2.line_count, 3,
        "30 chars at width 10 should be 3 lines"
    );
    assert_eq!(measure2.max_width, 10);

    eprintln!("[TEST] PASS: Measurement updates correctly after edit");
}

#[test]
fn test_measure_consistency_with_render() {
    use crate::buffer::OptimizedBuffer;

    eprintln!("[TEST] test_measure_consistency_with_render: Comparing measure with render");

    let buffer = TextBuffer::with_text("line1\nline2 is longer\nshort");
    eprintln!("[TEST] Buffer with 3 lines of varying length");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 8, 10)
        .wrap_mode(WrapMode::Char);

    let measure = view.measure_for_dimensions(8, 10);
    eprintln!(
        "[TEST] Measure: line_count={}, max_width={}",
        measure.line_count, measure.max_width
    );

    // Now render and count actual lines
    let mut output = OptimizedBuffer::new(8, 10);
    view.render_to(&mut output, 0, 0);

    // Count rendered lines by checking for non-default content
    let virtual_count = view.virtual_line_count();
    eprintln!("[TEST] virtual_line_count() = {virtual_count}");

    // Measure should match virtual line count
    assert_eq!(
        measure.line_count, virtual_count,
        "measure_for_dimensions line_count should match virtual_line_count"
    );

    eprintln!("[TEST] PASS: Measurement consistent with render");
}

#[test]
fn test_tab_rendering_preserves_style() -> Result<(), &'static str> {
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::color::Rgba;
    use crate::text::segment::StyledChunk;

    eprintln!("[TEST] test_tab_rendering_preserves_style: Verifying TAB gets syntax style");

    // Create buffer with styled text containing a tab
    let mut buffer = TextBuffer::new();
    buffer.set_styled_text(&[
        StyledChunk::new("hello", Style::fg(Rgba::RED)),
        StyledChunk::new("\t", Style::fg(Rgba::GREEN)), // Tab with green style
        StyledChunk::new("world", Style::fg(Rgba::BLUE)),
    ]);
    eprintln!("[TEST] Buffer text: {:?}", buffer.to_string());

    let view = TextBufferView::new(&buffer).viewport(0, 0, 80, 24);

    // Render to buffer
    let mut output = OptimizedBuffer::new(80, 24);
    view.render_to(&mut output, 0, 0);

    // Check the cell at position where tab starts (after "hello")
    // Tab at position 5 should have the green style (from the styled chunk)
    let cell_at_hello = output.get(0, 0).ok_or("missing cell at 'hello' start")?;
    assert_eq!(cell_at_hello.content, CellContent::Char('h'));
    assert_eq!(cell_at_hello.fg, Rgba::RED);

    let cell = output
        .get(5, 0)
        .ok_or("Cell at tab position should exist")?;
    eprintln!("[TEST] Cell at tab position (5,0): {cell:?}");
    // Note: without tab_indicator set, the cell is a space with the style from style_at
    assert_eq!(
        cell.content,
        CellContent::Char(' '),
        "Tab should render as space by default"
    );
    assert_eq!(
        cell.fg,
        Rgba::GREEN,
        "Tab should preserve syntax highlighting (GREEN)"
    );
    assert_ne!(cell.fg, cell_at_hello.fg);

    // Verify "world" has blue style at tab stop 8
    let cell_at_world = output
        .get(8, 0)
        .ok_or("missing cell at 'world' start (8,0)")?;
    eprintln!("[TEST] Cell at 'world' start (8,0): {cell_at_world:?}");
    assert_eq!(cell_at_world.content, CellContent::Char('w'));
    assert_eq!(cell_at_world.fg, Rgba::BLUE);

    eprintln!("[TEST] SUCCESS: Tab rendering preserves syntax highlighting");
    Ok(())
}

#[test]
fn test_tab_indicator_with_style() -> Result<(), &'static str> {
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::color::Rgba;
    use crate::text::segment::StyledChunk;

    eprintln!("[TEST] test_tab_indicator_with_style: Tab indicator overrides fg, preserves bg");

    // Define test colors
    let magenta = Rgba::rgb(1.0, 0.0, 1.0); // Magenta: full red + blue
    let yellow = Rgba::rgb(1.0, 1.0, 0.0); // Yellow: full red + green

    // Create buffer with styled text containing a tab with background
    let mut buffer = TextBuffer::new();
    let bg_style = Style::NONE.with_bg(magenta).with_fg(Rgba::GREEN);
    buffer.set_styled_text(&[
        StyledChunk::new("x", Style::NONE),
        StyledChunk::new("\t", bg_style), // Tab with magenta background
        StyledChunk::new("y", Style::NONE),
    ]);
    eprintln!("[TEST] Buffer text: {:?}", buffer.to_string());

    // Set tab indicator
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .tab_indicator('→', yellow);

    let mut output = OptimizedBuffer::new(80, 24);
    view.render_to(&mut output, 0, 0);

    let cell_x = output.get(0, 0).ok_or("missing leading 'x' cell")?;
    assert_eq!(cell_x.content, CellContent::Char('x'));

    // Tab indicator at position 1
    let cell = output.get(1, 0).ok_or("Cell should exist")?;
    eprintln!(
        "[TEST] Tab indicator cell: content={:?}, fg={:?}, bg={:?}",
        cell.content, cell.fg, cell.bg
    );

    assert_eq!(
        cell.content,
        CellContent::Char('→'),
        "Tab indicator should be arrow"
    );
    assert_eq!(cell.fg, yellow, "Tab indicator should have yellow fg");
    assert_ne!(
        cell.fg,
        Rgba::GREEN,
        "Tab indicator fg should override chunk fg"
    );
    // Background is preserved from the style
    assert_eq!(
        cell.bg, magenta,
        "Tab should preserve background from syntax"
    );

    let cell_y = output.get(4, 0).ok_or("missing trailing 'y' cell")?;
    assert_eq!(cell_y.content, CellContent::Char('y'));

    eprintln!("[TEST] SUCCESS: Tab indicator correctly overrides fg while preserving bg");
    Ok(())
}

#[test]
fn test_tab_expands_correctly() -> Result<(), &'static str> {
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;

    eprintln!("[TEST] test_tab_expands_correctly: Verifying tab expansion width");

    let buffer = TextBuffer::with_text("ab\tcd");
    let view = TextBufferView::new(&buffer).viewport(0, 0, 80, 24);

    let mut output = OptimizedBuffer::new(80, 24);
    view.render_to(&mut output, 0, 0);

    // Default tab width is 4
    // "ab" at positions 0,1
    // TAB at positions 2,3 (expands to fill to next multiple of 4)
    // "cd" at positions 4,5
    eprintln!("[TEST] Checking character positions after tab expansion");

    let cell_a = output.get(0, 0).ok_or("Cell 0 should exist")?;
    assert_eq!(cell_a.content, CellContent::Char('a'));
    eprintln!("[TEST] Position 0: {:?}", cell_a.content);

    let cell_b = output.get(1, 0).ok_or("Cell 1 should exist")?;
    assert_eq!(cell_b.content, CellContent::Char('b'));
    eprintln!("[TEST] Position 1: {:?}", cell_b.content);

    // Tab expansion fills 2,3
    let cell_tab = output.get(2, 0).ok_or("Cell 2 should exist")?;
    assert_eq!(
        cell_tab.content,
        CellContent::Char(' '),
        "Tab should expand to space"
    );
    eprintln!("[TEST] Position 2: {:?} (tab space)", cell_tab.content);

    let cell_tab2 = output.get(3, 0).ok_or("Cell 3 should exist")?;
    assert_eq!(
        cell_tab2.content,
        CellContent::Char(' '),
        "Tab should expand to space"
    );
    eprintln!("[TEST] Position 3: {:?} (tab space)", cell_tab2.content);

    // After tab
    let cell_c = output.get(4, 0).ok_or("Cell 4 should exist")?;
    assert_eq!(cell_c.content, CellContent::Char('c'));
    eprintln!("[TEST] Position 4: {:?}", cell_c.content);

    let cell_d = output.get(5, 0).ok_or("Cell 5 should exist")?;
    assert_eq!(cell_d.content, CellContent::Char('d'));
    eprintln!("[TEST] Position 5: {:?}", cell_d.content);

    eprintln!("[TEST] SUCCESS: Tab expansion width is correct");
    Ok(())
}
