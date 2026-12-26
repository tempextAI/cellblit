//! Structured, zero-ANSI frame export and bounded damage-rectangle coalescing
//! for native GPU presenters (GPU scene adapters,
//! and desktop/embedded shells).
//!
//! This module keeps native GPU/windowing ownership cleanly separated:
//! `cellblit` owns cell-buffer diffing, grapheme/hyperlink resolution,
//! coalesced run generation, cursor state, and bounded 2D damage rectangles,
//! while downstream hosts own GPU device submission and OS window management.

use std::borrow::Cow;
use std::time::Duration;

use bitflags::bitflags;

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellContent};
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::{DirtyRegion, Rect};
use crate::style::{ExtendedStyle, TextAttributes};
use crate::terminal::CursorState;

/// Default upper bound on coalesced damage rectangles emitted per frame.
///
/// Matches `DEFAULT_MAX_DAMAGE_RECTS` (`16`)
/// so scissored GPU partial-damage passes receive a bounded rectangle count.
pub const DEFAULT_MAX_DAMAGE_RECTS: usize = 16;

// Bound the pairwise merge work independently of the caller's output budget.
const MAX_DAMAGE_MERGE_CANDIDATES: usize = 4 * DEFAULT_MAX_DAMAGE_RECTS;

/// Default watchdog cap for DEC 2026 synchronized update holds (`250 ms`).
///
/// Matches `DEFAULT_MAX_SYNC_HOLD` so a
/// stalled producer or remote SSH peer cannot freeze a 120 fps GPU surface.
pub const DEFAULT_MAX_SYNC_HOLD: Duration = Duration::from_millis(250);

/// DEC Mode 2026 synchronized-frame hold metadata aligned with
/// a native GPU sync-frame queue.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct GpuSyncFrameState {
    /// Whether a DEC 2026 synchronized update bracket is currently open.
    pub sync_active: bool,
    /// Monotonic generation counter incremented on each sync-bracket transition.
    pub generation: u64,
    /// Elapsed wall time since the active sync bracket opened (`Duration::ZERO` when inactive).
    pub hold_elapsed: Duration,
}

impl GpuSyncFrameState {
    /// Construct synchronized-output state from a producer's current hold.
    #[must_use]
    pub const fn new(sync_active: bool, generation: u64, hold_elapsed: Duration) -> Self {
        Self {
            sync_active,
            generation,
            hold_elapsed,
        }
    }

    /// Whether an active synchronized-output hold has exceeded `max_hold`.
    #[must_use]
    pub fn is_hold_expired(&self, max_hold: Duration) -> bool {
        self.sync_active && self.hold_elapsed >= max_hold
    }

    /// Whether an active synchronized-output hold has exceeded [`DEFAULT_MAX_SYNC_HOLD`].
    #[must_use]
    pub fn is_default_hold_expired(&self) -> bool {
        self.is_hold_expired(DEFAULT_MAX_SYNC_HOLD)
    }
}

/// Axis-aligned integer rectangle (`[x, x+width) x [y, y+height)`) in cell or
/// scaled device-pixel coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct DamageRect {
    /// Left column (or x pixel).
    pub x: u32,
    /// Top row (or y pixel).
    pub y: u32,
    /// Width in cells (or pixels); `0` denotes an empty rectangle.
    pub width: u32,
    /// Height in rows (or pixels); `0` denotes an empty rectangle.
    pub height: u32,
}

impl DamageRect {
    /// Construct a damage rectangle from origin and extent.
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Construct a damage rectangle from a [`DirtyRegion`].
    #[must_use]
    pub const fn from_dirty_region(region: DirtyRegion) -> Self {
        Self::new(region.x, region.y, region.width, region.height)
    }

    /// Construct a damage rectangle from a [`Rect`].
    #[must_use]
    pub const fn from_rect(rect: Rect) -> Self {
        Self::new(rect.x, rect.y, rect.width, rect.height)
    }

    /// Whether this rectangle covers zero cells.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Area in cells (`width * height`).
    #[must_use]
    pub const fn area(self) -> u64 {
        (self.width as u64).saturating_mul(self.height as u64)
    }

