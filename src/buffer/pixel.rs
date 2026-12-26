//! Pixel-based rendering for high-resolution graphics.
//!
//! This module provides functions for rendering pixel data to the terminal
//! using Unicode block characters:
//!
//! - **Quadrant blocks**: 2x2 pixel blocks using Unicode 2580-259F characters
//! - **Grayscale**: Intensity mapping to ASCII/Unicode shade characters
//! - **Supersampling**: Averaging 2x2 pixel blocks for smoother rendering

use super::dither::DitherOptions;
use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::error::Error;
use crate::style::Style;

/// Unicode block characters for 2x2 quadrant rendering.
///
/// Quadrant blocks represent 4 pixels per terminal cell using 16 combinations:
/// - `' '` (0b0000): All empty
/// - `'▘'` (0b0001): Top-left only
/// - `'▝'` (0b0010): Top-right only
/// - `'▀'` (0b0011): Top row
/// - `'▖'` (0b0100): Bottom-left only
/// - `'▌'` (0b0101): Left column
/// - `'▞'` (0b0110): Diagonal (TL-BR)
/// - `'▛'` (0b0111): All except bottom-right
/// - `'▗'` (0b1000): Bottom-right only
/// - `'▚'` (0b1001): Anti-diagonal
/// - `'▐'` (0b1010): Right column
/// - `'▜'` (0b1011): All except bottom-left
/// - `'▄'` (0b1100): Bottom row
/// - `'▙'` (0b1101): All except top-right
/// - `'▟'` (0b1110): All except top-left
/// - `'█'` (0b1111): Full block
const QUADRANT_CHARS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

#[path = "pixel_block.rs"]
mod block;
pub use block::BlockGrid;

/// ASCII grayscale characters from darkest to lightest.
const GRAYSCALE_ASCII: &[char] = &[' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];

/// Unicode shade characters for grayscale (4 levels + space).
const GRAYSCALE_UNICODE: &[char] = &[' ', '░', '▒', '▓', '█'];

/// A 2D pixel buffer for high-resolution rendering.
///
/// Each pixel has an RGBA color. The buffer can be rendered to an
/// `OptimizedBuffer` using various methods.
#[derive(Clone, Debug)]
pub struct PixelBuffer {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Pixel data in row-major order (RGBA).
    pub pixels: Vec<Rgba>,
}

impl PixelBuffer {
    /// Create a new pixel buffer filled with transparent black.
    ///
    /// Dimensions are bounded via `bound_allocation` so pathological
    /// inputs cannot trigger a runaway allocation; `pixels.len()` always equals
    /// `width * height`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = super::bound_allocation(width, height, std::mem::size_of::<Rgba>());
        let size = (width as usize).saturating_mul(height as usize);
        Self {
            width,
            height,
            pixels: vec![Rgba::TRANSPARENT; size],
        }
    }

    /// Compute pixel index with overflow protection.
    ///
    /// Returns `None` if:
    /// - Coordinates are out of bounds
    /// - Index calculation would overflow
    #[inline]
    fn pixel_index(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.width || y >= self.height {
            return None;
        }
        // Use checked arithmetic to prevent overflow on large dimensions
        let row_offset = (y as usize).checked_mul(self.width as usize)?;
        let idx = row_offset.checked_add(x as usize)?;
        // Bounds check (should always pass given x/y bounds, but defense in depth)
        if idx < self.pixels.len() {
            Some(idx)
        } else {
            None
        }
    }

    /// Create a 16×16 pixel buffer from a 1-bit coverage bitmask, where bit 15
    /// of each `u16` row is column 0 and bit 0 is column 15 (matching
    /// 16x16 monochrome icon mask format).
    ///
    /// Set bits receive `fg`; cleared bits receive `bg`. The resulting buffer
    /// draws directly as an 8×8 quadrant-block grid via
    /// [`OptimizedBuffer::draw_supersample_buffer`].
    #[must_use]
    pub fn from_bitmask_16x16(mask: &[u16; 16], fg: Rgba, bg: Rgba) -> Self {
        let mut pixels = Vec::with_capacity(16 * 16);
        for &row_bits in mask {
            for col in 0..16u32 {
                let bit = 1u16 << (15 - col);
                pixels.push(if (row_bits & bit) != 0 { fg } else { bg });
            }
        }
        Self {
            width: 16,
            height: 16,
            pixels,
        }
    }

    /// Create from raw RGBA data.
    ///
    /// The pixel length usually comes from a decoder, so a mismatch is data
    /// rather than a typo — hence a `Result` and not a panic.
    ///
    /// # Errors
    /// - [`Error::DimensionOverflow`] if dimensions overflow
    /// - [`Error::SizeMismatch`] if pixel count doesn't match dimensions
    pub fn from_pixels(width: u32, height: u32, pixels: Vec<Rgba>) -> Result<Self, Error> {
        let expected_size = (width as usize)
            .checked_mul(height as usize)
            .ok_or(Error::DimensionOverflow { width, height })?;

        if pixels.len() != expected_size {
            return Err(Error::SizeMismatch {
                expected: expected_size,
                actual: pixels.len(),
            });
        }

        Ok(Self {
            width,
            height,
            pixels,
        })
    }

    /// Get pixel at (x, y).
    #[must_use]
    pub fn get(&self, x: u32, y: u32) -> Option<Rgba> {
        self.pixel_index(x, y).map(|idx| self.pixels[idx])
    }

    /// Set pixel at (x, y).
    pub fn set(&mut self, x: u32, y: u32, color: Rgba) {
        if let Some(idx) = self.pixel_index(x, y) {
            self.pixels[idx] = color;
        }
    }

    /// Fill entire buffer with a color.
    pub fn fill(&mut self, color: Rgba) {
        self.pixels.fill(color);
    }
}

