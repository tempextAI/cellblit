//! External damage tracking for [`SurfaceRenderable`].
//!
//! Callers with their own residency or pixel-update policy can report which
//! surface-local cell rectangles changed so the next render pass invalidates
//! cached graphics encodings and redraws the updated surface without growing
//! the damage list without bound.

use super::{MAX_DAMAGE_RECTS, SurfaceRenderable};
use crate::renderer::Rect;
use crate::retained::base::Renderable;

/// Clip a 1D interval `[start, start + length)` against an optional upper
/// bound `[0, bound)`, returning the clipped length or `None` when empty or
/// outside the bound.
fn clip_axis(start: u32, length: u32, bound: Option<u32>) -> Option<u32> {
    let end = start.saturating_add(length);
    let clamped_end = bound.map_or(end, |limit| end.min(limit));
    if start < clamped_end {
        Some(clamped_end.saturating_sub(start))
    } else {
        None
    }
}

/// Whether two rectangles overlap with positive area.
const fn rects_intersect(a: Rect, b: Rect) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let a_x2 = a.x.saturating_add(a.width);
    let a_y2 = a.y.saturating_add(a.height);
    let b_x2 = b.x.saturating_add(b.width);
    let b_y2 = b.y.saturating_add(b.height);
    a.x < b_x2 && b.x < a_x2 && a.y < b_y2 && b.y < a_y2
}

/// Whether two non-empty rectangles overlap or share an edge (excluding
/// diagonal corner-only contact).
const fn rects_overlap_or_share_edge(a: Rect, b: Rect) -> bool {
    let a_x2 = a.x.saturating_add(a.width);
    let a_y2 = a.y.saturating_add(a.height);
    let b_x2 = b.x.saturating_add(b.width);
    let b_y2 = b.y.saturating_add(b.height);
    let horizontal_touch_with_y_overlap = a.x <= b_x2 && b.x <= a_x2 && a.y < b_y2 && b.y < a_y2;
    let vertical_touch_with_x_overlap = a.y <= b_y2 && b.y <= a_y2 && a.x < b_x2 && b.x < a_x2;
    horizontal_touch_with_y_overlap || vertical_touch_with_x_overlap
}

/// Bounding rectangle covering both `a` and `b`.
fn rect_merge(a: Rect, b: Rect) -> Rect {
    let x1 = a.x.min(b.x);
    let y1 = a.y.min(b.y);
    let x2 = a.x.saturating_add(a.width).max(b.x.saturating_add(b.width));
    let y2 =
        a.y.saturating_add(a.height)
            .max(b.y.saturating_add(b.height));
    Rect::new(x1, y1, x2.saturating_sub(x1), y2.saturating_sub(y1))
}

impl SurfaceRenderable {
    /// Maximum number of distinct pending damage rectangles retained before
    /// promoting to full-surface damage.
    pub const MAX_DAMAGE_RECTS: usize = MAX_DAMAGE_RECTS;

    /// Record a damaged cell rectangle in surface-local coordinates
    /// (`0..width`, `0..height`).
    ///
    /// `rect` is clipped against the surface's resolved dimensions. Empty
    /// rectangles and rectangles completely outside the surface bounds are
    /// ignored without marking the renderable dirty or invalidating cached
    /// graphics output. Overlapping or edge-adjacent rectangles are merged;
    /// once more than [`MAX_DAMAGE_RECTS`] disjoint rectangles accumulate,
    /// tracking promotes to full-surface damage so memory stays bounded.
    pub fn mark_damage(&mut self, rect: Rect) {
        let Some(mut clipped) = self.clip_damage_rect(rect) else {
            return;
        };
        self.mark_dirty();
        if self.full_damage {
            return;
        }

        loop {
            let mut merged = false;
            let mut index = 0;
            while index < self.pending_damage.len() {
                if rects_overlap_or_share_edge(clipped, self.pending_damage[index]) {
                    clipped = rect_merge(clipped, self.pending_damage[index]);
                    self.pending_damage.swap_remove(index);
                    merged = true;
                } else {
                    index += 1;
                }
            }
            if !merged {
                break;
            }
        }

        if self.pending_damage.len() >= MAX_DAMAGE_RECTS {
            self.pending_damage.clear();
            self.full_damage = true;
        } else {
            self.pending_damage.push(clipped);
        }
    }