    /// Saturating right edge (`x + width`).
    #[must_use]
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    /// Saturating bottom edge (`y + height`).
    #[must_use]
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// Whether cell `(col, row)` lies inside this rectangle.
    #[must_use]
    pub const fn contains_cell(self, col: u32, row: u32) -> bool {
        !self.is_empty()
            && col >= self.x
            && col < self.right()
            && row >= self.y
            && row < self.bottom()
    }

    /// Minimal bounding rectangle covering both `self` and `other`.
    #[must_use]
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.right().max(other.right());
        let y1 = self.bottom().max(other.bottom());
        Self::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
    }

    /// Overlap between `self` and `other`, or an empty rectangle when disjoint.
    #[must_use]
    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::default();
        }
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 <= x0 || y1 <= y0 {
            return Self::default();
        }
        Self::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Clamp this rectangle to `[0, viewport_width) x [0, viewport_height)`.
    #[must_use]
    pub fn clip_to_viewport(self, viewport_width: u32, viewport_height: u32) -> Self {
        self.intersect(Self::new(0, 0, viewport_width, viewport_height))
    }

    /// Whether `self` and `other` overlap or share a horizontal/vertical edge.
    #[must_use]
    pub const fn overlaps_or_touches(self, other: Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    /// Project cell coordinates to device-pixel coordinates using integer cell
    /// metrics for direct GPU scissor or partial-damage blit submission.
    #[must_use]
    pub const fn to_pixel_rect(self, cell_width_px: u32, cell_height_px: u32) -> Self {
        Self::new(
            self.x.saturating_mul(cell_width_px),
            self.y.saturating_mul(cell_height_px),
            self.width.saturating_mul(cell_width_px),
            self.height.saturating_mul(cell_height_px),
        )
    }
}

/// Merge touching/overlapping rectangles in place until a fixed point.
fn merge_touching_in_place(rects: &mut Vec<DamageRect>) {
    let mut merged = true;
    while merged {
        merged = false;
        let mut i = 0;
        while i < rects.len() {
            let mut j = i + 1;
            while j < rects.len() {
                if rects[i].overlaps_or_touches(rects[j]) {
                    rects[i] = rects[i].union(rects[j]);
                    rects.swap_remove(j);
                    merged = true;
                } else {
                    j += 1;
                }
            }
            i += 1;
        }
    }
}

/// Merge consecutive vertical strips that share exact `(x, width)` bounds in place.
fn merge_vertical_strips(rects: &mut Vec<DamageRect>) {
    if rects.len() <= 1 {
        return;
    }
    rects.sort_unstable_by_key(|r| (r.x, r.width, r.y));
    let mut write = 0_usize;
    for read in 1..rects.len() {
        let rect = rects[read];
        if rects[write].x == rect.x
            && rects[write].width == rect.width
            && rect.y <= rects[write].bottom()
        {
            rects[write] = rects[write].union(rect);
        } else {
            write += 1;
            rects[write] = rect;
        }
    }
    rects.truncate(write + 1);
}

/// Find the pair of rectangles whose union introduces the least wasted area.
fn best_merge_pair(rects: &[DamageRect]) -> Option<(usize, usize)> {
    let mut best: Option<(u64, u64, usize, usize)> = None;
    for i in 0..rects.len() {
        for j in (i + 1)..rects.len() {
            let union = rects[i].union(rects[j]);
            let union_area = union.area();
            let combined = rects[i].area().saturating_add(rects[j].area());
            let waste = union_area.saturating_sub(combined);
            let candidate = (waste, union_area, i, j);
            if best.is_none_or(|current| candidate < current) {
                best = Some(candidate);
            }
        }
    }
    best.map(|(_, _, i, j)| (i, j))
}

