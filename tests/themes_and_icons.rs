//! Behavioral tests for Genesis Dark Ink / Light Paper themes, non-error red
//! highlight discipline, and 16x16 icon bitmask rendering.

use cellblit::buffer::{OptimizedBuffer, PixelBuffer};
use cellblit::color::Rgba;
use cellblit::highlight::{Theme, ThemeRegistry, TokenKind};
#[cfg(feature = "markdown")]
use cellblit::markdown::{MarkdownStyle, render_markdown_to_buffer};

fn is_red_hue(color: Rgba) -> bool {
    color.r > 0.70 && color.g < 0.45 && color.b < 0.45
}

#[test]
fn dark_ink_and_light_paper_themes_match_tokens_and_reserve_red_for_errors() -> Result<(), String> {
    let dark_ink = Theme::dark_ink();
    let light_paper = Theme::light_paper();

    assert_eq!(dark_ink.name(), "Dark Ink");
    assert_eq!(dark_ink.background(), Rgba::from_rgb_hex(0x100f0f));
    assert_eq!(dark_ink.foreground(), Rgba::from_rgb_hex(0xecebe4));
    assert_eq!(
        dark_ink.style_for(TokenKind::Keyword).fg,
        Some(Rgba::from_rgb_hex(0x3aa99f))
    );
    assert_eq!(
        dark_ink.style_for(TokenKind::String).fg,
        Some(Rgba::from_rgb_hex(0x879a39))
    );
    assert_eq!(
        dark_ink.style_for(TokenKind::Number).fg,
        Some(Rgba::from_rgb_hex(0xd0a215))
    );
    assert_eq!(
        dark_ink.style_for(TokenKind::Error).fg,
        Some(Rgba::from_rgb_hex(0xd14d41))
    );

    assert_eq!(light_paper.name(), "Light Paper");
    assert_eq!(light_paper.background(), Rgba::from_rgb_hex(0xf7f6f2));
    assert_eq!(light_paper.foreground(), Rgba::from_rgb_hex(0x181817));
    assert_eq!(
        light_paper.style_for(TokenKind::Keyword).fg,
        Some(Rgba::from_rgb_hex(0x2a8f86))
    );
    assert_eq!(
        light_paper.style_for(TokenKind::String).fg,
        Some(Rgba::from_rgb_hex(0x5f7a23))
    );
    assert_eq!(
        light_paper.style_for(TokenKind::Number).fg,
        Some(Rgba::from_rgb_hex(0xb87a0e))
    );
    assert_eq!(
        light_paper.style_for(TokenKind::Error).fg,
        Some(Rgba::from_rgb_hex(0xc24136))
    );

    let non_error_tokens = [
        TokenKind::Keyword,
        TokenKind::KeywordControl,
        TokenKind::KeywordModifier,
        TokenKind::KeywordType,
        TokenKind::Type,
        TokenKind::Function,
        TokenKind::String,
        TokenKind::StringEscape,
        TokenKind::Number,
        TokenKind::Boolean,
        TokenKind::Comment,
        TokenKind::CommentBlock,
        TokenKind::CommentDoc,
        TokenKind::Attribute,
        TokenKind::Macro,
        TokenKind::Operator,
        TokenKind::Punctuation,
        TokenKind::Lifetime,
        TokenKind::Label,
    ];

    for theme in [&dark_ink, &light_paper] {
        for token in non_error_tokens {
            if let Some(fg) = theme.style_for(token).fg {
                assert!(
                    !is_red_hue(fg),
                    "{} assigned red foreground {:?} to non-error token {:?}",
                    theme.name(),
                    fg,
                    token
                );
            }
        }
        let err_fg = theme
            .style_for(TokenKind::Error)
            .fg
            .ok_or_else(|| format!("{} missing error foreground", theme.name()))?;
        assert!(
            is_red_hue(err_fg),
            "{} error foreground {:?} should remain red",
            theme.name(),
            err_fg
        );
    }

    // Negative control: confirm the hue predicate detects legacy Light keyword red.
    let legacy_light_kw = Theme::light()
        .style_for(TokenKind::Keyword)
        .fg
        .ok_or_else(|| "Light theme missing keyword fg".to_owned())?;
    assert!(
        is_red_hue(legacy_light_kw),
        "negative control failed: expected legacy Light keyword to trigger red hue check"
    );

    let mut registry = ThemeRegistry::with_builtins();
    assert!(registry.get("dark ink").is_some());
    assert!(registry.get("light paper").is_some());
    registry
        .set_current("dark ink")
        .map_err(|err| format!("failed selecting dark ink: {err}"))?;
    assert_eq!(registry.current().name(), "Dark Ink");
    registry
        .set_current("light paper")
        .map_err(|err| format!("failed selecting light paper: {err}"))?;
    assert_eq!(registry.current().name(), "Light Paper");
    Ok(())
}

