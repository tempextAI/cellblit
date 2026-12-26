use super::*;

#[test]
fn test_pixel_buffer_creation() {
    let buf = PixelBuffer::new(10, 10);
    assert_eq!(buf.width, 10);
    assert_eq!(buf.height, 10);
    assert_eq!(buf.pixels.len(), 100);
}

#[test]
fn test_pixel_buffer_get_set() {
    let mut buf = PixelBuffer::new(10, 10);
    buf.set(5, 5, Rgba::RED);
    assert_eq!(buf.get(5, 5), Some(Rgba::RED));
}

#[test]
fn test_grayscale_buffer_creation() {
    let buf = GrayscaleBuffer::new(10, 10);
    assert_eq!(buf.width, 10);
    assert_eq!(buf.height, 10);
    assert_eq!(buf.values.len(), 100);
}

#[test]
fn test_quadrant_chars() {
    // Verify quadrant character mapping
    assert_eq!(QUADRANT_CHARS[0b0000], ' ');
    assert_eq!(QUADRANT_CHARS[0b1111], '█');
    assert_eq!(QUADRANT_CHARS[0b0011], '▀'); // top row
    assert_eq!(QUADRANT_CHARS[0b1100], '▄'); // bottom row
}

#[test]
fn test_draw_supersample_buffer() {
    let mut dest = OptimizedBuffer::new(10, 10);
    let mut src = PixelBuffer::new(4, 4);

    // Set top-left 2x2 to white
    src.set(0, 0, Rgba::WHITE);
    src.set(1, 0, Rgba::WHITE);
    src.set(0, 1, Rgba::WHITE);
    src.set(1, 1, Rgba::WHITE);

    dest.draw_supersample_buffer(0, 0, &src, 0.5);

    // First cell should be full block
    let cell = dest.get(0, 0).unwrap();
    assert_eq!(cell.content, crate::cell::CellContent::Char('█'));
}

#[test]
fn test_draw_grayscale_buffer() {
    let mut dest = OptimizedBuffer::new(10, 10);
    let mut src = GrayscaleBuffer::new(5, 5);

    src.set(0, 0, 0.0); // darkest
    src.set(1, 0, 1.0); // brightest

    dest.draw_grayscale_buffer(0, 0, &src, Rgba::WHITE, Rgba::BLACK);

    let cell0 = dest.get(0, 0).unwrap();
    let cell1 = dest.get(1, 0).unwrap();

    // Darkest should be space, brightest should be @
    assert_eq!(cell0.content, crate::cell::CellContent::Char(' '));
    assert_eq!(cell1.content, crate::cell::CellContent::Char('@'));
}

#[test]
fn test_luminance() {
    assert!((Rgba::WHITE.luminance() - 1.0).abs() < 0.01);
    assert!(Rgba::BLACK.luminance().abs() < 0.01);
    // Pure red has luminance ~0.299
    assert!((Rgba::RED.luminance() - 0.299).abs() < 0.01);
}

#[test]
fn test_srgb_linear_roundtrip() {
    // Test that srgb_to_linear and linear_to_srgb are inverses
    for i in 0..=10 {
        let value = i as f32 / 10.0;
        let linear = super::srgb_to_linear(value);
        let back = super::linear_to_srgb(linear);
        assert!(
            (value - back).abs() < 0.0001,
            "Roundtrip failed for {value}: got {back}"
        );
    }
}

#[test]
fn test_srgb_linear_boundary() {
    // Test at the boundary (0.04045)
    let below = super::srgb_to_linear(0.04);
    let above = super::srgb_to_linear(0.05);
    // Both should be positive and continuous
    assert!(below > 0.0);
    assert!(above > below);
}

#[test]
fn test_gamma_correct_average_brighter_than_naive() {
    // Averaging red and blue in sRGB space causes darkening.
    // Gamma-correct averaging should produce a brighter result.
    let red = Rgba::rgb(1.0, 0.0, 0.0);
    let blue = Rgba::rgb(0.0, 0.0, 1.0);

    // Naive sRGB average: (0.5, 0.0, 0.5)
    let naive_avg_r = 0.5;
    let naive_avg_b = 0.5;

    // Gamma-correct average: should be brighter
    let (fg, _bg) = super::average_colors(&[red, blue], &[true, true]);

    // In gamma-correct averaging, the midpoint of 1.0 and 0.0 in linear space
    // is 0.5, which converts back to sRGB as ~0.735 (brighter than 0.5)
    assert!(
        fg.r > naive_avg_r,
        "Gamma-correct red {} should be brighter than naive {}",
        fg.r,
        naive_avg_r
    );
    assert!(
        fg.b > naive_avg_b,
        "Gamma-correct blue {} should be brighter than naive {}",
        fg.b,
        naive_avg_b
    );
}