/// A grayscale buffer for intensity-based rendering.
#[derive(Clone, Debug)]
pub struct GrayscaleBuffer {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// Intensity values (0.0 = black, 1.0 = white).
    pub values: Vec<f32>,
}

impl GrayscaleBuffer {
    /// Create a new grayscale buffer filled with black.
    ///
    /// Dimensions are bounded via `bound_allocation` so pathological
    /// inputs cannot trigger a runaway allocation; `values.len()` always equals
    /// `width * height`.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let (width, height) = super::bound_allocation(width, height, std::mem::size_of::<f32>());
        let size = (width as usize).saturating_mul(height as usize);
        Self {
            width,
            height,
            values: vec![0.0; size],
        }
    }

    /// Compute pixel index with overflow protection.
    #[inline]
    fn pixel_index(&self, x: u32, y: u32) -> Option<usize> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let row_offset = (y as usize).checked_mul(self.width as usize)?;
        let idx = row_offset.checked_add(x as usize)?;
        if idx < self.values.len() {
            Some(idx)
        } else {
            None
        }
    }

    /// Get intensity at (x, y).
    #[must_use]
    pub fn get(&self, x: u32, y: u32) -> Option<f32> {
        self.pixel_index(x, y).map(|idx| self.values[idx])
    }

    /// Set intensity at (x, y).
    pub fn set(&mut self, x: u32, y: u32, value: f32) {
        if let Some(idx) = self.pixel_index(x, y) {
            self.values[idx] = value.clamp(0.0, 1.0);
        }
    }
}

