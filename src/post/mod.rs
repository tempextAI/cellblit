//! Post-processing filters, stateful post effects, predefined colour
//! matrices, and the colour-matrix primitive they share.
//!
//! Upstream parity: `post/filters.ts`, `post/effects.ts`, `post/matrices.ts`,
//! `TargetChannel` in `types.ts`, and the `colorMatrix` and
//! `colorMatrixUniform` methods of upstream `OptimizedBuffer`. [`matrix`]
//! holds the primitive, [`matrices`] holds the fourteen constants,
//! [`filters`] holds the filters, and [`effects`], [`noise_effects`] and
//! [`distortion`] hold the six effects of `post/effects.ts`. The crate root
//! re-exports [`TargetChannel`], [`ColorMatrix`], [`color_matrix`],
//! [`color_matrix_uniform`], [`BloomEffect`], and the six effects. Every operation changes an
//! [`OptimizedBuffer`](crate::OptimizedBuffer) in place through its public
//! cell accessors, and reads and writes each colour channel as the 8-bit value
//! that the upstream native buffer stores.

pub mod cell_effect;
pub mod distortion;
pub mod effects;
pub mod filters;
pub mod matrices;
pub mod matrix;
pub mod noise_effects;

pub use cell_effect::{
    CellEffect, CellFilter, ColorMatrixEffect, DistortionCellEffect, EffectContext, FilteredEffect,
    MotionPreference, ParallelEffect, SequenceEffect,
};
pub use distortion::DistortionEffect;
pub use effects::{CrtRollingBarEffect, RainbowTextEffect, VignetteEffect};
pub use filters::{
    ASCII_ART_DEFAULT_RAMP, BloomEffect, apply_ascii_art, apply_brightness,
    apply_chromatic_aberration, apply_gain, apply_invert, apply_noise, apply_saturation,
    apply_scanlines,
};
pub use matrices::{
    ACHROMATOPSIA_MATRIX, DEUTERANOPIA_COMP_MATRIX, DEUTERANOPIA_SIM_MATRIX, GRAYSCALE_MATRIX,
    GREENSCALE_MATRIX, INVERT_MATRIX, PROTANOPIA_COMP_MATRIX, PROTANOPIA_SIM_MATRIX, SEPIA_MATRIX,
    SOLARIZATION_MATRIX, SYNTHWAVE_MATRIX, TECHNICOLOR_MATRIX, TRITANOPIA_COMP_MATRIX,
    TRITANOPIA_SIM_MATRIX,
};
pub use matrix::{ColorMatrix, TargetChannel, color_matrix, color_matrix_uniform};
pub use noise_effects::{CloudsEffect, FlamesEffect};
