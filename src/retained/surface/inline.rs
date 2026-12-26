//! iTerm2 inline images for [`SurfaceRenderable`]: send the PNG as an
//! OSC 1337 image after the frame's cells, again only when it changes, and
//! only while its rect is wholly inside the pass's clip or render area.
//! Also erases an iTerm2 or Sixel image that is hidden or moved, because
//! neither protocol has a delete command and the surface draws no cells.

use super::{PixelSource, SurfaceError, SurfaceRenderable};
use crate::renderer::{FrameSideband, Rect};
use crate::retained::base::{Renderable, SidebandPass};
use crate::retained::kitty_direct::{InlinePlacement, PlacementMode, erase_rect};
use crate::terminal::graphics::{CellPlacement, Encoder, Protocol};

impl SurfaceRenderable {
    /// The erase for the iTerm2 or Sixel image last sent, as before-cells
    /// output, or `None` when no inline image is shown.
    pub(super) fn inline_teardown(&self) -> Option<FrameSideband> {
        self.inline_sent
            .map(|sent| FrameSideband::new(erase_rect(sent.cells), Vec::new()))
    }

    /// Convert a screen cell placement to a renderer rectangle.
    pub(super) fn placement_rect(cells: CellPlacement) -> Rect {
        Rect::new(
            u32::from(cells.column),
            u32::from(cells.row),
            u32::from(cells.width),
            u32::from(cells.height),
        )
    }

    /// Erase the inline image last sent, if any, and forget it, so a later
    /// show sends the image again.
    pub(super) fn drop_inline(&mut self, out: &mut FrameSideband) {
        if let Some(erase) = self.inline_teardown() {
            out.append(erase);
        }
        self.inline_sent = None;
        self.inline_sent_bytes = None;
    }

    /// Erase the inline image last sent when `wanted` goes to other cells or
    /// uses another protocol. A new image over the same cells covers it.
    pub(super) fn erase_moved_inline(&mut self, wanted: &InlinePlacement, out: &mut FrameSideband) {
        let moved = self
            .inline_sent
            .is_some_and(|sent| sent.cells != wanted.cells || sent.mode != wanted.mode);
        if moved {
            self.drop_inline(out);
        }
    }

    /// The visible cells of an inline image this pass and how many of its
    /// cells are cut at the left and the top, or `None` when the surface is
    /// hidden or no cell of it is inside the bound.
    ///
    /// The rect is placed at the surface's position plus `pass.origin`. The
    /// bound is `pass.clip` when the pass has one, else the render area.
    pub(super) fn inline_cells(
        &self,
        width: u32,
        height: u32,
        pass: &SidebandPass<'_>,
    ) -> Option<(CellPlacement, (u32, u32))> {
        let shown = pass.ancestors_visible
            && self.state.visible
            && self.state.opacity > 0.0
            && width > 0
            && height > 0;
        // Both Sixel and iTerm2 need another pass once the footer settles.
        // An ordinary empty clip, unlike unknown rows, requests no retry.
        if !shown || pass.defer_image_placement() {
            return None;
        }
        let (cols, rows) = pass.render_size?;
        let bound = pass.clip.unwrap_or_else(|| Rect::new(0, 0, cols, rows));
        let left = i64::from(self.left().saturating_add(pass.origin.0));
        let top = i64::from(self.top().saturating_add(pass.origin.1));
        let first_column = left.max(i64::from(bound.x));
        let first_row = top.max(i64::from(bound.y));
        let end_column = (left + i64::from(width)).min(i64::from(bound.x) + i64::from(bound.width));
        let end_row = (top + i64::from(height)).min(i64::from(bound.y) + i64::from(bound.height));
        if end_column <= first_column || end_row <= first_row {
            return None;
        }
        let cut = (
            u32::try_from(first_column - left).ok()?,
            u32::try_from(first_row - top).ok()?,
        );
        let cells = CellPlacement::new(
            u16::try_from(first_column).ok()?,
            u16::try_from(first_row).ok()?,
            u16::try_from(end_column - first_column).ok()?,
            u16::try_from(end_row - first_row).ok()?,
        )
        .ok()?;
        Some((cells, cut))
    }

    /// Send an iTerm2 inline image on a terminal without Kitty graphics, when
    /// the wanted image differs from the one last sent. Hands off to
    /// [`Self::emit_sixel`] when the terminal has Sixel, unless the source is
    /// a PNG and the terminal also takes iTerm2 images.
    pub(super) fn emit_inline(&mut self, pass: &SidebandPass<'_>, out: &mut FrameSideband) {
        let png_inline =
            pass.capabilities.iterm2_images && matches!(self.source, PixelSource::Png(_));
        if !png_inline && Self::sixel_available(pass) {
            self.emit_sixel(pass, out);
            return;
        }
        if !pass.capabilities.iterm2_images || self.state.destroyed {
            self.drop_inline(out);
            self.clear_damage();
            return;
        }
        let Some((width, height)) = self.rect_cells() else {
            self.last_error = Some(SurfaceError::RectUnresolved);
            self.drop_inline(out);
            self.clear_damage();
            return;
        };
        let Some((cells, _)) = self.inline_cells(width, height, pass) else {
            self.drop_inline(out);
            self.clear_damage();
            return;
        };
        // An iTerm2 image is sent as an undecoded PNG and cannot be cut, so
        // one not wholly inside the bound counts as hidden.
        let whole = u32::from(cells.width) == width && u32::from(cells.height) == height;
        if !whole {
            self.drop_inline(out);
            self.clear_damage();
            return;
        }
        if !matches!(self.source, PixelSource::Png(_)) {
            self.last_error = Some(SurfaceError::InlineRgbaUnsupported);
            self.drop_inline(out);
            self.clear_damage();
            return;
        }
        let Some(render_size) = pass.render_size else {
            self.clear_damage();
            return;
        };
        let wanted = InlinePlacement {
            mode: PlacementMode::Iterm2,
            cells,
            source_revision: self.source_revision,
            render_size,
            cell_pixels: None,
            cut: (0, 0),
        };
        let region = Self::placement_rect(cells);
        if !self.has_pending_damage() && self.inline_sent == Some(wanted) {
            out.reserve_region(region);
            if let Some(bytes) = self.inline_sent_bytes.as_deref() {
                out.push_full_repaint(bytes);
            }
            return;
        }
        self.erase_moved_inline(&wanted, out);
        let PixelSource::Png(png) = &self.source else {
            self.clear_damage();
            return;
        };
        let encoder =
            Encoder::with_max_png_bytes(Protocol::Iterm2, self.transport, self.max_png_bytes);
        match encoder.encode_png(self.image_id, png, cells) {
            Ok(sideband) => {
                let cached = sideband.after_cells().to_vec();
                out.append(sideband);
                out.reserve_region(region);
                self.inline_sent = Some(wanted);
                self.inline_sent_bytes = Some(cached);
                self.last_error = None;
                self.clear_damage();
            }
            Err(err) => {
                self.last_error = Some(SurfaceError::Encode(err));
                self.drop_inline(out);
                self.clear_damage();
            }
        }
    }
}
