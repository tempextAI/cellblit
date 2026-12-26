//! The vignette, CRT rolling bar, and rainbow text effects of upstream
//! `post/effects.ts`.
//!
//! Upstream parity: `VignetteEffect`, `CRTRollingBarEffect`, and
//! `RainbowTextEffect` at `post/effects.ts:264-984`, and the helpers `toU8`,
//! `channel`, `setRgb`, and `isGraphemeCell` at `post/effects.ts:1-21` (head
//! `32d67005`, equal to the `@opentui/core` 0.5.14 package). The six effects
//! of upstream `post/effects.ts` live in three files. This file holds
//! [`VignetteEffect`], [`CrtRollingBarEffect`], and [`RainbowTextEffect`].
//! `noise_effects.rs` holds the clouds and flames effects, and
//! `distortion.rs` holds the distortion effect. This file also holds the two
//! crate-private helpers `read_channel` and `store_channel`, which the other
//! two files use.
//!
//! Each effect keeps state between frames and changes a whole
//! [`OptimizedBuffer`] in place. Scalar parameters and frame times are `f64`,
//! as JavaScript numbers are. Every effect reads a colour channel as the 8-bit
//! value the upstream buffer stores, and stores every changed channel as an
//! 8-bit value, as upstream `toU8` does. Alpha is not changed. The vignette
//! darkens through the `f32` colour-matrix code, as upstream does through its
//! native `colorMatrix`. The rolling bar and the rainbow do their own
//! arithmetic in `f64`, in upstream's evaluation order.
//!
//! The effects ignore the scissor and opacity stacks, as the filters and
//! upstream do.
//!
//! Rust-form differences:
//!
//! - Rust has no default arguments. Each constructor documents the upstream
//!   defaults, and each `Default` implementation uses them.
//! - An upstream getter `x` and setter `x = v` are the methods `x()` and
//!   `set_x(v)`, with the upstream clamps.
//! - [`CrtRollingBarEffect`] is the Rust name of upstream
//!   `CRTRollingBarEffect`, as [`Rgba`] is the Rust name of `RGBA`.
//! - A grapheme cell, for the vignette, is a [`CellContent::Grapheme`], a
//!   [`CellContent::Continuation`], or a [`CellContent::Char`] that is two or
//!   more columns wide. Upstream stores each of these in its grapheme pool.
//! - Written difference: on a buffer with no rows, the rolling bar keeps its
//!   position. Upstream sets the position to `NaN`, and the bar never shows
//!   again.

use std::f64::consts::PI;

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellColorIntent, CellContent};
use crate::color::Rgba;
use crate::unicode::display_width_char;

use super::matrix::{ColorMatrix, TargetChannel, apply_mask_entries, channel_to_u8, u8_to_channel};

/// The matrix that maps every colour to black. The vignette blends toward it
/// by each cell's attenuation (upstream `VignetteEffect.zeroMatrix`).
const ZERO_MATRIX: ColorMatrix = [0.0; 16];

/// The lowest stored foreground channel that counts as white for
/// [`RainbowTextEffect`] (upstream `whiteThreshold`).
const WHITE_THRESHOLD: f64 = 0.9;

/// The smallest bar factor at which [`CrtRollingBarEffect`] changes a row.
const MIN_BAR_FACTOR: f64 = 0.001;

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

/// Read one colour channel as upstream reads its stored 8-bit value.
///
/// Upstream parity: `channel` (`post/effects.ts:7`). The result is the stored
/// 8-bit value divided by 255.
pub(super) fn read_channel(component: f32) -> f64 {
    f64::from(channel_to_u8(component)) / 255.0
}

/// Store one colour channel as upstream stores it.
///
/// Upstream parity: `toU8` (`post/effects.ts:3`) and the store in `setRgb`.
/// The value becomes an 8-bit value as `toU8` makes it, and the result is
/// that value divided by 255.
pub(super) fn store_channel(value: f64) -> f32 {
    u8_to_channel(to_u8(value))
}

/// Upstream `setRgb`: store three channels as 8-bit values and keep alpha.
fn with_rgb(color: Rgba, r: f64, g: f64, b: f64) -> Rgba {
    Rgba::new(
        store_channel(r),
        store_channel(g),
        store_channel(b),
        color.a,
    )
}

