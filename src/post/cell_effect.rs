//! Composable, scissor- and region-aware terminal cell effects with normalized
//! [`Duration`] delta times and reduced-motion support.
//!
//! Existing upstream-compatible post-processing types in [`super`] mutate an
//! entire [`OptimizedBuffer`] in place with mixed delta-time units (`ms` on
//! [`CrtRollingBarEffect`], seconds on [`RainbowTextEffect`], [`CloudsEffect`],
//! [`FlamesEffect`], and [`DistortionEffect`]). This module layers a uniform,
//! additive [`CellEffect`] contract on top without altering any existing API:
//!
//! - Every effect receives an [`EffectContext`] carrying a [`Duration`] delta,
//!   an optional region [`Rect`], and a [`MotionPreference`].
//! - Built-in adapters intersect `buffer.current_scissor()`, `ctx.region`, and
//!   the buffer's own bounds so zero cells outside the active clip change.
//! - [`FilteredEffect`], [`SequenceEffect`], and [`ParallelEffect`] compose
//!   effects cleanly while preserving pooled grapheme reference counts.

#![forbid(unsafe_code)]

use std::fmt;
use std::time::Duration;

use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::cell::{Cell, CellContent};
use crate::renderer::Rect;

use super::{
    BloomEffect, CloudsEffect, ColorMatrix, CrtRollingBarEffect, DistortionEffect, FlamesEffect,
    RainbowTextEffect, TargetChannel, VignetteEffect, color_matrix_uniform,
};

/// User or host motion preference aligned with desktop `prefers-reduced-motion`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MotionPreference {
    /// Play full time-based animations and effects.
    #[default]
    Full,
    /// Suppress or freeze time-varying motion, flicker, and jitter.
    Reduced,
}

impl MotionPreference {
    /// Return `true` when reduced motion is active.
    #[must_use]
    pub const fn is_reduced(self) -> bool {
        matches!(self, Self::Reduced)
    }

    /// Construct a preference from a boolean flag (`true` => [`Self::Reduced`]).
    #[must_use]
    pub const fn from_reduced(reduced: bool) -> Self {
        if reduced { Self::Reduced } else { Self::Full }
    }
}

/// Normalized execution context passed to every [`CellEffect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectContext {
    /// Elapsed frame delta in standard [`Duration`] units.
    pub delta: Duration,
    /// Optional explicit sub-region clip in buffer cell coordinates.
    pub region: Option<Rect>,
    /// Active motion preference (`Full` vs `Reduced`).
    pub motion: MotionPreference,
}

impl Default for EffectContext {
    fn default() -> Self {
        Self::new(Duration::ZERO)
    }
}

impl EffectContext {
    /// Create a full-motion context for one frame step `delta`.
    #[must_use]
    pub const fn new(delta: Duration) -> Self {
        Self {
            delta,
            region: None,
            motion: MotionPreference::Full,
        }
    }

    /// Restrict the effect to `region` (further intersected with any active buffer scissor).
    #[must_use]
    pub const fn with_region(mut self, region: Rect) -> Self {
        self.region = Some(region);
        self
    }

    /// Set the active [`MotionPreference`].
    #[must_use]
    pub const fn with_motion(mut self, motion: MotionPreference) -> Self {
        self.motion = motion;
        self
    }

    /// Convenience toggle for `prefers_reduced_motion`.
    #[must_use]
    pub const fn with_reduced_motion(mut self, reduced: bool) -> Self {
        self.motion = MotionPreference::from_reduced(reduced);
        self
    }