impl OptimizedBuffer {
    /// Draw a pixel buffer using 2x2 quadrant blocks.
    ///
    /// Each terminal cell represents a 2x2 pixel block. Colors are averaged
    /// to determine foreground and background, with the block character
    /// chosen to best represent which quadrants are "lit".
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position in terminal cells
    /// * `src` - Source pixel buffer
    /// * `threshold` - Brightness threshold (0.0-1.0) for considering a pixel "lit"
    #[allow(clippy::similar_names)]
    pub fn draw_supersample_buffer(&mut self, x: u32, y: u32, src: &PixelBuffer, threshold: f32) {
        // Each terminal cell = 2x2 pixels
        let cells_w = src.width / 2;
        let cells_h = src.height / 2;

        for cy in 0..cells_h {
            let Some(dest_y) = y.checked_add(cy) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for cx in 0..cells_w {
                let Some(dest_x) = x.checked_add(cx) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let px = cx * 2;
                let py = cy * 2;

                // Get 2x2 pixel block
                let tl = src.get(px, py).unwrap_or(Rgba::TRANSPARENT);
                let tr = src.get(px + 1, py).unwrap_or(Rgba::TRANSPARENT);
                let bl = src.get(px, py + 1).unwrap_or(Rgba::TRANSPARENT);
                let br = src.get(px + 1, py + 1).unwrap_or(Rgba::TRANSPARENT);

                // Calculate brightness for each pixel
                let tl_bright = tl.luminance();
                let tr_bright = tr.luminance();
                let bl_bright = bl.luminance();
                let br_bright = br.luminance();

                // Build quadrant mask
                let mut mask = 0u8;
                if tl_bright >= threshold {
                    mask |= 0b0001;
                }
                if tr_bright >= threshold {
                    mask |= 0b0010;
                }
                if bl_bright >= threshold {
                    mask |= 0b0100;
                }
                if br_bright >= threshold {
                    mask |= 0b1000;
                }

                // Average colors for foreground (lit) and background (unlit)
                let lit_mask = [
                    tl_bright >= threshold,
                    tr_bright >= threshold,
                    bl_bright >= threshold,
                    br_bright >= threshold,
                ];
                let (fg, bg) = average_colors(&[tl, tr, bl, br], &lit_mask);

                let ch = QUADRANT_CHARS[mask as usize];
                let style = Style::builder().fg(fg).bg(bg).build();
                let cell = Cell::new(ch, style);
                self.set(dest_x, dest_y, cell);
            }
        }
    }

    /// Draw a pixel buffer using 2x2 quadrant blocks with tone preparation
    /// and ordered (Bayer) dithering.
    ///
    /// Each pixel passes through `options.tone`, then its luminance is shifted
    /// by the pixel's Bayer threshold offset before comparing against the
    /// `0.5` midpoint to classify foreground vs background quadrants. With
    /// [`DitherOptions::default()`], output matches
    /// [`draw_supersample_buffer`](Self::draw_supersample_buffer) at threshold
    /// `0.5` for colors in `0.0..=1.0`.
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position in terminal cells
    /// * `pb` - Source pixel buffer
    /// * `options` - Tone preparation and ordered dithering settings
    pub fn draw_supersample_buffer_dithered(
        &mut self,
        x: u32,
        y: u32,
        pb: &PixelBuffer,
        options: DitherOptions,
    ) {
        let cells_w = pb.width / 2;
        let cells_h = pb.height / 2;

        for cy in 0..cells_h {
            let Some(dest_y) = y.checked_add(cy) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for cx in 0..cells_w {
                let Some(dest_x) = x.checked_add(cx) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let px = cx * 2;
                let py = cy * 2;

                let tl = options
                    .tone
                    .apply_rgba(pb.get(px, py).unwrap_or(Rgba::TRANSPARENT));
                let tr = options
                    .tone
                    .apply_rgba(pb.get(px + 1, py).unwrap_or(Rgba::TRANSPARENT));
                let bl = options
                    .tone
                    .apply_rgba(pb.get(px, py + 1).unwrap_or(Rgba::TRANSPARENT));
                let br = options
                    .tone
                    .apply_rgba(pb.get(px + 1, py + 1).unwrap_or(Rgba::TRANSPARENT));

                let tl_lit = tl.luminance() + options.threshold_offset(px, py) >= 0.5;
                let tr_lit = tr.luminance() + options.threshold_offset(px + 1, py) >= 0.5;
                let bl_lit = bl.luminance() + options.threshold_offset(px, py + 1) >= 0.5;
                let br_lit = br.luminance() + options.threshold_offset(px + 1, py + 1) >= 0.5;

                let mut mask = 0u8;
                if tl_lit {
                    mask |= 0b0001;
                }
                if tr_lit {
                    mask |= 0b0010;
                }
                if bl_lit {
                    mask |= 0b0100;
                }
                if br_lit {
                    mask |= 0b1000;
                }

                let lit_mask = [tl_lit, tr_lit, bl_lit, br_lit];
                let (fg, bg) = average_colors(&[tl, tr, bl, br], &lit_mask);

                let ch = QUADRANT_CHARS[mask as usize];
                let style = Style::builder().fg(fg).bg(bg).build();
                let cell = Cell::new(ch, style);
                self.set(dest_x, dest_y, cell);
            }
        }
    }

