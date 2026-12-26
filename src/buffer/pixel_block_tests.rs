//! Behaviour tests for least-error block drawing.
//!
//! Expected glyphs and colours are fixed literals. Colours pass through
//! linear light and back, so they are compared within a small tolerance.

use super::*;
use crate::cell::CellContent;

/// Tolerance for colour channels after the linear-light round trip.
const TOLERANCE: f32 = 1e-3;

/// Whether a drawn colour matches fixed RGB channels within [`TOLERANCE`].
fn close(c: Rgba, want: [f32; 3]) -> bool {
    (c.r - want[0]).abs() < TOLERANCE
        && (c.g - want[1]).abs() < TOLERANCE
        && (c.b - want[2]).abs() < TOLERANCE
}

/// Check one drawn cell against a fixed glyph and fixed RGB colours.
fn check_cell(
    dest: &OptimizedBuffer,
    x: u32,
    y: u32,
    glyph: char,
    fg: Option<[f32; 3]>,
    bg: [f32; 3],
) -> Result<(), String> {
    let cell = dest
        .get(x, y)
        .ok_or_else(|| format!("no cell at ({x}, {y})"))?;
    if cell.content != CellContent::Char(glyph) {
        return Err(format!(
            "cell ({x}, {y}): expected {glyph:?}, got {:?}",
            cell.content
        ));
    }
    if let Some(fg) = fg {
        if !close(cell.fg, fg) {
            return Err(format!("cell ({x}, {y}): fg {:?}, want {fg:?}", cell.fg));
        }
    }
    if !close(cell.bg, bg) {
        return Err(format!("cell ({x}, {y}): bg {:?}, want {bg:?}", cell.bg));
    }
    Ok(())
}

/// A 2x2 picture: left column one dark grey, right column a lighter grey.
fn low_contrast_cell() -> PixelBuffer {
    let dark = Rgba::from_rgb_u8(60, 60, 60);
    let light = Rgba::from_rgb_u8(80, 80, 80);
    let mut src = PixelBuffer::new(2, 2);
    src.set(0, 0, dark);
    src.set(0, 1, dark);
    src.set(1, 0, light);
    src.set(1, 1, light);
    src
}

/// 60/255 and 80/255.
const DARK: [f32; 3] = [0.2353, 0.2353, 0.2353];
const LIGHT: [f32; 3] = [0.3137, 0.3137, 0.3137];

#[test]
fn quadrant_block_keeps_low_contrast_shape() -> Result<(), String> {
    let src = low_contrast_cell();
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Quadrant);
    let cell = dest.get(0, 0).ok_or("no cell at (0, 0)")?;
    // The top-left sub-pixel is always background, so the lighter right
    // column is the foreground of a right half block.
    assert_eq!(cell.content, CellContent::Char('▐'));
    assert!(close(cell.fg, LIGHT), "fg {:?}, want {LIGHT:?}", cell.fg);
    assert!(close(cell.bg, DARK), "bg {:?}, want {DARK:?}", cell.bg);
    Ok(())
}

#[test]
fn threshold_path_flattens_the_same_low_contrast_picture() -> Result<(), String> {
    let src = low_contrast_cell();
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_supersample_buffer(0, 0, &src, 0.5);
    let cell = dest.get(0, 0).ok_or("no cell at (0, 0)")?;
    // Both greys are below 0.5, so no quadrant is lit: a blank cell whose
    // background is the linear-light mean of the two greys.
    assert_eq!(cell.content, CellContent::Char(' '));
    assert!(close(cell.fg, [1.0, 1.0, 1.0]), "fg {:?}", cell.fg);
    assert!(close(cell.bg, [0.2778, 0.2778, 0.2778]), "bg {:?}", cell.bg);
    Ok(())
}

#[test]
fn uniform_cell_draws_blank_block_with_its_colour() -> Result<(), String> {
    let teal = Rgba::from_rgb_u8(30, 200, 200);
    let mut src = PixelBuffer::new(2, 2);
    src.fill(teal);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Quadrant);
    // 30/255 and 200/255.
    assert_eq!(
        check_cell(&dest, 0, 0, ' ', None, [0.1176, 0.7843, 0.7843]),
        Ok(())
    );
    Ok(())
}

#[test]
fn half_grid_picks_lower_half_block_for_top_bottom_split() -> Result<(), String> {
    let mut src = PixelBuffer::new(2, 2);
    // Column 0: dark grey over light grey. Column 1: red over blue.
    src.set(0, 0, Rgba::from_rgb_u8(60, 60, 60));
    src.set(0, 1, Rgba::from_rgb_u8(80, 80, 80));
    src.set(1, 0, Rgba::RED);
    src.set(1, 1, Rgba::BLUE);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Half);
    // A half cell is one pixel wide and two tall; the top pixel is the
    // background, so the bottom pixel is drawn with the lower half block.
    check_cell(&dest, 0, 0, '▄', Some(LIGHT), DARK)?;
    check_cell(&dest, 1, 0, '▄', Some([0.0, 0.0, 1.0]), [1.0, 0.0, 0.0])
}