/// Coalesce row-local [`DirtyRegion`] spans into `out`, reusing its existing
/// allocation to avoid steady-state heap traffic on every frame.
///
/// Above 64 non-empty clamped spans, return one bounding rectangle in a
/// linear pass instead of running pairwise merges. Every non-empty clamped
/// cell is covered by at least one rectangle whenever `max_rects >= 1`.
pub fn coalesce_damage_rects_into(
    dirty: &[DirtyRegion],
    viewport: (u32, u32),
    max_rects: usize,
    out: &mut Vec<DamageRect>,
) {
    out.clear();
    let (vw, vh) = viewport;
    if dirty.is_empty() || vw == 0 || vh == 0 || max_rects == 0 {
        return;
    }

    let mut clipped = dirty
        .iter()
        .map(|&region| DamageRect::from_dirty_region(region).clip_to_viewport(vw, vh))
        .filter(|rect| !rect.is_empty());
    out.extend(clipped.by_ref().take(MAX_DAMAGE_MERGE_CANDIDATES));
    if let Some(overflow) = clipped.next() {
        let bounds = out
            .drain(..)
            .chain(clipped)
            .fold(overflow, DamageRect::union);
        out.push(bounds);
        return;
    }

    merge_vertical_strips(out);
    merge_touching_in_place(out);

    while out.len() > max_rects {
        let Some((i, j)) = best_merge_pair(out) else {
            break;
        };
        out[i] = out[i].union(out[j]);
        out.swap_remove(j);
        merge_touching_in_place(out);
    }

    out.sort_unstable_by_key(|r| (r.y, r.x, r.height, r.width));
}

/// Coalesce row-local [`DirtyRegion`] spans into at most `max_rects`
/// non-overlapping 2D [`DamageRect`] values clamped to `viewport`.
///
/// Every non-empty clamped cell from `dirty` is covered by at least one
/// returned rectangle whenever `max_rects >= 1`. See
/// [`coalesce_damage_rects_into`] for the fragmentation fallback.
#[must_use]
pub fn coalesce_damage_rects(
    dirty: &[DirtyRegion],
    viewport: (u32, u32),
    max_rects: usize,
) -> Vec<DamageRect> {
    let mut rects = Vec::new();
    coalesce_damage_rects_into(dirty, viewport, max_rects, &mut rects);
    rects
}

/// Controls which cells are emitted into [`GpuFrameExport::background_runs`]
/// and [`GpuFrameExport::text_runs`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GpuExportScope {
    /// Emit coalesced runs covering the full viewport regardless of damage.
    #[default]
    Full,
    /// Emit runs only for cells intersecting [`GpuFrameExport::damage`].
    ///
    /// Unchanged frames produce zero background runs and zero text runs.
    DamagedOnly,
}

/// Options controlling structured frame export for GPU hosts.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GpuExportOptions {
    /// Whether to export full-frame runs or only runs inside damaged rectangles.
    pub scope: GpuExportScope,
    /// Maximum number of coalesced [`DamageRect`] entries emitted per frame.
    pub max_damage_rects: usize,
    /// Optional clear background color omitted from [`GpuFrameExport::background_runs`]
    /// when the host clears its render target with that color.
    pub omit_default_background: Option<Rgba>,
    /// Omit fully transparent background runs (`color.a <= 0.0`) so composited
    /// GPU surfaces do not submit zero-alpha background quads while still
    /// reporting [`GpuFrameFeatures::TRANSPARENT_BG`] and exporting text runs.
    pub omit_transparent_backgrounds: bool,
    /// Force secure [`InputRenderable`](crate::retained::InputRenderable) nodes
    /// to render masked during [`CliRenderer::render_frame_export`](crate::retained::CliRenderer::render_frame_export),
    /// even when revealed on screen.
    pub redact_secure_inputs: bool,
}

impl Default for GpuExportOptions {
    fn default() -> Self {
        Self {
            scope: GpuExportScope::Full,
            max_damage_rects: DEFAULT_MAX_DAMAGE_RECTS,
            omit_default_background: None,
            omit_transparent_backgrounds: false,
            redact_secure_inputs: false,
        }
    }
}

