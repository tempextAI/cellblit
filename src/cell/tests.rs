use super::{Ansi16Color, Cell, CellColorIntent, CellContent, GraphemeId};
use crate::color::Rgba;
use crate::style::{Style, TextAttributes};

// GraphemeId tests
#[test]
fn colour_intent_composition_tracks_each_contributing_plane() {
    let dst = Cell {
        fg: Rgba::GREEN,
        bg: Rgba::BLUE,
        fg_intent: CellColorIntent::Indexed(42),
        bg_intent: CellColorIntent::Default,
        ..Cell::new('D', Style::NONE)
    };
    let src = Cell {
        fg: Rgba::RED,
        bg: Rgba::WHITE,
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Indexed(231),
        ..Cell::new('S', Style::NONE)
    };
    let opaque = src.blend_over(&dst);
    assert!(opaque.bits_eq(&src));
    let transparent = Cell {
        fg: Rgba::TRANSPARENT,
        bg: Rgba::TRANSPARENT,
        ..src
    };
    let no_paint = transparent.blend_over(&dst);
    assert_eq!(
        (no_paint.fg_intent, no_paint.bg_intent),
        (dst.fg_intent, dst.bg_intent)
    );
    let translucent = Cell {
        fg: src.fg.with_alpha(0.5),
        ..src
    };
    let mixed = translucent.blend_over(&dst);
    assert!(mixed.fg.bits_eq(translucent.fg.blend_over(src.bg)));
    assert_eq!(
        (mixed.fg_intent, mixed.bg_intent),
        (CellColorIntent::Rgba, src.bg_intent)
    );
}

#[test]
fn colour_intent_preserved_glyph_uses_overlay_background_provenance() {
    let dst = Cell {
        fg: Rgba::GREEN,
        bg: Rgba::BLUE,
        fg_intent: CellColorIntent::Named(Ansi16Color::Green),
        bg_intent: CellColorIntent::Indexed(21),
        ..Cell::new('D', Style::NONE)
    };
    let overlay = Cell {
        fg: Rgba::RED,
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Default,
        ..Cell::transparent()
    };
    let untouched = overlay.blend_over(&dst);
    assert!(untouched.fg.bits_eq(dst.fg));
    assert_eq!(untouched.fg_intent, dst.fg_intent);
    let painted = Cell {
        bg: Rgba::WHITE.with_alpha(0.5),
        ..overlay
    }
    .blend_over(&dst);
    assert_eq!(painted.content, dst.content);
    assert_eq!(
        (painted.fg_intent, painted.bg_intent),
        (CellColorIntent::Rgba, CellColorIntent::Rgba)
    );
}

#[test]
fn colour_intent_foreground_without_contribution_takes_composited_background() {
    let dst = Cell {
        bg: Rgba::BLUE,
        bg_intent: CellColorIntent::Indexed(21),
        ..Cell::new('D', Style::NONE)
    };
    let src = Cell {
        fg: Rgba::TRANSPARENT,
        bg: Rgba::TRANSPARENT,
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        ..Cell::new('S', Style::NONE)
    };
    // A nonzero background makes this use the alpha path, whose foreground
    // composites against its background rather than the destination glyph.
    let alpha_src = Cell {
        bg: Rgba::WHITE,
        bg_intent: CellColorIntent::Default,
        ..src
    };
    let result = alpha_src.blend_over(&dst);
    assert!(result.fg.bits_eq(alpha_src.bg));
    // A default background is not the default foreground: SGR 39 would
    // show the terminal's foreground, not the background this glyph takes.
    assert_eq!(result.fg_intent, CellColorIntent::Rgba);
    let named = Cell {
        bg_intent: CellColorIntent::Named(Ansi16Color::Blue),
        ..alpha_src
    }
    .blend_over(&dst);
    assert_eq!(named.fg_intent, CellColorIntent::Named(Ansi16Color::Blue));
}

