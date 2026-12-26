//! The two noise-driven post effects of upstream `post/effects.ts`: clouds and
//! flames.
//!
//! Upstream parity: `CloudsEffect` (`post/effects.ts:494-599`),
//! `FlamesEffect` (`post/effects.ts:605-721`), and the private `PerlinNoise`
//! class that both use (`post/effects.ts:380-488`), in `@opentui/core` 0.5.14
//! (the file is the same at upstream head `32d67005`). Each effect keeps its
//! own animation time and changes a whole [`OptimizedBuffer`] in place.
//!
//! Every scalar is `f64`, as JavaScript numbers are, and every `f64`
//! expression keeps upstream's order of operations, so each value matches
//! upstream bit for bit before it is stored. [`CloudsEffect`] passes its
//! per-cell attenuation to the colour-matrix code as `f32`, as upstream stores
//! it in a `Float32Array`. [`FlamesEffect`] reads each background channel as
//! the 8-bit value the upstream buffer stores and stores each changed channel
//! as an 8-bit value and keeps alpha. The clouds' zero matrix also scales the
//! background alpha, as the upstream native code does. Neither effect changes
//! the foreground, the cell content, or the attributes.
//!
//! Rust-form differences:
//!
//! - [`CloudsEffect::new`] and [`FlamesEffect::new`] take the random source
//!   of the permutation shuffle as a closure (`FnMut() -> f64`) and call it
//!   exactly 255 times, in upstream's shuffle order. Upstream calls
//!   `Math.random`. The closure keeps an effect deterministic for a seeded
//!   source. Neither effect implements `Default`, because a random source is
//!   required.
//! - Rust has no default arguments. Each constructor documents the upstream
//!   defaults.
//! - Upstream's property accessors are getter and setter methods. The setters
//!   clamp as upstream does; the constructors do not clamp, as upstream does
//!   not.
//! - A random value of 1.0 or more, a negative value, or a non-finite value
//!   would make upstream's shuffle index point outside the table. The Rust
//!   shuffle clamps the index to `0..=i`. For values in `0.0..1.0`, as
//!   `Math.random` returns, the two agree.
//! - [`CloudsEffect::apply`] computes its mask entries while it applies them,
//!   and does not build a mask array first. The mask does not depend on the
//!   buffer, so the result is the same.

use crate::buffer::OptimizedBuffer;

use super::effects::{read_channel, store_channel};
use super::matrix::{ColorMatrix, TargetChannel, apply_mask_entries};

/// The number of entries in the permutation before it is duplicated.
const PERMUTATION_SIZE: usize = 256;

/// The number of entries in the duplicated permutation table.
const PERMUTATION_TABLE_SIZE: usize = 2 * PERMUTATION_SIZE;

/// The number of gradient vectors.
const GRADIENT_COUNT: usize = 12;

/// The gradient vectors of the noise (upstream `grad3`,
/// `post/effects.ts:382-395`).
const GRAD3: [[f64; 3]; GRADIENT_COUNT] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
];

/// The number of noise octaves the clouds combine (`post/effects.ts:566`).
const CLOUDS_OCTAVES: usize = 4;

/// The number of noise octaves the flames combine (`post/effects.ts:667`).
const FLAMES_OCTAVES: usize = 3;

/// The matrix that maps every channel to 0. Blending with it at a mask
/// strength `s` scales each channel by `1 - s` (`post/effects.ts:596`).
const ZERO_MATRIX: ColorMatrix = [0.0; 16];

/// The magnitude from which every `f64` is a multiple of 256: 2^63.
const LATTICE_INDEX_LIMIT: f64 = (1_u64 << 63) as f64;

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

/// Upstream `Math.max(0, Math.min(1, value))`.
fn js_clamp_unit(value: f64) -> f64 {
    js_max(0.0, js_min(1.0, value))
}

/// Upstream `Math.floor(value) & 255`, the lattice cell index of one axis.
///
/// JavaScript `&` converts its operand with `ToInt32`, which keeps the low 32
/// bits of the integer, so the result is the low 8 bits of `floor(value)`.
/// The `i64` cast keeps those bits for every magnitude below 2^63. An `f64`
/// of magnitude 2^63 or more is a multiple of 256, and `ToInt32` maps NaN and
/// the infinities to 0, so all of those give 0.
fn lattice_index(value: f64) -> usize {
    let floor = value.floor();
    if floor.is_finite() && floor.abs() < LATTICE_INDEX_LIMIT {
        ((floor as i64) & 255) as usize
    } else {
        0
    }
}

