use super::*;

#[derive(Debug)]
struct LocalTestError(String);

impl std::fmt::Display for LocalTestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&'static str> for LocalTestError {
    fn from(s: &'static str) -> Self {
        Self(s.to_string())
    }
}

impl From<crate::unicode::WidthProfileError> for LocalTestError {
    fn from(err: crate::unicode::WidthProfileError) -> Self {
        Self(err.to_string())
    }
}

// =========================================================================
// Control scalars never enter a cell
// =========================================================================

#[test]
fn draw_text_drops_control_scalars_on_every_path() -> Result<(), &'static str> {
    // ASCII fast path: ESC and DEL vanish, 'b' lands right after 'a'.
    let mut fast = OptimizedBuffer::new(8, 1);
    draw_text(&mut fast, 0, 0, "a\x1b\x7fb", Style::NONE);
    assert_eq!(
        fast.get(0, 0).ok_or("missing fast cell (0, 0)")?.content,
        CellContent::Char('a')
    );
    assert_eq!(
        fast.get(1, 0).ok_or("missing fast cell (1, 0)")?.content,
        CellContent::Char('b')
    );
    assert_eq!(
        fast.get(2, 0).ok_or("missing fast cell (2, 0)")?.content,
        CellContent::Empty
    );

    // Unicode slow path: a C1 scalar and a "\r\n" cluster are dropped.
    let mut slow = OptimizedBuffer::new(8, 2);
    draw_text(&mut slow, 0, 0, "é\u{9b}x\r\ny", Style::NONE);
    assert_eq!(
        slow.get(0, 0).ok_or("missing slow cell (0, 0)")?.content,
        CellContent::Char('é')
    );
    assert_eq!(
        slow.get(1, 0).ok_or("missing slow cell (1, 0)")?.content,
        CellContent::Char('x')
    );
    // "\r\n" is one grapheme cluster; it is dropped, so 'y' follows 'x'
    // on the same row rather than moving to row 1.
    assert_eq!(
        slow.get(2, 0).ok_or("missing slow cell (2, 0)")?.content,
        CellContent::Char('y')
    );

    // Pool path and the single-character entry point.
    let mut pooled = OptimizedBuffer::new(8, 1);
    let mut pool = GraphemePool::new();
    draw_text_with_pool(&mut pooled, &mut pool, 0, 0, "a\x1b[b", Style::NONE);
    assert_eq!(
        pooled
            .get(0, 0)
            .ok_or("missing pooled cell (0, 0)")?
            .content,
        CellContent::Char('a')
    );
    assert_eq!(
        pooled
            .get(1, 0)
            .ok_or("missing pooled cell (1, 0)")?
            .content,
        CellContent::Char('[')
    );
    assert_eq!(
        pooled
            .get(2, 0)
            .ok_or("missing pooled cell (2, 0)")?
            .content,
        CellContent::Char('b')
    );
    draw_char_with_pool(&mut pooled, &mut pool, 5, 0, "\x1b", Style::NONE);
    assert_eq!(
        pooled
            .get(5, 0)
            .ok_or("missing pooled cell (5, 0)")?
            .content,
        CellContent::Empty
    );
    Ok(())
}

#[test]
fn per_cell_draws_cannot_assemble_a_csi_on_the_wire() -> Result<(), &'static str> {
    // Adjacent per-cell writes bypass draw_text; the writer is the last
    // line of defence and must not let the ESC through.
    let render = |chars: [char; 4]| -> Result<Vec<u8>, &'static str> {
        let mut buffer = OptimizedBuffer::new(4, 1);
        for (col, ch) in chars.into_iter().enumerate() {
            buffer.set(col as u32, 0, Cell::new(ch, Style::NONE));
        }
        let mut writer = crate::ansi::AnsiWriter::new(Vec::new());
        for col in 0..4 {
            writer.write_cell(buffer.get(col, 0).ok_or("missing cell in 4x1 buffer")?);
        }
        Ok(writer.buffer().to_vec())
    };
    // Byte-identical to drawing a space in the ESC's cell: the writer's
    // own SGR prefix is unchanged and the content carries no introducer.
    let hostile = render(['\x1b', '[', '2', 'J'])?;
    let benign = render([' ', '[', '2', 'J'])?;
    let distinct = render(['X', '[', '2', 'J'])?;
    assert_eq!(hostile, benign);
    assert_ne!(hostile, distinct);
    assert!(hostile.ends_with(b" [2J"));
    assert!(!hostile.windows(4).any(|w| w == b"\x1b[2J"));
    Ok(())
}