impl GpuExportOptions {
    /// Export full-frame background and text runs with bounded damage metadata.
    #[must_use]
    pub const fn full() -> Self {
        Self {
            scope: GpuExportScope::Full,
            max_damage_rects: DEFAULT_MAX_DAMAGE_RECTS,
            omit_default_background: None,
            omit_transparent_backgrounds: false,
            redact_secure_inputs: false,
        }
    }

    /// Export only background and text runs inside coalesced damage rectangles.
    #[must_use]
    pub const fn damaged_only() -> Self {
        Self {
            scope: GpuExportScope::DamagedOnly,
            max_damage_rects: DEFAULT_MAX_DAMAGE_RECTS,
            omit_default_background: None,
            omit_transparent_backgrounds: false,
            redact_secure_inputs: false,
        }
    }

    /// Set the maximum number of coalesced damage rectangles per frame.
    #[must_use]
    pub const fn with_max_damage_rects(mut self, max_damage_rects: usize) -> Self {
        self.max_damage_rects = max_damage_rects;
        self
    }

    /// Omit solid background runs matching `color` when the GPU host clears
    /// its target with that color.
    #[must_use]
    pub const fn with_omit_default_background(mut self, color: Rgba) -> Self {
        self.omit_default_background = Some(color);
        self
    }

    /// Omit fully transparent (`alpha <= 0.0`) background runs while preserving
    /// translucent (`0 < alpha < 1`) runs, text runs, and
    /// [`GpuFrameFeatures::TRANSPARENT_BG`].
    #[must_use]
    pub const fn with_omit_transparent_backgrounds(mut self, omit: bool) -> Self {
        self.omit_transparent_backgrounds = omit;
        self
    }

    /// Force secure [`InputRenderable`](crate::retained::InputRenderable) nodes
    /// to export masked bullets even when revealed on screen.
    #[must_use]
    pub const fn with_redact_secure_inputs(mut self, redact: bool) -> Self {
        self.redact_secure_inputs = redact;
        self
    }
}

bitflags! {
    /// Summary of visual features present in a [`GpuFrameExport`].
    ///
    /// Allows strict downstream scene adapters (such as GPU scene adapters)
    /// to check compatibility in O(1) without rescanning every cell.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct GpuFrameFeatures: u32 {
        /// At least one exported cell color has alpha != 1.0.
        const ALPHA            = 1 << 0;
        /// The hardware/overlay cursor is visible.
        const VISIBLE_CURSOR   = 1 << 1;
        /// At least one exported cell has [`TextAttributes::DIM`].
        const DIM              = 1 << 2;
        /// At least one exported cell has [`TextAttributes::BLINK`].
        const BLINK            = 1 << 3;
        /// At least one exported text run carries a resolved OSC 8 hyperlink.
        const HYPERLINKS       = 1 << 4;
        /// At least one exported cell carries extended underline/overline style.
        const UNDERLINE_STYLE  = 1 << 5;
        /// At least one reserved inline graphics region is active on this frame.
        const GRAPHICS_REGIONS = 1 << 6;
        /// At least one exported cluster occupies more than 1 cell or uses a grapheme cluster.
        const WIDE_GRAPHEMES   = 1 << 7;
        /// At least one exported cell has a fully transparent background (`bg.a <= 0.0`).
        const TRANSPARENT_BG   = 1 << 8;
    }
}

/// Coalesced horizontal background fill span in cell coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct GpuBackgroundRun {
    /// Starting column in cells.
    pub x: u32,
    /// Row in cells.
    pub y: u32,
    /// Span width in cells.
    pub width: u32,
    /// Effective background color (after `INVERSE` resolution).
    pub color: Rgba,
}

