//! Kitty virtual placement for [`SurfaceRenderable`].
//!
//! The image is sent once with a fixed cell grid; placeholder cells show it.

use super::{PixelSource, SurfaceError, SurfaceRenderable};
use crate::renderer::FrameSideband;
use crate::retained::base::SidebandPass;
use crate::retained::kitty_direct::PlacementMode;
use crate::terminal::graphics::{
    CellPlacement, KittyMedium, KittyPayloadFormat, Transport, kitty_virtual,
};

impl SurfaceRenderable {
    pub(super) fn emit_virtual(
        &mut self,
        width: u32,
        height: u32,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        // A virtual placement's cell grid is fixed at transfer time; a rect
        // that no longer matches what was transmitted, or any caller-marked
        // damage, needs a delete and a re-transmit under the same id.
        if self.transmitted {
            let still_matches = self
                .transmitted_size
                .is_some_and(|(cols, rows)| (u32::from(cols), u32::from(rows)) == (width, height));
            if !still_matches || self.has_pending_damage() {
                self.pending_delete = Some(self.image_id);
                self.forget_transmission();
                self.state.dirty = true;
            }
        }

        self.emit_pending_delete(out);

        // A destroyed surface deletes once, on whichever frame catches the
        // pending delete above, and never re-transmits after: on_remove and
        // destroy already reset `transmitted` to false, so without this
        // check the walk below would treat a destroyed-but-still-attached
        // surface as freshly untransmitted and send a new transfer for an
        // image nobody will ever show.
        if self.state.destroyed {
            self.clear_damage();
            return;
        }

        if self.transmitted {
            return;
        }
        if width == 0 || height == 0 {
            self.clear_damage();
            return;
        }

        let limit = kitty_virtual::DIACRITICS.len();
        if width as usize > limit || height as usize > limit {
            self.last_error = Some(SurfaceError::PlacementTooLarge { width, height });
            self.clear_damage();
            return;
        }

        let cols = width as u16;
        let rows = height as u16;
        let Ok(placement) = CellPlacement::new(0, 0, cols, rows) else {
            self.clear_damage();
            return;
        };

        let encoder = self.encoder_for_pass(pass.kitty_compression);
        let encoded = try_encode_virtual_file_transfer(
            &encoder,
            self.image_id,
            &self.source,
            placement,
            pass.kitty_file_transport,
        )
        .unwrap_or_else(|| match &self.source {
            PixelSource::Png(png) => {
                encoder.encode_kitty_virtual_png(self.image_id, png, placement)
            }
            PixelSource::Rgba {
                width,
                height,
                bytes,
            } => {
                encoder.encode_kitty_virtual_rgba(self.image_id, *width, *height, bytes, placement)
            }
        });
        match encoded {
            Ok(sideband) => {
                out.append(sideband);
                self.transmitted = true;
                self.transmitted_mode = Some(PlacementMode::Virtual);
                self.transmitted_size = Some((cols, rows));
                self.last_error = None;
                self.state.dirty = true;
                self.clear_damage();
            }
            Err(err) => {
                self.last_error = Some(SurfaceError::Encode(err));
                self.clear_damage();
            }
        }
    }
}

fn try_encode_virtual_file_transfer(
    encoder: &crate::terminal::graphics::Encoder,
    image_id: crate::terminal::graphics::ImageId,
    source: &PixelSource,
    placement: CellPlacement,
    file_transport: Option<
        &std::cell::RefCell<crate::retained::kitty_file_transport::KittyFileTransport>,
    >,
) -> Option<Result<FrameSideband, crate::terminal::graphics::EncodeError>> {
    if encoder.transport() != Transport::Direct {
        return None;
    }
    let file_tx = file_transport?;
    let (format, payload): (KittyPayloadFormat, &[u8]) = match source {
        PixelSource::Png(png) => (KittyPayloadFormat::Png, png.as_slice()),
        PixelSource::Rgba {
            width,
            height,
            bytes,
        } => (
            KittyPayloadFormat::Rgba {
                width: *width,
                height: *height,
            },
            bytes.as_slice(),
        ),
    };
    let path_bytes =
        file_tx
            .borrow_mut()
            .try_stage_file(image_id, payload, std::time::Instant::now())?;
    encoder
        .encode_kitty_virtual_medium(
            image_id,
            format,
            KittyMedium::File { path: &path_bytes },
            false,
            placement,
        )
        .map_or_else(
            |_| {
                file_tx.borrow_mut().abort_staged(image_id);
                None
            },
            |sideband| Some(Ok(sideband)),
        )
}
