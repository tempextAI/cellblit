//! Cell-based frame buffer with alpha blending and scissoring.
//!
//! This module provides [`OptimizedBuffer`], the primary drawing surface for
//! terminal rendering. Buffers are 2D grids of cells that support:
//!
//! - **Basic drawing**: Set individual cells, draw text, draw boxes
//! - **Scissor clipping**: Restrict drawing to rectangular regions
//! - **Opacity stacking**: Apply transparency to groups of operations
//! - **Alpha blending**: Composite cells using Porter-Duff "over"
//! - **Buffer compositing**: Draw one buffer onto another
//!
//! # Examples
//!

// Buffer operations naturally have many parameters for region copying
#![allow(clippy::too_many_arguments)]

mod border;
#[path = "captured.rs"]
mod captured;
pub mod context;
pub mod dither;
mod drawing;
pub mod layout_split;
mod opacity;
mod pixel;
pub mod rich_text;
mod scissor;
pub mod scrollbar;
#[path = "selected_text.rs"]
mod selected_text;
pub mod selection;
pub mod shader;

pub use border::{
    BORDER_CHAR_ARRAYS, BORDER_CHARS, BorderCharArraysRecord, BorderCharacters, BorderCharsRecord,
    BorderConfig, BorderSetting, BorderSides, BorderSidesConfig, BorderStyle, BoxCorner,
    BoxDrawOptions, BoxSideColors, BoxSideStyles, border_chars_to_array, box_corner_char,
    get_border_from_sides, get_border_sides, is_valid_border_style, parse_border_style,
};
pub use captured::{CapturedFrame, CapturedLine, CapturedSpan};
pub use dither::{DitherMode, DitherOptions, TonePrep, bayer_threshold};
pub use drawing::{
    Align, BoxBorderGlyphs, BoxOptions, BoxSides, BoxStyle, TitleAlign, draw_hline,
    draw_text_fitted, draw_text_fitted_sanitized, draw_vline, fit_sanitized_text_to_width,
    fit_text_to_width,
};
pub(crate) use drawing::{cluster_columns, draw_box_with_glyphs, draw_box_with_side_overrides};
pub use layout_split::{SplitConstraint, SplitDirection, split_rect};
pub use opacity::OpacityStack;
pub use pixel::{BlockGrid, GrayscaleBuffer, PixelBuffer};
pub use rich_text::{ParagraphOptions, TextLine, TextSpan, draw_line, draw_paragraph};
pub use scissor::{ClipRect, ScissorStack};
pub use scrollbar::{VerticalScrollbarState, VerticalScrollbarStyle, draw_vertical_scrollbar};
pub use selected_text::DrawTextSelection;
pub use selection::ScreenSelection;
pub use shader::{
    CpuShader, HalfBlockShaderRenderer, ShaderUniforms, ShaderVec2, WaterRippleShader,
};

use crate::cell::{Cell, CellContent, GraphemeId};
use crate::color::Rgba;
use crate::grapheme_pool::{self, GraphemePool};

/// Effective-opacity cutoff below which a draw contributes nothing visible
/// and may be skipped entirely.
///
/// Upstream parity: anomalyco/opentui commit `0336f49e` introduced an
/// `isFullyTransparent` short-circuit in the Zig buffer paths. In Rust we
/// use a small epsilon rather than `== 0.0` so that accumulated
/// multiplicative opacities (e.g. `0.001 * 0.5`) also skip cleanly.
pub(crate) const FULLY_TRANSPARENT_EPSILON: f32 = 0.001;

/// Returns true when the combined opacity and cell colors cannot contribute
/// any visible pixels. Used as an early-return guard in draw paths.
///
/// Upstream parity: commit `0336f49e`.
#[inline]
pub(super) fn is_fully_transparent(opacity: f32, fg: Rgba, bg: Rgba) -> bool {
    opacity < FULLY_TRANSPARENT_EPSILON || (fg.a <= 0.0 && bg.a <= 0.0)
}