/// Whether the vignette treats `content` as part of a grapheme run.
///
/// Upstream parity: `isGraphemeCell` (`post/effects.ts:19`), which tests for
/// a pooled grapheme or its continuation. Upstream pools every character two
/// or more columns wide, so a wide [`CellContent::Char`] counts as well.
fn is_grapheme_cell(content: CellContent) -> bool {
    match content {
        CellContent::Grapheme(_) | CellContent::Continuation => true,
        CellContent::Char(character) => display_width_char(character) >= 2,
        CellContent::Empty => false,
    }
}

/// The end of the run that starts at column `start` of `row`.
///
/// For a grapheme cell, the run holds it and every grapheme cell that follows
/// it in the row. For any other cell, the run holds that cell only.
fn run_end(row: &[Cell], start: usize) -> usize {
    let in_run = row
        .get(start)
        .is_some_and(|cell| is_grapheme_cell(cell.content));
    if !in_run {
        return start + 1;
    }
    row.iter()
        .skip(start)
        .position(|cell| !is_grapheme_cell(cell.content))
        .map_or(row.len(), |offset| start + offset)
}

/// A vignette: the cells darken with their distance from the buffer centre.
///
/// Upstream parity: `VignetteEffect` (`post/effects.ts:268`). The effect keeps
/// the attenuation of each cell for the last buffer size. It computes the
/// attenuations again when the size changes, and on the next
/// [`apply`](Self::apply) after [`set_strength`](Self::set_strength).
#[derive(Clone, Debug)]
pub struct VignetteEffect {
    /// The darkening at the farthest distance.
    strength: f64,
    /// The buffer size of `attenuation`, or `None` when it must be computed.
    cached_size: Option<(u32, u32)>,
    /// The attenuation of each cell in row-major order, as upstream
    /// `precomputedAttenuation`.
    attenuation: Vec<f32>,
    /// The attenuation each cell gets this frame, after the grapheme-run step;
    /// the strength column of upstream `precomputedAttenuationCellMask`.
    mask: Vec<f32>,
}

impl Default for VignetteEffect {
    /// The upstream constructor default: strength 0.5.
    fn default() -> Self {
        Self::new(0.5)
    }
}

impl VignetteEffect {
    /// Create a vignette (upstream `new VignetteEffect(strength = 0.5)`,
    /// `post/effects.ts:278`).
    ///
    /// The constructor does not clamp `strength`, as upstream does not. A
    /// strength above 1 turns the far cells black.
    #[must_use]
    pub fn new(strength: f64) -> Self {
        Self {
            strength,
            cached_size: None,
            attenuation: Vec::new(),
            mask: Vec::new(),
        }
    }

    /// The darkening at the farthest distance from the centre.
    ///
    /// Upstream parity: the `strength` getter (`post/effects.ts:291`).
    #[must_use]
    pub fn strength(&self) -> f64 {
        self.strength
    }

    /// Set the strength; a negative strength counts as 0, and NaN stays NaN,
    /// as `Math.max(0, strength)` gives. The next [`apply`](Self::apply)
    /// computes the attenuations again.
    ///
    /// Upstream parity: the `strength` setter (`post/effects.ts:282`).
    pub fn set_strength(&mut self, strength: f64) {
        self.strength = js_max(0.0, strength);
        self.cached_size = None;
        self.attenuation.clear();
        self.mask.clear();
    }