#[cfg(feature = "markdown")]
#[test]
fn markdown_dark_ink_and_light_paper_render_calibrated_non_red_headings() -> Result<(), String> {
    let md = "# Heading One\n\n## Heading Two\n\nPlain body with `inline` and [link](https://example.com).";

    let dark_style = MarkdownStyle::dark_ink();
    let light_style = MarkdownStyle::light_paper();

    assert_eq!(dark_style.background, Rgba::from_rgb_hex(0x100f0f));
    assert_eq!(dark_style.h1.fg, Some(Rgba::from_rgb_hex(0x3aa99f)));
    assert_eq!(light_style.background, Rgba::from_rgb_hex(0xf7f6f2));
    assert_eq!(light_style.h1.fg, Some(Rgba::from_rgb_hex(0x2a8f86)));

    for (name, style) in [("dark_ink", &dark_style), ("light_paper", &light_style)] {
        for (label, fg) in [
            ("h1", style.h1.fg),
            ("h2", style.h2.fg),
            ("h3", style.h3.fg),
            ("code", style.code.fg),
            ("link", style.link.fg),
            ("list_bullet", style.list_bullet.fg),
        ] {
            if let Some(color) = fg {
                assert!(
                    !is_red_hue(color),
                    "{name}.{label} should not use a red highlight ({color:?})"
                );
            }
        }
    }

    // Negative control: legacy MarkdownStyle::default().h1 uses coral-red.
    let legacy_h1 = MarkdownStyle::default()
        .h1
        .fg
        .ok_or_else(|| "default markdown h1 missing fg".to_owned())?;
    assert!(
        is_red_hue(legacy_h1),
        "negative control failed: expected default MarkdownStyle h1 to trigger red hue check"
    );

    let mut buf = OptimizedBuffer::new(60, 10);
    buf.clear(dark_style.background);
    let rows = render_markdown_to_buffer(&mut buf, 0, 0, md, &dark_style);
    assert!(rows >= 3, "expected rendered markdown rows, got {rows}");
    let h1_cell = buf
        .get(dark_style.margin, 0)
        .ok_or_else(|| "missing h1 origin cell".to_owned())?;
    assert_eq!(h1_cell.content.as_char(), Some('H'));
    assert_eq!(h1_cell.fg, Rgba::from_rgb_hex(0x3aa99f));
    Ok(())
}

#[test]
fn pixel_buffer_from_bitmask_16x16_draws_quadrant_cells_faithfully() -> Result<(), String> {
    let fg = Rgba::from_rgb_hex(0x3aa99f);
    let bg = Rgba::from_rgb_hex(0x100f0f);

    // Top-left 2x2 solid block (rows 0..2, cols 0..2 = MSB bits 15,14) and
    // bottom-right single pixel (row 15, col 15 = bit 0).
    let mut mask = [0u16; 16];
    mask[0] = 0b1100_0000_0000_0000;
    mask[1] = 0b1100_0000_0000_0000;
    mask[15] = 0b0000_0000_0000_0001;

    let pixels = PixelBuffer::from_bitmask_16x16(&mask, fg, bg);
    assert_eq!(pixels.width, 16);
    assert_eq!(pixels.height, 16);
    assert_eq!(pixels.get(0, 0), Some(fg));
    assert_eq!(pixels.get(1, 1), Some(fg));
    assert_eq!(pixels.get(2, 0), Some(bg));
    assert_eq!(pixels.get(15, 15), Some(fg));
    assert_eq!(pixels.get(14, 15), Some(bg));

    let mut out = OptimizedBuffer::new(10, 10);
    out.clear(bg);
    out.draw_supersample_buffer(1, 1, &pixels, 0.5);

    let top_left = out
        .get(1, 1)
        .ok_or_else(|| "missing top-left icon cell".to_owned())?;
    assert_eq!(top_left.content.as_char(), Some('█'));
    assert_eq!(top_left.fg.to_rgba_u8(), fg.to_rgba_u8());

    let bottom_right = out
        .get(8, 8)
        .ok_or_else(|| "missing bottom-right icon cell".to_owned())?;
    assert_eq!(bottom_right.content.as_char(), Some('▗'));

    // Negative control: empty bitmask produces only background pixels and spaces.
    let empty = PixelBuffer::from_bitmask_16x16(&[0u16; 16], fg, bg);
    assert_eq!(empty.get(0, 0), Some(bg));
    let mut out_empty = OptimizedBuffer::new(10, 10);
    out_empty.clear(bg);
    out_empty.draw_supersample_buffer(1, 1, &empty, 0.5);
    let empty_cell = out_empty
        .get(1, 1)
        .ok_or_else(|| "missing empty icon cell".to_owned())?;
    assert_eq!(empty_cell.content.as_char(), Some(' '));

    // Flipping only bit 15 of row 0 yields top-left quadrant '▘'.
    let mut single_px = [0u16; 16];
    single_px[0] = 0b1000_0000_0000_0000;
    let one_px = PixelBuffer::from_bitmask_16x16(&single_px, fg, bg);
    let mut out_one = OptimizedBuffer::new(10, 10);
    out_one.clear(bg);
    out_one.draw_supersample_buffer(1, 1, &one_px, 0.5);
    let one_cell = out_one
        .get(1, 1)
        .ok_or_else(|| "missing single-pixel icon cell".to_owned())?;
    assert_eq!(one_cell.content.as_char(), Some('▘'));
    Ok(())
}
