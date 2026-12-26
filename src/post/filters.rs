//! The nine post-processing filters of upstream `post/filters.ts`.
//!
//! Upstream parity: `applyScanlines`, `applyInvert`, `applyNoise`,
//! `applyChromaticAberration`, `applyAsciiArt`, `applyBrightness`,
//! `applyGain`, `applySaturation`, and `BloomEffect` at
//! `post/filters.ts:23-512` (the file is the same at `da5507e1` and
//! `32d67005`). Each filter changes a whole [`OptimizedBuffer`] in place.
//!
//! Upstream filters run in two kinds of arithmetic, and the Rust filters keep
//! both. The colour-matrix filters build an `f32` matrix and call the native
//! matrix code, which these filters reach through
//! [`color_matrix`] and
//! [`color_matrix_uniform`]. The chromatic
//! aberration, ASCII art, and bloom filters do their own arithmetic in `f64`,
//! as JavaScript numbers are. Scalar parameters are `f64` for the same reason;
//! each one is converted to `f32` where upstream stores it in a
//! `Float32Array` or passes it to native code. Every filter reads a colour
//! channel as the 8-bit value the upstream buffer stores, and every changed
//! channel is stored back as an 8-bit value.
//!
//! The filters ignore the scissor and opacity stacks, as upstream does.
//!
//! Rust-form differences:
//!
//! - Rust has no default arguments. Each function documents the upstream
//!   default, [`ASCII_ART_DEFAULT_RAMP`] holds the default ramp, and
//!   [`BloomEffect::default`] uses the upstream constructor defaults.
//! - [`apply_noise`] takes its random source as a closure. Upstream calls
//!   `Math.random`.
//! - [`apply_scanlines`] takes a whole number of rows as `step`. Upstream
//!   also accepts a fractional step.
//! - [`apply_ascii_art`] indexes the ramp by `char`. Upstream indexes UTF-16
//!   code units. The two agree for every character outside the
//!   supplementary planes. An empty ramp does nothing; upstream throws.
//! - [`BloomEffect::apply`] visits only the cells inside the buffer. Upstream
//!   also visits, and skips, the cells outside the buffer, and it never
//!   returns for an infinite radius.
//! - A mask is a `&[f32]` of flat `[x, y, strength]` triples, as the upstream
//!   `Float32Array` is; `None` or an empty slice selects the uniform path.

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellColorIntent, CellContent};
use crate::color::Rgba;

use super::matrices::INVERT_MATRIX;
use super::matrix::{
    ColorMatrix, TargetChannel, apply_mask_entries, channel_to_u8, color_matrix,
    color_matrix_uniform, u8_to_channel,
};

/// The default character ramp of [`apply_ascii_art`], from dark to bright.
///
/// Upstream: the default `ramp` argument of `applyAsciiArt`
/// (`post/filters.ts:188`).
pub const ASCII_ART_DEFAULT_RAMP: &str =
    r#" .'`^"",:;Il!i><~+_-?][}{1)(|\/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$"#;

/// JavaScript `Math.round`: the nearest integer, with ties toward positive
/// infinity. NaN and the infinities are returned unchanged.
fn js_round(value: f64) -> f64 {
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

/// JavaScript `Math.max` of two values: NaN when either value is NaN.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a >= b {
        a
    } else {
        b
    }
}

/// JavaScript `Math.min` of two values: NaN when either value is NaN.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a <= b {
        a
    } else {
        b
    }
}

/// Upstream `toU8`: a non-finite value becomes 0, and a finite value is
/// clamped to `0.0..=1.0`, scaled by 255, and rounded as `Math.round` does.
fn to_u8(value: f64) -> u8 {
    let value = if value.is_finite() { value } else { 0.0 };
    js_round(value.clamp(0.0, 1.0) * 255.0) as u8
}

/// Upstream `channel`: the stored 8-bit value of one channel divided by 255.
fn channel(component: f32) -> f64 {
    f64::from(channel_to_u8(component)) / 255.0
}