#[test]
fn test_draw_text() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text(&mut buffer, 0, 0, "Hello", Style::fg(Rgba::RED));

    let first = buffer.get(0, 0).ok_or("missing cell (0, 0)")?;
    assert_eq!(first.content, crate::cell::CellContent::Char('H'));
    assert_eq!(first.fg, Rgba::RED);
    assert_eq!(
        buffer.get(1, 0).ok_or("missing cell (1, 0)")?.content,
        crate::cell::CellContent::Char('e')
    );
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        crate::cell::CellContent::Char('l')
    );
    assert_eq!(
        buffer.get(3, 0).ok_or("missing cell (3, 0)")?.content,
        crate::cell::CellContent::Char('l')
    );
    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        crate::cell::CellContent::Char('o')
    );
    assert_eq!(
        buffer.get(5, 0).ok_or("missing cell (5, 0)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

// =========================================================================
// Newline handling tests
// =========================================================================

#[test]
fn test_draw_text_with_newline() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text(&mut buffer, 0, 0, "Hello\nWorld", Style::NONE);

    // "Hello" on row 0
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        crate::cell::CellContent::Char('H')
    );
    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        crate::cell::CellContent::Char('o')
    );
    assert_eq!(
        buffer.get(5, 0).ok_or("missing cell (5, 0)")?.content,
        crate::cell::CellContent::Empty
    );

    // "World" on row 1
    assert_eq!(
        buffer.get(0, 1).ok_or("missing cell (0, 1)")?.content,
        crate::cell::CellContent::Char('W')
    );
    assert_eq!(
        buffer.get(4, 1).ok_or("missing cell (4, 1)")?.content,
        crate::cell::CellContent::Char('d')
    );
    assert_eq!(
        buffer.get(5, 1).ok_or("missing cell (5, 1)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn test_draw_text_with_carriage_return() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text(&mut buffer, 0, 0, "XXXXX\rHello", Style::NONE);

    // \r resets to start column, "Hello" overwrites "XXXXX" on row 0
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        crate::cell::CellContent::Char('H')
    );
    assert_eq!(
        buffer.get(1, 0).ok_or("missing cell (1, 0)")?.content,
        crate::cell::CellContent::Char('e')
    );
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        crate::cell::CellContent::Char('l')
    );
    assert_eq!(
        buffer.get(3, 0).ok_or("missing cell (3, 0)")?.content,
        crate::cell::CellContent::Char('l')
    );
    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        crate::cell::CellContent::Char('o')
    );
    assert_eq!(
        buffer.get(0, 1).ok_or("missing cell (0, 1)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn test_draw_text_with_crlf() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text(&mut buffer, 0, 0, "Line1\r\nLine2", Style::NONE);

    // "Line1" on row 0
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        crate::cell::CellContent::Char('L')
    );
    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        crate::cell::CellContent::Char('1')
    );

    // "Line2" on row 1 (CRLF advances one row total)
    assert_eq!(
        buffer.get(0, 1).ok_or("missing cell (0, 1)")?.content,
        crate::cell::CellContent::Char('L')
    );
    assert_eq!(
        buffer.get(4, 1).ok_or("missing cell (4, 1)")?.content,
        crate::cell::CellContent::Char('2')
    );
    assert_eq!(
        buffer.get(0, 2).ok_or("missing cell (0, 2)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn test_draw_text_multiline_with_offset() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    // Start at column 5, row 2
    draw_text(&mut buffer, 5, 2, "A\nB\nC", Style::NONE);

    // Each line should start at column 5 (the starting x)
    assert_eq!(
        buffer.get(5, 2).ok_or("missing cell (5, 2)")?.content,
        crate::cell::CellContent::Char('A')
    );
    assert_eq!(
        buffer.get(5, 3).ok_or("missing cell (5, 3)")?.content,
        crate::cell::CellContent::Char('B')
    );
    assert_eq!(
        buffer.get(5, 4).ok_or("missing cell (5, 4)")?.content,
        crate::cell::CellContent::Char('C')
    );
    assert_eq!(
        buffer.get(4, 3).ok_or("missing cell (4, 3)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn test_draw_text_with_pool_multiline() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();
    draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "Line1\nLine2", Style::NONE);

    // "Line1" on row 0
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        crate::cell::CellContent::Char('L')
    );
    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        crate::cell::CellContent::Char('1')
    );

    // "Line2" on row 1
    assert_eq!(
        buffer.get(0, 1).ok_or("missing cell (0, 1)")?.content,
        crate::cell::CellContent::Char('L')
    );
    assert_eq!(
        buffer.get(4, 1).ok_or("missing cell (4, 1)")?.content,
        crate::cell::CellContent::Char('2')
    );
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn test_draw_wide_char() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text(&mut buffer, 0, 0, "漢字", Style::NONE);

    // First character at 0, continuation at 1
    // Second character at 2, continuation at 3
    let c0 = buffer.get(0, 0).ok_or("missing cell (0, 0)")?;
    let c1 = buffer.get(1, 0).ok_or("missing cell (1, 0)")?;
    let c2 = buffer.get(2, 0).ok_or("missing cell (2, 0)")?;
    let c3 = buffer.get(3, 0).ok_or("missing cell (3, 0)")?;
    let c4 = buffer.get(4, 0).ok_or("missing cell (4, 0)")?;

    assert_eq!(c0.content, CellContent::Char('漢'));
    assert!(!c0.is_continuation());
    assert_eq!(c0.display_width(), 2);
    assert!(c1.is_continuation());
    assert_eq!(c2.content, CellContent::Char('字'));
    assert!(!c2.is_continuation());
    assert_eq!(c2.display_width(), 2);
    assert!(c3.is_continuation());
    assert_eq!(c4.content, CellContent::Empty);
    Ok(())
}

