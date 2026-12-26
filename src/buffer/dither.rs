//! Ordered (Bayer) dithering and tone preparation for pixel, grayscale,
//! and block buffer rendering.
//!
//! Ordered dithering adds a deterministic, tile-periodic threshold offset
//! before quantization so low-depth terminal cells approximate intermediate
//! tones without temporal shimmer across frames. [`TonePrep`] adjusts black
//! and white points, exposure, contrast, and gamma prior to dithering while
//! guaranteeing finite outputs in `0.0..=1.0`.
//!
//! Use [`DitherOptions`] with
//! [`OptimizedBuffer::draw_supersample_buffer_dithered`](super::OptimizedBuffer::draw_supersample_buffer_dithered),
//! [`OptimizedBuffer::draw_grayscale_buffer_dithered`](super::OptimizedBuffer::draw_grayscale_buffer_dithered),
//! and [`OptimizedBuffer::draw_block_buffer_dithered`](super::OptimizedBuffer::draw_block_buffer_dithered).

use crate::color::Rgba;

/// Canonical 4x4 Bayer ordered-dithering index matrix (values `0..16`).
const BAYER_4X4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// Canonical 8x8 Bayer ordered-dithering index matrix (values `0..64`).
const BAYER_8X8: [[u8; 8]; 8] = [
    [0, 32, 8, 40, 2, 34, 10, 42],
    [48, 16, 56, 24, 50, 18, 58, 26],
    [12, 44, 4, 36, 14, 46, 6, 38],
    [60, 28, 52, 20, 62, 30, 54, 22],
    [3, 35, 11, 43, 1, 33, 9, 41],
    [51, 19, 59, 27, 49, 17, 57, 25],
    [15, 47, 7, 39, 13, 45, 5, 37],
    [63, 31, 55, 23, 61, 29, 53, 21],
];

/// Maximum absolute exposure shift in EV stops when clamping extreme values.
const MAX_EXPOSURE_STOPS: f32 = 32.0;

/// Maximum finite contrast multiplier applied around the `0.5` midpoint.
const MAX_CONTRAST: f32 = 1.0e6;

/// Ordered dithering pattern selector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DitherMode {
    /// Dithering disabled; threshold offset is always `0.0`.
    #[default]
    None,
    /// 4x4 periodic Bayer threshold matrix (16 balanced steps).
    Bayer4x4,
    /// 8x8 periodic Bayer threshold matrix (64 balanced steps).
    Bayer8x8,
}

/// Pre-dither tone preparation parameters applied per color channel.
///
/// Operations run in order:
/// 1. Remap `[black_point, white_point]` to `[0.0, 1.0]`.
/// 2. Scale by `2.0^exposure` (EV stops).
/// 3. Apply `contrast` around the `0.5` midpoint.
/// 4. Apply power-law `gamma` (`x^(1.0 / gamma)`), where `gamma > 1.0` lifts
///    midtones and `0.0 < gamma < 1.0` deepens them.
///
/// Non-finite inputs, degenerate black/white windows, and non-positive gamma
/// values are guarded so outputs are always finite and within `0.0..=1.0`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TonePrep {
    /// Exposure shift in EV stops (`0.0` is identity; `+1.0` doubles brightness).
    pub exposure: f32,
    /// Contrast multiplier around `0.5` (`1.0` is identity; `0.0` flattens to `0.5`).
    pub contrast: f32,
    /// Gamma exponent (`1.0` is identity; values `<= 0.0` or non-finite act as identity).
    pub gamma: f32,
    /// Input black point mapped to `0.0` (`0.0` is identity).
    pub black_point: f32,
    /// Input white point mapped to `1.0` (`1.0` is identity).
    pub white_point: f32,
}