#[test]
fn colour_intent_preserved_glyph_never_takes_background_default_as_foreground() {
    let dst = Cell {
        fg: Rgba::GREEN,
        fg_intent: CellColorIntent::Named(Ansi16Color::Green),
        ..Cell::new('D', Style::NONE)
    };
    let overlay = Cell {
        // Opaque background, transparent foreground: the alpha path keeps
        // the glyph and gives it the overlay background's colour.
        bg: Rgba::WHITE,
        bg_intent: CellColorIntent::Default,
        ..Cell::transparent()
    };
    let painted = overlay.blend_over(&dst);
    assert_eq!(painted.content, dst.content);
    assert!(painted.fg.bits_eq(Rgba::WHITE));
    assert_eq!(painted.fg_intent, CellColorIntent::Rgba);
}

#[test]
fn colour_intent_style_and_contrast_clear_only_recomputed_planes() {
    let original = Cell {
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Default,
        ..Cell::new('S', Style::fg(Rgba::RED).with_bg(Rgba::WHITE))
    };
    let mut styled = original;
    styled.apply_style(Style::fg(original.fg));
    assert_eq!(
        (styled.fg_intent, styled.bg_intent),
        (CellColorIntent::Rgba, original.bg_intent)
    );
    styled = original;
    styled.apply_style(Style::bg(original.bg));
    assert_eq!(
        (styled.fg_intent, styled.bg_intent),
        (original.fg_intent, CellColorIntent::Rgba)
    );
    styled = original;
    styled.apply_style(Style::bold());
    assert_eq!(
        (styled.fg_intent, styled.bg_intent),
        (original.fg_intent, original.bg_intent)
    );
    styled.contrast_blank_fg();
    assert_eq!(styled.fg_intent, original.fg_intent);
    styled.content = CellContent::Empty;
    styled.contrast_blank_fg();
    assert_eq!(styled.fg, Rgba::BLACK);
    assert_eq!(
        (styled.fg_intent, styled.bg_intent),
        (CellColorIntent::Rgba, original.bg_intent)
    );
}

#[test]
fn colour_intent_opacity_preserves_source_until_composition() {
    let mut src = Cell {
        fg: Rgba::RED,
        bg: Rgba::BLUE,
        fg_intent: CellColorIntent::Named(Ansi16Color::Red),
        bg_intent: CellColorIntent::Indexed(21),
        ..Cell::new('S', Style::NONE)
    };
    src.blend_with_opacity(0.5);
    let isolated = src.blend_over(&Cell::transparent());
    assert_eq!(isolated.bg_intent, src.bg_intent);
    let mixed = src.blend_over(&Cell::clear(Rgba::BLACK));
    assert_eq!(
        (mixed.fg_intent, mixed.bg_intent),
        (CellColorIntent::Rgba, CellColorIntent::Rgba)
    );
}

#[test]
fn test_grapheme_id_encoding() {
    let id = GraphemeId::new(0x0012_3456, 2);
    assert_eq!(id.pool_id(), 0x0012_3456);
    assert_eq!(id.width(), 2);
}

#[test]
fn test_grapheme_id_max_values() {
    // Max pool ID is 24 bits
    let id = GraphemeId::new(0x00FF_FFFF, 127);
    assert_eq!(id.pool_id(), 0x00FF_FFFF);
    assert_eq!(id.width(), 127);
}

#[test]
fn test_grapheme_id_overflow_masked() {
    // Values beyond 24 bits should be masked
    let id = GraphemeId::new(0x01FF_FFFF, 2);
    assert_eq!(id.pool_id(), 0x00FF_FFFF); // Upper bits masked
}

#[test]
fn test_grapheme_id_width_saturation() {
    // Width > 127 should saturate to 127 (only 7 bits available)
    let id128 = GraphemeId::new(1, 128);
    assert_eq!(id128.width(), 127, "width 128 should saturate to 127");

    let id255 = GraphemeId::new(1, 255);
    assert_eq!(id255.width(), 127, "width 255 should saturate to 127");

    // Width <= 127 should be preserved
    let id127 = GraphemeId::new(1, 127);
    assert_eq!(id127.width(), 127);

    let id0 = GraphemeId::new(1, 0);
    assert_eq!(id0.width(), 0);
}

#[test]
fn test_grapheme_id_placeholder() {
    let id = GraphemeId::placeholder(2);
    assert_eq!(id.pool_id(), 0);
    assert_eq!(id.width(), 2);
}