#[test]
fn test_draw_text_aligned_center_cjk() -> Result<(), &'static str> {
    // "中文" is display width 4 but 6 bytes long. Centering by byte
    // length in a field of width 10 would start at column 2
    // ((10 - 6) / 2); centering by display width must start at
    // column 3 ((10 - 4) / 2).
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text_aligned(&mut buffer, 0, 0, 10, "中文", Align::Center, Style::NONE);

    let first = buffer.get(3, 0).ok_or("missing cell (3, 0)")?;
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        crate::cell::CellContent::Empty
    );
    assert_eq!(first.content, crate::cell::CellContent::Char('中'));
    assert!(!first.is_continuation());
    assert!(
        buffer
            .get(4, 0)
            .ok_or("missing cell (4, 0)")?
            .is_continuation()
    );
    assert_eq!(
        buffer.get(5, 0).ok_or("missing cell (5, 0)")?.content,
        crate::cell::CellContent::Char('文')
    );
    assert!(
        buffer
            .get(6, 0)
            .ok_or("missing cell (6, 0)")?
            .is_continuation()
    );
    assert_eq!(
        buffer.get(7, 0).ok_or("missing cell (7, 0)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn test_draw_text_aligned_wider_than_field_clamps_to_start() -> Result<(), &'static str> {
    // "ABCDEF" is display width 6, wider than a field of width 4. Both
    // Center and End must clamp the saturating_sub to 0 and start at the
    // field's own x rather than computing a negative offset.
    let text = "ABCDEF";
    let field_x = 5;
    let field_width = 4;

    let mut center_buffer = OptimizedBuffer::new(80, 24);
    draw_text_aligned(
        &mut center_buffer,
        field_x,
        0,
        field_width,
        text,
        Align::Center,
        Style::NONE,
    );
    assert_eq!(
        center_buffer
            .get(field_x - 1, 0)
            .ok_or("missing center cell before field")?
            .content,
        crate::cell::CellContent::Empty
    );
    assert_eq!(
        center_buffer
            .get(field_x, 0)
            .ok_or("missing center cell at field_x")?
            .content,
        crate::cell::CellContent::Char('A')
    );
    assert_eq!(
        center_buffer
            .get(field_x + 5, 0)
            .ok_or("missing center cell at field_x + 5")?
            .content,
        crate::cell::CellContent::Char('F')
    );

    let mut end_buffer = OptimizedBuffer::new(80, 24);
    draw_text_aligned(
        &mut end_buffer,
        field_x,
        0,
        field_width,
        text,
        Align::End,
        Style::NONE,
    );
    assert_eq!(
        end_buffer
            .get(field_x - 1, 0)
            .ok_or("missing end cell before field")?
            .content,
        crate::cell::CellContent::Empty
    );
    assert_eq!(
        end_buffer
            .get(field_x, 0)
            .ok_or("missing end cell at field_x")?
            .content,
        crate::cell::CellContent::Char('A')
    );
    assert_eq!(
        end_buffer
            .get(field_x + 5, 0)
            .ok_or("missing end cell at field_x + 5")?
            .content,
        crate::cell::CellContent::Char('F')
    );
    Ok(())
}

#[test]
fn test_draw_text_aligned_end_ascii_hits_right_edge() -> Result<(), &'static str> {
    // "Hi" (width 2) in a field [0, 10) with Align::End must end flush
    // with the field's right edge: the last character lands on column
    // 9, the field's last column.
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_text_aligned(&mut buffer, 0, 0, 10, "Hi", Align::End, Style::NONE);

    assert_eq!(
        buffer.get(7, 0).ok_or("missing cell (7, 0)")?.content,
        crate::cell::CellContent::Empty
    );
    assert_eq!(
        buffer.get(8, 0).ok_or("missing cell (8, 0)")?.content,
        crate::cell::CellContent::Char('H')
    );
    assert_eq!(
        buffer.get(9, 0).ok_or("missing cell (9, 0)")?.content,
        crate::cell::CellContent::Char('i')
    );
    assert_eq!(
        buffer.get(10, 0).ok_or("missing cell (10, 0)")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn test_ellipsis_truncation_lands_on_a_wide_char_boundary() {
    // "漢字テスト" is five width-2 characters (display width 10, 15
    // bytes). Truncating to fit a budget of 7 columns (6 for the kept
    // prefix, 1 for the "…") must cut at a grapheme boundary and never
    // panic, and the kept prefix plus the ellipsis must fit the budget.
    let text = "漢字テスト";
    let budget = 7;

    assert!(crate::unicode::text_width(text) > budget);

    let cut = crate::unicode::find_position_by_display_width(text, budget.saturating_sub(1), 1);
    assert!(text.is_char_boundary(cut));

    let truncated = format!("{}…", &text[..cut]);
    // Equivalent to `kept_width + 1 <= budget` (the `+ 1` accounts for
    // the ellipsis character); clippy::int_plus_one prefers this form.
    assert!(crate::unicode::text_width(&text[..cut]) < budget);
    assert_eq!(truncated, "漢字テ…");
}

#[test]
fn test_draw_box() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    draw_box(&mut buffer, 0, 0, 10, 5, BoxStyle::single(Style::NONE));

    // Check corners and edges
    assert_eq!(
        buffer.get(0, 0).ok_or("missing top-left corner")?.content,
        crate::cell::CellContent::Char('┌')
    );
    assert_eq!(
        buffer.get(1, 0).ok_or("missing top edge")?.content,
        crate::cell::CellContent::Char('─')
    );
    assert_eq!(
        buffer.get(9, 0).ok_or("missing top-right corner")?.content,
        crate::cell::CellContent::Char('┐')
    );
    assert_eq!(
        buffer.get(0, 1).ok_or("missing left edge")?.content,
        crate::cell::CellContent::Char('│')
    );
    assert_eq!(
        buffer.get(1, 1).ok_or("missing interior cell")?.content,
        crate::cell::CellContent::Empty
    );
    assert_eq!(
        buffer
            .get(0, 4)
            .ok_or("missing bottom-left corner")?
            .content,
        crate::cell::CellContent::Char('└')
    );
    assert_eq!(
        buffer
            .get(9, 4)
            .ok_or("missing bottom-right corner")?
            .content,
        crate::cell::CellContent::Char('┘')
    );
    Ok(())
}

#[test]
fn test_draw_box_with_options_title() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(20, 5);
    let options = BoxOptions {
        style: BoxStyle::single(Style::NONE),
        sides: BoxSides::default(),
        fill: None,
        title: Some("Title".to_string()),
        title_align: TitleAlign::Left,
    };
    draw_box_with_options(&mut buffer, 0, 0, 10, 4, options);
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        crate::cell::CellContent::Char('┌')
    );
    assert_eq!(
        buffer.get(1, 0).ok_or("missing cell (1, 0)")?.content,
        crate::cell::CellContent::Char('─')
    );
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        crate::cell::CellContent::Char('T')
    );
    assert_eq!(
        buffer.get(6, 0).ok_or("missing cell (6, 0)")?.content,
        crate::cell::CellContent::Char('e')
    );
    assert_eq!(
        buffer.get(7, 0).ok_or("missing cell (7, 0)")?.content,
        crate::cell::CellContent::Char('─')
    );
    assert_eq!(
        buffer.get(9, 0).ok_or("missing cell (9, 0)")?.content,
        crate::cell::CellContent::Char('┐')
    );
    Ok(())
}