#[test]
fn test_gamma_correct_average_preserves_extremes() {
    // Averaging two whites should give white
    let (fg, _) = super::average_colors(&[Rgba::WHITE, Rgba::WHITE], &[true, true]);
    assert!((fg.r - 1.0).abs() < 0.001);
    assert!((fg.g - 1.0).abs() < 0.001);
    assert!((fg.b - 1.0).abs() < 0.001);

    // Averaging two blacks should give black
    let (fg, _) = super::average_colors(&[Rgba::BLACK, Rgba::BLACK], &[true, true]);
    assert!(fg.r.abs() < 0.001);
    assert!(fg.g.abs() < 0.001);
    assert!(fg.b.abs() < 0.001);
}

#[test]
fn test_gamma_correct_fg_bg_separation() {
    // Test that foreground and background are properly separated
    let red = Rgba::RED;
    let green = Rgba::GREEN;
    let blue = Rgba::BLUE;
    let white = Rgba::WHITE;

    // red and green are foreground, blue and white are background
    let mask = [true, true, false, false];
    let (fg, bg) = super::average_colors(&[red, green, blue, white], &mask);

    // fg should be yellow-ish (red + green), bg should be cyan-ish (blue + white)
    assert!(fg.r > 0.5, "FG should have red component");
    assert!(fg.g > 0.5, "FG should have green component");
    assert!(fg.b < 0.3, "FG should not have blue component");

    assert!(bg.b > 0.5, "BG should have blue component");
}

#[test]
fn test_from_pixels_success() {
    let pixels = vec![Rgba::RED; 100];
    let result = PixelBuffer::from_pixels(10, 10, pixels);
    assert!(result.is_ok());

    let buf = result.unwrap();
    assert_eq!(buf.width, 10);
    assert_eq!(buf.height, 10);
    assert_eq!(buf.pixels.len(), 100);
}

#[test]
fn test_from_pixels_size_mismatch() {
    let pixels = vec![Rgba::RED; 50]; // Wrong size
    let result = PixelBuffer::from_pixels(10, 10, pixels);
    assert!(result.is_err());

    match result {
        Err(Error::SizeMismatch { expected, actual }) => {
            assert_eq!(expected, 100);
            assert_eq!(actual, 50);
        }
        other => {
            assert!(
                matches!(other, Err(Error::SizeMismatch { .. })),
                "expected SizeMismatch error"
            );
        }
    }
}

#[test]
fn test_from_pixels_dimension_overflow() {
    // Very large dimensions that would overflow on 32-bit systems
    // or cause SizeMismatch on 64-bit systems (since empty vec can't match)
    let pixels = vec![];
    let result = PixelBuffer::from_pixels(u32::MAX, u32::MAX, pixels);
    assert!(result.is_err());

    // On 32-bit: DimensionOverflow (multiplication overflows)
    // On 64-bit: SizeMismatch (expected huge number, got 0)
    assert!(
        matches!(result, Err(Error::DimensionOverflow { .. }))
            || matches!(result, Err(Error::SizeMismatch { .. }))
    );
}

#[test]
fn test_from_pixels_accepts_matching_dimensions() {
    // The plain name is the fallible one now; a matching length succeeds.
    let pixels = vec![Rgba::BLUE; 25];
    let buf = PixelBuffer::from_pixels(5, 5, pixels)
        .expect("pixel data matches the dimensions in this test");
    assert_eq!(buf.width, 5);
    assert_eq!(buf.height, 5);
}

