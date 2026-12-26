//! Least-error block drawing for pixel buffers: [`BlockGrid`] and
//! [`OptimizedBuffer::draw_block_buffer`].

use super::{PixelBuffer, QUADRANT_CHARS, average_colors};
use crate::buffer::OptimizedBuffer;
use crate::buffer::dither::{DitherOptions, dither_rgba_levels};
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::Style;

/// Unicode half blocks for 1x2 rendering: bit 0 is the top pixel, bit 1 the
/// bottom pixel.
const HALF_CHARS: [char; 4] = [' ', '▀', '▄', '█'];

/// Most sub-pixels any [`BlockGrid`] packs into one cell.
const MAX_BLOCK_SUBPIXELS: usize = 8;

/// Number of quantization intervals per RGB channel (6 levels, matching the
/// 6x6x6 terminal color cube) used when ordered dithering is active in
/// [`OptimizedBuffer::draw_block_buffer_dithered`].
const BLOCK_DITHER_STEPS: f32 = 5.0;

/// First sextant, U+1FB00 BLOCK SEXTANT-1.
const SEXTANT_BASE: u32 = 0x1FB00;

/// First octant, U+1CD00 BLOCK OCTANT-3.
const OCTANT_BASE: u32 = 0x1CD00;

/// Octant masks with no octant code point, in ascending order, and the
/// existing character that draws each. Unicode 16 encodes the other 230
/// masks in mask order from [`OCTANT_BASE`].
const OCTANT_OMITTED: [(usize, char); 26] = [
    (0x00, ' '),
    (0x01, '\u{1CEA8}'), // LEFT HALF UPPER ONE QUARTER BLOCK
    (0x02, '\u{1CEAB}'), // RIGHT HALF UPPER ONE QUARTER BLOCK
    (0x03, '\u{1FB82}'), // UPPER ONE QUARTER BLOCK
    (0x05, '\u{2598}'),  // QUADRANT UPPER LEFT
    (0x0A, '\u{259D}'),  // QUADRANT UPPER RIGHT
    (0x0F, '\u{2580}'),  // UPPER HALF BLOCK
    (0x14, '\u{1FBE6}'), // MIDDLE LEFT ONE QUARTER BLOCK
    (0x28, '\u{1FBE7}'), // MIDDLE RIGHT ONE QUARTER BLOCK
    (0x3F, '\u{1FB85}'), // UPPER THREE QUARTERS BLOCK
    (0x40, '\u{1CEA3}'), // LEFT HALF LOWER ONE QUARTER BLOCK
    (0x50, '\u{2596}'),  // QUADRANT LOWER LEFT
    (0x55, '\u{258C}'),  // LEFT HALF BLOCK
    (0x5A, '\u{259E}'),  // QUADRANT UPPER RIGHT AND LOWER LEFT
    (0x5F, '\u{259B}'),  // QUADRANT UPPER LEFT AND UPPER RIGHT AND LOWER LEFT
    (0x80, '\u{1CEA0}'), // RIGHT HALF LOWER ONE QUARTER BLOCK
    (0xA0, '\u{2597}'),  // QUADRANT LOWER RIGHT
    (0xA5, '\u{259A}'),  // QUADRANT UPPER LEFT AND LOWER RIGHT
    (0xAA, '\u{2590}'),  // RIGHT HALF BLOCK
    (0xAF, '\u{259C}'),  // QUADRANT UPPER LEFT AND UPPER RIGHT AND LOWER RIGHT
    (0xC0, '\u{2582}'),  // LOWER ONE QUARTER BLOCK
    (0xF0, '\u{2584}'),  // LOWER HALF BLOCK
    (0xF5, '\u{2599}'),  // QUADRANT UPPER LEFT AND LOWER LEFT AND LOWER RIGHT
    (0xFA, '\u{259F}'),  // QUADRANT UPPER RIGHT AND LOWER LEFT AND LOWER RIGHT
    (0xFC, '\u{2586}'),  // LOWER THREE QUARTERS BLOCK
    (0xFF, '\u{2588}'),  // FULL BLOCK
];

