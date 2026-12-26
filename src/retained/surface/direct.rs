//! Direct placement for [`SurfaceRenderable`]: transfer the PNG once, then
//! place, move, or take down the cursor-addressed placement each frame.

use super::{PixelSource, SurfaceError, SurfaceRenderable};
use crate::renderer::FrameSideband;
use crate::retained::base::{Renderable, SidebandPass};
use crate::retained::kitty_direct::{
    ClippedPlacement, DIRECT_PLACEMENT_ID, DirectPlacement, PlacementMode,
    clipped_direct_placement, png_dimensions,
};
use crate::terminal::graphics::{KittyMedium, KittyPayloadFormat, SourceRect, Transport};

impl SurfaceRenderable {
    pub(super) fn emit_direct(
        &mut self,
        width: u32,
        height: u32,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        let render_size = pass.render_size;
        if self.transmitted && self.has_pending_damage() {
            self.pending_delete = Some(self.image_id);
            self.forget_transmission();
            self.state.dirty = true;
        }
        // The image delete also removes every placement of that image.
        if self.pending_delete.is_some() {
            self.placed = None;
        }
        self.emit_pending_delete(out);
        // Destroyed: delete once (above), never transmit again.
        if self.state.destroyed {
            self.clear_damage();
            return;
        }

        let shown = pass.ancestors_visible
            && self.state.visible
            && self.state.opacity > 0.0
            && width > 0
            && height > 0;
        if !shown {
            self.take_down_placement(out);
            self.clear_damage();
            return;
        }

        if !self.transmitted {
            let png = match &self.source {
                PixelSource::Png(png) => png,
                PixelSource::Rgba { .. } => {
                    self.last_error = Some(SurfaceError::DirectRgbaUnsupported);
                    self.clear_damage();
                    return;
                }
            };
            let Some(pixels) = png_dimensions(png) else {
                self.last_error = Some(SurfaceError::PngHeaderInvalid);
                self.clear_damage();
                return;
            };
            let encoder = self.encoder_for_pass(pass.kitty_compression);
            let encoded = try_encode_direct_file_transfer(
                &encoder,
                self.image_id,
                png,
                pass.kitty_file_transport,
            )
            .unwrap_or_else(|| encoder.encode_kitty_transmit_png(self.image_id, png));
            match encoded {
                Ok(sideband) => {
                    out.append(sideband);
                    self.transmitted = true;
                    self.transmitted_mode = Some(PlacementMode::Direct);
                    self.image_pixels = Some(pixels);
                    self.placed = None;
                    self.last_error = None;
                }
                Err(err) => {
                    self.last_error = Some(SurfaceError::Encode(err));
                    self.clear_damage();
                    return;
                }
            }
        }

        let Some((pixel_width, pixel_height)) = self.image_pixels else {
            self.clear_damage();
            return;
        };
        let Ok(whole) = SourceRect::new(0, 0, pixel_width, pixel_height) else {
            self.clear_damage();
            return;
        };
        if pass.defer_image_placement() {
            self.take_down_placement(out);
            self.clear_damage();
            return;
        }
        let left = self.left().saturating_add(pass.origin.0);
        let top = self.top().saturating_add(pass.origin.1);
        let (source, cells) =
            match clipped_direct_placement(left, top, width, height, whole, pass.clip) {
                ClippedPlacement::Visible(source, cells) => (source, cells),
                ClippedPlacement::Hidden => {
                    self.take_down_placement(out);
                    self.clear_damage();
                    return;
                }
                ClippedPlacement::TooLarge => {
                    self.last_error = Some(SurfaceError::PlacementTooLarge { width, height });
                    self.take_down_placement(out);
                    self.clear_damage();
                    return;
                }
            };
        let wanted = DirectPlacement {
            source,
            cells,
            render_size,
        };
        if self.placed == Some(wanted) {
            return;
        }
        match self
            .encoder()
            .encode_kitty_place(self.image_id, DIRECT_PLACEMENT_ID, source, cells)
        {
            Ok(sideband) => {
                out.append(sideband);
                self.placed = Some(wanted);
                self.clear_damage();
            }
            Err(err) => {
                self.last_error = Some(SurfaceError::Encode(err));
                self.clear_damage();
            }
        }
    }
}

fn try_encode_direct_file_transfer(
    encoder: &crate::terminal::graphics::Encoder,
    image_id: crate::terminal::graphics::ImageId,
    png: &[u8],
    file_transport: Option<
        &std::cell::RefCell<crate::retained::kitty_file_transport::KittyFileTransport>,
    >,
) -> Option<Result<FrameSideband, crate::terminal::graphics::EncodeError>> {
    if encoder.transport() != Transport::Direct {
        return None;
    }
    let file_tx = file_transport?;
    let path_bytes =
        file_tx
            .borrow_mut()
            .try_stage_file(image_id, png, std::time::Instant::now())?;
    encoder
        .encode_kitty_transmit_medium(
            image_id,
            KittyPayloadFormat::Png,
            KittyMedium::File { path: &path_bytes },
            false,
        )
        .map_or_else(
            |_| {
                file_tx.borrow_mut().abort_staged(image_id);
                None
            },
            |sideband| Some(Ok(sideband)),
        )
}