    /// Compute the effective clip rectangle by intersecting `buffer`'s bounds,
    /// `buffer.current_scissor()`, and optional [`Self::region`].
    ///
    /// Returns `None` when the intersection is empty.
    #[must_use]
    pub fn effective_bounds(&self, buffer: &OptimizedBuffer) -> Option<Rect> {
        let (bw, bh) = buffer.size();
        if bw == 0 || bh == 0 {
            return None;
        }
        let buf_clip = ClipRect::new(0, 0, bw, bh);
        let scissor = buffer.current_scissor();
        let mut clipped = intersect_clip(buf_clip, scissor)?;
        if let Some(region) = self.region {
            let reg_clip = ClipRect::new(
                i32::try_from(region.x).unwrap_or(i32::MAX),
                i32::try_from(region.y).unwrap_or(i32::MAX),
                region.width,
                region.height,
            );
            clipped = intersect_clip(clipped, reg_clip)?;
        }
        let x = u32::try_from(clipped.x).ok()?;
        let y = u32::try_from(clipped.y).ok()?;
        if clipped.width == 0 || clipped.height == 0 {
            return None;
        }
        Some(Rect::new(x, y, clipped.width, clipped.height))
    }

    /// Effective frame delta in seconds, clamped to `0.0` under [`MotionPreference::Reduced`].
    #[must_use]
    pub fn effective_delta_secs(&self) -> f64 {
        if self.motion.is_reduced() {
            0.0
        } else {
            self.delta.as_secs_f64()
        }
    }

    /// Effective frame delta in milliseconds, clamped to `0.0` under [`MotionPreference::Reduced`].
    #[must_use]
    pub fn effective_delta_ms(&self) -> f64 {
        self.effective_delta_secs() * 1000.0
    }
}

fn intersect_clip(a: ClipRect, b: ClipRect) -> Option<ClipRect> {
    let ax1 = i64::from(a.x);
    let ay1 = i64::from(a.y);
    let ax2 = ax1.saturating_add(i64::from(a.width));
    let ay2 = ay1.saturating_add(i64::from(a.height));

    let bx1 = i64::from(b.x);
    let by1 = i64::from(b.y);
    let bx2 = bx1.saturating_add(i64::from(b.width));
    let by2 = by1.saturating_add(i64::from(b.height));

    let x1 = ax1.max(bx1);
    let y1 = ay1.max(by1);
    let x2 = ax2.min(bx2);
    let y2 = ay2.min(by2);

    if x2 <= x1 || y2 <= y1 {
        return None;
    }

    let x = i32::try_from(x1).ok()?;
    let y = i32::try_from(y1).ok()?;
    let width = u32::try_from(x2 - x1).ok()?;
    let height = u32::try_from(y2 - y1).ok()?;
    Some(ClipRect::new(x, y, width, height))
}

/// Boxed cell predicate used by [`CellFilter::Custom`].
pub type CellFilterPredicate = Box<dyn Fn(u32, u32, &Cell) -> bool>;

/// Predicate controlling which cells inside the active clip are updated by a
/// [`FilteredEffect`].
pub enum CellFilter {
    /// Apply to every cell inside the effective clip.
    All,
    /// Apply only to cells whose content is not [`CellContent::Empty`].
    NonEmpty,
    /// Apply only to cells with visible non-whitespace text or graphemes.
    TextOnly,
    /// Update foreground channels only (preserve background and content).
    ForegroundOnly,
    /// Update background channels only (preserve foreground and content).
    BackgroundOnly,
    /// Caller-provided cell predicate `(x, y, cell) -> bool`.
    Custom(CellFilterPredicate),
}

impl fmt::Debug for CellFilter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::All => f.write_str("CellFilter::All"),
            Self::NonEmpty => f.write_str("CellFilter::NonEmpty"),
            Self::TextOnly => f.write_str("CellFilter::TextOnly"),
            Self::ForegroundOnly => f.write_str("CellFilter::ForegroundOnly"),
            Self::BackgroundOnly => f.write_str("CellFilter::BackgroundOnly"),
            Self::Custom(_) => f.write_str("CellFilter::Custom(<fn>)"),
        }
    }
}

impl CellFilter {
    /// Return `true` if cell `(x, y)` satisfies this filter.
    #[must_use]
    pub fn matches(&self, x: u32, y: u32, cell: &Cell) -> bool {
        match self {
            Self::All | Self::ForegroundOnly | Self::BackgroundOnly => true,
            Self::NonEmpty => !matches!(cell.content, CellContent::Empty),
            Self::TextOnly => match cell.content {
                CellContent::Empty => false,
                CellContent::Char(ch) => !ch.is_whitespace(),
                CellContent::Grapheme(_) | CellContent::Continuation => true,
            },
            Self::Custom(predicate) => predicate(x, y, cell),
        }
    }
}