fn assert_buffer_is_blank(buffer: &OptimizedBuffer) -> Result<(), &'static str> {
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
fn draw_supersample_buffer_clips_near_u32_max_without_wrapping() -> Result<(), &'static str> {
    let mut src = PixelBuffer::new(4, 4);
    src.fill(Rgba::WHITE);

    let mut clipped = OptimizedBuffer::new(4, 4);
    for (x, y) in [
        (u32::MAX, 0),
        (u32::MAX - 1, 0),
        (0, u32::MAX),
        (0, u32::MAX - 1),
        (u32::MAX, u32::MAX),
        (u32::MAX - 1, u32::MAX - 1),
    ] {
        clipped.draw_supersample_buffer(x, y, &src, 0.5);
    }
    assert_buffer_is_blank(&clipped)?;

    // Negative control: an in-bounds blit draws the expected 2x2 full blocks.
    let mut visible = OptimizedBuffer::new(4, 4);
    visible.draw_supersample_buffer(1, 1, &src, 0.5);
    for row in 1..=2 {
        for col in 1..=2 {
            let cell = visible.get(col, row).ok_or("missing visible cell")?;
            assert_eq!(cell.content, crate::cell::CellContent::Char('█'));
            assert!((cell.fg.r - 1.0).abs() < 0.001);
            assert!((cell.fg.g - 1.0).abs() < 0.001);
            assert!((cell.fg.b - 1.0).abs() < 0.001);
        }
    }
    assert_eq!(
        visible.get(0, 0).ok_or("missing origin cell")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}

#[test]
fn draw_grayscale_packed_and_block_buffers_clip_near_u32_max_without_wrapping()
-> Result<(), &'static str> {
    let mut gray = GrayscaleBuffer::new(4, 4);
    for py in 0..4 {
        for px in 0..4 {
            gray.set(px, py, 1.0);
        }
    }
    let packed_cell = Cell::new('X', Style::builder().fg(Rgba::RED).bg(Rgba::BLUE).build());
    let packed = vec![packed_cell; 4];
    let mut pixels = PixelBuffer::new(4, 8);
    pixels.fill(Rgba::GREEN);

    let far_positions = [
        (u32::MAX, 0),
        (u32::MAX - 1, 0),
        (0, u32::MAX),
        (0, u32::MAX - 1),
        (u32::MAX - 1, u32::MAX - 1),
    ];

    let mut clipped = OptimizedBuffer::new(4, 4);
    for (x, y) in far_positions {
        clipped.draw_grayscale_buffer(x, y, &gray, Rgba::WHITE, Rgba::BLACK);
        clipped.draw_grayscale_buffer_unicode(x, y, &gray, Rgba::WHITE, Rgba::BLACK);
        clipped.draw_grayscale_buffer_supersampled(x, y, &gray, Rgba::WHITE, Rgba::BLACK);
        clipped.draw_packed_buffer(x, y, 2, 2, &packed);
        for grid in [
            BlockGrid::Half,
            BlockGrid::Quadrant,
            BlockGrid::Sextant,
            BlockGrid::Octant,
        ] {
            clipped.draw_block_buffer(x, y, &pixels, grid);
        }
    }
    assert_buffer_is_blank(&clipped)?;

    // Negative controls: in-bounds blits write the expected glyphs and colors.
    let mut ascii_buf = OptimizedBuffer::new(4, 4);
    ascii_buf.draw_grayscale_buffer(0, 0, &gray, Rgba::WHITE, Rgba::BLACK);
    let ascii_cell = ascii_buf.get(0, 0).ok_or("missing ascii grayscale cell")?;
    assert_eq!(ascii_cell.content, crate::cell::CellContent::Char('@'));
    assert_eq!(ascii_cell.fg, Rgba::WHITE);

    let mut unicode_buf = OptimizedBuffer::new(4, 4);
    unicode_buf.draw_grayscale_buffer_unicode(0, 0, &gray, Rgba::WHITE, Rgba::BLACK);
    let unicode_cell = unicode_buf
        .get(0, 0)
        .ok_or("missing unicode grayscale cell")?;
    assert_eq!(unicode_cell.content, crate::cell::CellContent::Char('█'));

    let mut super_buf = OptimizedBuffer::new(4, 4);
    super_buf.draw_grayscale_buffer_supersampled(0, 0, &gray, Rgba::WHITE, Rgba::BLACK);
    let super_cell = super_buf
        .get(0, 0)
        .ok_or("missing supersampled grayscale cell")?;
    assert_eq!(super_cell.content, crate::cell::CellContent::Char('@'));

    let mut packed_buf = OptimizedBuffer::new(4, 4);
    packed_buf.draw_packed_buffer(1, 1, 2, 2, &packed);
    let target_packed = packed_buf.get(2, 2).ok_or("missing packed cell")?;
    assert_eq!(target_packed.content, crate::cell::CellContent::Char('X'));
    assert_eq!(target_packed.fg, Rgba::RED);
    assert_eq!(target_packed.bg, Rgba::BLUE);

    let mut block_buf = OptimizedBuffer::new(4, 4);
    block_buf.draw_block_buffer(0, 0, &pixels, BlockGrid::Quadrant);
    let block_cell = block_buf.get(0, 0).ok_or("missing block cell")?;
    assert_eq!(block_cell.content, crate::cell::CellContent::Char(' '));
    assert!(block_cell.bg.r.abs() < 0.001);
    assert!((block_cell.bg.g - 1.0).abs() < 0.001);
    assert!(block_cell.bg.b.abs() < 0.001);
    Ok(())
}

