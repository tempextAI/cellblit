//! The fourteen predefined colour matrices of upstream `post/matrices.ts`.
//!
//! Each constant is a [`ColorMatrix`]: sixteen `f32` values in row-major
//! order. Row 0 holds the red output coefficients, row 1 green, row 2 blue,
//! and row 3 alpha. Every matrix keeps the alpha row as the identity.
//!
//! Upstream stores each matrix in a `Float32Array`. The values here are the
//! same `f32` values, and the names are the upstream names. Apply a matrix
//! with [`color_matrix_uniform`](super::color_matrix_uniform) or
//! [`color_matrix`](super::color_matrix).

use super::ColorMatrix;

/// Standard sepia tone. Upstream: `post/matrices.ts:2`.
#[rustfmt::skip]
pub const SEPIA_MATRIX: ColorMatrix = [
    0.393, 0.769, 0.189, 0.0,
    0.349, 0.686, 0.168, 0.0,
    0.272, 0.534, 0.131, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Simulates protanopia (red blindness). It shows how colours appear to a
/// person with red blindness. Upstream: `post/matrices.ts:26`.
#[rustfmt::skip]
pub const PROTANOPIA_SIM_MATRIX: ColorMatrix = [
    0.567, 0.433, 0.0, 0.0,
    0.558, 0.442, 0.0, 0.0,
    0.0, 0.242, 0.758, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Simulates deuteranopia (green blindness). It shows how colours appear to a
/// person with green blindness. Upstream: `post/matrices.ts:46`.
#[rustfmt::skip]
pub const DEUTERANOPIA_SIM_MATRIX: ColorMatrix = [
    0.625, 0.375, 0.0, 0.0,
    0.7, 0.3, 0.0, 0.0,
    0.0, 0.3, 0.7, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Simulates tritanopia (blue blindness). It shows how colours appear to a
/// person with blue blindness. Upstream: `post/matrices.ts:66`.
#[rustfmt::skip]
pub const TRITANOPIA_SIM_MATRIX: ColorMatrix = [
    0.95, 0.05, 0.0, 0.0,
    0.0, 0.433, 0.567, 0.0,
    0.0, 0.475, 0.525, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Simulates achromatopsia (complete colour blindness) as grayscale. Upstream:
/// `post/matrices.ts:86`.
#[rustfmt::skip]
pub const ACHROMATOPSIA_MATRIX: ColorMatrix = [
    0.299, 0.587, 0.114, 0.0,
    0.299, 0.587, 0.114, 0.0,
    0.299, 0.587, 0.114, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Compensates for protanopia. It boosts red and shifts green and blue so that
/// colours are easier to tell apart. Upstream: `post/matrices.ts:106`.
#[rustfmt::skip]
pub const PROTANOPIA_COMP_MATRIX: ColorMatrix = [
    1.0, 0.2, 0.0, 0.0,
    0.0, 0.9, 0.1, 0.0,
    0.0, 0.1, 0.9, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Compensates for deuteranopia. It boosts green and adjusts red so that
/// colours are easier to tell apart. Upstream: `post/matrices.ts:126`.
#[rustfmt::skip]
pub const DEUTERANOPIA_COMP_MATRIX: ColorMatrix = [
    0.9, 0.1, 0.0, 0.0,
    0.2, 0.8, 0.0, 0.0,
    0.0, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Compensates for tritanopia. It boosts blue and adjusts green so that colours
/// are easier to tell apart. Upstream: `post/matrices.ts:146`.
#[rustfmt::skip]
pub const TRITANOPIA_COMP_MATRIX: ColorMatrix = [
    1.0, 0.0, 0.0, 0.0,
    0.0, 0.9, 0.1, 0.0,
    0.1, 0.0, 0.9, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Technicolor look. It enhances reds and greens for a vintage film look.
/// Upstream: `post/matrices.ts:170`.
#[rustfmt::skip]
pub const TECHNICOLOR_MATRIX: ColorMatrix = [
    1.5, -0.2, -0.3, 0.0,
    -0.3, 1.4, -0.1, 0.0,
    -0.2, -0.2, 1.4, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Solarization look. It applies a partial negative to each channel. Upstream:
/// `post/matrices.ts:191`.
#[rustfmt::skip]
pub const SOLARIZATION_MATRIX: ColorMatrix = [
    -0.5, 0.5, 0.5, 0.0,
    0.5, -0.5, 0.5, 0.0,
    0.5, 0.5, -0.5, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Synthwave look. It suppresses green and shifts red toward magenta. Upstream:
/// `post/matrices.ts:211`.
#[rustfmt::skip]
pub const SYNTHWAVE_MATRIX: ColorMatrix = [
    1.0, 0.0, 0.25, 0.0,
    0.1, 0.1, 0.1, 0.0,
    0.25, 0.0, 1.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Greenscale look. It maps luminance to the green channel only. Upstream:
/// `post/matrices.ts:231`.
#[rustfmt::skip]
pub const GREENSCALE_MATRIX: ColorMatrix = [
    0.0, 0.0, 0.0, 0.0,
    0.299, 0.587, 0.114, 0.0,
    0.0, 0.0, 0.0, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Grayscale with the BT.601 luminance weights. Upstream:
/// `post/matrices.ts:251`.
#[rustfmt::skip]
pub const GRAYSCALE_MATRIX: ColorMatrix = [
    0.299, 0.587, 0.114, 0.0,
    0.299, 0.587, 0.114, 0.0,
    0.299, 0.587, 0.114, 0.0,
    0.0, 0.0, 0.0, 1.0,
];

/// Photographic negative. Each colour channel becomes `alpha - channel`, which
/// is `1 - channel` for opaque colours. Upstream: `post/matrices.ts:271`.
#[rustfmt::skip]
pub const INVERT_MATRIX: ColorMatrix = [
    -1.0, 0.0, 0.0, 1.0,
    0.0, -1.0, 0.0, 1.0,
    0.0, 0.0, -1.0, 1.0,
    0.0, 0.0, 0.0, 1.0,
];