/// Composable, scissor-aware terminal cell effect.
pub trait CellEffect {
    /// Apply this effect to `buffer` under the clip, delta, and motion rules in `ctx`.
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext);
}

/// Run a full-buffer mutation strictly inside `ctx.effective_bounds(buffer)`
/// without leaking changes outside the active scissor/region and without
/// disturbing pooled grapheme reference counts.
///
/// When `allow_content_permutation` is `false` (all color-grading effects),
/// only style/color fields (`fg`, `bg`, `fg_intent`, `bg_intent`, `attributes`)
/// are written back. When `true` (e.g. row-rotating distortion), whole cells
/// within the sub-buffer are written back preserving 1:1 grapheme counts.
fn run_scoped(
    buffer: &mut OptimizedBuffer,
    ctx: &EffectContext,
    allow_content_permutation: bool,
    f: impl FnOnce(&mut OptimizedBuffer),
) {
    let Some(bounds) = ctx.effective_bounds(buffer) else {
        return;
    };
    let (bw, bh) = buffer.size();
    if bounds.x == 0 && bounds.y == 0 && bounds.width == bw && bounds.height == bh {
        f(buffer);
        return;
    }

    // Build an isolated scratch buffer sized to `bounds`. Populating cells via
    // `get_mut` keeps `scratch.has_graphemes == false`, so dropping `scratch`
    // never decrefs pooled graphemes still owned by `buffer`.
    let mut scratch = OptimizedBuffer::new(bounds.width, bounds.height);
    for dy in 0..bounds.height {
        for dx in 0..bounds.width {
            if let (Some(src), Some(dst)) = (
                buffer.get(bounds.x + dx, bounds.y + dy).copied(),
                scratch.get_mut(dx, dy),
            ) {
                *dst = src;
            }
        }
    }

    f(&mut scratch);

    for dy in 0..bounds.height {
        for dx in 0..bounds.width {
            if let (Some(updated), Some(target)) = (
                scratch.get(dx, dy).copied(),
                buffer.get_mut(bounds.x + dx, bounds.y + dy),
            ) {
                if allow_content_permutation {
                    *target = updated;
                } else {
                    copy_cell_paint(target, &updated);
                }
            }
        }
    }
}

fn copy_cell_paint(dst: &mut Cell, src: &Cell) {
    dst.fg = src.fg;
    dst.bg = src.bg;
    dst.fg_intent = src.fg_intent;
    dst.bg_intent = src.bg_intent;
    dst.attributes = src.attributes;
}

/// Composable uniform 4×4 color-matrix [`CellEffect`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorMatrixEffect {
    matrix: ColorMatrix,
    strength: f32,
    target: TargetChannel,
}

impl ColorMatrixEffect {
    /// Construct a color-matrix effect with `strength` (clamped on application)
    /// targeting `target`.
    #[must_use]
    pub const fn new(matrix: ColorMatrix, strength: f32, target: TargetChannel) -> Self {
        Self {
            matrix,
            strength,
            target,
        }
    }

    /// Return the configured strength.
    #[must_use]
    pub const fn strength(&self) -> f32 {
        self.strength
    }

    /// Update the blend strength.
    pub const fn set_strength(&mut self, strength: f32) {
        self.strength = strength;
    }

    /// Return the configured target channel selection.
    #[must_use]
    pub const fn target(&self) -> TargetChannel {
        self.target
    }
}

impl CellEffect for ColorMatrixEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let matrix = self.matrix;
        let strength = self.strength;
        let target = self.target;
        run_scoped(buffer, ctx, false, |buf| {
            color_matrix_uniform(buf, &matrix, strength, target);
        });
    }
}

/// Deterministic seeded [`CellEffect`] wrapper over [`DistortionEffect`].
///
/// Under [`MotionPreference::Reduced`], glitch displacement is suppressed and
/// the buffer is left unchanged.
#[derive(Clone, Debug)]
pub struct DistortionCellEffect {
    inner: DistortionEffect,
    rng_state: u64,
}