/// Sub-pixel grid used by [`OptimizedBuffer::draw_block_buffer`].
///
/// Each variant maps a block of pixels onto one terminal cell. More grids
/// may be added, so matches outside this crate need a wildcard arm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum BlockGrid {
    /// 1x2 pixels per cell, drawn with upper and lower half blocks.
    Half,
    /// 2x2 pixels per cell, drawn with quadrant blocks (U+2580-259F).
    #[default]
    Quadrant,
    /// 2x3 pixels per cell, drawn with sextants (U+1FB00-1FB3B).
    Sextant,
    /// 2x4 pixels per cell, drawn with octants (U+1CD00-1CDE5, Unicode 16).
    Octant,
}

impl BlockGrid {
    /// Pixels per cell as `(columns, rows)`.
    const fn dims(self) -> (u32, u32) {
        match self {
            Self::Half => (1, 2),
            Self::Quadrant => (2, 2),
            Self::Sextant => (2, 3),
            Self::Octant => (2, 4),
        }
    }

    /// Glyph for a foreground mask; bit `i` is sub-pixel `i` in row order.
    fn glyph(self, mask: usize) -> char {
        match self {
            Self::Half => HALF_CHARS[mask],
            Self::Quadrant => QUADRANT_CHARS[mask],
            Self::Sextant => sextant_glyph(mask),
            Self::Octant => octant_glyph(mask),
        }
    }
}

/// Sextant glyph for a 6-bit mask. Sextant `n` of the chart is bit `n - 1`.
///
/// The chart encodes masks 1 to 62 in order, leaving out the left column
/// (21) and right column (42), which the half blocks draw.
fn sextant_glyph(mask: usize) -> char {
    debug_assert!(mask < 64);
    match mask {
        0 => ' ',
        21 => '\u{258C}', // LEFT HALF BLOCK
        42 => '\u{2590}', // RIGHT HALF BLOCK
        63 => '\u{2588}', // FULL BLOCK
        _ => {
            let offset = mask - 1 - usize::from(mask > 21) - usize::from(mask > 42);
            char::from_u32(SEXTANT_BASE + offset as u32).unwrap_or(' ')
        }
    }
}

/// Octant glyph for an 8-bit mask. Octant `n` of the chart is bit `n - 1`.
fn octant_glyph(mask: usize) -> char {
    debug_assert!(mask < 256);
    let mut skipped = 0;
    for &(omitted, ch) in &OCTANT_OMITTED {
        if omitted == mask {
            return ch;
        }
        if omitted < mask {
            skipped += 1;
        }
    }
    char::from_u32(OCTANT_BASE + (mask - skipped) as u32).unwrap_or(' ')
}

impl OptimizedBuffer {
    /// Draw a pixel buffer using block glyphs chosen by least colour error.
    ///
    /// Each terminal cell covers one `grid` block of pixels. Every split of
    /// those pixels into a foreground and a background group is tried; the
    /// split with the least total squared OKLab distance from each pixel to
    /// its group mean wins, and its glyph is drawn with the two groups'
    /// linear-light mean colours. The top-left pixel is always background,
    /// and the first split found wins a tie, so the choice is deterministic.
    /// Unlike [`draw_supersample_buffer`](Self::draw_supersample_buffer)
    /// there is no brightness threshold, so low-contrast shapes survive.
    /// Alpha is ignored, as in that method; partial cells are not drawn.
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position in terminal cells
    /// * `src` - Source pixel buffer
    /// * `grid` - Pixels per cell and the glyph set to draw with
    pub fn draw_block_buffer(&mut self, x: u32, y: u32, src: &PixelBuffer, grid: BlockGrid) {
        let (cols, rows) = grid.dims();
        let Some(count) = usize::try_from(cols)
            .ok()
            .and_then(|c| usize::try_from(rows).ok().and_then(|r| c.checked_mul(r)))
        else {
            return;
        };
        debug_assert!(count <= MAX_BLOCK_SUBPIXELS);

        for cy in 0..src.height / rows {
            let Some(dest_y) = y.checked_add(cy) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for cx in 0..src.width / cols {
                let Some(dest_x) = x.checked_add(cx) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                // Gather the cell's sub-pixels in row order.
                let mut colors = [Rgba::TRANSPARENT; MAX_BLOCK_SUBPIXELS];
                let mut labs = [[0.0f32; 3]; MAX_BLOCK_SUBPIXELS];
                for i in 0..count {
                    let px = cx * cols + i as u32 % cols;
                    let py = cy * rows + i as u32 / cols;
                    colors[i] = src.get(px, py).unwrap_or(Rgba::TRANSPARENT);
                    labs[i] = colors[i].to_oklab();
                }

                let mask = least_error_mask(&labs[..count]);
                let lit: [bool; MAX_BLOCK_SUBPIXELS] =
                    std::array::from_fn(|i| mask & (1 << i) != 0);
                let (fg, bg) = average_colors(&colors[..count], &lit[..count]);

                let style = Style::builder().fg(fg).bg(bg).build();
                self.set(dest_x, dest_y, Cell::new(grid.glyph(mask), style));
            }
        }
    }