#[test]
fn test_draw_text_with_pool_ascii() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();

    draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "Hello", Style::fg(Rgba::RED));

    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Char('H')
    );
    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        CellContent::Char('o')
    );

    // No graphemes should be allocated for ASCII
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn test_draw_text_with_pool_emoji() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();

    // Use a ZWJ family emoji which is multi-codepoint
    draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "Hi 👨‍👩‍👧!", Style::NONE);

    // H, i, space should be Char
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Char('H')
    );
    assert_eq!(
        buffer.get(1, 0).ok_or("missing cell (1, 0)")?.content,
        CellContent::Char('i')
    );
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        CellContent::Char(' ')
    );

    // 👨‍👩‍👧 should be Grapheme with width 2 (multi-codepoint ZWJ sequence)
    let emoji_cell = buffer.get(3, 0).ok_or("missing cell (3, 0)")?;
    let CellContent::Grapheme(id) = emoji_cell.content else {
        return Err("expected pooled grapheme at (3, 0)");
    };
    assert_eq!(emoji_cell.display_width(), 2);

    // Cell 4 should be continuation
    assert!(
        buffer
            .get(4, 0)
            .ok_or("missing cell (4, 0)")?
            .is_continuation()
    );

    // ! at position 5
    assert_eq!(
        buffer.get(5, 0).ok_or("missing cell (5, 0)")?.content,
        CellContent::Char('!')
    );

    // One grapheme should be allocated and resolve from the pool
    assert_eq!(pool.active_count(), 1);
    assert_eq!(pool.get(id), Some("👨‍👩‍👧"));
    Ok(())
}