impl DistortionCellEffect {
    /// Create a distortion cell effect seeded with `seed`.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self::with_effect(DistortionEffect::default(), seed)
    }

    /// Wrap an existing configured [`DistortionEffect`] with deterministic seed `seed`.
    #[must_use]
    pub const fn with_effect(inner: DistortionEffect, seed: u64) -> Self {
        let state = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
        Self {
            inner,
            rng_state: state,
        }
    }

    /// Borrow the underlying [`DistortionEffect`].
    #[must_use]
    pub const fn inner(&self) -> &DistortionEffect {
        &self.inner
    }

    /// Mutably borrow the underlying [`DistortionEffect`].
    pub const fn inner_mut(&mut self) -> &mut DistortionEffect {
        &mut self.inner
    }

    fn next_unit_f64(state: &mut u64) -> f64 {
        // SplitMix64 step -> uniform [0, 1) with 53 bits of precision.
        *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = *state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        ((z >> 11) as f64) * (1.0 / ((1_u64 << 53) as f64))
    }
}

impl CellEffect for DistortionCellEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        if ctx.motion.is_reduced() {
            return;
        }
        let dt_secs = ctx.effective_delta_secs();
        let inner = &mut self.inner;
        let rng_state = &mut self.rng_state;
        run_scoped(buffer, ctx, true, |buf| {
            inner.apply(buf, dt_secs, || Self::next_unit_f64(rng_state));
        });
    }
}

impl CellEffect for VignetteEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        run_scoped(buffer, ctx, false, |buf| self.apply(buf));
    }
}

impl CellEffect for BloomEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        run_scoped(buffer, ctx, false, |buf| self.apply(buf));
    }
}

impl CellEffect for CrtRollingBarEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let delta_ms = ctx.effective_delta_ms();
        run_scoped(buffer, ctx, false, |buf| self.apply(buf, delta_ms));
    }
}

impl CellEffect for RainbowTextEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let delta_secs = ctx.effective_delta_secs();
        run_scoped(buffer, ctx, false, |buf| self.apply(buf, delta_secs));
    }
}

impl CellEffect for CloudsEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let delta_secs = ctx.effective_delta_secs();
        run_scoped(buffer, ctx, false, |buf| self.apply(buf, delta_secs));
    }
}

impl CellEffect for FlamesEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let delta_secs = ctx.effective_delta_secs();
        run_scoped(buffer, ctx, false, |buf| self.apply(buf, delta_secs));
    }
}

/// Applies an inner [`CellEffect`] only to cells matching a [`CellFilter`]
/// (and optional nested region override).
pub struct FilteredEffect<E> {
    inner: E,
    filter: CellFilter,
    region: Option<Rect>,
}

impl<E: fmt::Debug> fmt::Debug for FilteredEffect<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilteredEffect")
            .field("inner", &self.inner)
            .field("filter", &self.filter)
            .field("region", &self.region)
            .finish()
    }
}

impl<E> FilteredEffect<E> {
    /// Wrap `inner` with `filter`.
    #[must_use]
    pub const fn new(inner: E, filter: CellFilter) -> Self {
        Self {
            inner,
            filter,
            region: None,
        }
    }

    /// Further restrict this effect to `region`.
    #[must_use]
    pub const fn with_region(mut self, region: Rect) -> Self {
        self.region = Some(region);
        self
    }

    /// Borrow the wrapped effect.
    #[must_use]
    pub const fn inner(&self) -> &E {
        &self.inner
    }

    /// Mutably borrow the wrapped effect.
    pub const fn inner_mut(&mut self) -> &mut E {
        &mut self.inner
    }
}