#[test]
fn test_grapheme_id_roundtrip() {
    let id = GraphemeId::new(12345, 2);
    let raw = id.raw();
    let restored = GraphemeId::from_raw(raw);
    assert_eq!(id, restored);
}

// CellContent tests

#[test]
fn test_cell_content_grapheme_width() {
    let id = GraphemeId::new(42, 2);
    let content = CellContent::Grapheme(id);
    assert_eq!(content.display_width(), 2);
    assert!(content.is_grapheme());
    assert_eq!(content.grapheme_id(), Some(id));
}

#[test]
fn test_cell_content_as_str_without_pool() {
    assert_eq!(
        CellContent::Char('A').as_str_without_pool(),
        Some(std::borrow::Cow::Owned("A".to_string()))
    );
    assert_eq!(
        CellContent::Empty.as_str_without_pool(),
        Some(std::borrow::Cow::Borrowed(" "))
    );
    assert_eq!(
        CellContent::Continuation.as_str_without_pool(),
        Some(std::borrow::Cow::Borrowed(""))
    );
    // Grapheme requires pool lookup
    assert!(
        CellContent::Grapheme(GraphemeId::placeholder(2))
            .as_str_without_pool()
            .is_none()
    );
}

// Cell tests
#[test]
fn test_cell_new() {
    let cell = Cell::new('A', Style::fg(Rgba::RED));
    assert!(matches!(cell.content, CellContent::Char('A')));
    assert_eq!(cell.fg, Rgba::RED);
    assert_eq!(cell.display_width(), 1);
}

#[test]
fn test_cell_grapheme() {
    let cell = Cell::from_grapheme("👨‍👩‍👧", Style::NONE);
    assert!(matches!(cell.content, CellContent::Grapheme(_)));
    // ZWJ family emoji has width 2
    assert_eq!(cell.display_width(), 2);
}

#[test]
fn test_blend_over_attributes_override_for_content() {
    let bg = Cell::new('A', Style::bold());
    let fg = Cell::new('B', Style::NONE);
    let fg_attrs = fg.attributes;
    let blended = fg.blend_over(&bg);

    assert_eq!(blended.content, CellContent::Char('B'));
    assert_eq!(blended.attributes, fg_attrs);
}

#[test]
fn test_blend_over_empty_preserves_background_attrs_and_link() {
    let bg = Cell::new(
        'A',
        Style::builder()
            .fg(Rgba::RED)
            .bg(Rgba::BLACK)
            .bold()
            .link(7)
            .build(),
    );
    let fg = Cell::transparent();
    let blended = fg.blend_over(&bg);

    assert_eq!(blended, bg);
}

#[test]
fn test_cell_clear() {
    let cell = Cell::clear(Rgba::BLACK);
    assert!(cell.is_empty());
    assert_eq!(cell.bg, Rgba::BLACK);
}

#[test]
fn test_cell_continuation() {
    let cell = Cell::continuation(Rgba::BLACK);
    assert!(cell.is_continuation());
    assert_eq!(cell.display_width(), 0);
}

#[test]
fn test_wide_char() {
    let cell = Cell::new('漢', Style::NONE);
    assert_eq!(cell.display_width(), 2);
}

#[test]
fn test_write_content_with_pool() -> std::io::Result<()> {
    let cell = Cell::new('A', Style::NONE);
    let mut buf = Vec::new();
    cell.write_content_with_pool(&mut buf, |_| None)?;
    assert_eq!(&buf, b"A");

    // Test grapheme with pool lookup
    let id = GraphemeId::new(42, 2);
    let grapheme_cell = Cell {
        content: CellContent::Grapheme(id),
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };
    buf.clear();
    grapheme_cell.write_content_with_pool(&mut buf, |gid| {
        if gid.pool_id() == 42 {
            Some("👍".to_string())
        } else {
            None
        }
    })?;
    assert_eq!(String::from_utf8_lossy(&buf), "👍");
    Ok(())
}

// =========================================================================
// Additional tests
// =========================================================================