#[test]
fn dither_mode_none_matches_non_dithered_supersample_and_grayscale() -> Result<(), &'static str> {
    use crate::buffer::dither::{DitherMode, DitherOptions};

    let mut pb = PixelBuffer::new(16, 16);
    for py in 0..16 {
        for px in 0..16 {
            let v = (px as f32 + py as f32 * 0.5) / 24.0;
            pb.set(px, py, Rgba::rgb(v, (v * 0.8).min(1.0), (1.0 - v).max(0.0)));
        }
    }

    let mut plain_ss = OptimizedBuffer::new(8, 8);
    plain_ss.draw_supersample_buffer(0, 0, &pb, 0.5);
    let mut none_ss = OptimizedBuffer::new(8, 8);
    none_ss.draw_supersample_buffer_dithered(0, 0, &pb, DitherOptions::default());

    for row in 0..8 {
        for col in 0..8 {
            assert_eq!(
                none_ss.get(col, row),
                plain_ss.get(col, row),
                "DitherMode::None supersample cell ({col}, {row}) must match non-dithered draw"
            );
        }
    }

    // Negative control: Bayer4x4 diverges from DitherMode::None on the same gradient.
    let mut bayer_ss = OptimizedBuffer::new(8, 8);
    bayer_ss.draw_supersample_buffer_dithered(0, 0, &pb, DitherOptions::new(DitherMode::Bayer4x4));
    let mut ss_diffs = 0usize;
    for row in 0..8 {
        for col in 0..8 {
            if bayer_ss.get(col, row) != plain_ss.get(col, row) {
                ss_diffs += 1;
            }
        }
    }
    assert!(
        ss_diffs > 0,
        "negative control: Bayer4x4 supersample must differ from non-dithered output"
    );

    let mut gb = GrayscaleBuffer::new(16, 8);
    for py in 0..8 {
        for px in 0..16 {
            gb.set(px, py, px as f32 / 15.0);
        }
    }

    let mut plain_gs = OptimizedBuffer::new(16, 8);
    plain_gs.draw_grayscale_buffer_unicode(0, 0, &gb, Rgba::WHITE, Rgba::BLACK);
    let mut none_gs = OptimizedBuffer::new(16, 8);
    none_gs.draw_grayscale_buffer_dithered(
        0,
        0,
        &gb,
        Rgba::WHITE,
        Rgba::BLACK,
        GRAYSCALE_UNICODE,
        DitherOptions::default(),
    );
    for row in 0..8 {
        for col in 0..16 {
            assert_eq!(
                none_gs.get(col, row),
                plain_gs.get(col, row),
                "DitherMode::None grayscale cell ({col}, {row}) must match non-dithered draw"
            );
        }
    }

    // Negative control: Bayer4x4 diverges from DitherMode::None on the grayscale ramp.
    let mut bayer_gs = OptimizedBuffer::new(16, 8);
    bayer_gs.draw_grayscale_buffer_dithered(
        0,
        0,
        &gb,
        Rgba::WHITE,
        Rgba::BLACK,
        GRAYSCALE_UNICODE,
        DitherOptions::new(DitherMode::Bayer4x4),
    );
    let mut gs_diffs = 0usize;
    for row in 0..8 {
        for col in 0..16 {
            if bayer_gs.get(col, row) != plain_gs.get(col, row) {
                gs_diffs += 1;
            }
        }
    }
    assert!(
        gs_diffs > 0,
        "negative control: Bayer4x4 grayscale must differ from non-dithered output"
    );

    // Empty character ramp is a safe no-op without panic.
    let mut empty_ramp = OptimizedBuffer::new(4, 4);
    empty_ramp.draw_grayscale_buffer_dithered(
        0,
        0,
        &gb,
        Rgba::WHITE,
        Rgba::BLACK,
        &[],
        DitherOptions::new(DitherMode::Bayer4x4),
    );
    assert_buffer_is_blank(&empty_ramp)?;
    Ok(())
}

