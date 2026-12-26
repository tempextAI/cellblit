//! Damaged-row band repaint for [`CliRenderer`](super::CliRenderer)
//! (GH #32 / upstream PR #1810).
//!
//! Small-change frames group dirty vertical ranges into at most 16 bands, clear
//! only those rows (orphaning displaced global graphemes), and repaint only the
//! top-level subtrees whose paint bounds intersect each band, scissored to that
//! band.

use std::collections::{HashMap, HashSet};

use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::retained::base::{Renderable, RenderableHandle, RootRenderable};
use crate::retained::render_command::{collect_render_commands, execute_render_commands};

/// Maximum number of merged damaged-row bands per frame (upstream PR #1810).
pub(super) const MAX_DAMAGED_BANDS: usize = 16;

/// Which persistent frame buffer the last snapshot describes, so switching
/// between terminal-backed `render_frame` and `render_frame_headless` on the
/// same `CliRenderer` never reuses bands from a different buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BandTarget {
    PrimitiveFront,
    HeadlessBack,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChildSnapshot {
    handle: RenderableHandle,
    rect: Rect,
    z_index: i32,
}

#[derive(Debug)]
pub(super) struct BandRepaintState {
    enabled: bool,
    prev_target: Option<BandTarget>,
    prev_root_visible: bool,
    prev_children: Vec<ChildSnapshot>,
    prev_complete: bool,
    last_band_repainted: bool,
    last_bands: Vec<(u32, u32)>,
    last_cells_cleared: usize,
}

impl Default for BandRepaintState {
    fn default() -> Self {
        Self {
            enabled: true,
            prev_target: None,
            prev_root_visible: true,
            prev_children: Vec::new(),
            prev_complete: false,
            last_band_repainted: false,
            last_bands: Vec::new(),
            last_cells_cleared: 0,
        }
    }
}

