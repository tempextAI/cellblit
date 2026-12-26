use super::Rgba;
use proptest::prelude::*;

/// Strategy to generate valid RGBA colors with f32 in [0, 1].
fn rgba_strategy() -> impl Strategy<Value = Rgba> {
    (0.0f32..=1.0, 0.0f32..=1.0, 0.0f32..=1.0, 0.0f32..=1.0)
        .prop_map(|(r, g, b, a)| Rgba::new(r, g, b, a))
}

/// Strategy to generate u8 RGB values.
fn rgb_u8_strategy() -> impl Strategy<Value = (u8, u8, u8)> {
    (any::<u8>(), any::<u8>(), any::<u8>())
}

proptest! {
    /// Blending opaque color over anything returns the opaque color.
    #[test]
    fn blend_opaque_is_identity(fg in rgba_strategy(), bg in rgba_strategy()) {
        let opaque_fg = fg.with_alpha(1.0);
        let result = opaque_fg.blend_over(bg);
        prop_assert!((result.r - opaque_fg.r).abs() < 1e-6);
        prop_assert!((result.g - opaque_fg.g).abs() < 1e-6);
        prop_assert!((result.b - opaque_fg.b).abs() < 1e-6);
        prop_assert!((result.a - 1.0).abs() < 1e-6);
    }

    /// Blending transparent color over anything returns the background.
    #[test]
    fn blend_transparent_is_background(bg in rgba_strategy()) {
        let result = Rgba::TRANSPARENT.blend_over(bg);
        prop_assert!((result.r - bg.r).abs() < 1e-6);
        prop_assert!((result.g - bg.g).abs() < 1e-6);
        prop_assert!((result.b - bg.b).abs() < 1e-6);
        prop_assert!((result.a - bg.a).abs() < 1e-6);
    }

    /// lerp(0) returns self, lerp(1) returns other.
    #[test]
    fn lerp_endpoints(a in rgba_strategy(), b in rgba_strategy()) {
        let at_0 = a.lerp(b, 0.0);
        let at_1 = a.lerp(b, 1.0);

        prop_assert!((at_0.r - a.r).abs() < 1e-6);
        prop_assert!((at_0.g - a.g).abs() < 1e-6);
        prop_assert!((at_0.b - a.b).abs() < 1e-6);
        prop_assert!((at_0.a - a.a).abs() < 1e-6);

        prop_assert!((at_1.r - b.r).abs() < 1e-6);
        prop_assert!((at_1.g - b.g).abs() < 1e-6);
        prop_assert!((at_1.b - b.b).abs() < 1e-6);
        prop_assert!((at_1.a - b.a).abs() < 1e-6);
    }

    /// lerp(0.5) is the midpoint.
    #[test]
    fn lerp_midpoint(a in rgba_strategy(), b in rgba_strategy()) {
        let mid = a.lerp(b, 0.5);
        let expected_r = f32::midpoint(a.r, b.r);
        let expected_g = f32::midpoint(a.g, b.g);
        let expected_b = f32::midpoint(a.b, b.b);
        let expected_a = f32::midpoint(a.a, b.a);

        prop_assert!((mid.r - expected_r).abs() < 1e-5);
        prop_assert!((mid.g - expected_g).abs() < 1e-5);
        prop_assert!((mid.b - expected_b).abs() < 1e-5);
        prop_assert!((mid.a - expected_a).abs() < 1e-5);
    }

    /// u8 RGB round-trip preserves values.
    #[test]
    fn rgb_u8_roundtrip((r, g, b) in rgb_u8_strategy()) {
        let color = Rgba::from_rgb_u8(r, g, b);
        let (r2, g2, b2) = color.to_rgb_u8();
        prop_assert_eq!(r, r2);
        prop_assert_eq!(g, g2);
        prop_assert_eq!(b, b2);
    }

    /// blend_over result alpha is in [0, 1].
    #[test]
    fn blend_alpha_in_range(fg in rgba_strategy(), bg in rgba_strategy()) {
        let result = fg.blend_over(bg);
        prop_assert!(result.a >= 0.0);
        prop_assert!(result.a <= 1.0 + 1e-6);
    }

    /// with_alpha preserves RGB.
    #[test]
    fn with_alpha_preserves_rgb(color in rgba_strategy(), new_alpha in 0.0f32..=1.0) {
        let modified = color.with_alpha(new_alpha);
        prop_assert!((modified.r - color.r).abs() < 1e-6);
        prop_assert!((modified.g - color.g).abs() < 1e-6);
        prop_assert!((modified.b - color.b).abs() < 1e-6);
        prop_assert!((modified.a - new_alpha).abs() < 1e-6);
    }

    /// multiply_alpha(1.0) is identity.
    #[test]
    fn multiply_alpha_identity(color in rgba_strategy()) {
        let result = color.multiply_alpha(1.0);
        prop_assert!((result.a - color.a).abs() < 1e-6);
    }

    /// to_256_color always produces valid index (0-255).
    #[test]
    fn to_256_color_valid_range(color in rgba_strategy()) {
        let idx = color.to_256_color();
        // Valid range is 16-255 (skips first 16 standard colors for cube/gray)
        prop_assert!(idx >= 16);
    }

    /// to_16_color always produces valid index (0-15).
    #[test]
    fn to_16_color_valid_range(color in rgba_strategy()) {
        let idx = color.to_16_color();
        prop_assert!(idx < 16);
    }

    /// HSV conversion produces valid RGB values in [0, 1].
    #[test]
    fn hsv_produces_valid_rgb(
        h in -720.0f32..=720.0f32,
        s in 0.0f32..=1.0f32,
        v in 0.0f32..=1.0f32
    ) {
        let rgb = Rgba::from_hsv(h, s, v);
        prop_assert!(rgb.r >= 0.0 && rgb.r <= 1.0, "R out of range: {}", rgb.r);
        prop_assert!(rgb.g >= 0.0 && rgb.g <= 1.0, "G out of range: {}", rgb.g);
        prop_assert!(rgb.b >= 0.0 && rgb.b <= 1.0, "B out of range: {}", rgb.b);
    }

    /// HSV hue is periodic with period 360.
    #[test]
    fn hsv_hue_periodicity(
        h in 0.0f32..=360.0f32,
        s in 0.0f32..=1.0f32,
        v in 0.0f32..=1.0f32
    ) {
        let c1 = Rgba::from_hsv(h, s, v);
        let c2 = Rgba::from_hsv(h + 360.0, s, v);
        prop_assert!((c1.r - c2.r).abs() < 1e-5, "R mismatch at hue {h}");
        prop_assert!((c1.g - c2.g).abs() < 1e-5, "G mismatch at hue {h}");
        prop_assert!((c1.b - c2.b).abs() < 1e-5, "B mismatch at hue {h}");
    }

    /// HSV negative hue wraps correctly.
    #[test]
    fn hsv_negative_hue_wrap(
        h in 0.0f32..=360.0f32,
        s in 0.0f32..=1.0f32,
        v in 0.0f32..=1.0f32
    ) {
        let c_neg = Rgba::from_hsv(-h, s, v);
        let c_pos = Rgba::from_hsv(360.0 - h, s, v);
        prop_assert!((c_neg.r - c_pos.r).abs() < 1e-5, "R mismatch at -hue {h}");
        prop_assert!((c_neg.g - c_pos.g).abs() < 1e-5, "G mismatch at -hue {h}");
        prop_assert!((c_neg.b - c_pos.b).abs() < 1e-5, "B mismatch at -hue {h}");
    }

    /// HSV with s=0 produces grayscale (r=g=b=v).
    #[test]
    fn hsv_zero_saturation_is_gray(
        h in 0.0f32..=360.0f32,
        v in 0.0f32..=1.0f32
    ) {
        let c = Rgba::from_hsv(h, 0.0, v);
        prop_assert!((c.r - v).abs() < 1e-5, "R != V for zero saturation");
        prop_assert!((c.g - v).abs() < 1e-5, "G != V for zero saturation");
        prop_assert!((c.b - v).abs() < 1e-5, "B != V for zero saturation");
    }
}
