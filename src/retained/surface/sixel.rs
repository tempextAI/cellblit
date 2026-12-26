//! Sixel images for [`SurfaceRenderable`]: scale the pixels to the rect's
//! cell pixel size, keep the visible cells' pixels, quantize them, and send
//! the Sixel frame after the frame's cells, again only when it changes.

use super::{PixelSource, SurfaceError, SurfaceRenderable};
use crate::renderer::{FrameSideband, Rect};
use crate::retained::base::SidebandPass;
use crate::retained::kitty_direct::{InlinePlacement, PlacementMode};
use crate::terminal::graphics::{DEFAULT_MAX_SIXEL_BYTES, Encoder, Protocol, quantize};

/// Part of `pixels` scaled to `to_w` by `to_h` with nearest-neighbour
/// sampling: the `window` (left, top, width, height) of the scaled image,
/// so the result equals scaling the whole and then cropping. `pixels` holds
/// exactly `from_w * from_h * 4` bytes, both nonzero, and the window lies
/// inside `to_w` by `to_h`.
fn scale_nearest(
    pixels: &[u8],
    (from_w, from_h): (u32, u32),
    (to_w, to_h): (u32, u32),
    (window_x, window_y, window_w, window_h): (u32, u32, u32, u32),
) -> Vec<u8> {
    let mut out = Vec::with_capacity(window_w as usize * window_h as usize * 4);
    for y in u64::from(window_y)..u64::from(window_y) + u64::from(window_h) {
        let src_y = y * u64::from(from_h) / u64::from(to_h);
        for x in u64::from(window_x)..u64::from(window_x) + u64::from(window_w) {
            let src_x = x * u64::from(from_w) / u64::from(to_w);
            let at = ((src_y * u64::from(from_w) + src_x) * 4) as usize;
            out.extend_from_slice(&pixels[at..at + 4]);
        }
    }
    out
}

impl SurfaceRenderable {
    /// Sixel is used when the terminal reports it, the output does not pass
    /// through tmux, and the cell pixel size is known.
    pub(super) fn sixel_available(pass: &SidebandPass<'_>) -> bool {
        pass.capabilities.sixel && !pass.capabilities.tmux && pass.cell_pixel_size.is_some()
    }

    /// The source as RGBA8 pixels with its width and height.
    fn sixel_pixels(&self) -> Result<(u32, u32, Vec<u8>), SurfaceError> {
        let (width, height, bytes) = match &self.source {
            PixelSource::Rgba {
                width,
                height,
                bytes,
            } => (*width, *height, bytes.clone()),
            #[cfg(feature = "image")]
            PixelSource::Png(png) => {
                let image =
                    crate::image::NativeImage::decode(png).map_err(SurfaceError::SixelDecode)?;
                (image.width(), image.height(), image.rgba().to_vec())
            }
            #[cfg(not(feature = "image"))]
            PixelSource::Png(_) => return Err(SurfaceError::SixelPngNeedsImageFeature),
        };
        let expected = u64::from(width) * u64::from(height) * 4;
        if width == 0 || height == 0 || expected != bytes.len() as u64 {
            // The quantizer names the fault with its own typed error.
            let err = quantize::quantize_rgba8(width, height, &bytes, Self::sixel_policy(256))
                .err()
                .unwrap_or(quantize::QuantizeError::ZeroWidth);
            return Err(SurfaceError::SixelQuantize(err));
        }
        Ok((width, height, bytes))
    }

    const fn sixel_policy(palette_limit: usize) -> quantize::QuantizePolicy {
        quantize::QuantizePolicy {
            alpha: quantize::AlphaPolicy::CompositeOpaque {
                background: [0, 0, 0],
            },
            palette_limit,
        }
    }

    /// Send a Sixel image on a terminal without Kitty graphics, when the
    /// wanted image differs from the one last sent.
    pub(super) fn emit_sixel(&mut self, pass: &SidebandPass<'_>, out: &mut FrameSideband) {
        let (Some(cell_pixels), Some(render_size)) = (pass.cell_pixel_size, pass.render_size)
        else {
            self.drop_inline(out);
            self.clear_damage();
            return;
        };
        if self.state.destroyed {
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
        let Some((cells, (cut_columns, cut_rows))) = self.inline_cells(width, height, pass) else {
            self.drop_inline(out);
            self.clear_damage();
            return;
        };
        let target = width
            .checked_mul(cell_pixels.0)
            .zip(height.checked_mul(cell_pixels.1));
        let Some((target_w, target_h)) = target.filter(|&(w, h)| {
            w > 0
                && h > 0
                && !pass
                    .capabilities
                    .sixel_max_geometry
                    .is_some_and(|(max_w, max_h)| w > max_w || h > max_h)
        }) else {
            self.drop_inline(out);
            self.clear_damage();
            return;
        };
        let wanted = InlinePlacement {
            mode: PlacementMode::Sixel,
            cells,
            source_revision: self.source_revision,
            render_size,
            cell_pixels: Some(cell_pixels),
            cut: (cut_columns, cut_rows),
        };
        let visible_local = Rect::new(
            cut_columns,
            cut_rows,
            u32::from(cells.width),
            u32::from(cells.height),
        );
        let region = Self::placement_rect(cells);
        if !self.damage_intersects(visible_local) && self.inline_sent == Some(wanted) {
            out.reserve_region(region);
            if let Some(bytes) = self.inline_sent_bytes.as_deref() {
                out.push_full_repaint(bytes);
            }
            self.clear_damage();
            return;
        }
        self.erase_moved_inline(&wanted, out);
        let (src_w, src_h, pixels) = match self.sixel_pixels() {
            Ok(source) => source,
            Err(err) => {
                self.last_error = Some(err);
                self.drop_inline(out);
                self.clear_damage();
                return;
            }
        };
        // Keep only the visible cells' pixels, in whole cells: the cells cut
        // at the left and the top are skipped.
        let window_x = cut_columns * cell_pixels.0;
        let window_y = cut_rows * cell_pixels.1;
        let window_w = u32::from(cells.width) * cell_pixels.0;
        let window_h = u32::from(cells.height) * cell_pixels.1;
        let scaled = scale_nearest(
            &pixels,
            (src_w, src_h),
            (target_w, target_h),
            (window_x, window_y, window_w, window_h),
        );
        let palette_limit = pass
            .capabilities
            .sixel_color_registers
            .unwrap_or(256)
            .clamp(1, 256) as usize;
        let policy = Self::sixel_policy(palette_limit);
        let quantized = match quantize::quantize_rgba8(window_w, window_h, &scaled, policy) {
            Ok(quantized) => quantized,
            Err(err) => {
                self.last_error = Some(SurfaceError::SixelQuantize(err));
                self.drop_inline(out);
                self.clear_damage();
                return;
            }
        };
        let encoder = Encoder::with_max_bytes(
            Protocol::Sixel,
            self.transport,
            self.max_png_bytes,
            DEFAULT_MAX_SIXEL_BYTES,
        );
        match encoder.encode_indexed(&quantized.raster, cells) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retained::surface::SurfaceOptions;

    #[test]
    fn sixel_pixels_rejects_a_zero_sized_rgba_source() {
        let surface = SurfaceRenderable::new(SurfaceOptions::new(PixelSource::Rgba {
            width: 0,
            height: 1,
            bytes: vec![],
        }));
        assert!(matches!(
            surface.sixel_pixels(),
            Err(SurfaceError::SixelQuantize(
                quantize::QuantizeError::ZeroWidth
            ))
        ));
    }
}