#[test]
fn dithered_supersample_and_grayscale_distribute_mid_gray_levels() -> Result<(), &'static str> {
    use crate::buffer::dither::{DitherMode, DitherOptions};
    use std::collections::HashSet;

    // Uniform mid-gray (0.45): below 0.5 threshold and between Unicode levels 1 ('░') and 2 ('▒').
    let mut pb = PixelBuffer::new(16, 16);
    pb.fill(Rgba::rgb(0.45, 0.45, 0.45));

    let mut gb = GrayscaleBuffer::new(16, 8);
    for py in 0..8 {
        for px in 0..16 {
            gb.set(px, py, 0.45);
        }
    }

    // Negative control: DitherMode::None collapses both to flat single-glyph output.
    let mut none_ss = OptimizedBuffer::new(8, 8);
    none_ss.draw_supersample_buffer_dithered(0, 0, &pb, DitherOptions::default());
    for row in 0..8 {
        for col in 0..8 {
            let cell = none_ss
                .get(col, row)
                .ok_or("missing DitherMode::None cell")?;
            assert_eq!(
                cell.content,
                crate::cell::CellContent::Char(' '),
                "negative control: DitherMode::None must quantize 0.45 flat to space"
            );
        }
    }

    let mut none_gs = OptimizedBuffer::new(16, 8);
    none_gs.draw_grayscale_buffer_dithered(
        0,
        0,
        &gb,
        Rgba::WHITE,
        Rgba::BLACK,
        GRAYSCALE_UNICODE,
        DitherOptions::default(),
    );
    for row in 0..8 {
        for col in 0..16 {
            let cell = none_gs
                .get(col, row)
                .ok_or("missing DitherMode::None gray cell")?;
            assert_eq!(
                cell.content,
                crate::cell::CellContent::Char('▒'),
                "negative control: DitherMode::None must quantize 0.45 flat to '▒'"
            );
        }
    }

    for mode in [DitherMode::Bayer4x4, DitherMode::Bayer8x8] {
        let mut ss_buf = OptimizedBuffer::new(8, 8);
        ss_buf.draw_supersample_buffer_dithered(0, 0, &pb, DitherOptions::new(mode));
        let mut ss_glyphs = HashSet::new();
        let mut non_space_count = 0usize;
        let mut full_block_count = 0usize;
        for row in 0..8 {
            for col in 0..8 {
                let cell = ss_buf
                    .get(col, row)
                    .ok_or("missing dithered supersample cell")?;
                if let crate::cell::CellContent::Char(ch) = cell.content {
                    ss_glyphs.insert(ch);
                    if ch != ' ' {
                        non_space_count += 1;
                    }
                    if ch == '█' {
                        full_block_count += 1;
                    }
                }
            }
        }
        assert!(
            ss_glyphs.len() >= 2 && non_space_count > 0 && full_block_count == 0,
            "{mode:?} supersample on 0.45 gray must distribute multiple partial glyphs (got {ss_glyphs:?}, lit_cells={non_space_count}, full_blocks={full_block_count})"
        );

        let mut gs_buf = OptimizedBuffer::new(16, 8);
        gs_buf.draw_grayscale_buffer_dithered(
            0,
            0,
            &gb,
            Rgba::WHITE,
            Rgba::BLACK,
            GRAYSCALE_UNICODE,
            DitherOptions::new(mode),
        );
        let mut light_count = 0usize;
        let mut medium_count = 0usize;
        for row in 0..8 {
            for col in 0..16 {
                let cell = gs_buf.get(col, row).ok_or("missing dithered gray cell")?;
                match cell.content {
                    crate::cell::CellContent::Char('░') => light_count += 1,
                    crate::cell::CellContent::Char('▒') => medium_count += 1,
                    other => {
                        assert!(
                            matches!(other, crate::cell::CellContent::Char('░' | '▒')),
                            "{mode:?} grayscale on 0.45 must only emit adjacent levels '░'/'▒', got {other:?}"
                        );
                    }
                }
            }
        }
        assert!(
            light_count > 0 && medium_count > 0,
            "{mode:?} grayscale on 0.45 must distribute both '░' ({light_count}) and '▒' ({medium_count})"
        );
    }

    // Smooth mid-gray gradient across columns: Bayer produces 2D spatial variation across rows.
    let mut grad = GrayscaleBuffer::new(16, 8);
    for py in 0..8 {
        for px in 0..16 {
            grad.set(px, py, 0.2 + 0.6 * (px as f32 / 15.0));
        }
    }
    let mut grad_none = OptimizedBuffer::new(16, 8);
    grad_none.draw_grayscale_buffer_dithered(
        0,
        0,
        &grad,
        Rgba::WHITE,
        Rgba::BLACK,
        GRAYSCALE_UNICODE,
        DitherOptions::default(),
    );
    for col in 0..16 {
        assert_eq!(
            grad_none.get(col, 0),
            grad_none.get(col, 1),
            "negative control: non-dithered horizontal gradient has identical rows"
        );
    }
    for mode in [DitherMode::Bayer4x4, DitherMode::Bayer8x8] {
        let mut grad_dithered = OptimizedBuffer::new(16, 8);
        grad_dithered.draw_grayscale_buffer_dithered(
            0,
            0,
            &grad,
            Rgba::WHITE,
            Rgba::BLACK,
            GRAYSCALE_UNICODE,
            DitherOptions::new(mode),
        );
        let mut row_diffs = 0usize;
        for col in 0..16 {
            if grad_dithered.get(col, 0) != grad_dithered.get(col, 1) {
                row_diffs += 1;
            }
        }
        assert!(
            row_diffs > 0,
            "{mode:?} horizontal mid-gray gradient must distribute cells spatially across rows"
        );
    }
    Ok(())
}