#[test]
fn ascii_fast_path_through_pool_decrefs_overwritten_grapheme() -> Result<(), &'static str> {
    // : draw_text_with_pool gained an ASCII fast
    // path. It must write through set_blended_with_pool so ASCII
    // overwriting a pooled grapheme decrefs it immediately, not via the
    // deferred orphan drain that draw_text's non-pool path relies on.
    // Copying draw_text's fast path verbatim would leak the id here.
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();

    // A multi-codepoint ZWJ grapheme (width 2) at (0,0): one live pool id.
    draw_text_with_pool(
        &mut buffer,
        &mut pool,
        0,
        0,
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}",
        Style::NONE,
    );
    assert_eq!(pool.active_count(), 1);

    // Overwrite the same cells with pure ASCII, taking the fast path.
    draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "ABCD", Style::NONE);

    assert_eq!(
        pool.active_count(),
        0,
        "ASCII fast path leaked the overwritten grapheme id"
    );
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Char('A')
    );
    assert_eq!(
        buffer.get(1, 0).ok_or("missing cell (1, 0)")?.content,
        CellContent::Char('B')
    );
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        CellContent::Char('C')
    );
    assert_eq!(
        buffer.get(3, 0).ok_or("missing cell (3, 0)")?.content,
        CellContent::Char('D')
    );
    Ok(())
}

#[test]
fn test_draw_text_with_pool_single_codepoint_emoji() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();

    // Single codepoint emoji (👍) should be stored as Char, not Grapheme
    draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "👍", Style::NONE);

    let cell = buffer.get(0, 0).ok_or("missing cell (0, 0)")?;
    // Single codepoint emoji stored as Char (the codepoint fits in char)
    assert_eq!(cell.content, CellContent::Char('👍'));
    assert_eq!(cell.display_width(), 2);
    assert!(
        buffer
            .get(1, 0)
            .ok_or("missing cell (1, 0)")?
            .is_continuation()
    );

    // No graphemes allocated for single codepoint
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn active_width_profile_pools_single_codepoint_unicode_with_cached_width()
-> Result<(), LocalTestError> {
    let profile = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
    let conflicting = profile.try_with_override('👍', 1)?;
    let mut buffer = OptimizedBuffer::new(4, 1);
    let mut pool = GraphemePool::new();

    crate::unicode::with_width_profile(&profile, || {
        draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "👍", Style::NONE);
    });

    let cell = buffer.get(0, 0).ok_or("missing cell (0, 0)")?;
    let CellContent::Grapheme(id) = cell.content else {
        return Err("expected pooled grapheme under active width profile".into());
    };
    assert_eq!(id.width(), 2);
    crate::unicode::with_width_profile(&conflicting, || {
        assert_eq!(cell.display_width(), 2);
    });
    assert_eq!(pool.get(id), Some("👍"));
    assert!(
        buffer
            .get(1, 0)
            .ok_or("missing cell (1, 0)")?
            .is_continuation()
    );
    Ok(())
}

#[test]
fn active_width_profile_renders_blanks_when_pool_capacity_is_exhausted() -> Result<(), &'static str>
{
    let profile = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
    let mut buffer = OptimizedBuffer::new(4, 1);
    let mut pool = GraphemePool::with_soft_limit(0);

    crate::unicode::with_width_profile(&profile, || {
        draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "👍", Style::NONE);
    });

    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(
        buffer.get(1, 0).ok_or("missing cell (1, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn test_draw_text_with_pool_deduplication() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();

    // Draw the same multi-codepoint grapheme twice (family emoji)
    draw_text_with_pool(&mut buffer, &mut pool, 0, 0, "👨‍👩‍👧👨‍👩‍👧", Style::NONE);

    // Only one grapheme should be allocated (intern deduplicates)
    assert_eq!(pool.active_count(), 1);

    // Both cells should reference the same grapheme with refcount 2
    // First family at 0, continuation at 1; second family at 2, continuation at 3
    let cell1 = buffer.get(0, 0).ok_or("missing cell (0, 0)")?;
    let cell2 = buffer.get(2, 0).ok_or("missing cell (2, 0)")?;
    let (CellContent::Grapheme(id1), CellContent::Grapheme(id2)) = (cell1.content, cell2.content)
    else {
        return Err("expected grapheme content for pooled multi-codepoint cells");
    };

    assert_eq!(id1, id2);
    assert_eq!(pool.refcount(id1), 2);
    assert_eq!(pool.get(id1), Some("👨‍👩‍👧"));
    Ok(())
}

#[test]
fn test_draw_char_with_pool() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let mut pool = GraphemePool::new();

    // Single codepoint
    draw_char_with_pool(&mut buffer, &mut pool, 0, 0, "A", Style::NONE);
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Char('A')
    );

    // Multi-codepoint grapheme
    draw_char_with_pool(&mut buffer, &mut pool, 5, 0, "👨‍👩‍👧", Style::NONE);
    let cell = buffer.get(5, 0).ok_or("missing cell (5, 0)")?;
    let CellContent::Grapheme(id) = cell.content else {
        return Err("expected pooled grapheme at (5, 0)");
    };
    assert!(cell.content.is_grapheme());
    assert_eq!(cell.display_width(), 2);
    assert!(
        buffer
            .get(6, 0)
            .ok_or("missing cell (6, 0)")?
            .is_continuation()
    );
    assert_eq!(pool.get(id), Some("👨‍👩‍👧"));
    Ok(())
}