    /// Darken the foreground and background colours of `buffer`.
    ///
    /// Upstream parity: `VignetteEffect.apply(buffer)`
    /// (`post/effects.ts:354`). The centre is `(width / 2, height / 2)`. A
    /// cell at squared distance `d²` from the centre gets the attenuation
    /// `min(1, d² / max_d²) * strength`, where `max_d²` is the squared
    /// distance from the centre to the corner `(0, 0)`, or 1 when that is 0.
    /// The attenuation is computed in `f64` and kept as `f32`, as upstream
    /// keeps it in a `Float32Array`.
    ///
    /// Before the colours change, each run of grapheme cells in a row takes
    /// one attenuation: that of the cell at `start + floor(length / 2)` of the
    /// run (upstream `_preserveGraphemeRuns`, `post/effects.ts:325`). Every
    /// other cell takes its own. Each colour then moves toward black by its
    /// cell's attenuation, through the colour-matrix code with the zero
    /// matrix, strength 1, and [`TargetChannel::Both`]. A cell whose
    /// attenuation is 0 or not finite does not change.
    pub fn apply(&mut self, buffer: &mut OptimizedBuffer) {
        let (width, height) = buffer.size();
        if self.cached_size != Some((width, height)) {
            self.compute_factors(width, height);
        }
        let columns = width as usize;
        if columns == 0 {
            return;
        }
        self.preserve_grapheme_runs(buffer.cells(), columns);
        let entries = self
            .mask
            .iter()
            .enumerate()
            .map(move |(index, &attenuation)| {
                [
                    (index % columns) as f32,
                    (index / columns) as f32,
                    attenuation,
                ]
            });
        apply_mask_entries(buffer, &ZERO_MATRIX, entries, 1.0, TargetChannel::Both);
    }

    /// Compute the attenuation of every cell for a `width` by `height`
    /// buffer (upstream `_computeFactors`, `post/effects.ts:295`).
    fn compute_factors(&mut self, width: u32, height: u32) {
        let cells = width as usize * height as usize;
        self.attenuation.clear();
        self.attenuation.reserve(cells);
        let center_x = f64::from(width) / 2.0;
        let center_y = f64::from(height) / 2.0;
        let max_dist_sq = center_x * center_x + center_y * center_y;
        // `max_dist_sq` is 0 exactly when the buffer has no columns and no
        // rows; upstream then divides by 1.
        let safe_max_dist_sq = if width == 0 && height == 0 {
            1.0
        } else {
            max_dist_sq
        };
        let strength = self.strength;
        for y in 0..height {
            let dy = f64::from(y) - center_y;
            let dy_sq = dy * dy;
            for x in 0..width {
                let dx = f64::from(x) - center_x;
                let dist_sq = dx * dx + dy_sq;
                let base_attenuation = js_min(1.0, dist_sq / safe_max_dist_sq);
                self.attenuation.push((base_attenuation * strength) as f32);
            }
        }
        self.mask.clone_from(&self.attenuation);
        self.cached_size = Some((width, height));
    }

    /// Give each run of grapheme cells one attenuation, and every other cell
    /// its own (upstream `_preserveGraphemeRuns`, `post/effects.ts:325`).
    ///
    /// `cells` holds the rows of `columns` cells each, and `columns` is not 0.
    fn preserve_grapheme_runs(&mut self, cells: &[Cell], columns: usize) {
        let rows = cells
            .chunks_exact(columns)
            .zip(self.attenuation.chunks_exact(columns))
            .zip(self.mask.chunks_exact_mut(columns));
        for ((row, base), mask) in rows {
            let mut start = 0;
            while start < columns {
                let end = run_end(row, start);
                let Some(&attenuation) = base.get(start + (end - start) / 2) else {
                    break;
                };
                if let Some(run) = mask.get_mut(start..end) {
                    run.fill(attenuation);
                }
                start = end;
            }
        }
    }
}

/// Multiply the red, green, and blue channels of `color` by `multiplier`,
/// limited to 1.
fn scale_rgb(color: Rgba, multiplier: f64) -> Rgba {
    with_rgb(
        color,
        js_min(1.0, read_channel(color.r) * multiplier),
        js_min(1.0, read_channel(color.g) * multiplier),
        js_min(1.0, read_channel(color.b) * multiplier),
    )
}

/// A CRT rolling bar: a bright horizontal band that moves down the buffer.
///
/// Upstream parity: `CRTRollingBarEffect` (`post/effects.ts:727`). The
/// constructor and the setters clamp as upstream does: the height to
/// `0.01..=0.5`, and the intensity and the fade distance to `0.0..=1.0`. The
/// speed is not clamped. NaN values stay NaN, as `Math.max` and `Math.min`
/// give.
#[derive(Clone, Debug)]
pub struct CrtRollingBarEffect {
    /// The rows the bar moves per second.
    speed: f64,
    /// The bar height as a fraction of the buffer height.
    height: f64,
    /// The brightening at the bar centre.
    intensity: f64,
    /// The fade on each side, as a fraction of the bar height.
    fade_distance: f64,
    /// The bar position in rows.
    position: f64,
}

