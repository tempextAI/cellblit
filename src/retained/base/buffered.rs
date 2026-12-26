//! Reusable offscreen cell buffers for retained containers and buffered
//! renderable layers.

use std::cell::RefCell;

use super::Renderable;
use super::support::{render_children_with_commands, render_children_with_commands_culled};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;

/// Cached offscreen cell buffer for a renderable with `buffered = true`.
#[derive(Debug)]
pub(in crate::retained) struct BufferedLayerCache {
    pub(in crate::retained) buffer: OptimizedBuffer,
    pub(in crate::retained) left: i32,
    pub(in crate::retained) top: i32,
    pub(in crate::retained) width: u32,
    pub(in crate::retained) height: u32,
    pub(in crate::retained) target_width: u32,
    pub(in crate::retained) target_height: u32,
    pub(in crate::retained) valid: bool,
}

/// A clipped window copied from a reusable child-render buffer.
///
/// Children draw in content coordinates. `source_left` and `source_top` choose
/// the visible part of that content, while `destination_left` and
/// `destination_top` place the window in the parent frame. This is the shared
/// offset and clipping contract for retained containers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChildRenderRegion {
    /// Column in the target buffer where the window's left edge lands, in
    /// cells; may be negative.
    pub destination_left: i32,
    /// Row in the target buffer where the window's top edge lands, in cells;
    /// may be negative.
    pub destination_top: i32,
    /// First content column copied from the child buffer, in cells.
    pub source_left: u32,
    /// First content row copied from the child buffer, in cells.
    pub source_top: u32,
    /// Window width in cells; 0 copies nothing. The copy stops at the child
    /// buffer's right edge.
    pub width: u32,
    /// Window height in cells; 0 copies nothing. The copy stops at the child
    /// buffer's bottom edge.
    pub height: u32,
    /// Whether to blend the copied cells by alpha. Blending happens only when
    /// the target buffer also respects alpha; otherwise cells replace the
    /// target's cells.
    pub alpha_blend: bool,
}

impl ChildRenderRegion {
    /// Create a full window from the child buffer's origin with alpha blending.
    #[must_use]
    pub const fn new(destination_left: i32, destination_top: i32, width: u32, height: u32) -> Self {
        Self {
            destination_left,
            destination_top,
            source_left: 0,
            source_top: 0,
            width,
            height,
            alpha_blend: true,
        }
    }
}

/// Reusable offscreen target for retained container children.
///
/// [`Renderable::render`] deliberately keeps its original low-level signature,
/// so a parent that needs to displace or clip descendants renders them here and
/// copies a [`ChildRenderRegion`] into the frame. The buffer is retained across
/// frames; containers do not allocate a fresh cell grid on every draw. Such a
/// container must override [`Renderable::render_recursive`] so the default walk
/// does not draw the same children directly into the frame afterward; see
/// [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable).
#[derive(Debug)]
pub struct ChildRenderBuffer {
    buffer: RefCell<OptimizedBuffer>,
}

impl ChildRenderBuffer {
    /// Create an offscreen child target. Zero-sized content keeps a one-cell
    /// backing allocation so later resizes remain ordinary buffer operations.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            buffer: RefCell::new(OptimizedBuffer::new(width.max(1), height.max(1))),
        }
    }

    /// Resize the offscreen content area.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.buffer.get_mut().resize(width.max(1), height.max(1));
    }

    /// Current `(width, height)` of the offscreen backing cell grid.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        self.buffer.borrow().size()
    }

    /// Grow or shrink the offscreen buffer to `(width, height)` while avoiding
    /// full-buffer clears when only the height changes.
    pub(crate) fn ensure_size(&self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        let mut buffer = self.buffer.borrow_mut();
        let (cur_w, cur_h) = buffer.size();
        if cur_w == width {
            if height > cur_h {
                buffer.grow_rows(height, Rgba::TRANSPARENT);
            } else if height < cur_h {
                buffer.truncate_rows(height);
            }
        } else {
            buffer.resize(width, height);
        }
    }

    /// Draw `children` by stable z-order and copy the requested region into
    /// `target`.
    ///
    /// # Panics
    ///
    /// Panics if a child re-enters the same `ChildRenderBuffer` while it is
    /// rendering. Ordinary tree ownership prevents that cycle; containers must
    /// not expose a callback that recursively renders themselves.
    pub fn render_region(
        &self,
        children: &[Box<dyn Renderable>],
        target: &mut OptimizedBuffer,
        delta_time: f64,
        clear: Rgba,
        region: ChildRenderRegion,
    ) {
        if region.width == 0 || region.height == 0 {
            return;
        }

        {
            let mut buffer = self.buffer.borrow_mut();
            buffer.clear(clear);
            render_children_with_commands(children, &mut buffer, delta_time);
        }

        let buffer = self.buffer.borrow();
        target.draw_buffer_region(
            region.destination_left,
            region.destination_top,
            &buffer,
            region.source_left,
            region.source_top,
            region.width,
            region.height,
            region.alpha_blend,
        );
    }

    /// Like [`render_region`](Self::render_region), but clears only the
    /// visible viewport sub-rectangle and skips children whose bounds do not
    /// intersect it (GH #39 / upstream PR #1756).
    ///
    /// No inner scissor is pushed onto the scratch buffer so wide glyphs
    /// straddling the viewport edge render into the scratch buffer and clip
    /// through `target.draw_buffer_region` identically to [`render_region`](Self::render_region).
    ///
    /// # Panics
    ///
    /// Panics if a child re-enters the same `ChildRenderBuffer` while it is
    /// rendering.
    pub fn render_region_culled(
        &self,
        children: &[Box<dyn Renderable>],
        target: &mut OptimizedBuffer,
        delta_time: f64,
        clear: Rgba,
        region: ChildRenderRegion,
    ) {
        if region.width == 0 || region.height == 0 {
            return;
        }

        {
            let mut buffer = self.buffer.borrow_mut();
            let vx0 = region.source_left.min(buffer.width());
            let vy0 = region.source_top.min(buffer.height());
            let vx1 = region
                .source_left
                .saturating_add(region.width)
                .min(buffer.width());
            let vy1 = region
                .source_top
                .saturating_add(region.height)
                .min(buffer.height());
            if vx0 < vx1 && vy0 < vy1 {
                let vis_w = vx1 - vx0;
                let vis_h = vy1 - vy0;
                buffer.clear_rect(vx0, vy0, vis_w, vis_h, clear);
                render_children_with_commands_culled(
                    children,
                    &mut buffer,
                    delta_time,
                    vx0,
                    vy0,
                    vx1,
                    vy1,
                );
            }
        }

        let buffer = self.buffer.borrow();
        target.draw_buffer_region(
            region.destination_left,
            region.destination_top,
            &buffer,
            region.source_left,
            region.source_top,
            region.width,
            region.height,
            region.alpha_blend,
        );
    }
}