// Cell Creation Tests
#[test]
fn test_cell_default() {
    let cell = Cell::default();
    assert!(cell.content.is_empty());
    assert_eq!(cell.fg, Rgba::default());
    assert_eq!(cell.bg, Rgba::default());
    assert_eq!(cell.attributes, TextAttributes::empty());
}

#[test]
fn test_cell_with_style() {
    let style = Style::fg(Rgba::RED)
        .with_bg(Rgba::BLUE)
        .with_bold()
        .with_italic();
    let cell = Cell::new('X', style);
    assert_eq!(cell.fg, Rgba::RED);
    assert_eq!(cell.bg, Rgba::BLUE);
    assert!(cell.attributes.contains(TextAttributes::BOLD));
    assert!(cell.attributes.contains(TextAttributes::ITALIC));
}

#[test]
fn test_cell_with_fg_bg() {
    let cell = Cell::new('A', Style::fg(Rgba::GREEN).with_bg(Rgba::BLACK));
    assert_eq!(cell.fg, Rgba::GREEN);
    assert_eq!(cell.bg, Rgba::BLACK);
}

// Cell Comparison Tests
#[test]
fn test_cell_eq_same() {
    let cell1 = Cell::new('A', Style::fg(Rgba::RED));
    let cell2 = Cell::new('A', Style::fg(Rgba::RED));
    assert_eq!(cell1, cell2);
    assert!(cell1.bits_eq(&cell2));
}

#[test]
fn test_cell_eq_different_char() {
    let cell1 = Cell::new('A', Style::fg(Rgba::RED));
    let cell2 = Cell::new('B', Style::fg(Rgba::RED));
    assert_ne!(cell1, cell2);
    assert!(!cell1.bits_eq(&cell2));
}

#[test]
fn test_cell_eq_different_style() {
    let cell1 = Cell::new('A', Style::fg(Rgba::RED));
    let cell2 = Cell::new('A', Style::fg(Rgba::BLUE));
    assert_ne!(cell1, cell2);
    assert!(!cell1.bits_eq(&cell2));
}

#[test]
fn test_cell_eq_different_attributes() {
    let cell1 = Cell::new('A', Style::bold());
    let cell2 = Cell::new('A', Style::italic());
    assert_ne!(cell1, cell2);
    assert!(!cell1.bits_eq(&cell2));
}

// Wide Character Tests
#[test]
fn test_cell_cjk_characters() {
    // Chinese
    assert_eq!(Cell::new('中', Style::NONE).display_width(), 2);
    // Japanese
    assert_eq!(Cell::new('日', Style::NONE).display_width(), 2);
    // Korean
    assert_eq!(Cell::new('한', Style::NONE).display_width(), 2);
}

#[test]
fn test_cell_emoji_handling() {
    // Simple emoji
    let cell = Cell::from_grapheme("😀", Style::NONE);
    assert_eq!(cell.display_width(), 2);

    // Thumbs up
    let cell = Cell::from_grapheme("👍", Style::NONE);
    assert_eq!(cell.display_width(), 2);
}

#[test]
fn test_cell_combining_chars() {
    // e with combining acute accent: e + ́ = é
    let cell = Cell::from_grapheme("é", Style::NONE); // precomposed
    assert_eq!(cell.display_width(), 1);

    // "e\u{0301}" is 'e' followed by combining acute accent
    // This should be a grapheme cluster
    let combined = Cell::from_grapheme("e\u{0301}", Style::NONE);
    // The display width should be 1 (one visual character)
    assert_eq!(combined.display_width(), 1);
}

// CellContent Tests
#[test]
fn test_cell_content_display_width_all_variants() {
    // Single-width char
    assert_eq!(CellContent::Char('a').display_width(), 1);
    // Wide char
    assert_eq!(CellContent::Char('中').display_width(), 2);
    // Empty
    assert_eq!(CellContent::Empty.display_width(), 1);
    // Continuation
    assert_eq!(CellContent::Continuation.display_width(), 0);
    // Grapheme (width from ID)
    let id = GraphemeId::new(1, 3);
    assert_eq!(CellContent::Grapheme(id).display_width(), 3);
}