#[test]
fn supersample_output_is_unchanged_for_fixed_input() -> Result<(), String> {
    let mut src = PixelBuffer::new(4, 2);
    // Cell 0: red, white / yellow, blue. White and yellow pass 0.5.
    src.set(0, 0, Rgba::RED);
    src.set(1, 0, Rgba::WHITE);
    src.set(0, 1, Rgba::rgb(1.0, 1.0, 0.0));
    src.set(1, 1, Rgba::BLUE);
    // Cell 1: white top-left, the rest transparent black.
    src.set(2, 0, Rgba::WHITE);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_supersample_buffer(0, 0, &src, 0.5);
    check_cell(
        &dest,
        0,
        0,
        '▞',
        Some([1.0, 1.0, 0.7354]),
        [0.7354, 0.0, 0.7354],
    )?;
    check_cell(&dest, 1, 0, '▘', Some([1.0, 1.0, 1.0]), [0.0, 0.0, 0.0])
}

/// A two-column picture of `rows` rows, all `LIGHT` grey except the dark
/// sub-pixels listed as `(column, row)`.
fn two_column_picture(rows: u32, dark_at: &[(u32, u32)]) -> PixelBuffer {
    let mut src = PixelBuffer::new(2, rows);
    src.fill(Rgba::from_rgb_u8(80, 80, 80));
    for &(x, y) in dark_at {
        src.set(x, y, Rgba::from_rgb_u8(60, 60, 60));
    }
    src
}

#[test]
fn sextant_bottom_row_split_draws_sextant_56() -> Result<(), String> {
    // Top two rows light, bottom row dark: sub-pixels 5 and 6 are the
    // foreground, which is U+1FB2D BLOCK SEXTANT-56.
    let src = two_column_picture(3, &[(0, 2), (1, 2)]);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Sextant);
    assert_eq!(
        check_cell(&dest, 0, 0, '\u{1FB2D}', Some(DARK), LIGHT),
        Ok(())
    );
    // Only one cell row fits a 3-row picture.
    assert_eq!(dest.get(0, 1).map(|c| c.content), Some(CellContent::Empty));
    Ok(())
}

#[test]
fn sextant_column_split_draws_right_half_block() -> Result<(), String> {
    // Left column dark, right column light. The top-left sub-pixel is the
    // background, so the foreground is sextants 2, 4 and 6. The sextant
    // chart omits that mask because U+2590 RIGHT HALF BLOCK draws it.
    let src = two_column_picture(3, &[(0, 0), (0, 1), (0, 2)]);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Sextant);
    assert_eq!(
        check_cell(&dest, 0, 0, '\u{2590}', Some(LIGHT), DARK),
        Ok(())
    );
    assert_eq!(dest.get(1, 0).map(|c| c.content), Some(CellContent::Empty));
    Ok(())
}

#[test]
fn octant_single_lit_subpixel_draws_octant_3() -> Result<(), String> {
    // One dark sub-pixel at column 0, row 1 is octant 3: U+1CD00 BLOCK
    // OCTANT-3, the first character of the octant range.
    let src = two_column_picture(4, &[(0, 1)]);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Octant);
    assert_eq!(
        check_cell(&dest, 0, 0, '\u{1CD00}', Some(DARK), LIGHT),
        Ok(())
    );
    assert_eq!(dest.get(0, 1).map(|c| c.content), Some(CellContent::Empty));
    Ok(())
}

#[test]
fn octant_mask_without_octant_code_point_draws_covering_block() -> Result<(), String> {
    // One dark sub-pixel at the bottom right is octant 8. The octant chart
    // omits it because U+1CEA0 RIGHT HALF LOWER ONE QUARTER BLOCK draws it.
    let src = two_column_picture(4, &[(1, 3)]);
    let mut dest = OptimizedBuffer::new(4, 4);
    dest.draw_block_buffer(0, 0, &src, BlockGrid::Octant);
    assert_eq!(
        check_cell(&dest, 0, 0, '\u{1CEA0}', Some(DARK), LIGHT),
        Ok(())
    );
    // Top row light, the three rows below dark: octants 3 to 8 are the
    // foreground, drawn by U+2586 LOWER THREE QUARTERS BLOCK.
    let lower = two_column_picture(4, &[(0, 1), (1, 1), (0, 2), (1, 2), (0, 3), (1, 3)]);
    dest.draw_block_buffer(1, 0, &lower, BlockGrid::Octant);
    assert_eq!(
        check_cell(&dest, 1, 0, '\u{2586}', Some(DARK), LIGHT),
        Ok(())
    );
    Ok(())
}

#[test]
fn sextant_and_octant_glyphs_are_one_cell_wide() -> Result<(), String> {
    use crate::unicode::{WidthMethod, display_width_char_with_method};
    // U+1FB00 BLOCK SEXTANT-1 and U+1CD00 BLOCK OCTANT-3.
    for method in [WidthMethod::WcWidth, WidthMethod::Unicode] {
        assert_eq!(display_width_char_with_method('\u{1FB00}', method), 1);
        assert_eq!(display_width_char_with_method('\u{1CD00}', method), 1);
    }
    Ok(())
}