    /// Record a batch of damaged cell rectangles in surface-local coordinates.
    ///
    /// Equivalent to calling [`Self::mark_damage`] for each entry in `rects`,
    /// stopping early once full-surface damage and the dirty flag are both set.
    pub fn mark_damage_rects(&mut self, rects: &[Rect]) {
        for &rect in rects {
            self.mark_damage(rect);
            if self.full_damage && self.is_dirty() {
                break;
            }
        }
    }

    /// Mark the entire surface as damaged and mark the renderable dirty so the
    /// next render pass refreshes the image.
    pub fn mark_all_damaged(&mut self) {
        self.pending_damage.clear();
        self.full_damage = true;
        self.mark_dirty();
    }

    /// Whether any caller-marked damage is waiting to be rendered.
    #[must_use]
    pub fn has_pending_damage(&self) -> bool {
        self.full_damage || !self.pending_damage.is_empty()
    }

    /// Pending surface-local damage rectangles.
    ///
    /// Returns an empty list when no damage is pending or when damage has been
    /// promoted to full-surface damage (check [`Self::is_full_damage`]).
    #[must_use]
    pub fn pending_damage(&self) -> &[Rect] {
        &self.pending_damage
    }

    /// Whether pending damage covers the entire surface rather than individual
    /// rectangles.
    #[must_use]
    pub const fn is_full_damage(&self) -> bool {
        self.full_damage
    }

    /// Clear all pending damage rectangles and reset the full-surface damage
    /// flag.
    pub fn clear_damage(&mut self) {
        self.pending_damage.clear();
        self.full_damage = false;
    }

    /// Whether pending damage covers any cell inside `region` (in surface-local
    /// cell coordinates).
    pub(super) fn damage_intersects(&self, region: Rect) -> bool {
        if self.full_damage {
            return !region.is_empty();
        }
        self.pending_damage
            .iter()
            .any(|&rect| rects_intersect(rect, region))
    }

    fn clip_damage_rect(&self, rect: Rect) -> Option<Rect> {
        if rect.is_empty() {
            return None;
        }
        let width = clip_axis(rect.x, rect.width, self.width())?;
        let height = clip_axis(rect.y, rect.height, self.height())?;
        Some(Rect::new(rect.x, rect.y, width, height))
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_DAMAGE_RECTS, SurfaceRenderable};
    use crate::buffer::OptimizedBuffer;
    use crate::cell::CellContent;
    use crate::color::Rgba;
    use crate::renderer::{FrameSideband, Rect};
    use crate::retained::base::{Renderable, RenderableOptions, SidebandPass};
    use crate::retained::surface::{PixelSource, SurfaceOptions, SurfacePlacement};
    use crate::terminal::Capabilities;
    use crate::terminal::graphics::{ImageId, kitty_virtual};

    fn solid_rgba(width: u32, height: u32, rgba: [u8; 4]) -> Vec<u8> {
        let count = (width as usize).saturating_mul(height as usize);
        let mut bytes = Vec::with_capacity(count.saturating_mul(4));
        for _ in 0..count {
            bytes.extend_from_slice(&rgba);
        }
        bytes
    }