impl BandRepaintState {
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.invalidate();
        }
    }

    pub(super) const fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn invalidate(&mut self) {
        self.prev_target = None;
        self.prev_children.clear();
        self.prev_complete = false;
    }

    /// Record a skipped clean frame (`can_reuse`) so inspection metrics reflect
    /// that zero rows were cleared or band-repainted, while keeping the prior
    /// snapshot intact for the next dirty frame.
    pub(super) fn record_skipped_frame(&mut self) {
        self.last_band_repainted = false;
        self.last_bands.clear();
        self.last_cells_cleared = 0;
    }

    pub(super) const fn last_band_repainted(&self) -> bool {
        self.last_band_repainted
    }

    pub(super) fn last_bands(&self) -> &[(u32, u32)] {
        &self.last_bands
    }

    pub(super) const fn last_cells_cleared(&self) -> usize {
        self.last_cells_cleared
    }

    /// Record a full-frame repaint and snapshot the current visible tree so the
    /// next small-change frame can use damaged-row band repaint.
    pub(super) fn record_full_frame(
        &mut self,
        target: BandTarget,
        root: &RootRenderable,
        width: u32,
        height: u32,
        post_process_empty: bool,
    ) {
        let root_visible = root.visible();
        let (curr, complete) = if post_process_empty && root_visible {
            snapshot_root_children(root, width, height)
        } else {
            (Vec::new(), false)
        };
        self.prev_target = Some(target);
        self.prev_root_visible = root_visible;
        self.prev_children = curr.into_iter().map(|(snap, _, _)| snap).collect();
        self.prev_complete = complete;
        self.last_band_repainted = false;
        self.last_bands.clear();
        self.last_cells_cleared = (width as usize).saturating_mul(height as usize);
    }

    /// Plan a damaged-row band repaint for the current frame. Returns `None`
    /// when a full repaint is required (disabled, first frame, target switch,
    /// hidden root, unbounded visible child, sibling reorder, or full-screen
    /// damage).
    pub(super) fn plan(
        &self,
        target: BandTarget,
        root: &RootRenderable,
        width: u32,
        height: u32,
        can_use_prev: bool,
    ) -> Option<BandRepaintPlan> {
        if !self.enabled
            || !can_use_prev
            || !self.prev_complete
            || self.prev_target != Some(target)
            || !self.prev_root_visible
            || !root.visible()
            || width == 0
            || height == 0
        {
            return None;
        }
        let (curr, complete) = snapshot_root_children(root, width, height);
        if !complete {
            return None;
        }

        let prev_map: HashMap<RenderableHandle, (usize, ChildSnapshot)> = self
            .prev_children
            .iter()
            .enumerate()
            .map(|(idx, snap)| (snap.handle, (idx, *snap)))
            .collect();
        let curr_handles: HashSet<RenderableHandle> =
            curr.iter().map(|(snap, _, _)| snap.handle).collect();

        // Detect relative reordering of surviving siblings in O(n) without
        // false positives when unrelated siblings are added or removed.
        let mut last_prev_idx: Option<usize> = None;
        let mut raw_intervals: Vec<(u32, u32)> = Vec::new();

        for prev in &self.prev_children {
            if !curr_handles.contains(&prev.handle) {
                push_rect_rows(&mut raw_intervals, prev.rect, height);
            }
        }

        for (snap, _, is_dirty) in &curr {
            if let Some(&(prev_idx, prev)) = prev_map.get(&snap.handle) {
                if let Some(last) = last_prev_idx
                    && prev_idx <= last
                {
                    return None;
                }
                last_prev_idx = Some(prev_idx);
                if *is_dirty || snap.rect != prev.rect || snap.z_index != prev.z_index {
                    push_rect_rows(&mut raw_intervals, prev.rect, height);
                    push_rect_rows(&mut raw_intervals, snap.rect, height);
                }
            } else {
                push_rect_rows(&mut raw_intervals, snap.rect, height);
            }
        }

        let bands = coalesce_bands(raw_intervals, MAX_DAMAGED_BANDS);
        let damaged_rows: u32 = bands
            .iter()
            .map(|&(y0, y1)| y1.saturating_sub(y0))
            .fold(0u32, u32::saturating_add);
        if bands.is_empty() || damaged_rows >= height {
            return None;
        }

        Some(BandRepaintPlan {
            target,
            bands,
            damaged_rows,
            curr,
        })
    }

    /// Execute a previously planned band repaint into `buffer` and update state.
    pub(super) fn execute(
        &mut self,
        plan: BandRepaintPlan,
        root: &RootRenderable,
        buffer: &mut OptimizedBuffer,
        background_color: Rgba,
        delta_time: f64,
    ) {
        let width = buffer.width();
        let mut draw_order: Vec<(usize, Rect, i32)> = plan
            .curr
            .iter()
            .map(|(snap, child_idx, _)| (*child_idx, snap.rect, snap.z_index))
            .collect();
        draw_order.sort_by_key(|&(child_idx, _, z)| (z, child_idx));

        let mut commands = Vec::new();
        for &(y0, y1) in &plan.bands {
            let band_h = y1.saturating_sub(y0);
            if band_h == 0 {
                continue;
            }
            buffer.clear_rect_orphaning(0, y0, width, band_h, background_color);
            buffer.push_scissor(ClipRect::new(
                0,
                i32::try_from(y0).unwrap_or(i32::MAX),
                width,
                band_h,
            ));
            for &(child_idx, rect, _) in &draw_order {
                if rect.height == 0 {
                    continue;
                }
                let r_end = rect.y.saturating_add(rect.height);
                if rect.y < y1 && r_end > y0 {
                    commands.clear();
                    collect_render_commands(root.state.children[child_idx].as_ref(), &mut commands);
                    execute_render_commands(&commands, buffer, delta_time);
                }
            }
            buffer.pop_scissor();
        }

        self.prev_target = Some(plan.target);
        self.prev_root_visible = true;
        self.prev_children = plan.curr.into_iter().map(|(snap, _, _)| snap).collect();
        self.prev_complete = true;
        self.last_band_repainted = true;
        self.last_bands = plan.bands;
        self.last_cells_cleared = (plan.damaged_rows as usize).saturating_mul(width as usize);
    }
}

pub(super) struct BandRepaintPlan {
    target: BandTarget,
    pub(super) bands: Vec<(u32, u32)>,
    damaged_rows: u32,
    curr: Vec<(ChildSnapshot, usize, bool)>,
}

fn push_rect_rows(out: &mut Vec<(u32, u32)>, rect: Rect, frame_height: u32) {
    if rect.height == 0 || rect.y >= frame_height {
        return;
    }
    let y0 = rect.y;
    let y1 = rect.y.saturating_add(rect.height).min(frame_height);
    if y0 < y1 {
        out.push((y0, y1));
    }
}