/// Returns true when the combined opacity alone is below the visible threshold,
/// regardless of cell colors. Used for operations that will always source fg+bg
/// from existing cells (e.g. pure buffer composites) where short-circuiting on
/// opacity alone is correct.
///
/// Upstream parity: commit `0336f49e`.
#[inline]
fn opacity_is_transparent(opacity: f32) -> bool {
    opacity < FULLY_TRANSPARENT_EPSILON
}

/// Columns `content` occupies, saturated to the `u32` coordinate range.
///
/// A `Char` cell's width comes from `display_width_char`, which returns a
/// character-width override unchanged, and an override can be any `usize`.
/// Saturating keeps span arithmetic from overflowing and keeps a width such as
/// `2^32 + 2` from wrapping to 2.
pub(super) fn content_columns(content: CellContent) -> u32 {
    u32::try_from(content.display_width()).unwrap_or(u32::MAX)
}

fn is_kitty_placeholder_content(content: CellContent, pool: Option<&GraphemePool>) -> bool {
    match content {
        CellContent::Char(ch) => ch == '\u{10EEEE}',
        CellContent::Grapheme(id) => pool
            .map_or_else(
                || {
                    crate::grapheme_pool::with_resolved_global(id, |text| {
                        text.starts_with('\u{10EEEE}')
                    })
                },
                |pool| {
                    crate::grapheme_pool::with_resolved_managed(pool, id, |text| {
                        text.starts_with('\u{10EEEE}')
                    })
                },
            )
            .unwrap_or(false),
        CellContent::Empty | CellContent::Continuation => false,
    }
}

pub(super) fn blend_cell_over(
    incoming: Cell,
    background: &Cell,
    pool: Option<&GraphemePool>,
) -> Cell {
    let preserve_fg = incoming.content.is_empty()
        && incoming.bg.a < 1.0
        && incoming.blends_with_alpha()
        && background.content.shows_through_overlay()
        && is_kitty_placeholder_content(background.content, pool);
    incoming.blend_over_with_fg_preservation(background, preserve_fg)
}

fn blend_incoming_cell(
    mut incoming: Cell,
    background: &Cell,
    respect_alpha: bool,
    pool: Option<&GraphemePool>,
) -> Cell {
    if !respect_alpha {
        return incoming;
    }
    if !incoming.content.is_empty() && incoming.fg.a <= 0.0 && incoming.bg.a > 0.0 {
        incoming.content = CellContent::Empty;
    }
    blend_cell_over(incoming, background, pool)
}

fn freeze_cell_width_for_active_profile(cell: &mut Cell) -> Option<GraphemeId> {
    if !crate::unicode::has_active_width_profile() {
        return None;
    }
    let CellContent::Char(character) = cell.content else {
        return None;
    };
    let mut encoded = [0_u8; 4];
    let grapheme = character.encode_utf8(&mut encoded);
    let width = crate::unicode::display_width(grapheme);
    if (' '..='~').contains(&character) && width == 1 {
        return None;
    }
    let acquired = grapheme_pool::try_intern_default_with_width(grapheme, width);
    cell.content = acquired.map_or(CellContent::Char(' '), CellContent::Grapheme);
    acquired
}

fn freeze_cell_width_for_active_profile_with_pool(
    cell: &mut Cell,
    pool: &mut GraphemePool,
) -> Option<GraphemeId> {
    if !crate::unicode::has_active_width_profile() {
        return None;
    }
    let CellContent::Char(character) = cell.content else {
        return None;
    };
    let mut encoded = [0_u8; 4];
    let grapheme = character.encode_utf8(&mut encoded);
    let width = crate::unicode::display_width(grapheme);
    if (' '..='~').contains(&character) && width == 1 {
        return None;
    }
    let acquired = pool.try_intern_with_width(grapheme, width);
    cell.content = acquired.map_or(CellContent::Char(' '), CellContent::Grapheme);
    acquired
}

/// Handle an incoming id that a pool-aware write did not store.
///
/// The buffer only owns the references it stores. A global id that is not
/// stored stays with the caller and is not released, because a cell copied
/// with `get` carries no reference of its own. A width-frozen id that the
/// buffer interned itself (`frozen`) is released. A caller-pool id is
/// released to `pool`. This is the pool-aware form of the rule in
/// `OptimizedBuffer::release_unstored_without_pool`.
fn release_unstored_with_pool(pool: &mut GraphemePool, id: GraphemeId, frozen: bool) {
    if frozen || !id.is_global() {
        grapheme_pool::decref_managed(pool, id);
    }
}