// =========================================================================
// Edge/scissor clipping of wide clusters (upstream PR #1006)
// =========================================================================
//
// A wide cluster that cannot render all of its cells must be blanked, and
// pooled clusters must only be interned when they are actually written —
// otherwise every clipped draw leaks one pool reference.

#[test]
fn test_fully_clipped_pooled_grapheme_leaks_no_pool_ids() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(20, 5);
    let mut pool = GraphemePool::new();

    buffer.push_scissor(crate::buffer::ClipRect::new(0, 0, 2, 2));
    draw_text_with_pool(&mut buffer, &mut pool, 10, 3, "👨‍👩‍👧", Style::NONE);
    buffer.pop_scissor();

    assert_eq!(
        buffer.get(10, 3).ok_or("missing cell (10, 3)")?.content,
        CellContent::Empty
    );
    assert_eq!(
        buffer.get(11, 3).ok_or("missing cell (11, 3)")?.content,
        CellContent::Empty
    );
    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Empty
    );
    assert_eq!(pool.active_count(), 0, "clipped draw leaked a pool id");
    Ok(())
}

#[test]
fn test_out_of_bounds_pooled_grapheme_leaks_no_pool_ids() {
    let mut buffer = OptimizedBuffer::new(10, 2);
    let mut pool = GraphemePool::new();

    draw_text_with_pool(&mut buffer, &mut pool, 0, 5, "👨‍👩‍👧", Style::NONE);

    assert_eq!(
        pool.active_count(),
        0,
        "out-of-bounds draw leaked a pool id"
    );
}

#[test]
fn test_wide_char_at_right_edge_is_blanked_not_torn() -> Result<(), &'static str> {
    // Buffer of width 4: "abc" fills 0-2, the wide glyph would need
    // columns 3-4 but 4 is out of bounds. A torn head at column 3 would
    // paint two columns wide at present time.
    let mut buffer = OptimizedBuffer::new(4, 1);
    draw_text(&mut buffer, 0, 0, "abc中", Style::NONE);

    assert_eq!(
        buffer.get(0, 0).ok_or("missing cell (0, 0)")?.content,
        CellContent::Char('a')
    );
    assert_eq!(
        buffer.get(2, 0).ok_or("missing cell (2, 0)")?.content,
        CellContent::Char('c')
    );
    assert_eq!(
        buffer.get(3, 0).ok_or("missing cell (3, 0)")?.content,
        CellContent::Char(' ')
    );
    assert!(buffer.get(4, 0).is_none());
    Ok(())
}

#[test]
fn test_wide_pooled_grapheme_at_scissor_edge_blanks_and_does_not_leak() -> Result<(), &'static str>
{
    // Head cell visible, continuation cell scissored out: the cluster is
    // blanked in its visible cells and never interned.
    let mut buffer = OptimizedBuffer::new(20, 2);
    let mut pool = GraphemePool::new();

    buffer.push_scissor(crate::buffer::ClipRect::new(0, 0, 5, 2));
    draw_text_with_pool(&mut buffer, &mut pool, 4, 0, "👨‍👩‍👧", Style::NONE);
    buffer.pop_scissor();

    assert_eq!(
        buffer.get(4, 0).ok_or("missing cell (4, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(
        buffer.get(5, 0).ok_or("missing cell (5, 0)")?.content,
        CellContent::Empty
    );
    assert_eq!(
        pool.active_count(),
        0,
        "scissor-clipped draw leaked a pool id"
    );
    Ok(())
}

#[test]
fn test_clipped_narrow_pooled_cluster_leaks_no_pool_ids() -> Result<(), &'static str> {
    // Width-1 clusters (base + combining marks, e.g. Thai) follow the
    // same rule: no intern when the cell is not written.
    let mut buffer = OptimizedBuffer::new(10, 2);
    let mut pool = GraphemePool::new();

    buffer.push_scissor(crate::buffer::ClipRect::new(0, 0, 3, 1));
    draw_text_with_pool(&mut buffer, &mut pool, 5, 0, "ก็", Style::NONE);
    buffer.pop_scissor();

    assert_eq!(
        buffer.get(5, 0).ok_or("missing cell (5, 0)")?.content,
        CellContent::Empty
    );
    assert_eq!(pool.active_count(), 0);

    // The same cluster drawn inside the clip is still interned normally.
    buffer.push_scissor(crate::buffer::ClipRect::new(0, 0, 3, 1));
    draw_text_with_pool(&mut buffer, &mut pool, 1, 0, "ก็", Style::NONE);
    buffer.pop_scissor();
    assert_eq!(pool.active_count(), 1);
    let cell = buffer.get(1, 0).ok_or("missing cell (1, 0)")?;
    let CellContent::Grapheme(id) = cell.content else {
        return Err("expected pooled grapheme at (1, 0)");
    };
    assert!(cell.content.is_grapheme());
    assert_eq!(pool.get(id), Some("ก็"));
    Ok(())
}