impl Default for CrtRollingBarEffect {
    /// The upstream constructor defaults: speed 0.5, height 0.15, intensity
    /// 0.3, and fade distance 0.3.
    fn default() -> Self {
        Self::new(0.5, 0.15, 0.3, 0.3)
    }
}

impl CrtRollingBarEffect {
    /// Create a rolling bar at position 0 (upstream `new
    /// CRTRollingBarEffect(speed = 0.5, height = 0.15, intensity = 0.3,
    /// fadeDistance = 0.3)`, `post/effects.ts:734`).
    ///
    /// The height is clamped to `0.01..=0.5`, and the intensity and the fade
    /// distance to `0.0..=1.0`. The speed is not clamped.
    #[must_use]
    pub fn new(speed: f64, height: f64, intensity: f64, fade_distance: f64) -> Self {
        Self {
            speed,
            height: clamp_height(height),
            intensity: clamp_unit(intensity),
            fade_distance: clamp_unit(fade_distance),
            position: 0.0,
        }
    }

    /// The rows the bar moves per second.
    ///
    /// Upstream parity: the `speed` getter (`post/effects.ts:744`).
    #[must_use]
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Set the speed in rows per second. The value is not clamped; a negative
    /// speed moves the bar up.
    ///
    /// Upstream parity: the `speed` setter (`post/effects.ts:741`).
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed;
    }

    /// The bar height as a fraction of the buffer height.
    ///
    /// Upstream parity: the `height` getter (`post/effects.ts:751`).
    #[must_use]
    pub fn height(&self) -> f64 {
        self.height
    }

    /// Set the bar height, clamped to `0.01..=0.5`.
    ///
    /// Upstream parity: the `height` setter (`post/effects.ts:748`).
    pub fn set_height(&mut self, height: f64) {
        self.height = clamp_height(height);
    }

    /// The brightening at the bar centre.
    ///
    /// Upstream parity: the `intensity` getter (`post/effects.ts:758`).
    #[must_use]
    pub fn intensity(&self) -> f64 {
        self.intensity
    }

    /// Set the intensity, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `intensity` setter (`post/effects.ts:755`).
    pub fn set_intensity(&mut self, intensity: f64) {
        self.intensity = clamp_unit(intensity);
    }

    /// The fade on each side of the bar, as a fraction of the bar height.
    ///
    /// Upstream parity: the `fadeDistance` getter (`post/effects.ts:765`).
    #[must_use]
    pub fn fade_distance(&self) -> f64 {
        self.fade_distance
    }

    /// Set the fade distance, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `fadeDistance` setter (`post/effects.ts:762`).
    pub fn set_fade_distance(&mut self, fade_distance: f64) {
        self.fade_distance = clamp_unit(fade_distance);
    }

    /// Move the bar by `delta_time_ms` milliseconds and brighten the rows it
    /// covers.
    ///
    /// Upstream parity: `CRTRollingBarEffect.apply(buffer, deltaTime)`
    /// (`post/effects.ts:774`), which also takes milliseconds. The position
    /// grows by `delta_time_ms / 1000 * speed` and is then taken modulo the
    /// cycle height `rows + height * rows * 2`. The modulo keeps the sign of
    /// the position, as JavaScript `%` does. The bar is `height * rows` rows
    /// high and fades over `fade_distance` times that on each side. A row at
    /// distance `d` from the effect centre gets the factor
    /// `cos(d / half * π / 2)` when `d` is at most half the effect height
    /// `half`, and 0 otherwise. A row whose factor is above 0.001 has the red,
    /// green, and blue channels of both planes multiplied by
    /// `1 + intensity * factor`, limited to 1.
    ///
    /// On a buffer with no rows, the function does nothing and the position
    /// stays as it is. Upstream sets the position to `NaN`.
    pub fn apply(&mut self, buffer: &mut OptimizedBuffer, delta_time_ms: f64) {
        let (width, height) = buffer.size();
        if height == 0 {
            return;
        }
        let rows = f64::from(height);
        self.position += (delta_time_ms / 1000.0) * self.speed;
        let cycle_height = rows + self.height * rows * 2.0;
        self.position %= cycle_height;

        let bar_pixel_height = self.height * rows;
        let fade_pixel_distance = self.fade_distance * bar_pixel_height;
        let total_effect_height = bar_pixel_height + fade_pixel_distance * 2.0;
        let effect_center = self.position - total_effect_height / 2.0 + bar_pixel_height / 2.0;
        let half_effect_height = total_effect_height / 2.0;
        let intensity = self.intensity;

        let columns = width as usize;
        if columns == 0 {
            return;
        }
        for (y, row) in buffer.cells_mut().chunks_exact_mut(columns).enumerate() {
            let dist_from_center = (y as f64 - effect_center).abs();
            let bar_factor = if dist_from_center <= half_effect_height {
                let normalized_dist = dist_from_center / half_effect_height;
                (normalized_dist * PI / 2.0).cos()
            } else {
                0.0
            };
            if bar_factor > MIN_BAR_FACTOR {
                let row_multiplier = 1.0 + intensity * bar_factor;
                for cell in row {
                    cell.fg = scale_rgb(cell.fg, row_multiplier);
                    cell.fg_intent = CellColorIntent::Rgba;
                    cell.bg = scale_rgb(cell.bg, row_multiplier);
                    cell.bg_intent = CellColorIntent::Rgba;
                }
            }
        }
    }
}