/// Coalesced horizontal styled text run with resolved UTF-8 graphemes and exact
/// per-cluster cell advances.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GpuTextRun {
    /// Starting column in cells.
    pub x: u32,
    /// Row in cells.
    pub y: u32,
    /// Total occupied width in cells (`sum(cell_advances)`).
    pub cell_width: u32,
    /// Resolved UTF-8 text covering all clusters in this run.
    pub text: String,
    /// Cell advance (`1` for narrow, `2` for wide) for each cluster in `text`.
    pub cell_advances: Vec<u8>,
    /// Effective foreground color (after `INVERSE` resolution).
    pub fg: Rgba,
    /// Effective background color (after `INVERSE` resolution).
    pub bg: Rgba,
    /// Style attribute flags (with link ID bits cleared).
    pub attributes: TextAttributes,
    /// Extended underline style, underline color, and overline metadata.
    pub ext: ExtendedStyle,
    /// OSC 8 hyperlink pool ID carried on this run, if any.
    pub link_id: Option<u32>,
    /// Resolved OSC 8 hyperlink URL, if present on this run.
    pub link_url: Option<String>,
}

/// Zero-ANSI structured frame export for native GPU presenters and external
/// scene bridges.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct GpuFrameExport {
    /// Monotonic exported frame sequence number.
    pub frame_seq: u64,
    /// Viewport width in cells.
    pub width: u32,
    /// Viewport height in cells.
    pub height: u32,
    /// Whether this frame represents a full repaint of the viewport.
    pub full_redraw: bool,
    /// Whether synchronized-output framing (DEC mode 2026) is enabled.
    pub synchronized_output: bool,
    /// DEC 2026 synchronized-frame hold metadata (`sync_active`, `generation`, `hold_elapsed`).
    pub sync_frame: GpuSyncFrameState,
    /// Bounded, non-overlapping coalesced 2D damage rectangles.
    pub damage: Vec<DamageRect>,
    /// Coalesced horizontal background fill spans.
    pub background_runs: Vec<GpuBackgroundRun>,
    /// Coalesced horizontal styled text runs with resolved graphemes and URLs.
    pub text_runs: Vec<GpuTextRun>,
    /// Cursor position, visibility, shape, blink, and color.
    pub cursor: CursorState,
    /// Reserved inline graphics rectangles (Kitty/Sixel/Surface placements).
    pub reserved_regions: Vec<Rect>,
    /// O(1) feature summary flags observed while building this frame.
    pub features_used: GpuFrameFeatures,
}

impl GpuFrameExport {
    /// Whether no cells were damaged on this frame.
    #[must_use]
    pub fn is_empty_damage(&self) -> bool {
        self.damage.is_empty()
    }

    /// Total number of cells covered by [`Self::damage`].
    #[must_use]
    pub fn damaged_cell_area(&self) -> u64 {
        self.damage
            .iter()
            .fold(0_u64, |acc, rect| acc.saturating_add(rect.area()))
    }

    /// Total number of cells in the viewport (`width * height`).
    #[must_use]
    pub const fn total_cells(&self) -> u64 {
        (self.width as u64).saturating_mul(self.height as u64)
    }
}

/// Input parameters for [`export_buffer_frame`].
#[derive(Clone, Copy, Debug, Default)]
#[non_exhaustive]
pub struct GpuFrameMetadata<'a> {
    /// Monotonic frame sequence number.
    pub frame_seq: u64,
    /// Whether this frame is a full repaint.
    pub full_redraw: bool,
    /// Whether DEC mode 2026 synchronized output is enabled.
    pub synchronized_output: bool,
    /// DEC 2026 synchronized-frame hold metadata.
    pub sync_frame: GpuSyncFrameState,
    /// Pre-coalesced damage rectangles for this frame.
    pub damage: &'a [DamageRect],
    /// Current cursor state.
    pub cursor: CursorState,
    /// Active reserved inline graphics regions.
    pub reserved_regions: &'a [Rect],
}

impl<'a> GpuFrameMetadata<'a> {
    /// Construct metadata for a frame and its pre-coalesced damage rectangles.
    /// Set `full_redraw` if the frame is a full repaint.
    #[must_use]
    pub fn new(frame_seq: u64, damage: &'a [DamageRect]) -> Self {
        Self {
            frame_seq,
            damage,
            ..Self::default()
        }
    }
}

fn rgba_bits_eq(a: Rgba, b: Rgba) -> bool {
    a.r.to_bits() == b.r.to_bits()
        && a.g.to_bits() == b.g.to_bits()
        && a.b.to_bits() == b.b.to_bits()
        && a.a.to_bits() == b.a.to_bits()
}