impl<E: CellEffect> CellEffect for FilteredEffect<E> {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let effective_ctx = match (ctx.region, self.region) {
            (_, None) => *ctx,
            (None, Some(r)) => ctx.with_region(r),
            (Some(a), Some(b)) => {
                let Some(c) = intersect_clip(
                    ClipRect::new(
                        i32::try_from(a.x).unwrap_or(i32::MAX),
                        i32::try_from(a.y).unwrap_or(i32::MAX),
                        a.width,
                        a.height,
                    ),
                    ClipRect::new(
                        i32::try_from(b.x).unwrap_or(i32::MAX),
                        i32::try_from(b.y).unwrap_or(i32::MAX),
                        b.width,
                        b.height,
                    ),
                ) else {
                    return;
                };
                let (Ok(x), Ok(y)) = (u32::try_from(c.x), u32::try_from(c.y)) else {
                    return;
                };
                ctx.with_region(Rect::new(x, y, c.width, c.height))
            }
        };

        let Some(bounds) = effective_ctx.effective_bounds(buffer) else {
            return;
        };

        if matches!(self.filter, CellFilter::All) {
            self.inner.apply_effect(buffer, &effective_ctx);
            return;
        }

        // Snapshot target paint inside `bounds`, run the inner effect on a
        // scratch sub-buffer, and commit only matching cells/channels.
        let mut scratch = OptimizedBuffer::new(bounds.width, bounds.height);
        for dy in 0..bounds.height {
            for dx in 0..bounds.width {
                if let (Some(src), Some(dst)) = (
                    buffer.get(bounds.x + dx, bounds.y + dy).copied(),
                    scratch.get_mut(dx, dy),
                ) {
                    *dst = src;
                }
            }
        }
        let local_ctx = EffectContext {
            delta: effective_ctx.delta,
            region: None,
            motion: effective_ctx.motion,
        };
        self.inner.apply_effect(&mut scratch, &local_ctx);

        for dy in 0..bounds.height {
            let y = bounds.y + dy;
            for dx in 0..bounds.width {
                let x = bounds.x + dx;
                let (Some(updated), Some(target)) =
                    (scratch.get(dx, dy).copied(), buffer.get_mut(x, y))
                else {
                    continue;
                };
                if !self.filter.matches(x, y, target) {
                    continue;
                }
                match self.filter {
                    CellFilter::ForegroundOnly => {
                        target.fg = updated.fg;
                        target.fg_intent = updated.fg_intent;
                    }
                    CellFilter::BackgroundOnly => {
                        target.bg = updated.bg;
                        target.bg_intent = updated.bg_intent;
                    }
                    CellFilter::All
                    | CellFilter::NonEmpty
                    | CellFilter::TextOnly
                    | CellFilter::Custom(_) => {
                        copy_cell_paint(target, &updated);
                    }
                }
            }
        }
    }
}

/// Runs a sequence of child [`CellEffect`]s in registration order.
#[derive(Default)]
pub struct SequenceEffect {
    effects: Vec<Box<dyn CellEffect>>,
}

impl fmt::Debug for SequenceEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SequenceEffect")
            .field("len", &self.effects.len())
            .finish()
    }
}

impl SequenceEffect {
    /// Create an empty effect sequence.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Append an effect to the end of the sequence.
    #[must_use]
    pub fn push(mut self, effect: impl CellEffect + 'static) -> Self {
        self.effects.push(Box::new(effect));
        self
    }

    /// Append an effect in place.
    pub fn add(&mut self, effect: impl CellEffect + 'static) {
        self.effects.push(Box::new(effect));
    }

    /// Number of child effects.
    #[must_use]
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// Whether the sequence contains no child effects.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }
}

impl CellEffect for SequenceEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        if ctx.effective_bounds(buffer).is_none() {
            return;
        }
        for effect in &mut self.effects {
            effect.apply_effect(buffer, ctx);
        }
    }
}

/// Runs sibling [`CellEffect`]s against the same pre-pass buffer snapshot and
/// merges changed paint channels in deterministic registration order.
#[derive(Default)]
pub struct ParallelEffect {
    effects: Vec<Box<dyn CellEffect>>,
}

impl fmt::Debug for ParallelEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParallelEffect")
            .field("len", &self.effects.len())
            .finish()
    }
}

