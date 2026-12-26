use super::*;
#[test]
fn test_render_emoji_with_pool() -> Result<(), &'static str> {
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::grapheme_pool::GraphemePool;

    let buffer = TextBuffer::with_text("👨‍👩‍👧");
    let view = TextBufferView::new(&buffer).viewport(0, 0, 10, 1);
    let mut output = OptimizedBuffer::new(10, 1);
    let mut pool = GraphemePool::new();

    view.render_to_with_pool(&mut output, &mut pool, 0, 0);

    let cell = output.get(0, 0).ok_or("expected cell at (0, 0)")?;
    let CellContent::Grapheme(id) = cell.content else {
        return Err("expected Grapheme content at (0, 0)");
    };

    // Confirm it's NOT a placeholder (pool_id > 0)
    assert!(
        id.pool_id() > 0,
        "Expected valid pool ID for interned grapheme"
    );
    assert_eq!(id.width(), 2, "Width should be 2");

    // Verify content is preserved in pool
    assert_eq!(pool.get(id), Some("👨‍👩‍👧"));
    Ok(())
}

/// Upstream #799/PR #845: at specific wrap widths a fullwidth glyph was
/// duplicated at the wrap boundary (once at end of line, again at the
/// start of the next). Locking invariant: the virtual line byte ranges
/// reassemble the source text exactly — nothing duplicated, nothing lost —
/// and no line exceeds the wrap width.
#[test]
fn test_cjk_wrap_width_sweep_no_glyph_duplication() -> Result<(), &'static str> {
    let text = "这个问题确实存在于特定宽度的换行边界上，请确认修复没有再次出现。";
    for mode in [WrapMode::Char, WrapMode::Word] {
        for width in 4u32..=44 {
            let buffer = TextBuffer::with_text(text);
            let view = TextBufferView::new(&buffer)
                .viewport(0, 0, width, 64)
                .wrap_mode(mode);
            let info = view.line_info();

            let mut reassembled = String::new();
            let mut prev_end = 0usize;
            for i in 0..info.virtual_line_count() {
                let (start, end) = info
                    .virtual_line_byte_range(i)
                    .ok_or("expected byte range for virtual line")?;
                assert!(
                    start >= prev_end,
                    "mode {mode:?} width {width}: line {i} starts at {start} before previous end {prev_end} (glyph duplicated)"
                );
                assert!(
                    info.widths[i] <= width as usize,
                    "mode {mode:?} width {width}: line {i} width {} exceeds wrap width",
                    info.widths[i]
                );
                reassembled.push_str(&text[start..end]);
                prev_end = end;
            }
            assert_eq!(
                reassembled, text,
                "mode {mode:?} width {width}: wrapped lines do not reassemble the source"
            );
        }
    }
    Ok(())
}

/// Upstream #609: `lineStarts` returned display-column offsets instead of
/// byte offsets when wrapping multi-byte text, corrupting characters at
/// line boundaries. Our `LineInfo::starts`/`ends` are byte offsets on
/// grapheme boundaries; these are the issue's own vectors.
#[test]
fn test_wrap_line_starts_are_byte_offsets_not_columns() -> Result<(), &'static str> {
    // (text, wrap width, expected starts, expected line slices)
    let cases: &[(&str, u32, &[usize], &[&str])] = &[
        // Korean: "흐름도" is 9 bytes; the wrap must land after "흐름"
        // (byte 6), not at display column 4.
        ("흐름도", 4, &[0, 6], &["흐름", "도"]),
        // Chinese: "你好世界" is 12 bytes; wrap after "你好" (byte 6).
        ("你好世界", 4, &[0, 6], &["你好", "世界"]),
        // Korean with leading ASCII: " 안녕a" is 8 bytes; wrap at byte 7.
        (" 안녕a", 5, &[0, 7], &[" 안녕", "a"]),
        // Flag emoji: each flag is one 8-byte grapheme, width 2; a flag
        // must never be split into its regional indicators.
        ("🇰🇷🇯🇵🇨🇳", 4, &[0, 16], &["🇰🇷🇯🇵", "🇨🇳"]),
        // Skin-tone emoji: the modifier must never split from its base.
        // Note: upstream wcwidth counts base+modifier as 4 columns and
        // wraps each emoji alone; unicode-width measures the sequence as
        // 2 columns, so both emoji fit one 4-column line. The locked
        // invariant is byte offsets on intact grapheme boundaries.
        ("👋🏻👋🏿hi", 4, &[0, 16], &["👋🏻👋🏿", "hi"]),
    ];

    for (text, width, starts, slices) in cases {
        let buffer = TextBuffer::with_text(text);
        let view = TextBufferView::new(&buffer)
            .viewport(0, 0, *width, 16)
            .wrap_mode(WrapMode::Char);
        let info = view.line_info();
        assert_eq!(
            &info.starts, starts,
            "{text:?}: line starts must be byte offsets"
        );
        let actual: Vec<&str> = (0..info.virtual_line_count())
            .map(|i| {
                let (s, e) = info
                    .virtual_line_byte_range(i)
                    .ok_or("expected byte range for virtual line")?;
                Ok(&text[s..e])
            })
            .collect::<Result<Vec<_>, &'static str>>()?;
        assert_eq!(&actual, slices, "{text:?}: wrapped line content");
    }
    Ok(())
}