/// Clamp a rolling-bar height to `0.01..=0.5`; NaN stays NaN.
fn clamp_height(height: f64) -> f64 {
    js_max(0.01, js_min(0.5, height))
}

/// Clamp a value to `0.0..=1.0`; NaN stays NaN.
fn clamp_unit(value: f64) -> f64 {
    js_max(0.0, js_min(1.0, value))
}

/// Upstream `hsvToRgb` (`post/effects.ts:889`): the red, green, and blue
/// values of hue `h`, saturation `s`, and value `v`.
///
/// The sector is `floor(h * 6) % 6`, with the sign of `h`, as JavaScript `%`
/// gives. A negative or non-finite sector matches no upstream `switch` case,
/// and the result is black.
fn hsv_to_rgb(h: f64, s: f64, v: f64) -> (f64, f64, f64) {
    let i = (h * 6.0).floor();
    if !i.is_finite() {
        return (0.0, 0.0, 0.0);
    }
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match (i % 6.0) as i64 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        5 => (v, p, q),
        _ => (0.0, 0.0, 0.0),
    }
}

/// Whether each stored foreground channel of `color` is at least
/// [`WHITE_THRESHOLD`].
fn is_white(color: Rgba) -> bool {
    read_channel(color.r) >= WHITE_THRESHOLD
        && read_channel(color.g) >= WHITE_THRESHOLD
        && read_channel(color.b) >= WHITE_THRESHOLD
}

/// Rainbow text: white foregrounds take a moving diagonal rainbow.
///
/// Upstream parity: `RainbowTextEffect` (`post/effects.ts:840`). The
/// constructor does not clamp. The setters clamp as upstream does: the speed
/// to at least 0, the saturation and the value to `0.0..=1.0`, and the
/// repeats to at least 0.1. NaN values stay NaN, as `Math.max` and `Math.min`
/// give.
#[derive(Clone, Debug)]
pub struct RainbowTextEffect {
    /// The time advance per unit of frame time.
    speed: f64,
    /// The HSV saturation of the rainbow colours.
    saturation: f64,
    /// The HSV value of the rainbow colours.
    value: f64,
    /// The rainbow cycles across the buffer diagonal.
    repeats: f64,
    /// The animation time.
    time: f64,
}

impl Default for RainbowTextEffect {
    /// The upstream constructor defaults: speed 0.01, saturation 1, value 1,
    /// and repeats 3.
    fn default() -> Self {
        Self::new(0.01, 1.0, 1.0, 3.0)
    }
}