    fn png_with_tag(width: u32, height: u32, tag: &[u8]) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(tag);
        bytes
    }

    fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn kitty_virtual_caps() -> Capabilities {
        Capabilities {
            kitty_graphics: true,
            kitty_unicode_placeholders: true,
            ..Capabilities::default()
        }
    }

    fn kitty_direct_caps() -> Capabilities {
        Capabilities {
            kitty_graphics: true,
            kitty_unicode_placeholders: false,
            ..Capabilities::default()
        }
    }

    fn iterm2_caps() -> Capabilities {
        Capabilities {
            iterm2_images: true,
            ..Capabilities::default()
        }
    }

    fn sixel_caps() -> Capabilities {
        Capabilities {
            sixel: true,
            ..Capabilities::default()
        }
    }

    fn rgba_surface(
        id: ImageId,
        width: u32,
        height: u32,
        rgba: [u8; 4],
        placement: SurfacePlacement,
    ) -> SurfaceRenderable {
        SurfaceRenderable::new(
            SurfaceOptions::new(PixelSource::Rgba {
                width,
                height,
                bytes: solid_rgba(width, height, rgba),
            })
            .with_image_id(id)
            .with_placement(placement)
            .with_renderable(RenderableOptions {
                left: 1,
                top: 1,
                width: Some(width),
                height: Some(height),
                ..Default::default()
            }),
        )
    }

    #[test]
    fn mark_damage_redraws_updated_pixels_and_clears_damage_with_oob_negative_control()
    -> Result<(), Box<dyn std::error::Error>> {
        let id = ImageId::new(101)?;
        let caps = kitty_virtual_caps();
        let mut surface = rgba_surface(id, 4, 2, [255, 0, 0, 255], SurfacePlacement::KittyVirtual);

        // Frame 1: initial transfer and placeholder draw.
        let mut first = FrameSideband::default();
        surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
        assert!(
            !first.is_empty(),
            "first frame must transmit the initial RGBA surface"
        );
        assert!(
            !surface.has_pending_damage(),
            "initial surface must not have pending damage after transfer"
        );
        surface.mark_clean();

        // Negative control: empty and out-of-bounds rectangles must not mark
        // damage, must not dirty the renderable, and must preserve cache hits.
        surface.mark_damage(Rect::new(0, 0, 0, 2));
        surface.mark_damage(Rect::new(0, 0, 2, 0));
        surface.mark_damage(Rect::new(4, 0, 2, 1));
        surface.mark_damage(Rect::new(0, 2, 2, 1));
        surface.mark_damage_rects(&[Rect::new(0, 0, 0, 0), Rect::new(10, 10, 3, 3)]);
        assert!(
            !surface.has_pending_damage(),
            "empty and out-of-bounds rectangles must not register pending damage"
        );
        assert!(
            surface.pending_damage().is_empty(),
            "pending damage list must stay empty after ignored rectangles"
        );
        assert!(
            !surface.is_full_damage(),
            "ignored rectangles must not promote to full-surface damage"
        );
        assert!(
            !surface.is_dirty(),
            "ignored rectangles must not mark the surface dirty"
        );

        let mut unchanged = FrameSideband::default();
        surface.emit_sideband(SidebandPass::new(2, &caps), &mut unchanged);
        assert!(
            unchanged.is_empty(),
            "steady-state frame after empty/OOB mark_damage must keep the cache hit"
        );

        // Update pixels in place without calling set_source, then report sub-rect damage.
        if let PixelSource::Rgba { bytes, .. } = &mut surface.source {
            *bytes = solid_rgba(4, 2, [0, 0, 255, 255]);
        }
        let sub_rect = Rect::new(1, 0, 2, 1);
        surface.mark_damage(sub_rect);
        assert!(
            surface.has_pending_damage(),
            "in-bounds damage rectangle must register pending damage"
        );
        assert!(
            !surface.is_full_damage(),
            "single sub-rectangle must not set full-surface damage"
        );
        assert_eq!(
            surface.pending_damage(),
            &[sub_rect],
            "pending damage must store the clipped sub-rectangle"
        );
        assert!(
            surface.is_dirty(),
            "in-bounds damage rectangle must mark the surface dirty"
        );

        let mut updated = FrameSideband::default();
        surface.emit_sideband(SidebandPass::new(3, &caps), &mut updated);
        assert!(
            !updated.is_empty(),
            "damaged frame must re-transmit the updated pixels"
        );
        let delete_pos = find_bytes(updated.before_cells(), b"a=d")
            .ok_or("re-transmit must delete old image first")?;
        let transfer_pos = find_bytes(updated.before_cells(), b"a=t")
            .ok_or("re-transmit must include Kitty transfer command")?;
        assert!(
            delete_pos < transfer_pos,
            "delete must precede the replacement transfer"
        );
        assert_ne!(
            updated.before_cells(),
            first.before_cells(),
            "updated pixel payload must differ from initial red transmission"
        );
        assert!(
            !surface.has_pending_damage(),
            "pending damage must be cleared once the damaged frame is processed"
        );
        assert!(
            surface.pending_damage().is_empty(),
            "pending damage list must be empty after frame processing"
        );
        assert!(
            !surface.is_full_damage(),
            "full-damage flag must be cleared after frame processing"
        );

        let mut buffer = OptimizedBuffer::new(10, 6);
        surface.render(&mut buffer, 0.0);
        for row in 0..2u16 {
            for col in 0..4u16 {
                let x = 1 + u32::from(col);
                let y = 1 + u32::from(row);
                let cell = buffer.get(x, y).ok_or("surface cell in bounds")?;
                let expected = kitty_virtual::placeholder_cell(id, row, col)?;
                assert!(
                    !matches!(cell.content, CellContent::Empty),
                    "surface cell ({x}, {y}) must be populated after damaged redraw"
                );
                assert_eq!(
                    cell.fg,
                    Rgba::from_rgb_u8(expected.fg_rgb[0], expected.fg_rgb[1], expected.fg_rgb[2]),
                    "surface cell ({x}, {y}) must carry the image id foreground color"
                );
            }
        }

        // Steady state after damaged frame clears: next frame must be a cache hit again.
        let mut after = FrameSideband::default();
        surface.emit_sideband(SidebandPass::new(4, &caps), &mut after);
        assert!(
            after.is_empty(),
            "frame following a cleared damage update must return to steady-state cache hit"
        );

        Ok(())
    }

    #[test]
    fn mark_damage_overflow_promotes_to_full_damage_with_bounded_allocation()
    -> Result<(), Box<dyn std::error::Error>> {
        let id = ImageId::new(102)?;
        let mut surface = rgba_surface(
            id,
            200,
            4,
            [10, 20, 30, 255],
            SurfacePlacement::KittyVirtual,
        );

        // Fill exactly MAX_DAMAGE_RECTS disjoint 1x1 rectangles separated by 1 column.
        for index in 0..MAX_DAMAGE_RECTS {
            let x = u32::try_from(index * 2)?;
            surface.mark_damage(Rect::new(x, 0, 1, 1));
        }
        assert_eq!(
            surface.pending_damage().len(),
            MAX_DAMAGE_RECTS,
            "exactly MAX_DAMAGE_RECTS disjoint rectangles must stay tracked individually"
        );
        assert!(
            !surface.is_full_damage(),
            "reaching MAX_DAMAGE_RECTS without exceeding it must not promote to full damage"
        );
        assert!(
            surface.has_pending_damage(),
            "surface must report pending damage when rectangles are queued"
        );

        // One more disjoint rectangle overflows the cap and promotes to full-surface damage.
        let overflow_x = u32::try_from(MAX_DAMAGE_RECTS * 2)?;
        surface.mark_damage(Rect::new(overflow_x, 0, 1, 1));
        assert!(
            surface.is_full_damage(),
            "exceeding MAX_DAMAGE_RECTS must promote to full-surface damage"
        );
        assert!(
            surface.has_pending_damage(),
            "full-surface damage must report pending damage"
        );
        assert!(
            surface.pending_damage().is_empty(),
            "promoting to full-surface damage must clear the individual rectangle list"
        );
        assert!(
            surface.pending_damage.capacity() <= MAX_DAMAGE_RECTS,
            "damage vector capacity must remain bounded at MAX_DAMAGE_RECTS"
        );

        // Further flooding via batch API must not grow the allocation.
        let extra: Vec<Rect> = (0..128u32).map(|col| Rect::new(col, 2, 1, 1)).collect();
        surface.mark_damage_rects(&extra);
        assert!(
            surface.is_full_damage(),
            "additional batch damage after promotion must keep full-surface damage"
        );
        assert!(
            surface.pending_damage().is_empty(),
            "additional batch damage after promotion must not push new rectangles"
        );
        assert!(
            surface.pending_damage.capacity() <= MAX_DAMAGE_RECTS,
            "flooding mark_damage_rects must not expand damage vector capacity"
        );

        surface.clear_damage();
        assert!(
            !surface.has_pending_damage(),
            "clear_damage must clear full-surface damage"
        );
        assert!(
            !surface.is_full_damage(),
            "clear_damage must reset is_full_damage"
        );

        surface.mark_clean();
        surface.mark_all_damaged();
        assert!(
            surface.is_full_damage(),
            "mark_all_damaged must set full-surface damage"
        );
        assert!(
            surface.has_pending_damage(),
            "mark_all_damaged must report pending damage"
        );
        assert!(
            surface.is_dirty(),
            "mark_all_damaged must mark the surface dirty"
        );

        Ok(())
    }

    #[test]
    fn mark_damage_clips_coalesces_and_respects_clear_damage()
    -> Result<(), Box<dyn std::error::Error>> {
        let id = ImageId::new(103)?;
        let caps = kitty_virtual_caps();
        let mut surface = rgba_surface(id, 6, 4, [50, 60, 70, 255], SurfacePlacement::KittyVirtual);

        // Partial out-of-bounds rectangle clips to surface bounds (6x4).
        surface.mark_damage(Rect::new(4, 2, 10, 10));
        assert_eq!(
            surface.pending_damage(),
            &[Rect::new(4, 2, 2, 2)],
            "partially out-of-bounds rectangle must clip to surface dimensions"
        );

        // Clear and test merging across a bridging rectangle.
        surface.clear_damage();
        surface.mark_damage_rects(&[
            Rect::new(0, 0, 1, 1),
            Rect::new(2, 0, 1, 1),
            Rect::new(1, 0, 1, 1),
        ]);
        assert_eq!(
            surface.pending_damage(),
            &[Rect::new(0, 0, 3, 1)],
            "bridging rectangle must coalesce both adjacent rectangles into one"
        );

        // Negative control: diagonal corner-only rectangles stay distinct.
        surface.clear_damage();
        surface.mark_damage_rects(&[Rect::new(0, 0, 1, 1), Rect::new(1, 1, 1, 1)]);
        assert_eq!(
            surface.pending_damage().len(),
            2,
            "diagonal corner-only rectangles must not spuriously merge"
        );

        // Transmit initial frame, mark damage, then explicitly clear_damage:
        // negative control proving clear_damage suppresses redundant re-transmit.
        surface.clear_damage();
        let mut first = FrameSideband::default();
        surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
        assert!(!first.is_empty(), "initial frame must transmit");

        surface.mark_damage(Rect::new(0, 0, 2, 2));
        assert!(
            surface.has_pending_damage(),
            "valid damage must be pending before clear_damage"
        );
        surface.clear_damage();
        assert!(
            !surface.has_pending_damage(),
            "clear_damage must drop pending damage"
        );

        let mut second = FrameSideband::default();
        surface.emit_sideband(SidebandPass::new(2, &caps), &mut second);
        assert!(
            second.is_empty(),
            "cleared damage must not cause a redundant re-transmission"
        );

        Ok(())
    }

    #[test]
    fn mark_damage_invalidates_kitty_direct_iterm2_and_sixel_caches()
    -> Result<(), Box<dyn std::error::Error>> {
        // 1. Kitty direct placement
        let direct_id = ImageId::new(104)?;
        let direct_caps = kitty_direct_caps();
        let mut direct = SurfaceRenderable::new(
            SurfaceOptions::new(PixelSource::Png(png_with_tag(8, 8, b"frame-a")))
                .with_image_id(direct_id)
                .with_placement(SurfacePlacement::KittyDirect)
                .with_renderable(RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(4),
                    height: Some(2),
                    ..Default::default()
                }),
        );
        let direct_pass = SidebandPass::new(1, &direct_caps).with_render_size(Some((20, 10)));
        let mut direct_first = FrameSideband::default();
        direct.emit_sideband(direct_pass, &mut direct_first);
        assert!(
            !direct_first.is_empty(),
            "direct placement must transmit and place on frame 1"
        );

        // Negative control: OOB damage keeps direct placement cached.
        direct.mark_damage(Rect::new(4, 0, 2, 2));
        let mut direct_oob = FrameSideband::default();
        direct.emit_sideband(direct_pass, &mut direct_oob);
        assert!(
            direct_oob.is_empty(),
            "OOB damage must not invalidate Kitty direct placement cache"
        );

        direct.source = PixelSource::Png(png_with_tag(8, 8, b"frame-b"));
        direct.mark_damage(Rect::new(0, 0, 2, 1));
        let mut direct_second = FrameSideband::default();
        direct.emit_sideband(direct_pass, &mut direct_second);
        assert!(
            !direct_second.is_empty(),
            "in-bounds damage must re-transmit and re-place Kitty direct surface"
        );
        assert!(
            find_bytes(direct_second.before_cells(), b"a=d").is_some(),
            "damaged direct surface must delete stale image before re-transfer"
        );
        assert!(
            find_bytes(direct_second.before_cells(), b"a=t").is_some(),
            "damaged direct surface must transmit replacement PNG"
        );
        assert!(
            find_bytes(direct_second.after_cells(), b"a=p").is_some(),
            "damaged direct surface must re-emit direct placement"
        );
        assert!(
            !direct.has_pending_damage(),
            "direct placement must clear pending damage after refresh"
        );

        // 2. iTerm2 inline image
        let iterm_caps = iterm2_caps();
        let mut iterm = SurfaceRenderable::new(
            SurfaceOptions::new(PixelSource::Png(png_with_tag(8, 8, b"iterm-1")))
                .with_image_id(ImageId::new(105)?)
                .with_renderable(RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(4),
                    height: Some(2),
                    ..Default::default()
                }),
        );
        let iterm_pass = SidebandPass::new(1, &iterm_caps).with_render_size(Some((20, 10)));
        let mut iterm_first = FrameSideband::default();
        iterm.emit_sideband(iterm_pass, &mut iterm_first);
        assert!(
            !iterm_first.is_empty(),
            "iTerm2 surface must emit OSC 1337 on frame 1"
        );

        iterm.mark_damage(Rect::new(0, 2, 4, 1));
        let mut iterm_oob = FrameSideband::default();
        iterm.emit_sideband(iterm_pass, &mut iterm_oob);
        assert_eq!(
            iterm_oob.before_cells(),
            b"",
            "OOB damage must not erase iTerm2 image"
        );
        assert_eq!(
            iterm_oob.after_cells(),
            b"",
            "OOB damage must not re-send iTerm2 image on an incremental frame"
        );
        assert_eq!(
            iterm_oob.on_full_repaint(),
            iterm_first.after_cells(),
            "unchanged iTerm2 frame must retain cached payload for full repaints"
        );
        assert_eq!(
            iterm_oob.reserved_regions(),
            &[Rect::new(0, 0, 4, 2)],
            "unchanged iTerm2 frame must keep its region reserved"
        );

        iterm.source = PixelSource::Png(png_with_tag(8, 8, b"iterm-2"));
        iterm.mark_damage(Rect::new(1, 0, 2, 1));
        let mut iterm_second = FrameSideband::default();
        iterm.emit_sideband(iterm_pass, &mut iterm_second);
        assert!(
            !iterm_second.is_empty(),
            "in-bounds damage must re-encode iTerm2 inline image"
        );
        assert_ne!(
            iterm_second.after_cells(),
            iterm_first.after_cells(),
            "re-encoded iTerm2 payload must carry updated bytes"
        );
        assert!(
            !iterm.has_pending_damage(),
            "iTerm2 path must clear pending damage after re-encode"
        );

        // 3. Sixel image with clipped viewport (skips offscreen damage, redraws visible damage)
        let sixel_caps = sixel_caps();
        let mut sixel = rgba_surface(
            ImageId::new(106)?,
            4,
            6,
            [255, 0, 0, 255],
            SurfacePlacement::Auto,
        );
        sixel.set_position(0, 0);
        let sixel_pass = SidebandPass::new(1, &sixel_caps)
            .with_render_size(Some((20, 10)))
            .with_cell_pixel_size(Some((4, 6)))
            .within(0, 0, Some(Rect::new(0, 0, 4, 2)));

        let mut sixel_first = FrameSideband::default();
        sixel.emit_sideband(sixel_pass, &mut sixel_first);
        assert!(
            !sixel_first.is_empty(),
            "Sixel surface must encode visible cells on frame 1"
        );

        // Negative control: damage below the clipped viewport does not intersect visible rows 0..2.
        sixel.mark_damage(Rect::new(0, 4, 4, 2));
        assert!(
            sixel.has_pending_damage(),
            "in-surface damage below viewport is recorded in surface-local bounds"
        );
        let mut sixel_offscreen = FrameSideband::default();
        sixel.emit_sideband(sixel_pass, &mut sixel_offscreen);
        assert_eq!(
            sixel_offscreen.before_cells(),
            b"",
            "damage wholly outside the visible Sixel viewport must not erase"
        );
        assert_eq!(
            sixel_offscreen.after_cells(),
            b"",
            "damage wholly outside the visible Sixel viewport must not trigger re-encode"
        );
        assert_eq!(
            sixel_offscreen.on_full_repaint(),
            sixel_first.after_cells(),
            "unchanged Sixel viewport must retain cached payload for full repaints"
        );
        assert_eq!(
            sixel_offscreen.reserved_regions(),
            &[Rect::new(0, 0, 4, 2)],
            "unchanged Sixel viewport must keep its region reserved"
        );
        assert!(
            !sixel.has_pending_damage(),
            "offscreen Sixel pass must clear handled damage"
        );

        // Positive case: damage intersecting the visible viewport triggers re-encode with updated pixels.
        sixel.source = PixelSource::Rgba {
            width: 4,
            height: 6,
            bytes: solid_rgba(4, 6, [0, 255, 0, 255]),
        };
        sixel.mark_damage(Rect::new(1, 0, 2, 1));
        let mut sixel_second = FrameSideband::default();
        sixel.emit_sideband(sixel_pass, &mut sixel_second);
        assert!(
            !sixel_second.is_empty(),
            "visible Sixel damage must trigger re-encode"
        );
        assert_ne!(
            sixel_second.after_cells(),
            sixel_first.after_cells(),
            "re-encoded Sixel payload must reflect the updated green pixels"
        );
        assert!(
            !sixel.has_pending_damage(),
            "Sixel path must clear pending damage after re-encode"
        );

        Ok(())
    }
}
