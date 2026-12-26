//! The 4x4 colour-matrix primitive and the channel selector it applies to.
//!
//! Upstream parity: `TargetChannel` (`types.ts:52` at the stable pin
//! `da5507e1`, `types.ts:99` at `32d67005`) and the native `colorMatrix` and
//! `colorMatrixUniform` buffer methods (`buffer.ts:300-322`, native
//! `zig/buffer-methods.zig:84-215`). Upstream exposes the two operations as
//! `OptimizedBuffer` methods. Rust exposes them as free functions over a
//! mutable [`OptimizedBuffer`], so the buffer keeps its cell storage private.
//!
//! The upstream native buffer stores each colour channel as an 8-bit value.
//! Both functions read each channel as that 8-bit value, compute in `f32`, and
//! write each result back as an 8-bit value. A cell colour that is already on
//! the 8-bit grid, such as one built with [`Rgba::from_rgba_u8`], therefore
//! gives the same result as upstream.
//!
//! Both functions ignore the scissor and opacity stacks, as the upstream
//! native code does. They change colours only; cell content, attributes, and
//! grapheme references stay as they are.

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellColorIntent};
use crate::color::Rgba;

/// A 4x4 RGBA colour matrix in row-major order.
///
/// Row 0 holds the red output coefficients `[r->r, g->r, b->r, a->r]`. Rows 1,
/// 2, and 3 hold the green, blue, and alpha output coefficients in the same
/// form. Upstream passes a `Float32Array` and throws a `RangeError` unless it
/// has sixteen entries. The array type makes that check a compile-time
/// guarantee.
pub type ColorMatrix = [f32; 16];

/// The colour plane or planes that a colour matrix changes.
///
/// Upstream parity: `TargetChannel` (`types.ts:52` at `da5507e1`). The values
/// are the upstream values: `Fg` is 1, `Bg` is 2, and `Both` is 3, so the
/// value is a bit set of the two planes. Rust uses `Fg` and `Bg` for the
/// upstream member names `FG` and `BG`. The default is `Both`, which is the
/// default `target` of upstream `colorMatrix` and `colorMatrixUniform`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
#[repr(u8)]
pub enum TargetChannel {
    /// Foreground colours only (upstream `TargetChannel.FG`, value 1).
    Fg = 1,
    /// Background colours only (upstream `TargetChannel.BG`, value 2).
    Bg = 2,
    /// Foreground and background colours (upstream `TargetChannel.Both`,
    /// value 3).
    #[default]
    Both = 3,
}

impl TargetChannel {
    /// The upstream numeric value: 1, 2, or 3.
    #[must_use]
    pub const fn value(self) -> u8 {
        self as u8
    }

    /// The channel for an upstream numeric value, or `None` for any value
    /// other than 1, 2, or 3.
    #[must_use]
    pub const fn from_value(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Fg),
            2 => Some(Self::Bg),
            3 => Some(Self::Both),
            _ => None,
        }
    }

    /// Whether the channel includes the foreground plane.
    #[must_use]
    pub const fn includes_fg(self) -> bool {
        self.value() & 1 != 0
    }

    /// Whether the channel includes the background plane.
    #[must_use]
    pub const fn includes_bg(self) -> bool {
        self.value() & 2 != 0
    }
}

/// The largest coordinate a cell mask entry may hold, as upstream computes it
/// (`maxInt(u32)` converted to `f32`).
const MAX_MASK_COORDINATE: f32 = u32::MAX as f32;