#[test]
fn dithered_supersample_and_grayscale_clip_near_u32_max_without_wrapping()
-> Result<(), &'static str> {
    use crate::buffer::dither::{DitherMode, DitherOptions};

    let mut pb = PixelBuffer::new(4, 4);
    pb.fill(Rgba::WHITE);
    let mut gb = GrayscaleBuffer::new(4, 4);
    for py in 0..4 {
        for px in 0..4 {
            gb.set(px, py, 1.0);
        }
    }

    let far_positions = [
        (u32::MAX, 0),
        (u32::MAX - 1, 0),
        (0, u32::MAX),
        (0, u32::MAX - 1),
        (u32::MAX, u32::MAX),
        (u32::MAX - 1, u32::MAX - 1),
    ];

    let mut clipped = OptimizedBuffer::new(4, 4);
    for mode in [DitherMode::None, DitherMode::Bayer4x4, DitherMode::Bayer8x8] {
        let opts = DitherOptions::new(mode);
        for (x, y) in far_positions {
            clipped.draw_supersample_buffer_dithered(x, y, &pb, opts);
            clipped.draw_grayscale_buffer_dithered(
                x,
                y,
                &gb,
                Rgba::WHITE,
                Rgba::BLACK,
                GRAYSCALE_UNICODE,
                opts,
            );
        }
    }
    assert_buffer_is_blank(&clipped)?;

    // Negative control: in-bounds draws produce visible cells while origin stays empty.
    let mut visible_ss = OptimizedBuffer::new(4, 4);
    visible_ss.draw_supersample_buffer_dithered(
        1,
        1,
        &pb,
        DitherOptions::new(DitherMode::Bayer4x4),
    );
    let ss_cell = visible_ss
        .get(1, 1)
        .ok_or("missing visible supersample cell")?;
    assert_eq!(ss_cell.content, crate::cell::CellContent::Char('█'));
    assert_eq!(
        visible_ss.get(0, 0).ok_or("missing origin cell")?.content,
        crate::cell::CellContent::Empty
    );

    let mut visible_gs = OptimizedBuffer::new(4, 4);
    visible_gs.draw_grayscale_buffer_dithered(
        1,
        1,
        &gb,
        Rgba::WHITE,
        Rgba::BLACK,
        GRAYSCALE_UNICODE,
        DitherOptions::new(DitherMode::Bayer8x8),
    );
    let gs_cell = visible_gs
        .get(1, 1)
        .ok_or("missing visible grayscale cell")?;
    assert_eq!(gs_cell.content, crate::cell::CellContent::Char('█'));
    assert_eq!(
        visible_gs.get(0, 0).ok_or("missing origin cell")?.content,
        crate::cell::CellContent::Empty
    );
    Ok(())
}