impl RainbowTextEffect {
    /// Create a rainbow effect at time 0 (upstream `new
    /// RainbowTextEffect(speed = 0.01, saturation = 1.0, value = 1.0,
    /// repeats = 3.0)`, `post/effects.ts:847`).
    ///
    /// The constructor does not clamp, as upstream does not.
    #[must_use]
    pub fn new(speed: f64, saturation: f64, value: f64, repeats: f64) -> Self {
        Self {
            speed,
            saturation,
            value,
            repeats,
            time: 0.0,
        }
    }

    /// The time advance per unit of frame time.
    ///
    /// Upstream parity: the `speed` getter (`post/effects.ts:857`).
    #[must_use]
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Set the speed; a negative speed counts as 0.
    ///
    /// Upstream parity: the `speed` setter (`post/effects.ts:854`).
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = js_max(0.0, speed);
    }

    /// The HSV saturation of the rainbow colours.
    ///
    /// Upstream parity: the `saturation` getter (`post/effects.ts:864`).
    #[must_use]
    pub fn saturation(&self) -> f64 {
        self.saturation
    }

    /// Set the saturation, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `saturation` setter (`post/effects.ts:861`).
    pub fn set_saturation(&mut self, saturation: f64) {
        self.saturation = clamp_unit(saturation);
    }

    /// The HSV value of the rainbow colours.
    ///
    /// Upstream parity: the `value` getter (`post/effects.ts:871`).
    #[must_use]
    pub fn value(&self) -> f64 {
        self.value
    }

    /// Set the value, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `value` setter (`post/effects.ts:868`).
    pub fn set_value(&mut self, value: f64) {
        self.value = clamp_unit(value);
    }

    /// The number of rainbow cycles across the buffer diagonal.
    ///
    /// Upstream parity: the `repeats` getter (`post/effects.ts:878`).
    #[must_use]
    pub fn repeats(&self) -> f64 {
        self.repeats
    }

    /// Set the repeats; a value below 0.1 counts as 0.1.
    ///
    /// Upstream parity: the `repeats` setter (`post/effects.ts:875`).
    pub fn set_repeats(&mut self, repeats: f64) {
        self.repeats = js_max(0.1, repeats);
    }

    /// Advance the time by `delta_time` and recolour every white foreground.
    ///
    /// Upstream parity: `RainbowTextEffect.apply(buffer, deltaTime)`
    /// (`post/effects.ts:940`). `delta_time` is used as given, with no unit
    /// conversion. The time grows by `delta_time * speed`. A foreground is
    /// white when each of its stored red, green, and blue channels is at least
    /// 0.9: a stored 230 passes and 229 fails. The cell at `(x, y)` takes the
    /// hue `(projection / max_projection * repeats + time * 0.1) % 1`, where
    /// `projection` is `x * cos 25° + y * sin 25°` and `max_projection` is
    /// `width * cos 25° + height * sin 25°`. The new foreground is the HSV
    /// colour of that hue with the effect's saturation and value. A hue in
    /// `-5/6..0` gives black, as upstream's `switch` matches no case for its
    /// negative sector. A non-finite hue also gives black. Background colours
    /// and alpha stay as they are.
    pub fn apply(&mut self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        let (width, height) = buffer.size();
        self.time += delta_time * self.speed;

        let saturation = self.saturation;
        let value = self.value;
        let repeats = self.repeats;
        let time = self.time;

        let angle_rad = (25.0 * PI) / 180.0;
        let cos_angle = angle_rad.cos();
        let sin_angle = angle_rad.sin();
        let max_projection = f64::from(width) * cos_angle + f64::from(height) * sin_angle;

        let columns = width as usize;
        if columns == 0 {
            return;
        }
        for (y, row) in buffer.cells_mut().chunks_exact_mut(columns).enumerate() {
            for (x, cell) in row.iter_mut().enumerate() {
                if !is_white(cell.fg) {
                    continue;
                }
                let projection = x as f64 * cos_angle + y as f64 * sin_angle;
                let hue = ((projection / max_projection) * repeats + time * 0.1) % 1.0;
                let (r, g, b) = hsv_to_rgb(hue, saturation, value);
                cell.fg = with_rgb(cell.fg, r, g, b);
                cell.fg_intent = CellColorIntent::Rgba;
            }
        }
    }
}