impl ParallelEffect {
    /// Create an empty parallel effect group.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a sibling effect branch.
    #[must_use]
    pub fn push(mut self, effect: impl CellEffect + 'static) -> Self {
        self.effects.push(Box::new(effect));
        self
    }

    /// Add a sibling effect branch in place.
    pub fn add(&mut self, effect: impl CellEffect + 'static) {
        self.effects.push(Box::new(effect));
    }

    /// Number of sibling effect branches.
    #[must_use]
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// Whether the group contains no sibling branches.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }
}

impl CellEffect for ParallelEffect {
    fn apply_effect(&mut self, buffer: &mut OptimizedBuffer, ctx: &EffectContext) {
        let Some(bounds) = ctx.effective_bounds(buffer) else {
            return;
        };
        if self.effects.is_empty() {
            return;
        }
        if self.effects.len() == 1 {
            self.effects[0].apply_effect(buffer, ctx);
            return;
        }

        // Snapshot source region once; evaluate each branch independently on
        // the exact same source cells and merge changed paint fields in order.
        let (Ok(w_usize), Ok(h_usize)) = (
            usize::try_from(bounds.width),
            usize::try_from(bounds.height),
        ) else {
            return;
        };
        let Some(cell_count) = w_usize.checked_mul(h_usize) else {
            return;
        };
        let mut baseline = Vec::with_capacity(cell_count);
        for dy in 0..bounds.height {
            for dx in 0..bounds.width {
                baseline.push(
                    buffer
                        .get(bounds.x + dx, bounds.y + dy)
                        .copied()
                        .unwrap_or_default(),
                );
            }
        }

        let mut merged = baseline.clone();
        let mut branch_buf = OptimizedBuffer::new(bounds.width, bounds.height);
        let local_ctx = EffectContext {
            delta: ctx.delta,
            region: None,
            motion: ctx.motion,
        };

        for effect in &mut self.effects {
            for dy in 0..bounds.height {
                let row_offset = usize::try_from(dy)
                    .ok()
                    .and_then(|r| r.checked_mul(w_usize));
                let Some(row_offset) = row_offset else {
                    continue;
                };
                for dx in 0..bounds.width {
                    let Some(idx) = usize::try_from(dx)
                        .ok()
                        .and_then(|c| row_offset.checked_add(c))
                    else {
                        continue;
                    };
                    if let Some(dst) = branch_buf.get_mut(dx, dy) {
                        *dst = baseline[idx];
                    }
                }
            }
            effect.apply_effect(&mut branch_buf, &local_ctx);
            for dy in 0..bounds.height {
                let Some(row_offset) = usize::try_from(dy)
                    .ok()
                    .and_then(|r| r.checked_mul(w_usize))
                else {
                    continue;
                };
                for dx in 0..bounds.width {
                    let Some(idx) = usize::try_from(dx)
                        .ok()
                        .and_then(|c| row_offset.checked_add(c))
                    else {
                        continue;
                    };
                    let Some(after) = branch_buf.get(dx, dy).copied() else {
                        continue;
                    };
                    let base = baseline[idx];
                    let out = &mut merged[idx];
                    if after.fg != base.fg || after.fg_intent != base.fg_intent {
                        out.fg = after.fg;
                        out.fg_intent = after.fg_intent;
                    }
                    if after.bg != base.bg || after.bg_intent != base.bg_intent {
                        out.bg = after.bg;
                        out.bg_intent = after.bg_intent;
                    }
                    if after.attributes != base.attributes {
                        out.attributes = after.attributes;
                    }
                }
            }
        }

        for dy in 0..bounds.height {
            let Some(row_offset) = usize::try_from(dy)
                .ok()
                .and_then(|r| r.checked_mul(w_usize))
            else {
                continue;
            };
            for dx in 0..bounds.width {
                let Some(idx) = usize::try_from(dx)
                    .ok()
                    .and_then(|c| row_offset.checked_add(c))
                else {
                    continue;
                };
                if let Some(target) = buffer.get_mut(bounds.x + dx, bounds.y + dy) {
                    copy_cell_paint(target, &merged[idx]);
                }
            }
        }
    }
}