    /// Draw a pixel buffer using quadrant block glyphs chosen by least color
    /// error, with tone preparation and ordered (Bayer) dithering.
    ///
    /// Uses [`BlockGrid::Quadrant`] (2x2 pixels per cell). Each sub-pixel
    /// passes through `options.tone`; when `options.mode` is not
    /// [`DitherMode::None`](crate::buffer::dither::DitherMode::None), each
    /// channel is ordered-dithered across six intensity steps before OKLab
    /// split fitting and linear-light color averaging. With
    /// [`DitherOptions::default()`], output matches
    /// [`draw_block_buffer`](Self::draw_block_buffer) with
    /// [`BlockGrid::Quadrant`] for colors in `0.0..=1.0`.
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position in terminal cells
    /// * `pb` - Source pixel buffer
    /// * `options` - Tone preparation and ordered dithering settings
    pub fn draw_block_buffer_dithered(
        &mut self,
        x: u32,
        y: u32,
        pb: &PixelBuffer,
        options: DitherOptions,
    ) {
        self.draw_block_buffer_grid_dithered(x, y, pb, BlockGrid::Quadrant, options);
    }

    /// Draw a pixel buffer using the given [`BlockGrid`] with tone preparation
    /// and ordered (Bayer) dithering.
    ///
    /// Behaves like [`draw_block_buffer_dithered`](Self::draw_block_buffer_dithered)
    /// for any [`BlockGrid`] variant (half, quadrant, sextant, or octant). With
    /// [`DitherOptions::default()`], output matches
    /// [`draw_block_buffer`](Self::draw_block_buffer) for the same grid.
    pub fn draw_block_buffer_grid_dithered(
        &mut self,
        x: u32,
        y: u32,
        pb: &PixelBuffer,
        grid: BlockGrid,
        options: DitherOptions,
    ) {
        let (cols, rows) = grid.dims();
        let Some(count) = usize::try_from(cols)
            .ok()
            .and_then(|c| usize::try_from(rows).ok().and_then(|r| c.checked_mul(r)))
        else {
            return;
        };
        debug_assert!(count <= MAX_BLOCK_SUBPIXELS);

        for cy in 0..pb.height / rows {
            let Some(dest_y) = y.checked_add(cy) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for cx in 0..pb.width / cols {
                let Some(dest_x) = x.checked_add(cx) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let mut colors = [Rgba::TRANSPARENT; MAX_BLOCK_SUBPIXELS];
                let mut labs = [[0.0f32; 3]; MAX_BLOCK_SUBPIXELS];
                for i in 0..count {
                    let px = cx * cols + i as u32 % cols;
                    let py = cy * rows + i as u32 / cols;
                    let raw = pb.get(px, py).unwrap_or(Rgba::TRANSPARENT);
                    colors[i] = dither_rgba_levels(raw, px, py, &options, BLOCK_DITHER_STEPS);
                    labs[i] = colors[i].to_oklab();
                }

                let mask = least_error_mask(&labs[..count]);
                let lit: [bool; MAX_BLOCK_SUBPIXELS] =
                    std::array::from_fn(|i| mask & (1 << i) != 0);
                let (fg, bg) = average_colors(&colors[..count], &lit[..count]);

                let style = Style::builder().fg(fg).bg(bg).build();
                self.set(dest_x, dest_y, Cell::new(grid.glyph(mask), style));
            }
        }
    }
}