/// C04 upstream commit `152435f3`: a cell span holds at most 16 columns.
/// A wider cluster keeps its advance but writes styled blanks, so later text
/// cannot leave a stale glyph tail.
#[test]
fn clusters_over_16_cells_blank_their_full_span() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(20, 1);
    let mut pool = GraphemePool::new();

    place_cluster(
        &mut buffer,
        Some(&mut pool),
        0,
        0,
        "wide cluster",
        None,
        16,
        Rgba::WHITE,
        Rgba::BLUE,
        crate::style::TextAttributes::empty(),
    );
    assert!(
        buffer
            .get(0, 0)
            .ok_or("missing head cell (0, 0)")?
            .content
            .is_grapheme()
    );
    assert_eq!(pool.active_count(), 1);
    for x in 1..16 {
        assert!(
            buffer
                .get(x, 0)
                .ok_or("missing continuation cell")?
                .is_continuation(),
            "column {x}"
        );
    }

    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    place_cluster(
        &mut buffer,
        Some(&mut pool),
        0,
        0,
        "too wide cluster",
        None,
        17,
        Rgba::WHITE,
        Rgba::BLUE,
        crate::style::TextAttributes::empty(),
    );

    for x in 0..17 {
        let cell = buffer.get(x, 0).ok_or("missing blanked cell")?;
        assert_eq!(cell.content, CellContent::Char(' '), "column {x}");
        assert_eq!(cell.bg, Rgba::BLUE, "column {x}");
    }
    assert_eq!(pool.active_count(), 0, "overwide cluster must not intern");
    Ok(())
}