fn effective_colors(cell: &Cell) -> (Rgba, Rgba) {
    if cell.attributes.contains(TextAttributes::INVERSE) {
        (cell.bg, cell.fg)
    } else {
        (cell.fg, cell.bg)
    }
}

/// Collect sorted, non-overlapping `[start_col, end_col)` intervals on `row`
/// covered by `damage` and clamped to `width`.
fn collect_row_damage_intervals(
    row: u32,
    width: u32,
    damage: &[DamageRect],
    out: &mut Vec<(u32, u32)>,
) {
    out.clear();
    for rect in damage {
        if row >= rect.y && row < rect.bottom() && !rect.is_empty() {
            let start = rect.x.min(width);
            let end = rect.right().min(width);
            if start < end {
                out.push((start, end));
            }
        }
    }
    if out.len() <= 1 {
        return;
    }
    out.sort_unstable_by_key(|&(start, end)| (start, end));
    let mut write = 0_usize;
    for read in 1..out.len() {
        let (start, end) = out[read];
        if start <= out[write].1 {
            out[write].1 = out[write].1.max(end);
        } else {
            write += 1;
            out[write] = (start, end);
        }
    }
    out.truncate(write + 1);
}

fn push_background_cell(
    runs: &mut Vec<GpuBackgroundRun>,
    col: u32,
    row: u32,
    color: Rgba,
    omit: Option<Rgba>,
    omit_transparent: bool,
) {
    if (omit_transparent && color.a <= 0.0) || omit.is_some_and(|clear| rgba_bits_eq(color, clear))
    {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.y == row
        && last.x.saturating_add(last.width) == col
        && rgba_bits_eq(last.color, color)
    {
        last.width = last.width.saturating_add(1);
    } else {
        runs.push(GpuBackgroundRun {
            x: col,
            y: row,
            width: 1,
            color,
        });
    }
}

fn resolve_cell_cluster<'a>(
    content: CellContent,
    pool: Option<&'a GraphemePool>,
    char_buf: &'a mut [u8; 4],
) -> Option<(Cow<'a, str>, u8, bool)> {
    match content {
        CellContent::Char(ch) => {
            let width = crate::unicode::display_width_char(ch).clamp(1, 2) as u8;
            let text = ch.encode_utf8(char_buf);
            Some((Cow::Borrowed(text), width, width > 1))
        }
        CellContent::Grapheme(id) => {
            let text = pool
                .and_then(|local| crate::grapheme_pool::resolve_managed(local, id))
                .or_else(|| crate::grapheme_pool::resolve_global(id).map(Cow::Owned))
                .unwrap_or(Cow::Borrowed(" "));
            let width = id.width().clamp(1, 255) as u8;
            Some((text, width, true))
        }
        CellContent::Empty => Some((Cow::Borrowed(" "), 1, false)),
        CellContent::Continuation => None,
    }
}

fn cell_has_visible_decoration(flags: TextAttributes, ext: ExtendedStyle, has_link: bool) -> bool {
    has_link
        || flags.intersects(TextAttributes::UNDERLINE | TextAttributes::STRIKETHROUGH)
        || !ext.is_empty()
}

fn record_cell_features(
    features: &mut GpuFrameFeatures,
    fg: Rgba,
    bg: Rgba,
    flags: TextAttributes,
    ext: ExtendedStyle,
    is_wide_or_grapheme: bool,
) {
    if (fg.a - 1.0).abs() > f32::EPSILON || (bg.a - 1.0).abs() > f32::EPSILON {
        features.insert(GpuFrameFeatures::ALPHA);
    }
    if bg.a <= 0.0 {
        features.insert(GpuFrameFeatures::TRANSPARENT_BG);
    }
    if flags.contains(TextAttributes::DIM) {
        features.insert(GpuFrameFeatures::DIM);
    }
    if flags.contains(TextAttributes::BLINK) {
        features.insert(GpuFrameFeatures::BLINK);
    }
    if !ext.is_empty() {
        features.insert(GpuFrameFeatures::UNDERLINE_STYLE);
    }
    if is_wide_or_grapheme {
        features.insert(GpuFrameFeatures::WIDE_GRAPHEMES);
    }
}