/// Upstream `setRgb`: store three channels as 8-bit values and keep alpha.
fn with_rgb(color: Rgba, r: f64, g: f64, b: f64) -> Rgba {
    Rgba::new(
        u8_to_channel(to_u8(r)),
        u8_to_channel(to_u8(g)),
        u8_to_channel(to_u8(b)),
        color.a,
    )
}

/// BT.601 luminance of the stored channels, in upstream's evaluation order.
fn luminance(color: Rgba) -> f64 {
    0.299 * channel(color.r) + 0.587 * channel(color.g) + 0.114 * channel(color.b)
}

/// A matrix that scales the red, green, and blue channels by `scale`.
#[rustfmt::skip]
const fn scale_matrix(scale: f32) -> ColorMatrix {
    [
        scale, 0.0, 0.0, 0.0,
        0.0, scale, 0.0, 0.0,
        0.0, 0.0, scale, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// Apply `matrix` to both planes through `cell_mask`, or to every cell when
/// the mask is absent or empty.
fn apply_masked_or_uniform(
    buffer: &mut OptimizedBuffer,
    matrix: &ColorMatrix,
    cell_mask: Option<&[f32]>,
) {
    match cell_mask {
        Some(mask) if !mask.is_empty() => {
            color_matrix(buffer, matrix, mask, 1.0, TargetChannel::Both);
        }
        _ => color_matrix_uniform(buffer, matrix, 1.0, TargetChannel::Both),
    }
}

/// Darken the background of every `step`-th row.
///
/// Upstream parity: `applyScanlines(buffer, strength = 0.8, step = 2)`
/// (`post/filters.ts:23`). The background red, green, and blue channels of
/// rows `0`, `step`, `2 * step`, and so on are multiplied by `strength`.
/// Foreground colours stay as they are. The function does nothing when
/// `strength` is exactly 1 or `step` is 0.
#[expect(clippy::float_cmp, reason = "upstream tests `=== 1.0`")]
pub fn apply_scanlines(buffer: &mut OptimizedBuffer, strength: f64, step: u32) {
    if strength == 1.0 || step == 0 {
        return;
    }
    let matrix = scale_matrix(strength as f32);
    let (width, height) = buffer.size();
    let entries = (0..height)
        .step_by(step as usize)
        .flat_map(move |y| (0..width).map(move |x| [x as f32, y as f32, 1.0]));
    apply_mask_entries(buffer, &matrix, entries, 1.0, TargetChannel::Bg);
}

/// Invert the foreground and background colours.
///
/// Upstream parity: `applyInvert(buffer, strength = 1.0)`
/// (`post/filters.ts:72`). Each channel moves toward `alpha - channel` by
/// `strength`, through [`INVERT_MATRIX`]. The function does nothing when
/// `strength` is 0.
pub fn apply_invert(buffer: &mut OptimizedBuffer, strength: f64) {
    if strength == 0.0 {
        return;
    }
    color_matrix_uniform(buffer, &INVERT_MATRIX, strength as f32, TargetChannel::Both);
}

/// Brighten or dim each cell by a random amount.
///
/// Upstream parity: `applyNoise(buffer, strength = 0.1)`
/// (`post/filters.ts:103`). The function calls `random` once per cell, in
/// row-major order. Each call must return a value in `0.0..1.0`, as
/// `Math.random` does. A value `v` scales the cell's foreground and background
/// red, green, and blue channels by `1 + strength * (2 * v - 1)`. The function
/// does nothing, and calls `random` no times, when `strength` is 0. Upstream
/// draws from `Math.random`; the closure keeps the Rust filter deterministic
/// for a seeded source.
pub fn apply_noise<R>(buffer: &mut OptimizedBuffer, strength: f64, mut random: R)
where
    R: FnMut() -> f64,
{
    if strength == 0.0 {
        return;
    }
    let matrix = scale_matrix((1.0 + strength) as f32);
    let (width, height) = buffer.size();
    let entries = (0..height)
        .flat_map(move |y| (0..width).map(move |x| (x, y)))
        .map(move |(x, y)| [x as f32, y as f32, ((random() - 0.5) * 2.0) as f32]);
    apply_mask_entries(buffer, &matrix, entries, 1.0, TargetChannel::Both);
}

/// The stored channel that `pick` selects from the colour at `column`.
///
/// A NaN column reads as 0, as upstream's `undefined & 0xff` does.
fn sample_channel(row: &[Rgba], column: f64, pick: fn(Rgba) -> f32) -> f64 {
    if column.is_nan() {
        return 0.0;
    }
    row.get(column as usize)
        .map_or(0.0, |color| channel(pick(*color)))
}

/// Shift the foreground red and blue channels apart, more toward the edges.
///
/// Upstream parity: `applyChromaticAberration(buffer, strength = 1)`
/// (`post/filters.ts:155`). For each cell, the offset is the cell's distance
/// from the buffer centre, divided by the larger half-dimension, times
/// `strength`, rounded as `Math.round` does. The red channel is read from the
/// cell `offset` columns to the left and the blue channel from the cell
/// `offset` columns to the right, both clamped to the row. All reads use the
/// colours from before the call. Green, alpha, and background colours stay as
/// they are.
#[expect(clippy::imprecise_flops, reason = "upstream uses sqrt, not hypot")]
pub fn apply_chromatic_aberration(buffer: &mut OptimizedBuffer, strength: f64) {
    let (width, height) = buffer.size();
    if width == 0 {
        return;
    }
    let center_x = f64::from(width) / 2.0;
    let center_y = f64::from(height) / 2.0;
    let scale = js_max(center_x, center_y);
    let last_column = f64::from(width) - 1.0;
    let mut source: Vec<Rgba> = Vec::with_capacity(width as usize);
    for (y, row) in buffer
        .cells_mut()
        .chunks_exact_mut(width as usize)
        .enumerate()
    {
        source.clear();
        source.extend(row.iter().map(|cell| cell.fg));
        let dy = y as f64 - center_y;
        for (x, cell) in row.iter_mut().enumerate() {
            let column = x as f64;
            let dx = column - center_x;
            let offset = js_round((dx * dx + dy * dy).sqrt() / scale * strength);
            let red_column = js_max(0.0, js_min(last_column, column - offset));
            let blue_column = js_max(0.0, js_min(last_column, column + offset));
            let red = sample_channel(&source, red_column, |color| color.r);
            let green = sample_channel(&source, column, |color| color.g);
            let blue = sample_channel(&source, blue_column, |color| color.b);
            cell.fg = with_rgb(cell.fg, red, green, blue);
            cell.fg_intent = CellColorIntent::Rgba;
        }
    }
}

/// A matrix that sets the red, green, and blue channels to `color` times the
/// input alpha.
#[rustfmt::skip]
const fn fill_matrix(color: Rgba) -> ColorMatrix {
    [
        0.0, 0.0, 0.0, color.r,
        0.0, 0.0, 0.0, color.g,
        0.0, 0.0, 0.0, color.b,
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// Replace the content of the cell at `(x, y)` with `character`, keeping its
/// colours, attributes, and extended style.
///
/// A displaced pooled grapheme reference is queued for pool-aware cleanup,
/// as [`OptimizedBuffer::set`] queues it.
fn replace_content(buffer: &mut OptimizedBuffer, x: u32, y: u32, cell: Cell, character: char) {
    if matches!(cell.content, CellContent::Grapheme(_)) {
        buffer.clear_rect_orphaning(x, y, 1, 1, cell.bg);
    }
    if let Some(target) = buffer.get_mut(x, y) {
        *target = Cell {
            content: CellContent::Char(character),
            ..cell
        };
    }
}

/// Replace each cell with a ramp character chosen by its background
/// luminance, then paint every cell with two flat colours.
///
/// Upstream parity: `applyAsciiArt(buffer, ramp, fgColor = { r: 1, g: 1,
/// b: 1 }, bgColor = { r: 0, g: 0, b: 0 })` (`post/filters.ts:186`).
/// [`ASCII_ART_DEFAULT_RAMP`] is the upstream default ramp, and
/// [`Rgba::WHITE`] and [`Rgba::BLACK`] are the default colours. Each cell gets
/// the ramp character at `floor(luminance * ramp_length)`, limited to the last
/// character. The luminance uses the BT.601 weights on the background colour.
/// Then each foreground becomes `fg_color` times the foreground alpha, and
/// each background becomes `bg_color` times the background alpha. The alpha
/// channels of `fg_color` and `bg_color` are ignored, as upstream colours have
/// none. Attributes stay as they are.
///
/// Ramp characters are stored as single characters without a display-width
/// check, as upstream stores them. Use single-column characters. A displaced
/// pooled grapheme is queued for pool-aware cleanup, as
/// [`OptimizedBuffer::set`] queues it; call
/// [`OptimizedBuffer::drain_orphaned_graphemes`] with the owning pool to
/// release it. An empty ramp does nothing; upstream throws a `TypeError`.
pub fn apply_ascii_art(buffer: &mut OptimizedBuffer, ramp: &str, fg_color: Rgba, bg_color: Rgba) {
    let ramp: Vec<char> = ramp.chars().collect();
    let Some(&last) = ramp.last() else {
        return;
    };
    let length = ramp.len() as f64;
    let (width, height) = buffer.size();
    for y in 0..height {
        for x in 0..width {
            let Some(cell) = buffer.get(x, y).copied() else {
                continue;
            };
            let index = js_min(length - 1.0, (luminance(cell.bg) * length).floor());
            let character = ramp.get(index as usize).copied().unwrap_or(last);
            replace_content(buffer, x, y, cell, character);
        }
    }
    color_matrix_uniform(buffer, &fill_matrix(fg_color), 1.0, TargetChannel::Fg);
    color_matrix_uniform(buffer, &fill_matrix(bg_color), 1.0, TargetChannel::Bg);
}

/// Add `brightness` to the red, green, and blue channels.
///
/// Upstream parity: `applyBrightness(buffer, brightness = 0.0, cellMask?)`
/// (`post/filters.ts:263`). Each channel becomes
/// `channel + brightness * alpha` in both planes. With a non-empty
/// `cell_mask`, only the masked cells change, each by its mask strength;
/// otherwise every cell changes. The function does nothing when `brightness`
/// is 0.
pub fn apply_brightness(buffer: &mut OptimizedBuffer, brightness: f64, cell_mask: Option<&[f32]>) {
    if brightness == 0.0 {
        return;
    }
    let b = brightness as f32;
    #[rustfmt::skip]
    let matrix = [
        1.0, 0.0, 0.0, b,
        0.0, 1.0, 0.0, b,
        0.0, 0.0, 1.0, b,
        0.0, 0.0, 0.0, 1.0,
    ];
    apply_masked_or_uniform(buffer, &matrix, cell_mask);
}

/// Multiply the red, green, and blue channels by `gain`.
///
/// Upstream parity: `applyGain(buffer, gain = 1.0, cellMask?)`
/// (`post/filters.ts:300`). A negative gain counts as 0, and a NaN gain stays
/// NaN, as `Math.max(0, gain)` gives. Both planes change. With a non-empty
/// `cell_mask`, only the masked cells change, each by its mask strength;
/// otherwise every cell changes. The function does nothing when `gain` is
/// exactly 1.
#[expect(clippy::float_cmp, reason = "upstream tests `=== 1.0`")]
pub fn apply_gain(buffer: &mut OptimizedBuffer, gain: f64, cell_mask: Option<&[f32]>) {
    if gain == 1.0 {
        return;
    }
    let matrix = scale_matrix(js_max(0.0, gain) as f32);
    apply_masked_or_uniform(buffer, &matrix, cell_mask);
}

/// The saturation matrix of upstream `createSaturationMatrix`, computed in
/// `f64` and stored as `f32`.
fn saturation_matrix(saturation: f64) -> ColorMatrix {
    let s = js_max(0.0, saturation);
    let sr = 0.299 * (1.0 - s);
    let sg = 0.587 * (1.0 - s);
    let sb = 0.114 * (1.0 - s);
    #[rustfmt::skip]
    let matrix = [
        (sr + s) as f32, sg as f32, sb as f32, 0.0,
        sr as f32, (sg + s) as f32, sb as f32, 0.0,
        sr as f32, sg as f32, (sb + s) as f32, 0.0,
        0.0, 0.0, 0.0, 1.0,
    ];
    matrix
}

/// Change the colour saturation.
///
/// Upstream parity: `applySaturation(buffer, cellMask?, strength = 1.0)`
/// (`post/filters.ts:379`), with the upstream argument order. `strength` is
/// the saturation: 0 is grayscale, 1 is unchanged, and values above 1 add
/// saturation. A negative strength counts as 0. Both planes change. With a
/// non-empty `cell_mask`, only the masked cells change, each by its mask
/// strength; otherwise every cell changes. The function does nothing when
/// `strength` is exactly 1 or exactly 0, as upstream's early return does.
#[expect(clippy::float_cmp, reason = "upstream tests `=== 1.0`")]
pub fn apply_saturation(buffer: &mut OptimizedBuffer, cell_mask: Option<&[f32]>, strength: f64) {
    if strength == 1.0 || strength == 0.0 {
        return;
    }
    apply_masked_or_uniform(buffer, &saturation_matrix(strength), cell_mask);
}

/// A cell brighter than the bloom threshold.
#[derive(Clone, Copy, Debug)]
struct BrightCell {
    x: usize,
    y: usize,
    intensity: f64,
}

/// A bloom filter: bright cells brighten their neighbours.
///
/// Upstream parity: `BloomEffect` (`post/filters.ts:398`). The constructor and
/// the setters normalize their values as upstream does: the threshold is
/// clamped to `0.0..=1.0`, a negative strength counts as 0, and the radius is
/// rounded as `Math.round` does and counts as 0 when negative. NaN values stay
/// NaN, as `Math.max` and `Math.min` give.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct BloomEffect {
    threshold: f64,
    strength: f64,
    radius: f64,
}

impl Default for BloomEffect {
    /// The upstream constructor defaults: threshold 0.8, strength 0.2, and
    /// radius 2.
    fn default() -> Self {
        Self::new(0.8, 0.2, 2.0)
    }
}

impl BloomEffect {
    /// Create a bloom filter (upstream `new BloomEffect(threshold, strength,
    /// radius)`).
    #[must_use]
    pub fn new(threshold: f64, strength: f64, radius: f64) -> Self {
        Self {
            threshold: js_max(0.0, js_min(1.0, threshold)),
            strength: js_max(0.0, strength),
            radius: js_max(0.0, js_round(radius)),
        }
    }

    /// The luminance a cell must exceed to bloom.
    #[must_use]
    pub fn threshold(&self) -> f64 {
        self.threshold
    }

    /// Set the threshold, clamped to `0.0..=1.0`.
    pub fn set_threshold(&mut self, threshold: f64) {
        self.threshold = js_max(0.0, js_min(1.0, threshold));
    }

    /// The bloom strength.
    #[must_use]
    pub fn strength(&self) -> f64 {
        self.strength
    }

    /// Set the strength; a negative strength counts as 0.
    pub fn set_strength(&mut self, strength: f64) {
        self.strength = js_max(0.0, strength);
    }

    /// The bloom radius in cells. The value is always a whole number or NaN.
    #[must_use]
    pub fn radius(&self) -> f64 {
        self.radius
    }

    /// Set the radius, rounded as `Math.round` does; a negative radius counts
    /// as 0.
    pub fn set_radius(&mut self, radius: f64) {
        self.radius = js_max(0.0, js_round(radius));
    }

    /// Apply the bloom to `buffer`.
    ///
    /// Upstream parity: `BloomEffect.apply(buffer)`
    /// (`post/filters.ts:430`). A cell blooms when the larger of its foreground
    /// and background luminance exceeds the threshold. Its intensity is
    /// `(luminance - threshold) / (1 - threshold + 1e-6)`. The bright cells are
    /// found first, from the colours before the call, in row-major order. Each
    /// bright cell then adds `intensity * strength * falloff` to the red,
    /// green, and blue channels of both planes of every other cell within
    /// `radius`, limited to 1. The falloff is `1 - distance² / radius²`. Each
    /// addition is stored as 8-bit values before the next one, so overlapping
    /// blooms add up. The function does nothing when the strength or the
    /// radius is 0.
    pub fn apply(&self, buffer: &mut OptimizedBuffer) {
        let Self {
            threshold,
            strength,
            radius,
        } = *self;
        if strength <= 0.0 || radius <= 0.0 {
            return;
        }
        let width = buffer.width() as usize;
        let height = buffer.height() as usize;
        if width == 0 || radius.is_nan() {
            return;
        }
        let bright = bright_cells(buffer.cells(), width, threshold);
        let cells = buffer.cells_mut();
        for spot in &bright {
            spread_bloom(cells, width, height, *spot, strength, radius);
        }
    }
}

/// The cells whose larger plane luminance exceeds `threshold`, in row-major
/// order.
fn bright_cells(cells: &[Cell], width: usize, threshold: f64) -> Vec<BrightCell> {
    let mut bright = Vec::new();
    for (index, cell) in cells.iter().enumerate() {
        let lum = js_max(luminance(cell.fg), luminance(cell.bg));
        if lum > threshold {
            let intensity = (lum - threshold) / (1.0 - threshold + 1e-6);
            bright.push(BrightCell {
                x: index % width,
                y: index / width,
                intensity: js_max(0.0, intensity),
            });
        }
    }
    bright
}

/// Add `amount` to the red, green, and blue channels of `color`, limited to 1.
fn brighten(color: Rgba, amount: f64) -> Rgba {
    with_rgb(
        color,
        js_min(1.0, channel(color.r) + amount),
        js_min(1.0, channel(color.g) + amount),
        js_min(1.0, channel(color.b) + amount),
    )
}

/// Spread one bright cell's bloom over the cells within `radius` of it.
///
/// `radius` is a positive whole number or positive infinity. The loops visit
/// only cells inside the buffer, in upstream's order: rows top to bottom, and
/// columns left to right within a row.
fn spread_bloom(
    cells: &mut [Cell],
    width: usize,
    height: usize,
    spot: BrightCell,
    strength: f64,
    radius: f64,
) {
    let radius_sq = radius * radius;
    let reach = radius as i64;
    let (spot_x, spot_y) = (spot.x as i64, spot.y as i64);
    let first_y = spot_y.saturating_sub(reach).max(0);
    let last_y = spot_y.saturating_add(reach).min(height as i64 - 1);
    let first_x = spot_x.saturating_sub(reach).max(0);
    let last_x = spot_x.saturating_add(reach).min(width as i64 - 1);
    for sample_y in first_y..=last_y {
        let ky = (sample_y - spot_y) as f64;
        for sample_x in first_x..=last_x {
            let kx = (sample_x - spot_x) as f64;
            if sample_x == spot_x && sample_y == spot_y {
                continue;
            }
            let dist_sq = kx * kx + ky * ky;
            if dist_sq > radius_sq {
                continue;
            }
            let falloff = 1.0 - dist_sq / radius_sq;
            let amount = spot.intensity * strength * falloff;
            let index = sample_y as usize * width + sample_x as usize;
            if let Some(cell) = cells.get_mut(index) {
                cell.fg = brighten(cell.fg, amount);
                cell.fg_intent = CellColorIntent::Rgba;
                cell.bg = brighten(cell.bg, amount);
                cell.bg_intent = CellColorIntent::Rgba;
            }
        }
    }
}