#[test]
fn test_draw_text_consistency() -> Result<(), &'static str> {
    // Case 1: draw_text (Fast path for ASCII)
    let mut buf1 = OptimizedBuffer::new(10, 1);
    draw_text(&mut buf1, 0, 0, "A\tB", Style::NONE);

    // Case 2: draw_text_with_pool (Standard path, even for ASCII if pool is used)
    let mut buf2 = OptimizedBuffer::new(10, 1);
    let mut pool = GraphemePool::new();
    draw_text_with_pool(&mut buf2, &mut pool, 0, 0, "A\tB", Style::NONE);

    // Verify consistency:
    // 'A' at 0
    assert_eq!(
        buf1.get(0, 0).ok_or("missing buf1 cell (0, 0)")?.content,
        CellContent::Char('A')
    );
    assert_eq!(
        buf2.get(0, 0).ok_or("missing buf2 cell (0, 0)")?.content,
        CellContent::Char('A')
    );

    // The tab draws as two spaces, as upstream does, so 'B' lands at 3.
    assert_eq!(
        buf1.get(1, 0).ok_or("missing buf1 cell (1, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(
        buf1.get(2, 0).ok_or("missing buf1 cell (2, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(
        buf2.get(1, 0).ok_or("missing buf2 cell (1, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(
        buf2.get(2, 0).ok_or("missing buf2 cell (2, 0)")?.content,
        CellContent::Char(' ')
    );
    assert_eq!(
        buf1.get(3, 0).ok_or("missing buf1 cell (3, 0)")?.content,
        CellContent::Char('B')
    );
    assert_eq!(
        buf2.get(3, 0).ok_or("missing buf2 cell (3, 0)")?.content,
        CellContent::Char('B')
    );
    Ok(())
}

// =========================================================================
// Far-position overflow clipping ( / upstream #1556)
// =========================================================================

fn assert_drawing_buffer_is_blank(buffer: &OptimizedBuffer) -> Result<(), &'static str> {
    let blank = Cell::clear(Rgba::TRANSPARENT);
    for row in 0..buffer.height() {
        for col in 0..buffer.width() {
            let cell = buffer.get(col, row).ok_or("missing cell in buffer")?;
            assert_eq!(cell, &blank);
        }
    }
    Ok(())
}

#[test]
fn draw_text_multiline_clips_near_u32_max_without_wrapping() -> Result<(), &'static str> {
    let opaque = Style::fg(Rgba::RED);
    let translucent = Style::fg(Rgba::new(1.0, 0.0, 0.0, 0.5));
    let far_positions = [
        (0, u32::MAX),
        (0, u32::MAX - 1),
        (u32::MAX, 0),
        (u32::MAX - 1, 0),
        (u32::MAX, u32::MAX),
        (u32::MAX - 1, u32::MAX - 1),
    ];

    let mut clipped = OptimizedBuffer::new(8, 4);
    let mut pool = GraphemePool::new();
    for (x, y) in far_positions {
        // ASCII fast path and translucent ASCII fallback path
        draw_text(&mut clipped, x, y, "A\nB\nC", opaque);
        draw_text(&mut clipped, x, y, "A\nB\nC", translucent);
        // Unicode grapheme path
        draw_text(&mut clipped, x, y, "é\n漢\nZ", opaque);
        // Pooled ASCII fallback and pooled Unicode paths
        draw_text_with_pool(&mut clipped, &mut pool, x, y, "A\nB\nC", translucent);
        draw_text_with_pool(&mut clipped, &mut pool, x, y, "é\n👨‍👩‍👧\nZ", opaque);
    }
    assert_drawing_buffer_is_blank(&clipped)?;
    assert_eq!(pool.active_count(), 0);

    // Negative control: normal in-bounds multiline draws land on the expected rows.
    let mut visible = OptimizedBuffer::new(8, 4);
    draw_text(&mut visible, 1, 1, "A\nB", translucent);
    assert_eq!(
        visible
            .get(1, 1)
            .ok_or("missing translucent row 1")?
            .content,
        CellContent::Char('A')
    );
    assert_eq!(
        visible
            .get(1, 2)
            .ok_or("missing translucent row 2")?
            .content,
        CellContent::Char('B')
    );
    assert_eq!(
        visible.get(1, 0).ok_or("missing untouched row 0")?.content,
        CellContent::Empty
    );

    let mut unicode_visible = OptimizedBuffer::new(8, 4);
    draw_text_with_pool(&mut unicode_visible, &mut pool, 2, 1, "é\n👨‍👩‍👧", opaque);
    assert_eq!(
        unicode_visible
            .get(2, 1)
            .ok_or("missing unicode row 1")?
            .content,
        CellContent::Char('é')
    );
    assert!(
        unicode_visible
            .get(2, 2)
            .ok_or("missing emoji row 2")?
            .content
            .is_grapheme()
    );
    assert_eq!(pool.active_count(), 1);
    Ok(())
}

#[test]
fn draw_text_aligned_and_box_clip_near_u32_max_without_wrapping() -> Result<(), &'static str> {
    let mut clipped = OptimizedBuffer::new(8, 4);
    for x in [u32::MAX, u32::MAX - 1, u32::MAX - 2] {
        for align in [Align::Start, Align::Center, Align::End] {
            draw_text_aligned(&mut clipped, x, 0, 10, "Hi", align, Style::fg(Rgba::GREEN));
        }
    }
    for (x, y) in [
        (u32::MAX, 0),
        (u32::MAX - 1, 0),
        (0, u32::MAX),
        (0, u32::MAX - 1),
        (u32::MAX - 1, u32::MAX - 1),
    ] {
        draw_box(&mut clipped, x, y, 4, 4, BoxStyle::single(Style::NONE));
    }
    assert_drawing_buffer_is_blank(&clipped)?;

    // Negative control: normal in-bounds alignment and box draw as expected.
    let mut visible = OptimizedBuffer::new(8, 4);
    draw_text_aligned(
        &mut visible,
        0,
        0,
        6,
        "Hi",
        Align::End,
        Style::fg(Rgba::GREEN),
    );
    let h_cell = visible.get(4, 0).ok_or("missing aligned 'H'")?;
    assert_eq!(h_cell.content, CellContent::Char('H'));
    assert_eq!(h_cell.fg, Rgba::GREEN);
    assert_eq!(
        visible.get(5, 0).ok_or("missing aligned 'i'")?.content,
        CellContent::Char('i')
    );

    draw_box(&mut visible, 0, 1, 4, 3, BoxStyle::single(Style::NONE));
    assert_eq!(
        visible.get(0, 1).ok_or("missing box top-left")?.content,
        CellContent::Char('┌')
    );
    assert_eq!(
        visible.get(3, 1).ok_or("missing box top-right")?.content,
        CellContent::Char('┐')
    );
    assert_eq!(
        visible.get(0, 3).ok_or("missing box bottom-left")?.content,
        CellContent::Char('└')
    );
    assert_eq!(
        visible.get(3, 3).ok_or("missing box bottom-right")?.content,
        CellContent::Char('┘')
    );
    Ok(())
}