fn coalesce_bands(mut intervals: Vec<(u32, u32)>, max_bands: usize) -> Vec<(u32, u32)> {
    intervals.retain(|&(y0, y1)| y0 < y1);
    if intervals.is_empty() {
        return Vec::new();
    }
    intervals.sort_unstable_by_key(|&(y0, y1)| (y0, y1));

    let mut merged: Vec<(u32, u32)> = Vec::with_capacity(intervals.len());
    for (y0, y1) in intervals {
        if let Some(last) = merged.last_mut()
            && y0 <= last.1
        {
            last.1 = last.1.max(y1);
        } else {
            merged.push((y0, y1));
        }
    }

    while merged.len() > max_bands {
        let mut best_i = 0usize;
        let mut best_gap = u32::MAX;
        for i in 0..(merged.len() - 1) {
            let gap = merged[i + 1].0.saturating_sub(merged[i].1);
            if gap < best_gap {
                best_gap = gap;
                best_i = i;
            }
        }
        merged[best_i].1 = merged[best_i + 1].1;
        merged.remove(best_i + 1);
    }
    merged
}

fn snapshot_root_children(
    root: &RootRenderable,
    width: u32,
    height: u32,
) -> (Vec<(ChildSnapshot, usize, bool)>, bool) {
    let mut out = Vec::with_capacity(root.state.children.len());
    for (idx, child) in root.state.children.iter().enumerate() {
        if !child.visible() || child.is_destroyed() {
            continue;
        }
        let Some(rect) = subtree_bounds(child.as_ref(), width, height) else {
            return (Vec::new(), false);
        };
        let dirty = child.is_subtree_dirty();
        out.push((
            ChildSnapshot {
                handle: child.handle(),
                rect,
                z_index: child.z_index(),
            },
            idx,
            dirty,
        ));
    }
    (out, true)
}

fn subtree_bounds(node: &dyn Renderable, width: u32, height: u32) -> Option<Rect> {
    let state = node.state();
    // Closure draw hooks may paint outside `paint_bounds()`; fall back to a
    // full frame when any visible node carries a per-instance draw hook.
    if state.listeners.has_render_hooks() {
        return None;
    }
    // Use `paint_bounds()` rather than `hit_rect()` so multiline legacy
    // TextRenderables whose lines extend past an explicit `height` are never
    // under-measured and never leave stale rows behind.
    let own_rect = if state.width == Some(0) || state.height == Some(0) {
        Rect::new(0, 0, 0, 0)
    } else {
        node.paint_bounds(width, height)?
    };
    let mut bounds = clamp_rect(own_rect, width, height);
    if state.children.is_empty() {
        return Some(bounds);
    }
    // Renderables like ScrollBoxRenderable draw and clip all children inside
    // their own render(), contributing no child render commands.
    let mut child_cmds = Vec::new();
    node.collect_child_render_commands(&mut child_cmds);
    if child_cmds.is_empty() {
        return Some(bounds);
    }
    let clip = node.scissor_rect().map(|c| {
        let x0 = c.x.max(0) as u32;
        let y0 = c.y.max(0) as u32;
        let x1 = c.x.saturating_add_unsigned(c.width).max(0) as u32;
        let y1 = c.y.saturating_add_unsigned(c.height).max(0) as u32;
        clamp_rect(
            Rect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)),
            width,
            height,
        )
    });
    for child in &state.children {
        if !child.visible() || child.is_destroyed() {
            continue;
        }
        let mut child_rect = subtree_bounds(child.as_ref(), width, height)?;
        if let Some(c) = clip {
            child_rect = intersect_rect(child_rect, c);
        }
        bounds = union_rect(bounds, child_rect);
    }
    Some(bounds)
}

fn clamp_rect(rect: Rect, width: u32, height: u32) -> Rect {
    if rect.width == 0 || rect.height == 0 || rect.x >= width || rect.y >= height {
        return Rect::new(0, 0, 0, 0);
    }
    let x1 = rect.x.saturating_add(rect.width).min(width);
    let y1 = rect.y.saturating_add(rect.height).min(height);
    Rect::new(rect.x, rect.y, x1 - rect.x, y1 - rect.y)
}

fn union_rect(a: Rect, b: Rect) -> Rect {
    if a.width == 0 || a.height == 0 {
        return b;
    }
    if b.width == 0 || b.height == 0 {
        return a;
    }
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
    let y1 =
        a.y.saturating_add(a.height)
            .max(b.y.saturating_add(b.height));
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn intersect_rect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.x.saturating_add(a.width).min(b.x.saturating_add(b.width));
    let y1 =
        a.y.saturating_add(a.height)
            .min(b.y.saturating_add(b.height));
    if x0 >= x1 || y0 >= y1 {
        Rect::new(0, 0, 0, 0)
    } else {
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}