impl TonePrep {
    /// Identity tone preparation that leaves valid `0.0..=1.0` channels unchanged.
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            exposure: 0.0,
            contrast: 1.0,
            gamma: 1.0,
            black_point: 0.0,
            white_point: 1.0,
        }
    }

    /// Return a copy with the given exposure shift in EV stops.
    #[must_use]
    pub const fn with_exposure(mut self, exposure: f32) -> Self {
        self.exposure = exposure;
        self
    }

    /// Return a copy with the given contrast multiplier around `0.5`.
    #[must_use]
    pub const fn with_contrast(mut self, contrast: f32) -> Self {
        self.contrast = contrast;
        self
    }

    /// Return a copy with the given gamma value.
    #[must_use]
    pub const fn with_gamma(mut self, gamma: f32) -> Self {
        self.gamma = gamma;
        self
    }

    /// Return a copy with the given black point in `0.0..=1.0`.
    #[must_use]
    pub const fn with_black_point(mut self, black_point: f32) -> Self {
        self.black_point = black_point;
        self
    }

    /// Return a copy with the given white point in `0.0..=1.0`.
    #[must_use]
    pub const fn with_white_point(mut self, white_point: f32) -> Self {
        self.white_point = white_point;
        self
    }

    /// Apply tone preparation to a single channel value, returning a finite
    /// value clamped to `0.0..=1.0`.
    ///
    /// Non-finite inputs (`NaN`, `±Inf`) and invalid parameters (such as
    /// zero/negative gamma or inverted black/white points) are handled safely
    /// without panicking.
    #[must_use]
    pub fn apply_channel(&self, v: f32) -> f32 {
        let mut x = clamp_unit(v);

        let bp = if self.black_point.is_finite() {
            self.black_point.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let wp = if self.white_point.is_finite() {
            self.white_point.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if bp > 0.0 || wp < 1.0 {
            let span = wp - bp;
            if span <= f32::EPSILON {
                x = if x >= wp && x > 0.0 { 1.0 } else { 0.0 };
            } else {
                x = clamp_unit((x - bp) / span);
            }
        }

        let exposure = if self.exposure.is_nan() {
            0.0
        } else {
            self.exposure.clamp(-MAX_EXPOSURE_STOPS, MAX_EXPOSURE_STOPS)
        };
        if exposure.abs() > 0.0 {
            x = clamp_unit(x * exposure.exp2());
        }

        let contrast = if self.contrast.is_nan() {
            1.0
        } else if self.contrast.is_infinite() {
            if self.contrast.is_sign_positive() {
                MAX_CONTRAST
            } else {
                0.0
            }
        } else {
            self.contrast.clamp(0.0, MAX_CONTRAST)
        };
        if (contrast - 1.0).abs() > 0.0 {
            x = clamp_unit((x - 0.5) * contrast + 0.5);
        }

        if self.gamma.is_finite() && self.gamma > 0.0 && (self.gamma - 1.0).abs() > 0.0 {
            let inv_gamma = 1.0 / self.gamma;
            if inv_gamma.is_finite() {
                x = clamp_unit(x.powf(inv_gamma));
            }
        }

        x
    }

    /// Apply tone preparation to the RGB channels of `color`, clamping all
    /// four channels (including alpha) to finite values in `0.0..=1.0`.
    #[must_use]
    pub fn apply_rgba(&self, color: Rgba) -> Rgba {
        Rgba::new(
            self.apply_channel(color.r),
            self.apply_channel(color.g),
            self.apply_channel(color.b),
            clamp_unit(color.a),
        )
    }
}

impl Default for TonePrep {
    fn default() -> Self {
        Self::identity()
    }
}

/// Configuration for ordered dithering and tone preparation.
///
/// [`DitherOptions::default()`] disables dithering (`mode = DitherMode::None`,
/// `strength = 1.0`, `tone = TonePrep::identity()`), matching non-dithered
/// rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct DitherOptions {
    /// Ordered dithering pattern.
    pub mode: DitherMode,
    /// Dither amplitude scale in `0.0..=1.0` (`1.0` is full Bayer range).
    pub strength: f32,
    /// Pre-dither tone preparation applied before thresholding.
    pub tone: TonePrep,
}

impl DitherOptions {
    /// Create options with the given dithering mode, full strength (`1.0`),
    /// and identity tone preparation.
    #[must_use]
    pub const fn new(mode: DitherMode) -> Self {
        Self {
            mode,
            strength: 1.0,
            tone: TonePrep::identity(),
        }
    }

    /// Return a copy with the given dithering mode.
    #[must_use]
    pub const fn with_mode(mut self, mode: DitherMode) -> Self {
        self.mode = mode;
        self
    }

