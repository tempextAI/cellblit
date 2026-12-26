use super::{RgbTriplet, Rgba};
use std::fmt;

impl Rgba {
    /// Fully transparent black.
    pub const TRANSPARENT: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };

    /// Opaque black.
    pub const BLACK: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    /// Opaque white.
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    /// Opaque red.
    pub const RED: Self = Self {
        r: 1.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    /// Opaque green.
    pub const GREEN: Self = Self {
        r: 0.0,
        g: 1.0,
        b: 0.0,
        a: 1.0,
    };

    /// Opaque blue.
    pub const BLUE: Self = Self {
        r: 0.0,
        g: 0.0,
        b: 1.0,
        a: 1.0,
    };

    /// Create a new RGBA color from f32 components.
    #[must_use]
    pub const fn new(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Create an opaque color from f32 RGB components.
    #[must_use]
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// Create an opaque color from u8 RGB components.
    ///
    /// `const`, so colours can live in `const` tables
    ///.
    #[must_use]
    pub const fn from_rgb_u8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: 1.0,
        }
    }

    /// Create an opaque color from a `0xRRGGBB` literal, in `const` context.
    ///
    /// The compile-time twin of [`from_hex`](Self::from_hex): a literal
    /// cannot fail to parse, so there is no `Option` and nothing to unwrap.
    /// Bits above the low 24 are ignored.
    ///
    /// ```
    /// use cellblit::Rgba;
    /// const INK: Rgba = Rgba::from_rgb_hex(0x0D1117);
    /// assert_eq!(Rgba::from_hex("#0D1117"), Some(INK));
    /// assert_eq!(INK.to_rgb_u8(), (0x0D, 0x11, 0x17));
    /// ```
    #[must_use]
    pub const fn from_rgb_hex(hex: u32) -> Self {
        Self::from_rgb_u8(
            ((hex >> 16) & 0xFF) as u8,
            ((hex >> 8) & 0xFF) as u8,
            (hex & 0xFF) as u8,
        )
    }

    /// Create a color from u8 RGBA components, in `const` context.
    #[must_use]
    pub const fn from_rgba_u8(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a: a as f32 / 255.0,
        }
    }

    /// Create a color with JavaScript OpenTUI's `RGBA.fromValues` semantics.
    ///
    /// JavaScript numbers are `f64`. Each finite channel is clamped to
    /// `0.0..=1.0`, rounded to eight bits, and normalized back to a float;
    /// non-finite channels become zero. Use [`Rgba::new`] when full `f32`
    /// precision is desired instead.
    #[must_use]
    pub fn from_values_js(r: f64, g: f64, b: f64, a: f64) -> Self {
        fn quantize(value: f64) -> u8 {
            if value.is_finite() {
                (value.clamp(0.0, 1.0) * 255.0).round() as u8
            } else {
                0
            }
        }

        Self::from_rgba_u8(quantize(r), quantize(g), quantize(b), quantize(a))
    }

    /// Parse a hex color string (e.g., "#FF0000" or "FF0000").
    ///
    /// Supports 3-char (`#RGB`), 4-char (`#RGBA`), 6-char (`#RRGGBB`),
    /// and 8-char (`#RRGGBBAA`) formats.
    #[must_use]
    pub fn from_hex(hex: &str) -> Option<Self> {
        // M3: validate ASCII before byte-index slicing
        if !hex.is_ascii() {
            return None;
        }
        let hex = hex.strip_prefix('#').unwrap_or(hex);
        // `u8::from_str_radix` accepts a leading `+`, so "+f" would read as 15.
        // Upstream `hexToRgb` accepts hex digits only.
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }

        match hex.len() {
            3 => {
                // #RGB -> #RRGGBB
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                Some(Self::from_rgb_u8(r * 17, g * 17, b * 17))
            }
            4 => {
                // #RGBA -> #RRGGBBAA
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                let a = u8::from_str_radix(&hex[3..4], 16).ok()?;
                Some(Self::from_rgba_u8(r * 17, g * 17, b * 17, a * 17))
            }
            6 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                Some(Self::from_rgb_u8(r, g, b))
            }
            8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                Some(Self::from_rgba_u8(r, g, b, a))
            }
            _ => None,
        }
    }

    /// Parse a hex color with JavaScript OpenTUI's `RGBA.fromHex` fallback.
    ///
    /// The accepted 3/4/6/8-digit forms are identical to [`Rgba::from_hex`],
    /// but malformed input logs a warning and returns opaque magenta instead of
    /// `None`. The warning uses `tracing` rather than writing directly to stderr,
    /// so the host controls whether and where diagnostics are emitted.
    #[must_use]
    pub fn from_hex_js(hex: &str) -> Self {
        Self::from_hex(hex).unwrap_or_else(|| {
            let stripped = hex.strip_prefix('#').unwrap_or(hex);
            let short: Vec<char> = stripped.chars().take(5).collect();
            let preview = match short.len() {
                3 | 4 => short.into_iter().flat_map(|ch| [ch, ch]).collect(),
                _ => {
                    let mut chars = stripped.chars();
                    let mut preview: String = chars.by_ref().take(128).collect();
                    if chars.next().is_some() {
                        preview.push_str("...");
                    }
                    preview
                }
            };
            tracing::warn!(
                hex = ?preview,
                "invalid hex color; defaulting to magenta"
            );
            Self::from_rgb_u8(255, 0, 255)
        })
    }

    /// Create a color from HSV values.
    ///
    /// - h: Hue in degrees [0, 360)
    /// - s: Saturation [0, 1]
    /// - v: Value [0, 1]
    #[must_use]
    #[allow(clippy::many_single_char_names)]
    pub fn from_hsv(h: f32, s: f32, v: f32) -> Self {
        if s <= 0.0 {
            return Self::rgb(v, v, v);
        }

        let h = h.rem_euclid(360.0);
        let h = h / 60.0;
        let i = h.floor() as i32;
        let f = h - i as f32;
        let p = v * (1.0 - s);
        let q = v * s.mul_add(-f, 1.0);
        let t = v * s.mul_add(f - 1.0, 1.0);

        match i {
            0 => Self::rgb(v, t, p),
            1 => Self::rgb(q, v, p),
            2 => Self::rgb(p, v, t),
            3 => Self::rgb(p, q, v),
            4 => Self::rgb(t, p, v),
            _ => Self::rgb(v, p, q),
        }
    }

    /// Upstream OpenTUI's `hsvToRgb`, with JavaScript number semantics.
    ///
    /// `h` is in degrees, and `s` and `v` are fractions. The sector is
    /// `floor(h / 60) % 6`, and JavaScript's `%` keeps the sign of `h`.
    /// Unlike [`Rgba::from_hsv`], the hue does not wrap: a negative sector, a
    /// NaN hue, or an infinite hue matches no case of upstream's `switch` and
    /// gives opaque black. The channels then pass through
    /// [`Rgba::from_values_js`], so they are clamped to `0.0..=1.0` and rounded
    /// to eight bits.
    #[must_use]
    pub fn from_hsv_js(h: f64, s: f64, v: f64) -> Self {
        // JavaScript rounds every product, so avoid fused multiply-add here.
        let sector = (h / 60.0).floor();
        let f = h / 60.0 - sector;
        let p = v * (1.0 - s);
        let q = v * (1.0 - f * s);
        let t = v * (1.0 - (1.0 - f) * s);
        // A finite sector modulo 6 is an integer in -5..=5, or -0.0, which
        // upstream's `case 0` matches.
        let index = sector % 6.0;
        let (r, g, b) = if index.is_finite() && index >= 0.0 {
            match index as u8 {
                0 => (v, t, p),
                1 => (q, v, p),
                2 => (p, v, t),
                3 => (p, q, v),
                4 => (t, p, v),
                _ => (v, p, q),
            }
        } else {
            (0.0, 0.0, 0.0)
        };
        Self::from_values_js(r, g, b, 1.0)
    }

    /// Upstream OpenTUI's `RGBA.toString()`: `rgba(r, g, b, a)`, with each
    /// channel written as JavaScript's `toFixed(2)` writes it.
    ///
    /// Each channel is rounded to eight bits, as upstream stores it, and then
    /// divided by 255. No 8-bit value lies halfway between two hundredths, so
    /// Rust's formatting gives the same digits as `toFixed`. The
    /// [`Display`](fmt::Display) form stays `#RRGGBB`.
    ///
    /// ```
    /// use cellblit::Rgba;
    /// assert_eq!(
    ///     Rgba::from_rgba_u8(255, 128, 0, 255).to_string_js(),
    ///     "rgba(1.00, 0.50, 0.00, 1.00)"
    /// );
    /// ```
    #[must_use]
    pub fn to_string_js(self) -> String {
        let (r, g, b, a) = self.to_rgba_u8();
        let channel = |byte: u8| f64::from(byte) / 255.0;
        format!(
            "rgba({:.2}, {:.2}, {:.2}, {:.2})",
            channel(r),
            channel(g),
            channel(b),
            channel(a)
        )
    }

    /// Blend this color over another using standard alpha compositing (Porter-Duff "over").
    ///
    /// `self` is the foreground (on top), `other` is the background.
    #[must_use]
    pub fn blend_over(self, other: Self) -> Self {
        // Epsilon for numerical stability - values below this threshold are
        // considered effectively zero to prevent division instability
        const ALPHA_EPSILON: f32 = 1e-6;

        if self.a >= 1.0 {
            return self;
        }
        if self.a <= 0.0 {
            return other;
        }
        if other.a <= 0.0 {
            return self;
        }

        let self_a = self.a;
        let other_weight = other.a * (1.0 - self_a);
        let out_a = self_a + other_weight;

        // Use epsilon threshold to prevent numerical instability from division
        // by very small numbers which could amplify floating-point errors
        if out_a <= ALPHA_EPSILON {
            return Self::TRANSPARENT;
        }

        let inv_out_a = 1.0 / out_a;

        Self {
            r: (other.r * other_weight).mul_add(inv_out_a, self.r * self_a * inv_out_a),
            g: (other.g * other_weight).mul_add(inv_out_a, self.g * self_a * inv_out_a),
            b: (other.b * other_weight).mul_add(inv_out_a, self.b * self_a * inv_out_a),
            a: out_a,
        }
    }

    /// Return a new color with the specified alpha value.
    #[must_use]
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self {
            r: self.r,
            g: self.g,
            b: self.b,
            a: alpha,
        }
    }

    /// Multiply this color's alpha by the given factor.
    #[must_use]
    pub fn multiply_alpha(self, factor: f32) -> Self {
        // L4: guard against NaN propagation from callers
        debug_assert!(!factor.is_nan(), "multiply_alpha called with NaN factor");
        self.with_alpha(self.a * factor)
    }

    /// Convert to u8 RGB tuple, clamping values to [0, 255].
    #[must_use]
    pub fn to_rgb_u8(self) -> RgbTriplet {
        let to_u8 = |value: f32| (value * 255.0).round().clamp(0.0, 255.0) as u8;
        (to_u8(self.r), to_u8(self.g), to_u8(self.b))
    }

    /// Convert to u8 RGBA tuple, clamping values to [0, 255].
    #[must_use]
    pub fn to_rgba_u8(self) -> (u8, u8, u8, u8) {
        let (r, g, b) = self.to_rgb_u8();
        let a = (self.a * 255.0).round().clamp(0.0, 255.0) as u8;
        (r, g, b, a)
    }

    /// Check if this color is fully transparent.
    #[must_use]
    pub fn is_transparent(self) -> bool {
        self.a <= 0.0
    }

    /// Check if this color is fully opaque.
    #[must_use]
    pub fn is_opaque(self) -> bool {
        self.a >= 1.0
    }

    /// Convert to packed u64 for fast integer comparison.
    ///
    /// This packs all 4 f32 components into a single u128 by reinterpreting
    /// their bit patterns. This allows fast cell comparison during diff
    /// detection by comparing integers instead of floating-point.
    ///
    /// Note: This is for comparison purposes only, not for serialization.
    /// NaN values will compare as different even if logically equivalent.
    #[inline]
    #[must_use]
    pub const fn to_bits(self) -> u128 {
        let r = self.r.to_bits() as u128;
        let g = self.g.to_bits() as u128;
        let b = self.b.to_bits() as u128;
        let a = self.a.to_bits() as u128;
        r | (g << 32) | (b << 64) | (a << 96)
    }

    /// Fast bitwise equality check.
    ///
    /// This is faster than float comparison for cell diffing
    /// because it uses integer operations instead of floating-point.
    #[inline]
    #[must_use]
    pub const fn bits_eq(self, other: Self) -> bool {
        self.to_bits() == other.to_bits()
    }

    /// Calculate luminance (perceived brightness).
    ///
    /// Uses the standard luminance formula: 0.299*R + 0.587*G + 0.114*B
    /// This matches the ITU-R BT.601 standard for luminance.
    #[must_use]
    pub fn luminance(self) -> f32 {
        0.299 * self.r + 0.587 * self.g + 0.114 * self.b
    }

    /// Convert to OKLab as `[L, a, b]`, ignoring alpha.
    ///
    /// sRGB is decoded to linear light, then mapped through Björn Ottosson's
    /// published OKLab matrices. Distances in OKLab track perceived colour
    /// difference, which the block encoder uses to rank splits.
    #[must_use]
    pub(crate) fn to_oklab(self) -> [f32; 3] {
        let lin = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        let (r, g, b) = (lin(self.r), lin(self.g), lin(self.b));
        let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_99 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        [
            0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
            0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
        ]
    }

    /// Linearly interpolate between two colors.
    #[must_use]
    pub fn lerp(self, other: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        Self {
            r: (other.r - self.r).mul_add(t, self.r),
            g: (other.g - self.g).mul_add(t, self.g),
            b: (other.b - self.b).mul_add(t, self.b),
            a: (other.a - self.a).mul_add(t, self.a),
        }
    }

    /// Convert to nearest 256-color palette index.
    ///
    /// This is the fallback for terminals without truecolor. A 256-color
    /// terminal offers two regions: the 6x6x6 color cube (16-231) and the
    /// 24-step gray ramp (232-255). Both candidates are computed and the
    /// nearer one wins by squared RGB distance, so a color sitting on a cube
    /// value is not pushed onto the coarser ramp, nor a near-neutral color
    /// onto the coarser cube. Ties go to the ramp, the finer of the two
    /// scales for near-neutral colors.
    ///
    /// Indices 0-15 are never produced: those are the terminal's themeable
    /// colors, and [`Rgba::ansi_16_exact`] is how they are kept.
    #[must_use]
    pub fn to_256_color(self) -> u8 {
        let (r, g, b) = self.to_rgb_u8();
        let (cube_index, cube_dist) = Self::nearest_cube(r, g, b);
        let (gray_index, gray_dist) = Self::nearest_gray(r, g, b);
        if gray_dist <= cube_dist {
            gray_index
        } else {
            cube_index
        }
    }

    /// The ANSI-16 palette index this color is exactly, if it is one.
    ///
    /// A color that came from one of the 16 named terminal colors should go
    /// back out as SGR 30-37 / 90-97 rather than as RGB, so the user's
    /// terminal theme applies instead of our fixed approximations (upstream
    /// #852). [`Rgba`] stores channels only, so the origin is recovered by an
    /// exact match against the palette [`Rgba::from_16_color`] produces — a
    /// round trip, not a stored tag. A faded (non-opaque) color no longer is
    /// the named color and returns `None`.
    #[must_use]
    pub fn ansi_16_exact(self) -> Option<u8> {
        if self.a < 1.0 {
            return None;
        }
        let rgb = self.to_rgb_u8();
        (0..16u8).find(|&index| Self::from_16_color(index).to_rgb_u8() == rgb)
    }

    /// Nearest 6x6x6 cube entry: `(palette index, squared RGB distance)`.
    fn nearest_cube(r: u8, g: u8, b: u8) -> (u8, u32) {
        const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let ri = Self::nearest_cube_index(r);
        let gi = Self::nearest_cube_index(g);
        let bi = Self::nearest_cube_index(b);
        let dist = squared_distance(
            (r, g, b),
            (CUBE[ri as usize], CUBE[gi as usize], CUBE[bi as usize]),
        );
        (16 + 36 * ri + 6 * gi + bi, dist)
    }

    /// Nearest gray-ramp entry: `(palette index, squared RGB distance)`.
    ///
    /// The ramp holds 24 levels at 8, 18, ..., 238, so the level nearest the
    /// rounded channel mean is the best the ramp can do; the distance is
    /// measured against the real color, which is what makes a colorful input
    /// lose to the cube.
    fn nearest_gray(r: u8, g: u8, b: u8) -> (u8, u32) {
        let sum = u16::from(r) + u16::from(g) + u16::from(b);
        // Round the mean to the nearest integer without floating point.
        let mean = u8::try_from((sum * 2 + 3) / 6).unwrap_or(u8::MAX);
        // Level boundaries sit at 13 + 10*i, so (mean - 3) / 10 selects them.
        let level = (mean.saturating_sub(3) / 10).min(23);
        let value = 8 + level * 10;
        (
            232 + level,
            squared_distance((r, g, b), (value, value, value)),
        )
    }

    /// Find the nearest index in the 6x6x6 cube for a component value.
    ///
    /// Uses a lookup table for O(1) mapping instead of linear search.
    /// The cube values are [0, 95, 135, 175, 215, 255] with boundaries
    /// at midpoints: 48, 115, 155, 195, 235.
    #[inline]
    fn nearest_cube_index(val: u8) -> u8 {
        // Boundaries between cube values (midpoints)
        // 0-47→0, 48-114→1, 115-154→2, 155-194→3, 195-234→4, 235-255→5
        if val < 48 {
            0
        } else if val < 115 {
            1
        } else if val < 155 {
            2
        } else if val < 195 {
            3
        } else if val < 235 {
            4
        } else {
            5
        }
    }

    /// Convert to nearest 16-color (basic ANSI) palette index.
    ///
    /// Returns a value 0-15 for the standard ANSI colors:
    /// 0-7: black, red, green, yellow, blue, magenta, cyan, white (normal)
    /// 8-15: bright versions of the above
    #[must_use]
    pub fn to_16_color(self) -> u8 {
        let (r, g, b) = self.to_rgb_u8();
        let r = i32::from(r);
        let g = i32::from(g);
        let b = i32::from(b);

        // Standard ANSI palette (approximate values)
        #[rustfmt::skip]
        const PALETTE: [(i32, i32, i32); 16] = [
            (0, 0, 0),       // 0 Black
            (128, 0, 0),     // 1 Red
            (0, 128, 0),     // 2 Green
            (128, 128, 0),   // 3 Yellow
            (0, 0, 128),     // 4 Blue
            (128, 0, 128),   // 5 Magenta
            (0, 128, 128),   // 6 Cyan
            (192, 192, 192), // 7 White
            (128, 128, 128), // 8 Bright Black
            (255, 0, 0),     // 9 Bright Red
            (0, 255, 0),     // 10 Bright Green
            (255, 255, 0),   // 11 Bright Yellow
            (0, 0, 255),     // 12 Bright Blue
            (255, 0, 255),   // 13 Bright Magenta
            (0, 255, 255),   // 14 Bright Cyan
            (255, 255, 255), // 15 Bright White
        ];

        let mut best_idx = 0;
        let mut min_dist = i32::MAX;

        for (i, &(pr, pg, pb)) in PALETTE.iter().enumerate() {
            let dr = r - pr;
            let dg = g - pg;
            let db = b - pb;
            // Squared Euclidean distance
            let dist = dr * dr + dg * dg + db * db;

            if dist < min_dist {
                min_dist = dist;
                best_idx = i;
            }
        }

        best_idx as u8
    }

    /// Create an Rgba from a 256-color palette index.
    #[must_use]
    pub fn from_256_color(index: u8) -> Self {
        match index {
            // Standard 16 colors (approximations)
            0 => Self::from_rgb_u8(0, 0, 0),        // Black
            1 => Self::from_rgb_u8(128, 0, 0),      // Red
            2 => Self::from_rgb_u8(0, 128, 0),      // Green
            3 => Self::from_rgb_u8(128, 128, 0),    // Yellow
            4 => Self::from_rgb_u8(0, 0, 128),      // Blue
            5 => Self::from_rgb_u8(128, 0, 128),    // Magenta
            6 => Self::from_rgb_u8(0, 128, 128),    // Cyan
            7 => Self::from_rgb_u8(192, 192, 192),  // White
            8 => Self::from_rgb_u8(128, 128, 128),  // Bright Black (Gray)
            9 => Self::from_rgb_u8(255, 0, 0),      // Bright Red
            10 => Self::from_rgb_u8(0, 255, 0),     // Bright Green
            11 => Self::from_rgb_u8(255, 255, 0),   // Bright Yellow
            12 => Self::from_rgb_u8(0, 0, 255),     // Bright Blue
            13 => Self::from_rgb_u8(255, 0, 255),   // Bright Magenta
            14 => Self::from_rgb_u8(0, 255, 255),   // Bright Cyan
            15 => Self::from_rgb_u8(255, 255, 255), // Bright White
            // 6x6x6 color cube (16-231)
            16..=231 => {
                let idx = index - 16;
                let r = (idx / 36) % 6;
                let g = (idx / 6) % 6;
                let b = idx % 6;
                let cube_values: [u8; 6] = [0, 95, 135, 175, 215, 255];
                Self::from_rgb_u8(
                    cube_values[r as usize],
                    cube_values[g as usize],
                    cube_values[b as usize],
                )
            }
            // Grayscale ramp (232-255)
            232..=255 => {
                let gray = 8 + (index - 232) * 10;
                Self::from_rgb_u8(gray, gray, gray)
            }
        }
    }

    /// Create an Rgba from a 16-color (basic ANSI) palette index.
    #[must_use]
    pub fn from_16_color(index: u8) -> Self {
        Self::from_256_color(index & 0x0F)
    }

    /// Hash the four IEEE-754 channel bit patterns, normalizing `-0.0` to `+0.0`.
    pub(crate) fn hash_bits<H: std::hash::Hasher>(&self, state: &mut H) {
        let Self { r, g, b, a } = *self;
        for channel in [r, g, b, a] {
            let bits = if channel == 0.0 {
                0.0_f32.to_bits()
            } else {
                channel.to_bits()
            };
            state.write_u32(bits);
        }
    }
}

/// Squared RGB distance between two 8-bit colors, used to pick the nearer of
/// two palette candidates.
fn squared_distance(a: (u8, u8, u8), b: (u8, u8, u8)) -> u32 {
    let channel = |x: u8, y: u8| {
        let d = u32::from(x.abs_diff(y));
        d * d
    };
    channel(a.0, b.0) + channel(a.1, b.1) + channel(a.2, b.2)
}

impl fmt::Display for Rgba {
    #[allow(clippy::many_single_char_names)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Use round() to match to_rgb_u8() for consistent hex output
        let to_hex_u8 = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        let r = to_hex_u8(self.r);
        let g = to_hex_u8(self.g);
        let b = to_hex_u8(self.b);
        if self.a >= 1.0 {
            write!(f, "#{r:02X}{g:02X}{b:02X}")
        } else {
            let a = to_hex_u8(self.a);
            write!(f, "#{r:02X}{g:02X}{b:02X}{a:02X}")
        }
    }
}
