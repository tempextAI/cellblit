use super::options::{
    BlocksCacheKey, ImageProtocol, ImageRenderable, ImageRenderableError, resolve_image_protocol,
};

use crate::buffer::{OptimizedBuffer, PixelBuffer};
use crate::color::Rgba;
use crate::renderer::FrameSideband;
use crate::retained::base::{Renderable, RenderableState, SidebandPass};
use crate::retained::kitty_direct::DIRECT_PLACEMENT_ID;
use crate::style::Style;
use crate::terminal::graphics::{Protocol, kitty_virtual};

impl Renderable for ImageRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn emit_sideband(&mut self, pass: SidebandPass<'_>, out: &mut FrameSideband) {
        if self.image().is_none() {
            // Destroyed or cleared: take down what is still on screen once.
            // The renderer sends a stored teardown only for a node that left
            // the tree, so this node sends its own.
            self.emit_pending_delete(pass, out);
            self.take_down_direct_placement(pass, out);
            return;
        }
        let pass_aspect = pass
            .cell_pixel_size
            .map(|(width, height)| f64::from(height) / f64::from(width));
        let next_aspect = self.cell_aspect_ratio.or(pass_aspect).unwrap_or(2.0);
        if (self.effective_cell_aspect_ratio - next_aspect).abs() > f64::EPSILON {
            self.effective_cell_aspect_ratio = next_aspect;
            self.invalidate_raster_caches();
            self.state.dirty = true;
        }
        let has_pixel_resolution = self.has_pixel_resolution || pass.cell_pixel_size.is_some();
        let mut selected =
            resolve_image_protocol(self.protocol, Some(pass.capabilities), has_pixel_resolution);
        // The size limit uses the scale `emit_sixel` draws at; a raster over
        // the limit would otherwise select Sixel and then draw nothing.
        let (sixel_cell_width, sixel_cell_height) = Self::sixel_pixels_per_cell(pass);
        if selected == ImageProtocol::Sixel
            && self.cell_rect().is_some_and(|rect| {
                pass.capabilities
                    .sixel_max_geometry
                    .is_some_and(|(max_width, max_height)| {
                        rect.width.saturating_mul(sixel_cell_width) > max_width
                            || rect.height.saturating_mul(sixel_cell_height) > max_height
                    })
            })
        {
            selected = ImageProtocol::Blocks;
        }
        let previous_effective = self.effective_protocol;
        if self.effective_protocol == ImageProtocol::Kitty && selected != ImageProtocol::Kitty {
            self.pending_delete = self.transmitted.take().is_some();
            self.kitty_placement = None;
            // An image delete removes the image's placements too; with no
            // transfer held, delete the placement itself.
            if self.pending_delete {
                self.direct_placed = None;
            } else {
                self.take_down_direct_placement(pass, out);
            }
        }
        self.effective_protocol = selected;
        self.emit_pending_delete(pass, out);
        if self.transmitted.is_some() && self.kitty_resume_count != pass.resume_count {
            self.transmitted = None;
            self.direct_placed = None;
            self.kitty_placement = None;
        }
        self.kitty_resume_count = pass.resume_count;
        if self.state.opacity <= 0.0 {
            self.take_down_direct_placement(pass, out);
            if previous_effective != ImageProtocol::Blocks || self.kitty_placement.is_some() {
                self.state.dirty = true;
            }
            self.effective_protocol = ImageProtocol::Blocks;
            self.kitty_placement = None;
            return;
        }
        let Some(rect) = self.cell_rect() else {
            self.take_down_direct_placement(pass, out);
            if self.width().is_none() || self.height().is_none() {
                self.record_render_error(ImageRenderableError::RectUnresolved);
            }
            if self.effective_protocol != previous_effective {
                self.state.dirty = true;
            }
            return;
        };
        let previous_placement = self.kitty_placement;
        match selected {
            ImageProtocol::Kitty => self.emit_kitty(rect, pass, out),
            ImageProtocol::Sixel => self.emit_sixel(rect, pass, out),
            ImageProtocol::Auto | ImageProtocol::Blocks => {
                self.kitty_placement = None;
            }
        }
        if self.effective_protocol != previous_effective
            || self.kitty_placement != previous_placement
        {
            self.state.dirty = true;
        }
    }

    /// The Kitty delete for this image when it was transmitted, or for its
    /// direct placement alone when only a placement is held; otherwise
    /// nothing.
    fn teardown_sideband(&self) -> Option<FrameSideband> {
        let encoder = self.encoder(Protocol::Kitty);
        if self.transmitted.is_some() {
            encoder.delete(self.image_id).ok()
        } else if self.direct_placed.is_some() {
            encoder
                .delete_placement(self.image_id, DIRECT_PLACEMENT_ID)
                .ok()
        } else {
            None
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if self.state.opacity <= 0.0 {
            return;
        }
        let Some(rect) = self.cell_rect() else {
            return;
        };
        if self.effective_protocol == ImageProtocol::Kitty {
            if self.kitty_placement != Some(rect) {
                if self.direct_placed.is_some() {
                    let empty = crate::cell::Cell::clear(Rgba::TRANSPARENT);
                    for row in 0..rect.height {
                        let y = rect.y + row as i32;
                        if y < 0 {
                            continue;
                        }
                        for column in 0..rect.width {
                            let x = rect.x + column as i32;
                            if x < 0 {
                                continue;
                            }
                            buffer.set(x as u32, y as u32, empty);
                        }
                    }
                }
                return;
            }
            let mut utf8 = [0u8; 16];
            for row in 0..rect.height {
                for column in 0..rect.width {
                    let Ok(cell) =
                        kitty_virtual::placeholder_cell(self.image_id, row as u16, column as u16)
                    else {
                        continue;
                    };
                    let x = rect.x + column as i32;
                    let y = rect.y + row as i32;
                    if x < 0 || y < 0 {
                        continue;
                    }
                    let mut len = 0usize;
                    for ch in cell.cluster {
                        len += ch.encode_utf8(&mut utf8[len..]).len();
                    }
                    let Ok(text) = std::str::from_utf8(&utf8[..len]) else {
                        continue;
                    };
                    let style = Style {
                        fg: Some(Rgba::from_rgb_u8(
                            cell.fg_rgb[0],
                            cell.fg_rgb[1],
                            cell.fg_rgb[2],
                        )),
                        ..Style::NONE
                    };
                    buffer.draw_text(x as u32, y as u32, text, style);
                }
            }
            return;
        }
        if self.effective_protocol == ImageProtocol::Sixel || rect.x < 0 || rect.y < 0 {
            return;
        }
        let Some(crop) = self.effective_crop() else {
            return;
        };
        let key = BlocksCacheKey {
            revision: self.revision,
            width: rect.width,
            height: rect.height,
            crop,
            aspect_bits: self.effective_cell_aspect_ratio.to_bits(),
        };
        let mut cache = self.blocks_cache.borrow_mut();
        let hit = cache
            .entry
            .as_ref()
            .is_some_and(|(cached, _)| *cached == key);
        if hit {
            cache.hits = cache.hits.saturating_add(1);
        } else {
            let Ok((width, height, rgba)) = self.scaled_pixels(rect, (2, 2)) else {
                return;
            };
            let colors = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| Rgba::from_rgba_u8(pixel[0], pixel[1], pixel[2], pixel[3]))
                .collect();
            let Ok(pixels) = PixelBuffer::from_pixels(width, height, colors) else {
                return;
            };
            cache.misses = cache.misses.saturating_add(1);
            cache.entry = Some((key, pixels));
        }
        let Some((_, pixels)) = cache.entry.as_ref() else {
            return;
        };
        buffer.push_opacity(self.state.opacity);
        buffer.draw_supersample_buffer(rect.x as u32, rect.y as u32, pixels, 0.5);
        buffer.pop_opacity();
    }

    /// `render` applies the opacity to the pixels itself, so the render
    /// commands push none and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }

    fn on_remove(&mut self) {
        if self.transmitted.take().is_some() {
            self.pending_delete = true;
        }
        self.kitty_placement = None;
        self.direct_placed = None;
    }

    fn destroy(&mut self) {
        let Some(mut listeners) = self.state.begin_destroy() else {
            return;
        };
        listeners.emit(crate::retained::RenderableEvent::Destroyed);
        // A direct placement held without a transfer has no image delete to
        // remove it; keep it so the next sideband walk deletes it.
        let placement_only = if self.transmitted.is_none() {
            self.direct_placed
        } else {
            None
        };
        self.on_remove();
        self.direct_placed = placement_only;
        self.image = None;
        self.source = None;
        self.invalidate_raster_caches();
        for child in &mut self.state.children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state.children.clear();
    }
}