/// Optimized cell buffer for terminal rendering.
///
/// The buffer maintains a 2D grid of [`Cell`]s along with scissor and opacity
/// stacks for controlling how drawing operations are applied.
///
/// # Coordinate System
///
/// Coordinates are (x, y) where (0, 0) is the top-left corner. X increases
/// to the right, Y increases downward.
///
/// # Drawing Behavior
///
/// All drawing operations respect the current scissor stack (clipping) and
/// opacity stack (transparency). Use [`set_blended`](Self::set_blended) for
/// alpha-compositing or [`set`](Self::set) for direct replacement.
#[derive(Debug)]
pub struct OptimizedBuffer {
    width: u32,
    height: u32,
    cells: Vec<Cell>,

    scissor_stack: ScissorStack,
    opacity_stack: OpacityStack,

    id: String,
    respect_alpha: bool,

    /// Grapheme IDs that were overwritten by non-pool operations.
    /// These need to be cleaned up when a pool becomes available.
    orphaned_graphemes: Vec<GraphemeId>,

    /// True if any cell in `cells` may hold a `CellContent::Grapheme`
    /// (conservatively set on grapheme writes and mutable slice access,
    /// cleared when the buffer is wiped).
    has_graphemes: bool,
}

impl Clone for OptimizedBuffer {
    fn clone(&self) -> Self {
        if self.has_graphemes {
            crate::grapheme_pool::incref_global_iter(self.cells.iter().filter_map(|cell| {
                match cell.content {
                    CellContent::Grapheme(id) if id.is_global() => Some(id),
                    _ => None,
                }
            }));
        }
        Self {
            width: self.width,
            height: self.height,
            cells: self.cells.clone(),
            scissor_stack: self.scissor_stack.clone(),
            opacity_stack: self.opacity_stack.clone(),
            id: self.id.clone(),
            respect_alpha: self.respect_alpha,
            orphaned_graphemes: Vec::new(),
            has_graphemes: self.has_graphemes,
        }
    }
}

impl Drop for OptimizedBuffer {
    fn drop(&mut self) {
        if self.has_graphemes {
            crate::grapheme_pool::decref_global_iter(self.cells.iter().filter_map(|cell| {
                match cell.content {
                    CellContent::Grapheme(id) if id.is_global() => Some(id),
                    _ => None,
                }
            }));
        }
        self.drain_global_orphaned_graphemes();
    }
}

/// Bound buffer dimensions to prevent OOM from garbage terminal-size queries.
///
/// Cell buffers use direct indexing (`row * width + col`) without a per-access
/// Vec-len guard, so the *dimensions themselves* must be bounded — not just the
/// backing length. Both axes are clamped to `[1, u16::MAX]` (terminals address
/// via `u16` winsize), and the product is capped by a ~1 GiB memory budget so
/// `vec![elem; width * height]` can never request multiple gigabytes.
///
/// The budget is per allocation, so a renderer holding several size-derived
/// structures still totals a small multiple of it. Reviewed on 2026-08-03 and
/// kept that way; see the module unit tests for
/// the reasoning and for the shape a per-renderer ceiling would take.
pub(crate) fn bound_allocation(w: u32, h: u32, elem_bytes: usize) -> (u32, u32) {
    const BUDGET: usize = 1 << 30; // ~1 GiB
    let w = w.clamp(1, u32::from(u16::MAX));
    let h = h.clamp(1, u32::from(u16::MAX));
    let cap = (BUDGET / elem_bytes.max(1)).max(1);
    if (w as usize).saturating_mul(h as usize) <= cap {
        return (w, h);
    }
    let h = (cap / w as usize).max(1) as u32;
    (w, h)
}

mod optimized_buffer {
    mod composition;
    mod drawing;
    mod fast_draw;
    mod storage;
}

impl Default for OptimizedBuffer {
    fn default() -> Self {
        Self::new(80, 24)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::float_cmp)] // Exact float comparison is intentional in tests

    mod basics;
    mod drawing;
    mod pooling;
}