    /// Draw a grayscale buffer using ASCII shade characters.
    ///
    /// Maps intensity values to characters: ' ' `.` `:` `-` `=` `+` `*` `#` `%` `@`
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position
    /// * `src` - Source grayscale buffer
    /// * `fg` - Foreground color for shade characters
    /// * `bg` - Background color
    pub fn draw_grayscale_buffer(
        &mut self,
        x: u32,
        y: u32,
        src: &GrayscaleBuffer,
        fg: Rgba,
        bg: Rgba,
    ) {
        self.draw_grayscale_buffer_with_chars(x, y, src, fg, bg, GRAYSCALE_ASCII);
    }

    /// Draw a grayscale buffer using Unicode shade blocks.
    ///
    /// Maps intensity values to: ' ' `░` `▒` `▓` `█`
    pub fn draw_grayscale_buffer_unicode(
        &mut self,
        x: u32,
        y: u32,
        src: &GrayscaleBuffer,
        fg: Rgba,
        bg: Rgba,
    ) {
        self.draw_grayscale_buffer_with_chars(x, y, src, fg, bg, GRAYSCALE_UNICODE);
    }

    /// Draw a grayscale buffer with custom character set.
    fn draw_grayscale_buffer_with_chars(
        &mut self,
        x: u32,
        y: u32,
        src: &GrayscaleBuffer,
        fg: Rgba,
        bg: Rgba,
        chars: &[char],
    ) {
        let num_chars = chars.len();
        let style = Style::builder().fg(fg).bg(bg).build();

        for py in 0..src.height {
            let Some(dest_y) = y.checked_add(py) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for px in 0..src.width {
                let Some(dest_x) = x.checked_add(px) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let intensity = src.get(px, py).unwrap_or(0.0);
                // Map intensity to character index
                let idx =
                    ((intensity * (num_chars - 1) as f32).round() as usize).min(num_chars - 1);
                let ch = chars[idx];
                let cell = Cell::new(ch, style);
                self.set(dest_x, dest_y, cell);
            }
        }
    }

    /// Draw a grayscale buffer with a custom character ramp, tone preparation,
    /// and ordered (Bayer) dithering.
    ///
    /// Each pixel intensity passes through `options.tone`, scales across the
    /// character ramp, and adds its Bayer threshold offset before rounding to
    /// the nearest ramp index. Passing an empty `chars` ramp is a no-op. With
    /// [`DitherOptions::default()`], output matches non-dithered grayscale
    /// drawing for the same ramp.
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position in terminal cells
    /// * `gb` - Source grayscale buffer
    /// * `fg` - Foreground color for shade characters
    /// * `bg` - Background color
    /// * `chars` - Ordered ramp from darkest to lightest character
    /// * `options` - Tone preparation and ordered dithering settings
    pub fn draw_grayscale_buffer_dithered(
        &mut self,
        x: u32,
        y: u32,
        gb: &GrayscaleBuffer,
        fg: Rgba,
        bg: Rgba,
        chars: &[char],
        options: DitherOptions,
    ) {
        let Some(max_idx) = chars.len().checked_sub(1) else {
            return;
        };
        let max_idx_f = max_idx as f32;
        let style = Style::builder().fg(fg).bg(bg).build();

        for py in 0..gb.height {
            let Some(dest_y) = y.checked_add(py) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for px in 0..gb.width {
                let Some(dest_x) = x.checked_add(px) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let raw = gb.get(px, py).unwrap_or(0.0);
                let toned = options.tone.apply_channel(raw);
                let dithered = toned * max_idx_f + options.threshold_offset(px, py);
                let idx = (dithered.round().clamp(0.0, max_idx_f) as usize).min(max_idx);
                let cell = Cell::new(chars[idx], style);
                self.set(dest_x, dest_y, cell);
            }
        }
    }