    /// Return a copy with the given dither strength in `0.0..=1.0`.
    #[must_use]
    pub const fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self
    }

    /// Return a copy with the given tone preparation settings.
    #[must_use]
    pub const fn with_tone(mut self, tone: TonePrep) -> Self {
        self.tone = tone;
        self
    }

    /// Scaled Bayer threshold offset at pixel coordinate `(x, y)`.
    ///
    /// Returns `0.0` when `mode` is [`DitherMode::None`] or `strength` is
    /// non-positive or `NaN`. Finite outputs always lie strictly inside
    /// `(-0.5, 0.5)`.
    #[must_use]
    pub fn threshold_offset(&self, x: u32, y: u32) -> f32 {
        if self.mode == DitherMode::None {
            return 0.0;
        }
        let strength = clamp_unit(self.strength);
        if strength <= 0.0 {
            return 0.0;
        }
        bayer_threshold(self.mode, x, y) * strength
    }
}

impl Default for DitherOptions {
    fn default() -> Self {
        Self::new(DitherMode::None)
    }
}

/// Centered ordered-dithering threshold at pixel coordinate `(x, y)`.
///
/// - [`DitherMode::None`] returns `0.0`.
/// - [`DitherMode::Bayer4x4`] returns one of 16 exact fractions in
///   `[-15/32, +15/32]` (strictly within `(-0.5, 0.5)`), periodic every 4
///   pixels in both axes with zero mean.
/// - [`DitherMode::Bayer8x8`] returns one of 64 exact fractions in
///   `[-63/128, +63/128]` (strictly within `(-0.5, 0.5)`), periodic every 8
///   pixels in both axes with zero mean.
#[must_use]
pub const fn bayer_threshold(mode: DitherMode, x: u32, y: u32) -> f32 {
    match mode {
        DitherMode::None => 0.0,
        DitherMode::Bayer4x4 => {
            let entry = BAYER_4X4[(y & 3) as usize][(x & 3) as usize];
            (entry as f32 + 0.5) / 16.0 - 0.5
        }
        DitherMode::Bayer8x8 => {
            let entry = BAYER_8X8[(y & 7) as usize][(x & 7) as usize];
            (entry as f32 + 0.5) / 64.0 - 0.5
        }
    }
}

/// Clamp any `f32` to a finite value in `0.0..=1.0`, mapping `NaN` and
/// negative infinity to `0.0` and positive infinity to `1.0`.
#[inline]
pub(super) fn clamp_unit(v: f32) -> f32 {
    if !v.is_finite() {
        if v.is_sign_positive() && v.is_infinite() {
            1.0
        } else {
            0.0
        }
    } else if v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else {
        v
    }
}

