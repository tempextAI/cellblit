//! RGBA color type with alpha blending operations.
//!
//! This module provides the [`Rgba`] type, which represents colors using
//! floating-point RGBA components. It supports:
//!
//! - **Color creation**: From f32/u8 components, hex strings, or HSV values
//! - **Alpha blending**: Porter-Duff "over" compositing for layered rendering
//! - **Color conversion**: To/from 256-color and 16-color terminal palettes
//! - **Interpolation**: Linear interpolation between colors
//!
//! # Examples
//!

mod indexed;
mod input;
mod rgba;
mod theme;

pub use indexed::{IndexedColorRangeError, ansi256_index_to_rgb, normalize_indexed_color_index};
pub use input::{
    ColorInput, ColorParseError, hex_to_rgb, hsv_to_rgb, parse_color, parse_color_input, rgb_to_hex,
};
pub use theme::{
    ColorIntent, NormalizedColorValue, TerminalColors, ThemedColor, ThemedColorInput,
    normalize_color_value,
};

/// An 8-bit red, green, blue triple: upstream OpenTUI's `RGBTriplet`.
///
/// Upstream declares `readonly [number, number, number]` with no range. The
/// `u8` range is a Rust choice. [`Rgba::to_rgb_u8`] returns this type.
pub type RgbTriplet = (u8, u8, u8);

/// Upstream OpenTUI's `DEFAULT_FOREGROUND_RGB`: the color upstream's
/// `RGBA.defaultForeground()` resolves to when no terminal color is known.
pub const DEFAULT_FOREGROUND_RGB: RgbTriplet = (255, 255, 255);

/// Upstream OpenTUI's `DEFAULT_BACKGROUND_RGB`: the color upstream's
/// `RGBA.defaultBackground()` resolves to when no terminal color is known.
pub const DEFAULT_BACKGROUND_RGB: RgbTriplet = (0, 0, 0);

/// RGBA color with f32 components in range [0.0, 1.0].
///
/// Colors are stored as floating-point values for precision during blending
/// operations. Terminal output converts to appropriate formats (true color,
/// 256-color, or 16-color) based on terminal capabilities.
///
/// # Examples
///
/// assert!(true); // The preceding statements compile as documented.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rgba {
    /// Red channel, nominally 0.0 to 1.0; constructors such as [`Rgba::new`]
    /// do not clamp it, and conversion to `u8` does.
    pub r: f32,
    /// Green channel, nominally 0.0 to 1.0; constructors such as
    /// [`Rgba::new`] do not clamp it, and conversion to `u8` does.
    pub g: f32,
    /// Blue channel, nominally 0.0 to 1.0; constructors such as [`Rgba::new`]
    /// do not clamp it, and conversion to `u8` does.
    pub b: f32,
    /// Alpha, from 0.0 (transparent) to 1.0 (opaque); the color channels are
    /// not multiplied by it.
    pub a: f32,
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod proptests;

/// Explicit unit tests for Porter-Duff alpha blending.
/// These supplement the property-based tests above with specific,
/// documented test cases.
#[cfg(test)]
mod porter_duff_tests;

// =========================================================================
// Color Edge Case Tests
// =========================================================================
#[cfg(test)]
mod edge_case_tests;