#[test]
fn test_cell_content_as_char() {
    assert_eq!(CellContent::Char('A').as_char(), Some('A'));
    assert_eq!(CellContent::Char('中').as_char(), Some('中'));
    assert_eq!(CellContent::Empty.as_char(), None);
    assert_eq!(CellContent::Continuation.as_char(), None);
    assert_eq!(
        CellContent::Grapheme(GraphemeId::placeholder(2)).as_char(),
        None
    );
}

// Cell Method Tests
#[test]
fn test_cell_apply_style() {
    let mut cell = Cell::new('A', Style::NONE);
    assert_eq!(cell.fg, Rgba::WHITE);

    cell.apply_style(Style::fg(Rgba::RED).with_bold());
    assert_eq!(cell.fg, Rgba::RED);
    assert!(cell.attributes.contains(TextAttributes::BOLD));
}

#[test]
fn test_cell_apply_style_partial() {
    // apply_style should only change set fields
    let mut cell = Cell::new('A', Style::fg(Rgba::RED).with_bg(Rgba::BLUE));
    cell.apply_style(Style::fg(Rgba::GREEN)); // Only set fg
    assert_eq!(cell.content, CellContent::Char('A'));
    assert_eq!(cell.fg, Rgba::GREEN);
    assert_eq!(cell.bg, Rgba::BLUE); // bg unchanged
    assert_eq!(cell.attributes, TextAttributes::empty());

    cell.apply_style(Style::bg(Rgba::WHITE).with_bold());
    assert_eq!(cell.fg, Rgba::GREEN); // fg preserved
    assert_eq!(cell.bg, Rgba::WHITE);
    assert_eq!(cell.attributes, TextAttributes::BOLD);
}

#[test]
fn test_cell_blend_with_opacity() {
    let mut cell = Cell::new('A', Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK));
    cell.blend_with_opacity(0.5);
    assert!((cell.fg.a - 0.5).abs() < 1e-6);
    assert!((cell.bg.a - 0.5).abs() < 1e-6);
    assert_eq!(cell.content, CellContent::Char('A'));

    cell.blend_with_opacity(0.5);
    assert!((cell.fg.a - 0.25).abs() < 1e-6);
    assert!((cell.bg.a - 0.25).abs() < 1e-6);
}

#[test]
fn test_cell_bits_eq_vs_eq() {
    // bits_eq should behave same as PartialEq for normal cases
    let cell1 = Cell::new('A', Style::fg(Rgba::RED));
    let cell2 = Cell::new('A', Style::fg(Rgba::RED));
    assert_eq!(cell1 == cell2, cell1.bits_eq(&cell2));

    let cell3 = Cell::new('B', Style::fg(Rgba::RED));
    assert_eq!(cell1 == cell3, cell1.bits_eq(&cell3));
}

#[test]
fn test_cell_write_content_empty() -> std::io::Result<()> {
    let cell = Cell::clear(Rgba::BLACK);
    let mut buf = Vec::new();
    cell.write_content(&mut buf)?;
    assert_eq!(&buf, b" ");
    assert_eq!(cell.display_width(), 1);
    assert!(cell.is_empty());
    Ok(())
}

#[test]
fn test_cell_write_content_continuation() -> std::io::Result<()> {
    let cell = Cell::continuation(Rgba::BLACK);
    let mut buf = Vec::new();
    cell.write_content(&mut buf)?;
    assert_eq!(&buf, b"");
    assert_eq!(cell.display_width(), 0);
    assert!(cell.is_continuation());
    Ok(())
}

#[test]
fn test_cell_write_content_grapheme_placeholder() -> std::io::Result<()> {
    // Without pool, grapheme writes spaces matching width
    let id = GraphemeId::new(42, 2);
    let cell = Cell {
        content: CellContent::Grapheme(id),
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };
    let mut buf = Vec::new();
    cell.write_content(&mut buf)?;
    assert_eq!(&buf, b"  "); // Two spaces for width 2
    assert_eq!(cell.display_width(), 2);
    assert_eq!(cell.content.grapheme_id(), Some(id));
    Ok(())
}