/// Quantize one colour channel to the 8-bit value the upstream buffer stores.
///
/// This is upstream `rgbaComponentToU8`: a non-finite channel becomes 0, and a
/// finite channel is clamped to `0.0..=1.0`, scaled by 255, and rounded half
/// away from zero.
pub(crate) fn channel_to_u8(component: f32) -> u8 {
    if !component.is_finite() {
        return 0;
    }
    (component.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// Convert an 8-bit channel back to `0.0..=1.0` (upstream `u8ToComponent`).
pub(crate) fn u8_to_channel(value: u8) -> f32 {
    f32::from(value) / 255.0
}

/// Read one colour channel as upstream reads its stored 8-bit value.
fn stored_channel(component: f32) -> f32 {
    u8_to_channel(channel_to_u8(component))
}

/// Apply `matrix` to one colour and blend the result with the input.
///
/// This is upstream `applyMatrix4x4Scalar` followed by the 8-bit store. The
/// expression order matches upstream, so the `f32` results match bit for bit.
fn transform(matrix: &ColorMatrix, color: Rgba, strength: f32) -> Rgba {
    #[rustfmt::skip]
    let [
        m00, m01, m02, m03,
        m10, m11, m12, m13,
        m20, m21, m22, m23,
        m30, m31, m32, m33,
    ] = *matrix;
    let r = stored_channel(color.r);
    let g = stored_channel(color.g);
    let b = stored_channel(color.b);
    let a = stored_channel(color.a);

    let new_r = m00 * r + m01 * g + m02 * b + m03 * a;
    let new_g = m10 * r + m11 * g + m12 * b + m13 * a;
    let new_b = m20 * r + m21 * g + m22 * b + m23 * a;
    let new_a = m30 * r + m31 * g + m32 * b + m33 * a;

    Rgba::new(
        stored_channel(r + (new_r - r) * strength),
        stored_channel(g + (new_g - g) * strength),
        stored_channel(b + (new_b - b) * strength),
        stored_channel(a + (new_a - a) * strength),
    )
}

/// Apply `matrix` to the planes of one cell that `target` selects.
fn transform_cell(cell: &mut Cell, matrix: &ColorMatrix, strength: f32, target: TargetChannel) {
    if target.includes_fg() {
        cell.fg = transform(matrix, cell.fg, strength);
        cell.fg_intent = CellColorIntent::Rgba;
    }
    if target.includes_bg() {
        cell.bg = transform(matrix, cell.bg, strength);
        cell.bg_intent = CellColorIntent::Rgba;
    }
}

/// The body of upstream native `colorMatrix`, over `[x, y, strength]` entries
/// in order; [`color_matrix`] documents the skip rules. The filters pass
/// generated entries here so that they need no mask allocation.
pub(crate) fn apply_mask_entries<I>(
    buffer: &mut OptimizedBuffer,
    matrix: &ColorMatrix,
    entries: I,
    strength: f32,
    target: TargetChannel,
) where
    I: IntoIterator<Item = [f32; 3]>,
{
    if !strength.is_finite() {
        return;
    }
    let (width, height) = buffer.size();
    for [x, y, mask_strength] in entries {
        if x < 0.0 || y < 0.0 {
            continue;
        }
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        if x > MAX_MASK_COORDINATE || y > MAX_MASK_COORDINATE {
            continue;
        }
        let (x, y) = (x as u32, y as u32);
        if x >= width || y >= height {
            continue;
        }
        let cell_strength = mask_strength * strength;
        if !cell_strength.is_finite() || cell_strength == 0.0 {
            continue;
        }
        if let Some(cell) = buffer.get_mut(x, y) {
            transform_cell(cell, matrix, cell_strength, target);
        }
    }
}

/// Apply `matrix` to the cells that `cell_mask` names.
///
/// Upstream parity: `OptimizedBuffer.colorMatrix(matrix, cellMask, strength,
/// target)`. `cell_mask` holds flat `[x, y, strength]` triples, as the upstream
/// `Float32Array` does. Trailing values that do not form a whole triple are
/// ignored. A `&[[f32; 3]]` converts to this form with `as_flattened`.
///
/// For each entry, every selected channel becomes
/// `input + (matrix * input - input) * entry_strength * strength`. The
/// function does nothing when `strength` is non-finite. An entry is skipped
/// when a coordinate is negative, non-finite, or outside the buffer, or when
/// its combined strength is non-finite or zero. A fractional coordinate is
/// truncated toward zero. A cell named twice is transformed twice. Results
/// are not clamped before the 8-bit store, which clamps them to `0.0..=1.0`.
pub fn color_matrix(
    buffer: &mut OptimizedBuffer,
    matrix: &ColorMatrix,
    cell_mask: &[f32],
    strength: f32,
    target: TargetChannel,
) {
    let (entries, _remainder) = cell_mask.as_chunks::<3>();
    apply_mask_entries(buffer, matrix, entries.iter().copied(), strength, target);
}

/// Apply `matrix` to every cell of `buffer`.
///
/// Upstream parity: `OptimizedBuffer.colorMatrixUniform(matrix, strength,
/// target)`. Every selected channel becomes
/// `input + (matrix * input - input) * strength`. The function does nothing
/// when `strength` is zero or non-finite. Results are not clamped before the
/// 8-bit store, which clamps them to `0.0..=1.0`.
pub fn color_matrix_uniform(
    buffer: &mut OptimizedBuffer,
    matrix: &ColorMatrix,
    strength: f32,
    target: TargetChannel,
) {
    if strength == 0.0 || !strength.is_finite() {
        return;
    }
    for cell in buffer.cells_mut() {
        transform_cell(cell, matrix, strength, target);
    }
}