    /// Draw a grayscale buffer with 2x2 supersampling.
    ///
    /// Each terminal cell represents a 2x2 pixel block, with intensities
    /// averaged for smoother rendering.
    pub fn draw_grayscale_buffer_supersampled(
        &mut self,
        x: u32,
        y: u32,
        src: &GrayscaleBuffer,
        fg: Rgba,
        bg: Rgba,
    ) {
        let cells_w = src.width / 2;
        let cells_h = src.height / 2;
        let num_chars = GRAYSCALE_ASCII.len();
        let style = Style::builder().fg(fg).bg(bg).build();

        for cy in 0..cells_h {
            let Some(dest_y) = y.checked_add(cy) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            for cx in 0..cells_w {
                let Some(dest_x) = x.checked_add(cx) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let px = cx * 2;
                let py = cy * 2;

                // Average 2x2 block
                let tl = src.get(px, py).unwrap_or(0.0);
                let tr = src.get(px + 1, py).unwrap_or(0.0);
                let bl = src.get(px, py + 1).unwrap_or(0.0);
                let br = src.get(px + 1, py + 1).unwrap_or(0.0);
                let avg = (tl + tr + bl + br) / 4.0;

                let idx = ((avg * (num_chars - 1) as f32).round() as usize).min(num_chars - 1);
                let ch = GRAYSCALE_ASCII[idx];
                let cell = Cell::new(ch, style);
                self.set(dest_x, dest_y, cell);
            }
        }
    }

    /// Draw pre-computed packed cell data.
    ///
    /// This is useful for rendering output from compute shaders or other
    /// pre-processed rendering pipelines.
    ///
    /// # Arguments
    /// * `x`, `y` - Destination position
    /// * `width`, `height` - Dimensions of packed data
    /// * `cells` - Pre-computed cells in row-major order
    pub fn draw_packed_buffer(&mut self, x: u32, y: u32, width: u32, height: u32, cells: &[Cell]) {
        let Some(required_cells) = (width as usize).checked_mul(height as usize) else {
            return;
        };
        if cells.len() < required_cells {
            return;
        }

        for py in 0..height {
            let Some(dest_y) = y.checked_add(py) else {
                break;
            };
            if dest_y >= self.height() {
                break;
            }
            let row_offset = py as usize * width as usize;
            for px in 0..width {
                let Some(dest_x) = x.checked_add(px) else {
                    break;
                };
                if dest_x >= self.width() {
                    break;
                }
                let idx = row_offset + px as usize;
                self.set(dest_x, dest_y, cells[idx]);
            }
        }
    }
}

/// Convert sRGB gamma-encoded value to linear light.
///
/// sRGB uses a piecewise transfer function: linear near zero, then gamma 2.4.
#[inline]
fn srgb_to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

/// Convert linear light value to sRGB gamma-encoded.
///
/// Inverse of `srgb_to_linear`.
#[inline]
fn linear_to_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// Helper function to average colors using gamma-correct linear blending.
///
/// Colors are converted to linear space before averaging, then converted
/// back to sRGB. This prevents the darkening bias that occurs when averaging
/// directly in sRGB space.
fn average_colors(colors: &[Rgba], mask: &[bool]) -> (Rgba, Rgba) {
    let mut fg_r = 0.0f32;
    let mut fg_g = 0.0f32;
    let mut fg_b = 0.0f32;
    let mut fg_count = 0u32;

    let mut bg_r = 0.0f32;
    let mut bg_g = 0.0f32;
    let mut bg_b = 0.0f32;
    let mut bg_count = 0u32;

    // Accumulate in linear space for correct blending
    for (i, &color) in colors.iter().enumerate() {
        let lin_r = srgb_to_linear(color.r);
        let lin_g = srgb_to_linear(color.g);
        let lin_b = srgb_to_linear(color.b);

        if mask[i] {
            fg_r += lin_r;
            fg_g += lin_g;
            fg_b += lin_b;
            fg_count += 1;
        } else {
            bg_r += lin_r;
            bg_g += lin_g;
            bg_b += lin_b;
            bg_count += 1;
        }
    }

    // Average in linear space, then convert back to sRGB
    let fg = if fg_count > 0 {
        Rgba::rgb(
            linear_to_srgb(fg_r / fg_count as f32),
            linear_to_srgb(fg_g / fg_count as f32),
            linear_to_srgb(fg_b / fg_count as f32),
        )
    } else {
        Rgba::WHITE
    };

    let bg = if bg_count > 0 {
        Rgba::rgb(
            linear_to_srgb(bg_r / bg_count as f32),
            linear_to_srgb(bg_g / bg_count as f32),
            linear_to_srgb(bg_b / bg_count as f32),
        )
    } else {
        Rgba::BLACK
    };

    (fg, bg)
}

#[cfg(test)]
#[path = "pixel_block_tests.rs"]
mod block_tests;

#[cfg(test)]
mod tests;