/// Upstream `PerlinNoise.dot`: the dot product of a gradient and an offset.
fn dot(gradient: [f64; 3], x: f64, y: f64, z: f64) -> f64 {
    let [gx, gy, gz] = gradient;
    gx * x + gy * y + gz * z
}

/// Upstream `PerlinNoise.mix`: linear interpolation from `a` to `b`.
fn mix(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// Upstream `PerlinNoise.fade`: the quintic fade curve.
fn fade(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// Three-dimensional gradient noise with a shuffled permutation table.
///
/// Upstream parity: the private `PerlinNoise` class
/// (`post/effects.ts:380-488`).
#[derive(Debug, Clone)]
struct PerlinNoise {
    /// The shuffled permutation of `0..=255`, stored twice so that a hash
    /// plus an offset never needs a wrap (upstream `perm`).
    perm: [u8; PERMUTATION_TABLE_SIZE],
}

impl PerlinNoise {
    /// Build the permutation table from `random`, which is called exactly 255
    /// times.
    ///
    /// Upstream parity: the `PerlinNoise` constructor
    /// (`post/effects.ts:397-413`). The shuffle runs `i` from 255 down to 1
    /// and swaps entry `i` with entry `floor(random() * (i + 1))`.
    fn new<R: FnMut() -> f64>(mut random: R) -> Self {
        let mut p: [u8; PERMUTATION_SIZE] = std::array::from_fn(|i| i as u8);
        for i in (1..PERMUTATION_SIZE).rev() {
            // Upstream indexes with `Math.floor(Math.random() * (i + 1))`. A
            // value of 1.0 or more, a negative value, or a non-finite value
            // would point outside `0..=i`. The saturating cast maps NaN and
            // negative values to 0, and `min` keeps the index at or below
            // `i`, so the swap always stays inside the table.
            let r = ((random() * (i + 1) as f64).floor() as usize).min(i);
            p.swap(i, r);
        }
        let perm = std::array::from_fn(|i| p[i & (PERMUTATION_SIZE - 1)]);
        Self { perm }
    }

    /// The permutation entry at `index`, widened for index arithmetic.
    fn perm_at(&self, index: usize) -> usize {
        usize::from(self.perm[index])
    }

    /// The gradient that the permutation entry at `index` selects.
    fn gradient(&self, index: usize) -> [f64; 3] {
        GRAD3[self.perm_at(index) % GRADIENT_COUNT]
    }

    /// The noise value at `(x, y, z)`, nominally in `-1.0..=1.0`.
    ///
    /// Upstream parity: `PerlinNoise.noise3d` (`post/effects.ts:431-487`).
    fn noise3d(&self, x: f64, y: f64, z: f64) -> f64 {
        let cx = lattice_index(x);
        let cy = lattice_index(y);
        let cz = lattice_index(z);

        let xf = x - x.floor();
        let yf = y - y.floor();
        let zf = z - z.floor();

        let u = fade(xf);
        let v = fade(yf);
        let w = fade(zf);

        // Each lattice index is at most 255 and each table entry is at most
        // 255, so every hash below is at most 510 and every index read is at
        // most 511, inside the 512-entry table.
        let a = self.perm_at(cx) + cy;
        let aa = self.perm_at(a) + cz;
        let ab = self.perm_at(a + 1) + cz;
        let b = self.perm_at(cx + 1) + cy;
        let ba = self.perm_at(b) + cz;
        let bb = self.perm_at(b + 1) + cz;

        mix(
            mix(
                mix(
                    dot(self.gradient(aa), xf, yf, zf),
                    dot(self.gradient(ba), xf - 1.0, yf, zf),
                    u,
                ),
                mix(
                    dot(self.gradient(ab), xf, yf - 1.0, zf),
                    dot(self.gradient(bb), xf - 1.0, yf - 1.0, zf),
                    u,
                ),
                v,
            ),
            mix(
                mix(
                    dot(self.gradient(aa + 1), xf, yf, zf - 1.0),
                    dot(self.gradient(ba + 1), xf - 1.0, yf, zf - 1.0),
                    u,
                ),
                mix(
                    dot(self.gradient(ab + 1), xf, yf - 1.0, zf - 1.0),
                    dot(self.gradient(bb + 1), xf - 1.0, yf - 1.0, zf - 1.0),
                    u,
                ),
                v,
            ),
            w,
        )
    }
}

/// Animated cloud shadows that darken the background with gradient noise.
///
/// Upstream parity: `CloudsEffect` (`post/effects.ts:494-599`). Each call to
/// [`apply`](Self::apply) advances the animation time, computes a cloud
/// density for every cell from four octaves of noise, and blends the
/// background towards black by that density.
#[derive(Debug, Clone)]
pub struct CloudsEffect {
    /// The noise source, built once by the constructor.
    noise: PerlinNoise,
    /// The noise scale (upstream `_scale`).
    scale: f64,
    /// The animation speed (upstream `_speed`).
    speed: f64,
    /// The cloud cover (upstream `_density`).
    density: f64,
    /// The largest darkening (upstream `_darkness`).
    darkness: f64,
    /// The animation time, which starts at 0 (upstream `time`).
    time: f64,
}

impl CloudsEffect {
    /// Create a clouds effect.
    ///
    /// Upstream parity: `new CloudsEffect(scale, speed, density, darkness)`
    /// (`post/effects.ts:502-508`). The upstream defaults are `scale` 0.02,
    /// `speed` 0.5, `density` 0.6, and `darkness` 0.7. The constructor does
    /// not clamp its arguments, as upstream does not. It calls `random`
    /// exactly 255 times to shuffle the noise permutation, where upstream
    /// calls `Math.random`. Each call should return a value in `0.0..1.0`;
    /// any other value is clamped to a valid shuffle index.
    #[must_use]
    pub fn new<R: FnMut() -> f64>(
        scale: f64,
        speed: f64,
        density: f64,
        darkness: f64,
        random: R,
    ) -> Self {
        Self {
            noise: PerlinNoise::new(random),
            scale,
            speed,
            density,
            darkness,
            time: 0.0,
        }
    }

    /// The noise scale. A larger scale gives smaller clouds.
    ///
    /// Upstream parity: the `scale` getter (`post/effects.ts:513`).
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Set the noise scale to `max(0.001, scale)`.
    ///
    /// Upstream parity: the `scale` setter (`post/effects.ts:510-512`).
    pub fn set_scale(&mut self, scale: f64) {
        self.scale = js_max(0.001, scale);
    }

    /// The animation speed: the time added per unit of `delta_time`.
    ///
    /// Upstream parity: the `speed` getter (`post/effects.ts:520`).
    #[must_use]
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Set the animation speed to `max(0, speed)`.
    ///
    /// Upstream parity: the `speed` setter (`post/effects.ts:517-519`).
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = js_max(0.0, speed);
    }

    /// The cloud cover. A higher density gives more clouds.
    ///
    /// Upstream parity: the `density` getter (`post/effects.ts:527`).
    #[must_use]
    pub fn density(&self) -> f64 {
        self.density
    }

    /// Set the cloud cover, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `density` setter (`post/effects.ts:524-526`).
    pub fn set_density(&mut self, density: f64) {
        self.density = js_clamp_unit(density);
    }

    /// The largest darkening: 0 changes nothing, and 1 can darken a cell to
    /// black.
    ///
    /// Upstream parity: the `darkness` getter (`post/effects.ts:534`).
    #[must_use]
    pub fn darkness(&self) -> f64 {
        self.darkness
    }

    /// Set the largest darkening, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `darkness` setter (`post/effects.ts:531-533`).
    pub fn set_darkness(&mut self, darkness: f64) {
        self.darkness = js_clamp_unit(darkness);
    }

    /// The darkening of the cell at `(x, y)` for the current time.
    ///
    /// This is the body of the upstream mask loop
    /// (`post/effects.ts:559-589`): four octaves of noise, normalised to
    /// `0.0..=1.0`, less the clear-sky part `1 - density`, times `darkness`.
    fn attenuation(&self, x: f64, y: f64) -> f64 {
        let scale = self.scale;
        let time_offset = self.time;

        let mut noise_value = 0.0;
        let mut amplitude = 1.0;
        let mut frequency = 1.0;
        let mut max_value = 0.0;

        for _ in 0..CLOUDS_OCTAVES {
            let nx = f64::midpoint(x * scale * frequency, time_offset);
            let ny = y * scale * frequency * 0.5;
            let nz = time_offset * 0.3;

            noise_value += self.noise.noise3d(nx, ny, nz) * amplitude;
            max_value += amplitude;
            amplitude *= 0.5;
            frequency *= 2.0;
        }

        noise_value = f64::midpoint(noise_value / max_value, 1.0);
        let cloud_density = js_max(0.0, noise_value - (1.0 - self.density));
        cloud_density * self.darkness
    }

    /// Advance the animation by `delta_time` and darken the background.
    ///
    /// Upstream parity: `CloudsEffect.apply(buffer, deltaTime)`
    /// (`post/effects.ts:542-598`). The time grows by `delta_time * speed`.
    /// Each cell's darkening `s` is converted to `f32` and applied through
    /// the zero colour matrix with strength 1.0 to the background only, so
    /// each background channel, alpha included, becomes `c + (0 - c) * s`
    /// before the 8-bit store. A cell whose darkening is 0 or non-finite is
    /// skipped, as the upstream native code skips it. The foreground does
    /// not change.
    pub fn apply(&mut self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.time += delta_time * self.speed;

        let effect = &*self;
        let (width, height) = buffer.size();
        let entries = (0..height)
            .flat_map(move |y| (0..width).map(move |x| (x, y)))
            .map(move |(x, y)| {
                let attenuation = effect.attenuation(f64::from(x), f64::from(y));
                [x as f32, y as f32, attenuation as f32]
            });
        apply_mask_entries(buffer, &ZERO_MATRIX, entries, 1.0, TargetChannel::Bg);
    }
}

/// The flame colour for one flame intensity, before it is scaled by that
/// intensity.
///
/// Upstream parity: the colour bands of `FlamesEffect.apply`
/// (`post/effects.ts:692-707`): white to yellow above 0.7, orange above 0.4,
/// and red below.
fn flame_colour(flame_intensity: f64) -> (f64, f64, f64) {
    if flame_intensity > 0.7 {
        (1.0, 1.0, 0.3 + (flame_intensity - 0.7) * 2.3)
    } else if flame_intensity > 0.4 {
        (1.0, 0.5 + (flame_intensity - 0.4) * 1.67, 0.0)
    } else {
        (0.3 + flame_intensity * 1.75, flame_intensity * 0.5, 0.0)
    }
}

/// Animated flames that brighten the background with gradient noise.
///
/// Upstream parity: `FlamesEffect` (`post/effects.ts:605-721`). Each call to
/// [`apply`](Self::apply) advances the animation time, computes a flame
/// intensity for every cell from three octaves of noise, and raises each
/// background channel to at least the flame colour. The flames are strongest
/// in row 0 and fade to nothing towards the last row, as upstream computes
/// them.
#[derive(Debug, Clone)]
pub struct FlamesEffect {
    /// The noise source, built once by the constructor.
    noise: PerlinNoise,
    /// The noise scale (upstream `_scale`).
    scale: f64,
    /// The animation speed (upstream `_speed`).
    speed: f64,
    /// The flame strength (upstream `_intensity`).
    intensity: f64,
    /// The animation time, which starts at 0 (upstream `time`).
    time: f64,
}

impl FlamesEffect {
    /// Create a flames effect.
    ///
    /// Upstream parity: `new FlamesEffect(scale, speed, intensity)`
    /// (`post/effects.ts:612-617`). The upstream defaults are `scale` 0.03,
    /// `speed` 0.02, and `intensity` 0.8. The constructor does not clamp its
    /// arguments, as upstream does not. It calls `random` exactly 255 times
    /// to shuffle the noise permutation, where upstream calls `Math.random`.
    /// Each call should return a value in `0.0..1.0`; any other value is
    /// clamped to a valid shuffle index.
    #[must_use]
    pub fn new<R: FnMut() -> f64>(scale: f64, speed: f64, intensity: f64, random: R) -> Self {
        Self {
            noise: PerlinNoise::new(random),
            scale,
            speed,
            intensity,
            time: 0.0,
        }
    }

    /// The noise scale. A larger scale gives narrower flames.
    ///
    /// Upstream parity: the `scale` getter (`post/effects.ts:622`).
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Set the noise scale to `max(0.001, scale)`.
    ///
    /// Upstream parity: the `scale` setter (`post/effects.ts:619-621`).
    pub fn set_scale(&mut self, scale: f64) {
        self.scale = js_max(0.001, scale);
    }

    /// The animation speed: the time added per unit of `delta_time`.
    ///
    /// Upstream parity: the `speed` getter (`post/effects.ts:629`).
    #[must_use]
    pub fn speed(&self) -> f64 {
        self.speed
    }

    /// Set the animation speed to `max(0, speed)`.
    ///
    /// Upstream parity: the `speed` setter (`post/effects.ts:626-628`).
    pub fn set_speed(&mut self, speed: f64) {
        self.speed = js_max(0.0, speed);
    }

    /// The flame strength.
    ///
    /// Upstream parity: the `intensity` getter (`post/effects.ts:636`).
    #[must_use]
    pub fn intensity(&self) -> f64 {
        self.intensity
    }

    /// Set the flame strength, clamped to `0.0..=1.0`.
    ///
    /// Upstream parity: the `intensity` setter (`post/effects.ts:633-635`).
    pub fn set_intensity(&mut self, intensity: f64) {
        self.intensity = js_clamp_unit(intensity);
    }

    /// The noise of the cell at `(x, y)` for the current time, normalised to
    /// `0.0..=1.0`.
    ///
    /// This is the noise part of the upstream cell loop
    /// (`post/effects.ts:660-680`): three octaves, with the row counted up
    /// from the bottom edge.
    fn flame_noise(&self, x: f64, y: f64, height: f64) -> f64 {
        let scale = self.scale;
        let time_offset = self.time;

        let mut noise_value = 0.0;
        let mut amplitude = 1.0;
        let mut frequency = 1.0;
        let mut max_value = 0.0;

        for _ in 0..FLAMES_OCTAVES {
            let nx = f64::midpoint(x * scale * frequency, time_offset);
            let ny = (height - y) * scale * frequency * 2.0 * 0.5;
            let nz = time_offset * 2.0;

            noise_value += self.noise.noise3d(nx, ny, nz) * amplitude;
            max_value += amplitude;
            amplitude *= 0.5;
            frequency *= 2.0;
        }

        f64::midpoint(noise_value / max_value, 1.0)
    }

    /// Advance the animation by `delta_time` and draw the flames into the
    /// background.
    ///
    /// Upstream parity: `FlamesEffect.apply(buffer, deltaTime)`
    /// (`post/effects.ts:644-720`). The time grows by `delta_time * speed`.
    /// A cell's flame intensity is its noise times `1 - y / height` times
    /// `intensity`. A cell whose flame intensity is not above 0 is left as it
    /// is. Otherwise each background red, green, and blue channel becomes the
    /// larger of its stored 8-bit value and the flame colour channel times
    /// the flame intensity, stored as an 8-bit value. Alpha and the
    /// foreground do not change.
    pub fn apply(&mut self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.time += delta_time * self.speed;

        let (width, height) = buffer.size();
        let rows = f64::from(height);
        for y in 0..height {
            let row = f64::from(y);
            let height_factor = 1.0 - row / rows;

            for x in 0..width {
                let noise_value = self.flame_noise(f64::from(x), row, rows);
                let flame_intensity = noise_value * height_factor * self.intensity;

                if flame_intensity > 0.0 {
                    let (r, g, b) = flame_colour(flame_intensity);
                    if let Some(cell) = buffer.get_mut(x, y) {
                        let before = cell.bg;
                        let bg = &mut cell.bg;
                        bg.r = store_channel(js_max(read_channel(bg.r), r * flame_intensity));
                        bg.g = store_channel(js_max(read_channel(bg.g), g * flame_intensity));
                        bg.b = store_channel(js_max(read_channel(bg.b), b * flame_intensity));
                        // The computed background is RGB, whatever named or
                        // default colour the cell held before.
                        if !cell.bg.bits_eq(before) {
                            cell.bg_intent = crate::cell::CellColorIntent::Rgba;
                        }
                    }
                }
            }
        }
    }
}