/// Apply tone preparation and ordered-dithered multi-level quantization to an
/// RGBA pixel at `(x, y)`.
///
/// With `options.mode == DitherMode::None` or non-positive strength, returns
/// the tone-prepared color unmodified so non-dithered draws stay exact.
#[inline]
pub(super) fn dither_rgba_levels(
    color: Rgba,
    x: u32,
    y: u32,
    options: &DitherOptions,
    steps: f32,
) -> Rgba {
    let toned = options.tone.apply_rgba(color);
    if options.mode == DitherMode::None {
        return toned;
    }
    let strength = clamp_unit(options.strength);
    if strength <= 0.0 {
        return toned;
    }
    let threshold = bayer_threshold(options.mode, x, y);
    let quantize = |channel: f32| {
        let q = ((channel * steps + threshold).round() / steps).clamp(0.0, 1.0);
        clamp_unit(channel + (q - channel) * strength)
    };
    Rgba::new(
        quantize(toned.r),
        quantize(toned.g),
        quantize(toned.b),
        toned.a,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_4x4_and_8x8_matrices_are_strictly_balanced_and_periodic() {
        for (mode, side) in [(DitherMode::Bayer4x4, 4u32), (DitherMode::Bayer8x8, 8u32)] {
            let total = (side * side) as usize;
            let mut values = Vec::with_capacity(total);
            let mut sum = 0.0_f64;

            for y in 0..side {
                for x in 0..side {
                    let t = bayer_threshold(mode, x, y);
                    assert!(
                        t > -0.5 && t < 0.5,
                        "{mode:?} threshold at ({x}, {y}) = {t} must lie strictly in (-0.5, 0.5)"
                    );
                    values.push(t);
                    sum += f64::from(t);

                    // Verify periodicity across multiple tiles and large coordinates.
                    for offset in [side, side * 3, side * 1_000_000] {
                        let tx = bayer_threshold(mode, x + offset, y);
                        let ty = bayer_threshold(mode, x, y + offset);
                        let txy = bayer_threshold(mode, x + offset, y + offset);
                        assert_eq!(
                            tx.to_bits(),
                            t.to_bits(),
                            "{mode:?} must repeat every {side} pixels in x"
                        );
                        assert_eq!(
                            ty.to_bits(),
                            t.to_bits(),
                            "{mode:?} must repeat every {side} pixels in y"
                        );
                        assert_eq!(
                            txy.to_bits(),
                            t.to_bits(),
                            "{mode:?} must repeat every {side} pixels in x and y"
                        );
                    }
                }
            }

            assert!(
                sum.abs() < 1e-9,
                "{mode:?} threshold sum must be 0.0 for zero mean, got {sum}"
            );

            values.sort_by(f32::total_cmp);
            for (k, &actual) in values.iter().enumerate() {
                let expected = (k as f32 + 0.5) / total as f32 - 0.5;
                assert!(
                    (actual - expected).abs() < 1e-7,
                    "{mode:?} sorted slot {k}: expected {expected}, got {actual}"
                );
            }
        }

        // Negative control: DitherMode::None is exact zero everywhere, unlike Bayer matrices.
        for y in 0..8u32 {
            for x in 0..8u32 {
                let none_t = bayer_threshold(DitherMode::None, x, y);
                assert_eq!(
                    none_t.to_bits(),
                    0.0_f32.to_bits(),
                    "DitherMode::None must always return 0.0 at ({x}, {y})"
                );
                assert!(
                    bayer_threshold(DitherMode::Bayer4x4, x, y).abs() > 0.0,
                    "Bayer4x4 threshold must be non-zero at ({x}, {y})"
                );
                assert!(
                    bayer_threshold(DitherMode::Bayer8x8, x, y).abs() > 0.0,
                    "Bayer8x8 threshold must be non-zero at ({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn tone_prep_identity_shaping_and_non_finite_safety() {
        let identity = TonePrep::default();
        assert_eq!(identity, TonePrep::identity());

        for sample in [0.0_f32, 0.1, 0.25, 0.5, 0.75, 0.9, 1.0] {
            assert_eq!(
                identity.apply_channel(sample).to_bits(),
                sample.to_bits(),
                "identity TonePrep must preserve {sample}"
            );
        }
        let rgba = Rgba::new(0.25, 0.5, 0.75, 0.4);
        let applied = identity.apply_rgba(rgba);
        assert_eq!(applied.r.to_bits(), rgba.r.to_bits());
        assert_eq!(applied.g.to_bits(), rgba.g.to_bits());
        assert_eq!(applied.b.to_bits(), rgba.b.to_bits());
        assert_eq!(applied.a.to_bits(), rgba.a.to_bits());

        // Contrast shaping around midpoint 0.5 (negative control: identity leaves 0.25/0.75 intact).
        let high_contrast = TonePrep::identity().with_contrast(2.0);
        assert!(
            (high_contrast.apply_channel(0.5) - 0.5).abs() < 1e-6,
            "contrast 2.0 must keep midpoint 0.5 fixed"
        );
        assert!(
            high_contrast.apply_channel(0.25).abs() < 1e-6,
            "contrast 2.0 must map 0.25 to 0.0"
        );
        assert!(
            (high_contrast.apply_channel(0.75) - 1.0).abs() < 1e-6,
            "contrast 2.0 must map 0.75 to 1.0"
        );
        assert!(
            (identity.apply_channel(0.25) - 0.25).abs() < 1e-6,
            "negative control: identity must not crush 0.25"
        );

        // Gamma shaping: >1 lifts midtones, <1 darkens midtones.
        let bright_gamma = TonePrep::identity().with_gamma(2.0);
        let dark_gamma = TonePrep::identity().with_gamma(0.5);
        assert!(
            (bright_gamma.apply_channel(0.25) - 0.5).abs() < 1e-5,
            "gamma 2.0 must lift 0.25 to 0.5"
        );
        assert!(
            (dark_gamma.apply_channel(0.5) - 0.25).abs() < 1e-5,
            "gamma 0.5 must darken 0.5 to 0.25"
        );

        // Exposure and black/white point remapping.
        let plus_one_ev = TonePrep::identity().with_exposure(1.0);
        assert!(
            (plus_one_ev.apply_channel(0.25) - 0.5).abs() < 1e-6,
            "+1 EV exposure must double 0.25 to 0.5"
        );
        let stretched = TonePrep::identity()
            .with_black_point(0.2)
            .with_white_point(0.8);
        assert!(
            stretched.apply_channel(0.2).abs() < 1e-6,
            "black_point 0.2 must map to 0.0"
        );
        assert!(
            (stretched.apply_channel(0.5) - 0.5).abs() < 1e-6,
            "midpoint 0.5 inside [0.2, 0.8] must stay 0.5"
        );
        assert!(
            (stretched.apply_channel(0.8) - 1.0).abs() < 1e-6,
            "white_point 0.8 must map to 1.0"
        );

        // Non-finite inputs, zero/negative gamma, and inverted black/white windows never panic.
        let zero_gamma = TonePrep::identity().with_gamma(0.0);
        assert!(
            zero_gamma.apply_channel(0.0).abs() < 1e-6,
            "zero gamma must keep black at 0.0"
        );
        assert!(
            (zero_gamma.apply_channel(0.5) - 0.5).abs() < 1e-6,
            "zero gamma must fall back to identity on midtones"
        );

        let pathological = [
            zero_gamma,
            TonePrep::identity().with_gamma(-2.0),
            TonePrep::identity().with_gamma(f32::NAN),
            TonePrep::identity().with_gamma(f32::INFINITY),
            TonePrep::identity().with_gamma(1e-40),
            TonePrep::identity()
                .with_exposure(f32::NAN)
                .with_contrast(f32::INFINITY)
                .with_black_point(f32::NAN)
                .with_white_point(f32::NEG_INFINITY),
            TonePrep::identity()
                .with_exposure(f32::INFINITY)
                .with_contrast(f32::NEG_INFINITY)
                .with_black_point(0.8)
                .with_white_point(0.2),
            TonePrep::identity()
                .with_black_point(0.5)
                .with_white_point(0.5),
        ];
        let inputs = [
            f32::NAN,
            f32::NEG_INFINITY,
            f32::INFINITY,
            -1.0,
            0.0,
            0.5,
            1.0,
            2.0,
        ];
        for tone in pathological {
            for sample in inputs {
                let out = tone.apply_channel(sample);
                assert!(
                    out.is_finite() && (0.0..=1.0).contains(&out),
                    "apply_channel must stay finite in 0..=1 for {tone:?} on {sample}, got {out}"
                );
            }
            let out_rgba = tone.apply_rgba(Rgba::new(
                f32::NAN,
                f32::INFINITY,
                f32::NEG_INFINITY,
                f32::NAN,
            ));
            for ch in [out_rgba.r, out_rgba.g, out_rgba.b, out_rgba.a] {
                assert!(
                    ch.is_finite() && (0.0..=1.0).contains(&ch),
                    "apply_rgba channel must stay finite in 0..=1, got {ch}"
                );
            }
        }
    }

    #[test]
    fn dither_options_defaults_and_strength_bounds() {
        let default_opts = DitherOptions::default();
        assert_eq!(default_opts.mode, DitherMode::None);
        assert!(
            (default_opts.strength - 1.0).abs() < 1e-6,
            "default dither strength must be 1.0"
        );
        assert_eq!(default_opts.tone, TonePrep::identity());
        assert_eq!(
            default_opts.threshold_offset(3, 5).to_bits(),
            0.0_f32.to_bits(),
            "default DitherOptions offset must be 0.0"
        );

        let full = DitherOptions::new(DitherMode::Bayer4x4);
        let half = full.with_strength(0.5);
        assert!(
            (half.threshold_offset(1, 2) - full.threshold_offset(1, 2) * 0.5).abs() < 1e-6,
            "half strength must halve Bayer offset"
        );

        // Negative controls: zero, negative, and NaN strengths produce zero offset;
        // infinite strength clamps to full scale inside (-0.5, 0.5).
        for zeroed in [
            full.with_strength(0.0),
            full.with_strength(-0.5),
            full.with_strength(f32::NAN),
        ] {
            assert_eq!(
                zeroed.threshold_offset(1, 2).to_bits(),
                0.0_f32.to_bits(),
                "non-positive or NaN strength must yield 0.0 offset"
            );
        }
        let inf_offset = full.with_strength(f32::INFINITY).threshold_offset(1, 2);
        assert!(
            inf_offset.is_finite() && (inf_offset - full.threshold_offset(1, 2)).abs() < 1e-6,
            "infinite strength must clamp to 1.0 scale"
        );
    }
}