/// Upstream PR #1143 (closes #1183): word wrap must allow breaks between
/// CJK characters, so CJK graphemes fill the line after punctuation
/// instead of dragging the whole run to the next line.
#[test]
fn test_word_wrap_cjk_graphemes_fill_line_after_punctuation() -> Result<(), &'static str> {
    let buffer = TextBuffer::with_text("一二，三四五六七");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 10, 10)
        .wrap_mode(WrapMode::Word);
    let info = view.line_info();
    assert_eq!(info.virtual_line_count(), 2);
    assert_eq!(info.widths, vec![10, 6]);
    let text = "一二，三四五六七";
    let (s0, e0) = info
        .virtual_line_byte_range(0)
        .ok_or("missing virtual line 0 range")?;
    let (s1, e1) = info
        .virtual_line_byte_range(1)
        .ok_or("missing virtual line 1 range")?;
    assert_eq!(&text[s0..e0], "一二，三四");
    assert_eq!(&text[s1..e1], "五六七");
    Ok(())
}

/// Issue #1183's exception: a wrap does not occur between a CJK character
/// and a following punctuation mark, so marks like U+3001 stay attached
/// to the preceding character instead of starting a line.
#[test]
fn test_word_wrap_cjk_punctuation_never_starts_a_line() -> Result<(), &'static str> {
    let text = "你好、世界";
    let buffer = TextBuffer::with_text(text);
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 4, 10)
        .wrap_mode(WrapMode::Word);
    let info = view.line_info();
    assert_eq!(info.virtual_line_count(), 3);
    assert_eq!(info.widths, vec![2, 4, 4]);
    assert_eq!(info.starts, vec![0, 3, 9]);
    let actual: Vec<&str> = (0..info.virtual_line_count())
        .map(|i| {
            let (s, e) = info
                .virtual_line_byte_range(i)
                .ok_or("expected byte range for virtual line")?;
            Ok(&text[s..e])
        })
        .collect::<Result<Vec<_>, &'static str>>()?;
    assert_eq!(actual, vec!["你", "好、", "世界"]);
    Ok(())
}

/// Upstream PR #1304/PR #1295: chunk widths saturated at u16::MAX, so
/// lines longer than 65535 columns drifted. Our widths are `usize`
/// end to end; lock that with a line beyond 65535 columns.
#[test]
fn test_wide_line_width_beyond_u16_columns() {
    let text = "你".repeat(40_000); // 80,000 display columns, 120,000 bytes
    let buffer = TextBuffer::with_text(&text);

    let view = TextBufferView::new(&buffer).viewport(0, 0, 80, 24);
    let info = view.line_info();
    assert_eq!(info.max_width, 80_000, "unwrapped width must not saturate");

    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 80, 24)
        .wrap_mode(WrapMode::Char)
        .wrap_width(70_000);
    let info = view.line_info();
    assert_eq!(info.widths, vec![70_000, 10_000]);
    // 35,000 chars at 3 bytes each: the second line starts at byte 105,000.
    assert_eq!(info.starts, vec![0, 105_000]);
}