/// Pick the foreground mask whose two-group split has the least OKLab error.
///
/// Bit `i` set puts sub-pixel `i` in the foreground. Bit 0 stays clear: a
/// mask and its complement are the same split with the colours swapped.
/// Error is the sum of squared distances from each pixel to its group mean.
fn least_error_mask(labs: &[[f32; 3]]) -> usize {
    let splits = 1usize << labs.len().saturating_sub(1);
    let mut best_mask = 0;
    let mut best_error = f32::INFINITY;
    for split in 0..splits {
        let mask = split << 1;
        let mut sums = [[0.0f32; 3]; 2];
        let mut counts = [0u32; 2];
        for (i, lab) in labs.iter().enumerate() {
            let group = usize::from(mask & (1 << i) != 0);
            counts[group] += 1;
            for k in 0..3 {
                sums[group][k] += lab[k];
            }
        }
        let mut error = 0.0f32;
        for (i, lab) in labs.iter().enumerate() {
            let group = usize::from(mask & (1 << i) != 0);
            let n = counts[group] as f32;
            for k in 0..3 {
                let d = lab[k] - sums[group][k] / n;
                error += d * d;
            }
        }
        if error < best_error {
            best_error = error;
            best_mask = mask;
        }
    }
    best_mask
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::dither::{DitherMode, DitherOptions, TonePrep};
    use crate::cell::CellContent;
    use std::collections::HashSet;

    fn assert_blank(buffer: &OptimizedBuffer) -> Result<(), &'static str> {
        let blank = Cell::clear(Rgba::TRANSPARENT);
        for row in 0..buffer.height() {
            for col in 0..buffer.width() {
                let cell = buffer.get(col, row).ok_or("missing cell in buffer")?;
                assert_eq!(
                    cell, &blank,
                    "clipped cell ({col}, {row}) must remain blank"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn block_dither_mode_none_matches_draw_block_buffer() -> Result<(), &'static str> {
        let mut pb = PixelBuffer::new(16, 16);
        for py in 0..16 {
            for px in 0..16 {
                let r = px as f32 / 15.0;
                let g = py as f32 / 15.0;
                let b = (1.0 - r * 0.5).clamp(0.0, 1.0);
                pb.set(px, py, Rgba::rgb(r, g, b));
            }
        }

        let mut plain = OptimizedBuffer::new(8, 8);
        plain.draw_block_buffer(0, 0, &pb, BlockGrid::Quadrant);
        let mut none_dithered = OptimizedBuffer::new(8, 8);
        none_dithered.draw_block_buffer_dithered(0, 0, &pb, DitherOptions::default());

        for row in 0..8 {
            for col in 0..8 {
                assert_eq!(
                    none_dithered.get(col, row),
                    plain.get(col, row),
                    "DitherMode::None block cell ({col}, {row}) must match draw_block_buffer"
                );
            }
        }

        // Negative control: Bayer4x4 changes cells on a mid-gray input.
        let mut mid = PixelBuffer::new(16, 16);
        mid.fill(Rgba::rgb(0.44, 0.44, 0.44));
        let mut mid_plain = OptimizedBuffer::new(8, 8);
        mid_plain.draw_block_buffer(0, 0, &mid, BlockGrid::Quadrant);
        let mut mid_bayer = OptimizedBuffer::new(8, 8);
        mid_bayer.draw_block_buffer_dithered(0, 0, &mid, DitherOptions::new(DitherMode::Bayer4x4));

        let mut diffs = 0usize;
        for row in 0..8 {
            for col in 0..8 {
                if mid_bayer.get(col, row) != mid_plain.get(col, row) {
                    diffs += 1;
                }
            }
        }
        assert!(
            diffs > 0,
            "negative control: Bayer4x4 block draw must diverge from DitherMode::None on mid-gray"
        );
        Ok(())
    }

    #[test]
    fn block_dither_distributes_mid_gray_gradient_vs_flat_none() -> Result<(), &'static str> {
        // Uniform mid-gray at 0.44 (2.20 in 5-step space): sits off-grid so Bayer distributes glyphs.
        let mut flat = PixelBuffer::new(16, 16);
        flat.fill(Rgba::rgb(0.44, 0.44, 0.44));

        // Negative control: DitherMode::None emits flat blank cells everywhere.
        let mut flat_none = OptimizedBuffer::new(8, 8);
        flat_none.draw_block_buffer_dithered(0, 0, &flat, DitherOptions::default());
        for row in 0..8 {
            for col in 0..8 {
                let cell = flat_none.get(col, row).ok_or("missing flat none cell")?;
                assert_eq!(
                    cell.content,
                    CellContent::Char(' '),
                    "negative control: DitherMode::None on uniform 0.44 must draw only ' '"
                );
            }
        }

        // Horizontal mid-gray gradient across columns (0.21..=0.79).
        let mut grad = PixelBuffer::new(16, 16);
        for py in 0..16 {
            for px in 0..16 {
                let v = 0.21 + 0.58 * (px as f32 / 15.0);
                grad.set(px, py, Rgba::rgb(v, v, v));
            }
        }
        let mut grad_none = OptimizedBuffer::new(8, 8);
        grad_none.draw_block_buffer_dithered(0, 0, &grad, DitherOptions::default());
        for col in 0..8 {
            assert_eq!(
                grad_none.get(col, 0),
                grad_none.get(col, 1),
                "negative control: DitherMode::None horizontal gradient repeats rows identically"
            );
        }

        for mode in [DitherMode::Bayer4x4, DitherMode::Bayer8x8] {
            let mut flat_dithered = OptimizedBuffer::new(8, 8);
            flat_dithered.draw_block_buffer_dithered(0, 0, &flat, DitherOptions::new(mode));
            let mut flat_glyphs = HashSet::new();
            for row in 0..8 {
                for col in 0..8 {
                    let cell = flat_dithered
                        .get(col, row)
                        .ok_or("missing flat dithered cell")?;
                    if let CellContent::Char(ch) = cell.content {
                        flat_glyphs.insert(ch);
                    }
                }
            }
            assert!(
                flat_glyphs.len() >= 2,
                "{mode:?} block draw on 0.44 gray must distribute multiple glyphs, got {flat_glyphs:?}"
            );

            let mut grad_dithered = OptimizedBuffer::new(8, 8);
            grad_dithered.draw_block_buffer_dithered(0, 0, &grad, DitherOptions::new(mode));
            let mut grad_glyphs = HashSet::new();
            let mut row_diffs = 0usize;
            for row in 0..8 {
                for col in 0..8 {
                    let cell = grad_dithered.get(col, row).ok_or("missing gradient cell")?;
                    if let CellContent::Char(ch) = cell.content {
                        grad_glyphs.insert(ch);
                    }
                }
            }
            for col in 0..8 {
                if grad_dithered.get(col, 0) != grad_dithered.get(col, 1) {
                    row_diffs += 1;
                }
            }
            assert!(
                grad_glyphs.len() >= 3 && row_diffs > 0,
                "{mode:?} block draw on mid-gray gradient must produce multi-level spatial variation (glyphs={grad_glyphs:?}, row_diffs={row_diffs})"
            );
        }
        Ok(())
    }

    #[test]
    fn block_dither_preserves_pure_black_and_white_and_applies_tone_prep()
    -> Result<(), &'static str> {
        let mut black = PixelBuffer::new(8, 8);
        black.fill(Rgba::BLACK);
        let mut white = PixelBuffer::new(8, 8);
        white.fill(Rgba::WHITE);

        for mode in [DitherMode::Bayer4x4, DitherMode::Bayer8x8] {
            let opts = DitherOptions::new(mode);

            let mut black_dest = OptimizedBuffer::new(4, 4);
            black_dest.draw_block_buffer_dithered(0, 0, &black, opts);
            let mut white_dest = OptimizedBuffer::new(4, 4);
            white_dest.draw_block_buffer_dithered(0, 0, &white, opts);

            for row in 0..4 {
                for col in 0..4 {
                    let bcell = black_dest.get(col, row).ok_or("missing black cell")?;
                    assert_eq!(
                        bcell.content,
                        CellContent::Char(' '),
                        "{mode:?} must keep pure black speckle-free"
                    );
                    assert!(
                        bcell.bg.r < 1e-3 && bcell.bg.g < 1e-3 && bcell.bg.b < 1e-3,
                        "{mode:?} pure black bg must stay black, got {:?}",
                        bcell.bg
                    );

                    let wcell = white_dest.get(col, row).ok_or("missing white cell")?;
                    assert_eq!(
                        wcell.content,
                        CellContent::Char(' '),
                        "{mode:?} must keep pure white speckle-free"
                    );
                    assert!(
                        (wcell.bg.r - 1.0).abs() < 1e-3
                            && (wcell.bg.g - 1.0).abs() < 1e-3
                            && (wcell.bg.b - 1.0).abs() < 1e-3,
                        "{mode:?} pure white bg must stay white, got {:?}",
                        wcell.bg
                    );
                }
            }
        }

        // Tone prep (+1 EV) lifts 0.25 gray to 0.5 before dithering, creating non-blank cells.
        let mut dark = PixelBuffer::new(8, 8);
        dark.fill(Rgba::rgb(0.25, 0.25, 0.25));
        let lifted_opts = DitherOptions::new(DitherMode::Bayer4x4)
            .with_tone(TonePrep::identity().with_exposure(1.0));
        let mut lifted = OptimizedBuffer::new(4, 4);
        lifted.draw_block_buffer_dithered(0, 0, &dark, lifted_opts);
        let cell = lifted.get(0, 0).ok_or("missing lifted cell")?;
        assert_ne!(
            cell.content,
            CellContent::Char(' '),
            "lifted 0.25 -> 0.5 gray under Bayer4x4 must dither into a non-blank quadrant glyph"
        );
        Ok(())
    }

    #[test]
    fn block_dither_clips_near_u32_max_without_wrapping() -> Result<(), &'static str> {
        let mut pb = PixelBuffer::new(4, 8);
        pb.fill(Rgba::GREEN);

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
                clipped.draw_block_buffer_dithered(x, y, &pb, opts);
                for grid in [
                    BlockGrid::Half,
                    BlockGrid::Quadrant,
                    BlockGrid::Sextant,
                    BlockGrid::Octant,
                ] {
                    clipped.draw_block_buffer_grid_dithered(x, y, &pb, grid, opts);
                }
            }
        }
        assert_blank(&clipped)?;

        // Negative control: in-bounds draw writes visible cells while origin stays empty.
        let mut visible = OptimizedBuffer::new(4, 4);
        visible.draw_block_buffer_dithered(1, 1, &pb, DitherOptions::new(DitherMode::Bayer4x4));
        let cell = visible.get(1, 1).ok_or("missing visible block cell")?;
        assert_eq!(cell.content, CellContent::Char(' '));
        assert!(
            cell.bg.g > 0.99 && cell.bg.r < 0.01 && cell.bg.b < 0.01,
            "in-bounds green block cell must be green, got {:?}",
            cell.bg
        );
        assert_eq!(
            visible.get(0, 0).ok_or("missing origin cell")?.content,
            CellContent::Empty
        );
        Ok(())
    }
}