// Grapheme Storage Tests
#[test]
fn test_grapheme_cluster_storage() {
    // Family emoji (multi-codepoint ZWJ sequence)
    let cell = Cell::from_grapheme("👨‍👩‍👧‍👦", Style::NONE);
    assert!(matches!(cell.content, CellContent::Grapheme(_)));
    assert_eq!(cell.display_width(), 2);

    // Flag emoji (regional indicator sequence)
    let flag = Cell::from_grapheme("🇺🇸", Style::NONE);
    assert!(matches!(flag.content, CellContent::Grapheme(_)));
    assert_eq!(flag.display_width(), 2);
}

#[test]
fn test_grapheme_width_calculation() {
    // Verify width is correctly cached in GraphemeId
    let id = GraphemeId::new(100, 4);
    assert_eq!(id.width(), 4);

    let content = CellContent::Grapheme(id);
    assert_eq!(content.display_width(), 4);

    // Cell should use content's display_width
    let cell = Cell {
        content,
        fg: Rgba::WHITE,
        bg: Rgba::BLACK,
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };
    assert_eq!(cell.display_width(), 4);
}

// Edge Cases
#[test]
fn test_cell_zero_width_chars() {
    // Zero-width joiner and other invisible characters
    let cell = Cell::new('\u{200B}', Style::NONE); // Zero-width space
    assert_eq!(cell.display_width(), 0);
}

#[test]
fn test_cell_blend_over_transparent() {
    let bg = Cell::new('A', Style::bg(Rgba::RED));
    // Note: blend_over preserves background content only for CellContent::Empty,
    // not for space characters. Use Cell::transparent() to get Empty content.
    let fg = Cell::transparent();
    let blended = fg.blend_over(&bg);
    // Foreground is Empty so should preserve background content
    assert_eq!(blended.content, CellContent::Char('A'));
    assert_eq!(blended.fg, bg.fg);
    assert_eq!(blended.bg, bg.bg);
}

// Upstream parity: anomalyco/opentui #1068 — blend fg into flattened bg.
// Transparent border-glyph FG should composite against the final composited
// background, not against the destination foreground.
#[test]
fn test_blend_over_transparent_fg_against_composited_bg() {
    // Destination: cell with content, black FG, blue BG
    let dst = Cell {
        content: CellContent::Char('X'),
        fg: Rgba::BLACK,
        bg: Rgba::from_rgb_u8(0, 0, 200),
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };
    // Source: box-drawing glyph with semi-transparent white FG
    let src = Cell {
        content: CellContent::Char('│'),
        fg: Rgba::WHITE.with_alpha(0.5),
        bg: Rgba::TRANSPARENT,
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    let result = src.blend_over(&dst);

    // Content should be the source's glyph
    assert_eq!(result.content, CellContent::Char('│'));
    // FG should be white(0.5) blended against blue BG, NOT against black FG.
    // Blue channel should be noticeably non-zero (~0.39 after blend math).
    assert!(
        result.fg.b > 0.2,
        "FG blue channel {:.3} should reflect blending against blue BG, not black FG",
        result.fg.b
    );
    // BG should be destination BG (source BG was transparent)
    assert_eq!(result.bg, Rgba::from_rgb_u8(0, 0, 200));
}

// Verify that when source content is empty and BG has alpha, the source BG
// blends over the destination FG (not the other way around).
#[test]
fn test_blend_over_empty_source_bg_blends_over_dst_fg() {
    let dst = Cell::new('A', Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK));
    // Source: empty content, semi-transparent blue BG
    let src = Cell {
        content: CellContent::Empty,
        fg: Rgba::TRANSPARENT,
        bg: Rgba::BLUE.with_alpha(0.5),
        attributes: TextAttributes::empty(),
        ext: crate::style::ExtendedStyle::NONE,
        ..Cell::default()
    };

    let result = src.blend_over(&dst);

    // Content preserved from destination
    assert_eq!(result.content, CellContent::Char('A'));
    // FG should be blue(0.5) blended over white, yielding a light blue tint
    assert!(result.fg.b > result.fg.r, "FG should be blue-tinted");
    // BG should be blue(0.5) blended over black
    assert!(result.bg.b > 0.0);
}