struct PendingRunSpaces {
    row: u32,
    next_col: u32,
    count: u32,
}

impl PendingRunSpaces {
    const fn empty() -> Self {
        Self {
            row: 0,
            next_col: 0,
            count: 0,
        }
    }

    fn clear(&mut self) {
        self.count = 0;
    }

    fn matches_run(
        run: &GpuTextRun,
        fg: Rgba,
        bg: Rgba,
        flags: TextAttributes,
        ext: ExtendedStyle,
        link_id: Option<u32>,
        link_url: Option<&str>,
    ) -> bool {
        run.attributes == flags
            && run.ext == ext
            && rgba_bits_eq(run.fg, fg)
            && rgba_bits_eq(run.bg, bg)
            && run.link_id == link_id
            && run.link_url.as_deref() == link_url
    }

    #[allow(clippy::too_many_arguments)]
    fn try_record_space(
        &mut self,
        runs: &[GpuTextRun],
        col: u32,
        row: u32,
        fg: Rgba,
        bg: Rgba,
        flags: TextAttributes,
        ext: ExtendedStyle,
        link_id: Option<u32>,
        link_url: Option<&str>,
    ) {
        let Some(last) = runs.last() else {
            self.clear();
            return;
        };
        let expected_col = if self.count > 0 && self.row == row {
            self.next_col
        } else {
            last.x.saturating_add(last.cell_width)
        };
        if last.y == row
            && col == expected_col
            && Self::matches_run(last, fg, bg, flags, ext, link_id, link_url)
        {
            self.row = row;
            self.next_col = col.saturating_add(1);
            self.count = self.count.saturating_add(1);
        } else {
            self.clear();
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_cluster(
        &mut self,
        runs: &mut Vec<GpuTextRun>,
        col: u32,
        row: u32,
        cluster: &str,
        advance: u8,
        fg: Rgba,
        bg: Rgba,
        flags: TextAttributes,
        ext: ExtendedStyle,
        link_id: Option<u32>,
        link_url: Option<&str>,
    ) {
        if let Some(last) = runs.last_mut()
            && last.y == row
            && Self::matches_run(last, fg, bg, flags, ext, link_id, link_url)
        {
            let run_end = last.x.saturating_add(last.cell_width);
            if col == run_end && self.count == 0 {
                last.text.push_str(cluster);
                last.cell_advances.push(advance);
                last.cell_width = last.cell_width.saturating_add(u32::from(advance));
                return;
            }
            if self.count > 0 && self.row == row && col == self.next_col {
                let spaces = self.count as usize;
                last.text.reserve(spaces + cluster.len());
                last.cell_advances.reserve(spaces + 1);
                for _ in 0..spaces {
                    last.text.push(' ');
                    last.cell_advances.push(1);
                }
                last.text.push_str(cluster);
                last.cell_advances.push(advance);
                last.cell_width = last
                    .cell_width
                    .saturating_add(self.count)
                    .saturating_add(u32::from(advance));
                self.clear();
                return;
            }
        }
        self.clear();
        runs.push(GpuTextRun {
            x: col,
            y: row,
            cell_width: u32::from(advance),
            text: cluster.to_owned(),
            cell_advances: vec![advance],
            fg,
            bg,
            attributes: flags,
            ext,
            link_id,
            link_url: link_url.map(str::to_owned),
        });
    }
}

/// Build a structured [`GpuFrameExport`] directly from an [`OptimizedBuffer`]
/// and optional [`GraphemePool`] and [`LinkPool`] without emitting ANSI
/// sequences.
#[must_use]
pub fn export_buffer_frame(
    buffer: &OptimizedBuffer,
    grapheme_pool: Option<&GraphemePool>,
    link_pool: Option<&LinkPool>,
    meta: GpuFrameMetadata<'_>,
    options: GpuExportOptions,
) -> GpuFrameExport {
    let (width, height) = buffer.size();
    let mut features = GpuFrameFeatures::empty();
    if meta.cursor.visible {
        features.insert(GpuFrameFeatures::VISIBLE_CURSOR);
    }
    if !meta.reserved_regions.is_empty() {
        features.insert(GpuFrameFeatures::GRAPHICS_REGIONS);
    }

    let damage = meta.damage.to_vec();
    let reserved_regions = meta.reserved_regions.to_vec();
    if width == 0
        || height == 0
        || (options.scope == GpuExportScope::DamagedOnly && damage.is_empty())
    {
        return GpuFrameExport {
            frame_seq: meta.frame_seq,
            width,
            height,
            full_redraw: meta.full_redraw,
            synchronized_output: meta.synchronized_output,
            sync_frame: meta.sync_frame,
            damage,
            background_runs: Vec::new(),
            text_runs: Vec::new(),
            cursor: meta.cursor,
            reserved_regions,
            features_used: features,
        };
    }

    let mut background_runs = Vec::new();
    let mut text_runs = Vec::new();
    let cells = buffer.cells();
    let width_usize = width as usize;
    let damaged_only = options.scope == GpuExportScope::DamagedOnly;
    let mut row_intervals: Vec<(u32, u32)> = Vec::new();

    for (row_usize, row_cells) in cells
        .chunks_exact(width_usize)
        .take(height as usize)
        .enumerate()
    {
        let row = row_usize as u32;
        if damaged_only {
            collect_row_damage_intervals(row, width, &damage, &mut row_intervals);
            if row_intervals.is_empty() {
                continue;
            }
        } else {
            row_intervals.clear();
            row_intervals.push((0, width));
        }

        let mut char_buf = [0u8; 4];
        let mut pending_spaces = PendingRunSpaces::empty();
        for &(start_col, end_col) in &row_intervals {
            pending_spaces.clear();
            for col in start_col..end_col {
                let cell = &row_cells[col as usize];
                let (fg, bg) = effective_colors(cell);
                let flags = cell.attributes.flags_only();
                let link_id = cell.attributes.link_id();
                let link_url = link_id.and_then(|id| link_pool.and_then(|pool| pool.get(id)));

                push_background_cell(
                    &mut background_runs,
                    col,
                    row,
                    bg,
                    options.omit_default_background,
                    options.omit_transparent_backgrounds,
                );

                let Some((cluster, advance, wide)) =
                    resolve_cell_cluster(cell.content, grapheme_pool, &mut char_buf)
                else {
                    // Continuation cell: background already emitted above.
                    if (bg.a - 1.0).abs() > f32::EPSILON {
                        features.insert(GpuFrameFeatures::ALPHA);
                    }
                    if bg.a <= 0.0 {
                        features.insert(GpuFrameFeatures::TRANSPARENT_BG);
                    }
                    continue;
                };

                record_cell_features(&mut features, fg, bg, flags, cell.ext, wide);

                if flags.contains(TextAttributes::HIDDEN) {
                    pending_spaces.clear();
                    continue;
                }
                let has_link = link_url.is_some();
                if has_link {
                    features.insert(GpuFrameFeatures::HYPERLINKS);
                }
                if cluster.as_ref() == " "
                    && !cell_has_visible_decoration(flags, cell.ext, has_link)
                {
                    pending_spaces.try_record_space(
                        &text_runs, col, row, fg, bg, flags, cell.ext, link_id, link_url,
                    );
                    continue;
                }

                pending_spaces.push_cluster(
                    &mut text_runs,
                    col,
                    row,
                    cluster.as_ref(),
                    advance,
                    fg,
                    bg,
                    flags,
                    cell.ext,
                    link_id,
                    link_url,
                );
            }
        }
    }

    GpuFrameExport {
        frame_seq: meta.frame_seq,
        width,
        height,
        full_redraw: meta.full_redraw,
        synchronized_output: meta.synchronized_output,
        sync_frame: meta.sync_frame,
        damage,
        background_runs,
        text_runs,
        cursor: meta.cursor,
        reserved_regions,
        features_used: features,
    }
}
