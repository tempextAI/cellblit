use super::helpers::{crop_rgba, encode_rgba_png, placement_pixel_size, scale_source_rect};
use super::options::{
    CellRect, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableError, Transmission,
};

use crate::image::{Crop, NativeImage};
use crate::renderer::{FrameSideband, Rect};
use crate::retained::base::{SidebandBudget, SidebandPass};
use crate::retained::kitty_direct::{
    ClippedPlacement, DIRECT_PLACEMENT_ID, DirectPlacement, clipped_direct_placement, erase_rect,
};
use crate::retained::kitty_file_transport::KittyFileTransport;
use crate::retained::surface::SurfacePlacement;
use crate::terminal::graphics::{
    CellPlacement, Encoder, KittyCompression, KittyMedium, KittyPayloadFormat, Protocol, Transport,
    quantize,
};

impl ImageRenderable {
    pub(super) fn emit_kitty(
        &mut self,
        rect: CellRect,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        let direct =
            self.kitty_placement_choice.resolve(pass.capabilities) == SurfacePlacement::KittyDirect;
        // After a resume the terminal may have dropped the image (entering
        // the alternate screen again clears every image), so transfer and
        // place it again. No delete goes out: there may be nothing to delete.
        if self.transmitted.is_some() && self.kitty_resume_count != pass.resume_count {
            self.transmitted = None;
            self.direct_placed = None;
            self.kitty_placement = None;
        }
        self.kitty_resume_count = pass.resume_count;
        // A change of the placement actually used replaces the image.
        if self.transmitted.is_some_and(|sent| sent.direct != direct) {
            self.transmitted = None;
            self.direct_placed = None;
            self.kitty_placement = None;
            self.emit_image_delete(pass, out);
        }
        if direct {
            self.emit_kitty_direct(rect, pass, out);
        } else {
            self.emit_kitty_virtual(rect, pass, out);
        }
    }

    /// Send the image delete scheduled by a replacement, a removal, or
    /// `destroy`, once. The image delete also removes its placements.
    pub(super) fn emit_pending_delete(&mut self, pass: SidebandPass<'_>, out: &mut FrameSideband) {
        if self.pending_delete {
            match self.encoder(Protocol::Kitty).delete(self.image_id) {
                Ok(sideband) => {
                    if let Some(budget) = pass.budget {
                        budget.deduct_saturating(sideband.byte_len());
                    }
                    out.append(sideband);
                    self.pending_delete = false;
                    self.direct_placed = None;
                }
                Err(error) => self.record_render_error(ImageRenderableError::Encode(error)),
            }
        }
    }

    pub(super) fn emit_image_delete(&self, pass: SidebandPass<'_>, out: &mut FrameSideband) {
        match self.encoder(Protocol::Kitty).delete(self.image_id) {
            Ok(sideband) => {
                if let Some(budget) = pass.budget {
                    budget.deduct_saturating(sideband.byte_len());
                }
                out.append(sideband);
            }
            Err(error) => self.record_render_error(ImageRenderableError::Encode(error)),
        }
    }

    /// Delete the direct placement on screen, if any. The image stays held.
    pub(super) fn take_down_direct_placement(
        &mut self,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        if self.direct_placed.take().is_some() {
            match self
                .encoder(Protocol::Kitty)
                .delete_placement(self.image_id, DIRECT_PLACEMENT_ID)
            {
                Ok(sideband) => {
                    if let Some(budget) = pass.budget {
                        budget.deduct_saturating(sideband.byte_len());
                    }
                    out.append(sideband);
                }
                Err(error) => self.record_render_error(ImageRenderableError::Encode(error)),
            }
        }
    }

    pub(super) fn emit_kitty_direct(
        &mut self,
        rect: CellRect,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        self.kitty_placement = None;
        if !self.state.visible || !pass.ancestors_visible {
            self.take_down_direct_placement(pass, out);
            return;
        }
        let Some(image) = Self::image_from(self.source.as_ref(), self.image.as_ref()) else {
            return;
        };
        let held = self
            .transmitted
            .filter(|sent| sent.direct && sent.revision == self.revision);
        let (uploaded_width, uploaded_height) = if let Some(sent) = held {
            (sent.uploaded_width, sent.uploaded_height)
        } else {
            // Reserve 96 bytes for the direct placement (`a=p`) inside the
            // per-image upload ceiling so `encode_kitty_direct_for_frame` and
            // `try_reserve(byte_len + 96)` agree and never infinite-defer.
            const DIRECT_PLACE_OVERHEAD: usize = 96;
            let upload_frame_limit = pass.budget.map(|budget| {
                budget
                    .single_frame_limit()
                    .saturating_sub(DIRECT_PLACE_OVERHEAD)
            });
            if let Some(limit) = upload_frame_limit
                && (limit == 0 || self.fallback_blocks_cache == Some((self.revision, rect, limit)))
            {
                self.take_down_direct_placement(pass, out);
                self.effective_protocol = ImageProtocol::Blocks;
                self.kitty_placement = None;
                return;
            }
            let placement_px =
                placement_pixel_size(rect, pass, image.width(), image.height(), self.fit);
            let compression = self.effective_kitty_compression(pass.kitty_compression);
            match self.encode_kitty_direct_for_frame(
                image,
                placement_px,
                upload_frame_limit,
                compression,
                pass.kitty_file_transport,
            ) {
                Ok(KittyEncodeOutcome::Encoded(sideband, uploaded_width, uploaded_height)) => {
                    let needed = sideband.byte_len().saturating_add(DIRECT_PLACE_OVERHEAD);
                    if let Some(budget) = pass.budget
                        && !budget.try_reserve(needed)
                    {
                        budget.mark_deferred();
                        self.state.dirty = true;
                        return;
                    }
                    self.fallback_blocks_cache = None;
                    out.append(sideband);
                    self.transmitted = Some(Transmission {
                        revision: self.revision,
                        placement: rect,
                        direct: true,
                        uploaded_width,
                        uploaded_height,
                    });
                    self.direct_placed = None;
                    self.clear_error();
                    (uploaded_width, uploaded_height)
                }
                Ok(KittyEncodeOutcome::FallbackBlocks) => {
                    if let Some(limit) = upload_frame_limit {
                        self.fallback_blocks_cache = Some((self.revision, rect, limit));
                    }
                    self.take_down_direct_placement(pass, out);
                    self.effective_protocol = ImageProtocol::Blocks;
                    self.kitty_placement = None;
                    return;
                }
                Err(error) => {
                    self.record_render_error(error);
                    return;
                }
            }
        };
        let Some(crop) = self.effective_crop() else {
            return;
        };
        let Some(source) = scale_source_rect(
            crop,
            (image.width(), image.height()),
            (uploaded_width, uploaded_height),
        ) else {
            return;
        };
        if pass.defer_image_placement() {
            self.take_down_direct_placement(pass, out);
            return;
        }
        // `rect` is in content cells; a scroll box moves the pass origin and
        // sets the clip to its viewport.
        let left = rect.x.saturating_add(pass.origin.0);
        let top = rect.y.saturating_add(pass.origin.1);
        let (source, cells) =
            match clipped_direct_placement(left, top, rect.width, rect.height, source, pass.clip) {
                ClippedPlacement::Visible(source, cells) => (source, cells),
                ClippedPlacement::Hidden => {
                    self.take_down_direct_placement(pass, out);
                    return;
                }
                ClippedPlacement::TooLarge => {
                    self.record_render_error(ImageRenderableError::PlacementInvalid);
                    self.take_down_direct_placement(pass, out);
                    return;
                }
            };
        let wanted = DirectPlacement {
            source,
            cells,
            render_size: pass.render_size,
        };
        if self.direct_placed == Some(wanted) {
            return;
        }
        match self.encoder(Protocol::Kitty).encode_kitty_place(
            self.image_id,
            DIRECT_PLACEMENT_ID,
            source,
            cells,
        ) {
            Ok(sideband) => {
                if held.is_some()
                    && let Some(budget) = pass.budget
                {
                    budget.deduct_saturating(sideband.byte_len());
                }
                out.append(sideband);
                self.direct_placed = Some(wanted);
            }
            Err(error) => self.record_render_error(ImageRenderableError::Encode(error)),
        }
    }

    pub(super) fn emit_kitty_virtual(
        &mut self,
        rect: CellRect,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        let Some(image) = Self::image_from(self.source.as_ref(), self.image.as_ref()) else {
            return;
        };
        if self
            .transmitted
            .is_some_and(|sent| sent.revision == self.revision && sent.placement == rect)
        {
            self.kitty_placement = Some(rect);
            return;
        }
        let placement = match Self::placement(CellRect { x: 0, y: 0, ..rect }) {
            Ok(placement) => placement,
            Err(error) => {
                self.record_render_error(error);
                return;
            }
        };
        let frame_limit = pass.budget.map(SidebandBudget::single_frame_limit);
        if let Some(limit) = frame_limit
            && (limit == 0 || self.fallback_blocks_cache == Some((self.revision, rect, limit)))
        {
            self.effective_protocol = ImageProtocol::Blocks;
            self.kitty_placement = None;
            return;
        }
        let wire_limit = frame_limit.map_or(self.max_kitty_frame_bytes, |limit| {
            self.max_kitty_frame_bytes.min(limit)
        });
        let effective_crop = self.effective_crop();
        let is_cropped =
            effective_crop.is_some_and(|crop| crop != Crop::full(image.width(), image.height()));
        let compression = self.effective_kitty_compression(pass.kitty_compression);
        let file_tx = pass.kitty_file_transport;
        let encoded = if self.fit == ImageFit::Cover {
            match self.scaled_pixels(rect, (2, 2)) {
                Ok((width, height, rgba)) => {
                    let encoder = self.kitty_encoder(compression);
                    if let Some(sideband) = self.try_encode_kitty_virtual_file(
                        &encoder,
                        KittyPayloadFormat::Rgba { width, height },
                        &rgba,
                        placement,
                        wire_limit,
                        file_tx,
                    ) {
                        Ok(KittyEncodeOutcome::Encoded(sideband, width, height))
                    } else if let Ok(sideband) = encoder.encode_kitty_virtual_rgba(
                        self.image_id,
                        width,
                        height,
                        &rgba,
                        placement,
                    ) && sideband.byte_len() <= wire_limit
                    {
                        Ok(KittyEncodeOutcome::Encoded(sideband, width, height))
                    } else {
                        let placement_px =
                            placement_pixel_size(rect, pass, width, height, self.fit);
                        NativeImage::from_rgba(rgba, width, height)
                            .map_err(ImageRenderableError::Image)
                            .and_then(|cropped| {
                                self.encode_kitty_virtual_for_frame(
                                    &cropped,
                                    placement,
                                    placement_px,
                                    frame_limit,
                                    compression,
                                    file_tx,
                                )
                            })
                    }
                }
                Err(error) => Err(error),
            }
        } else if is_cropped && let Some(crop) = effective_crop {
            let placement_px = placement_pixel_size(rect, pass, crop.width, crop.height, self.fit);
            image
                .scaled_crop(crop, crop.width, crop.height)
                .map_err(ImageRenderableError::Image)
                .and_then(|rgba| {
                    NativeImage::from_rgba(rgba, crop.width, crop.height)
                        .map_err(ImageRenderableError::Image)
                })
                .and_then(|cropped| {
                    self.encode_kitty_virtual_for_frame(
                        &cropped,
                        placement,
                        placement_px,
                        frame_limit,
                        compression,
                        file_tx,
                    )
                })
        } else {
            let placement_px =
                placement_pixel_size(rect, pass, image.width(), image.height(), self.fit);
            self.encode_kitty_virtual_for_frame(
                image,
                placement,
                placement_px,
                frame_limit,
                compression,
                file_tx,
            )
        };
        match encoded {
            Ok(KittyEncodeOutcome::Encoded(sideband, uploaded_width, uploaded_height)) => {
                if let Some(budget) = pass.budget
                    && !budget.try_reserve(sideband.byte_len())
                {
                    budget.mark_deferred();
                    self.state.dirty = true;
                    return;
                }
                self.fallback_blocks_cache = None;
                out.append(sideband);
                self.transmitted = Some(Transmission {
                    revision: self.revision,
                    placement: rect,
                    direct: false,
                    uploaded_width,
                    uploaded_height,
                });
                self.kitty_placement = Some(rect);
                self.clear_error();
            }
            Ok(KittyEncodeOutcome::FallbackBlocks) => {
                if let Some(limit) = frame_limit {
                    self.fallback_blocks_cache = Some((self.revision, rect, limit));
                }
                self.effective_protocol = ImageProtocol::Blocks;
                self.kitty_placement = None;
            }
            Err(error) => self.record_render_error(error),
        }
    }

    fn encode_kitty_direct_for_frame(
        &self,
        image: &NativeImage,
        placement_px: (u32, u32),
        frame_limit: Option<usize>,
        compression: KittyCompression,
        file_transport: Option<&std::cell::RefCell<KittyFileTransport>>,
    ) -> Result<KittyEncodeOutcome, ImageRenderableError> {
        let orig_w = image.width();
        let orig_h = image.height();
        let wire_limit = frame_limit.map_or(self.max_kitty_frame_bytes, |limit| {
            self.max_kitty_frame_bytes.min(limit)
        });
        let encoded_png;
        let png = if let Some(png) = image.passthrough_png() {
            png
        } else {
            encoded_png = encode_rgba_png(orig_w, orig_h, image.rgba())?;
            encoded_png.as_slice()
        };
        if png.len() <= self.max_png_bytes {
            let encoder = self.kitty_encoder(compression);
            if let Some(sideband) =
                self.try_encode_kitty_direct_file(&encoder, png, wire_limit, file_transport)
            {
                return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
            }
            if let Ok(sideband) = encoder.encode_kitty_transmit_png(self.image_id, png)
                && sideband.byte_len() <= wire_limit
            {
                return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
            }
        }

        // Upstream PR #1896: retry once at the displayed placement pixel size.
        // If even that copy exceeds the frame output limit, fall back to Blocks.
        if let Some(outcome) = self.try_placement_size_retry(
            image,
            placement_px,
            wire_limit,
            frame_limit,
            compression,
            |encoder, scaled_png| encoder.encode_kitty_transmit_png(self.image_id, scaled_png),
        )? {
            return Ok(outcome);
        }

        self.encode_scaled_kitty_png(
            image,
            png,
            wire_limit,
            compression,
            |encoder, scaled_png| encoder.encode_kitty_transmit_png(self.image_id, scaled_png),
        )
        .map(|(sb, w, h)| KittyEncodeOutcome::Encoded(sb, w, h))
    }

    fn encode_kitty_virtual_for_frame(
        &self,
        image: &NativeImage,
        placement: CellPlacement,
        placement_px: (u32, u32),
        frame_limit: Option<usize>,
        compression: KittyCompression,
        file_transport: Option<&std::cell::RefCell<KittyFileTransport>>,
    ) -> Result<KittyEncodeOutcome, ImageRenderableError> {
        let orig_w = image.width();
        let orig_h = image.height();
        let wire_limit = frame_limit.map_or(self.max_kitty_frame_bytes, |limit| {
            self.max_kitty_frame_bytes.min(limit)
        });
        let encoder = self.kitty_encoder(compression);
        if let Some(png) = image.passthrough_png() {
            if png.len() <= self.max_png_bytes {
                if let Some(sideband) = self.try_encode_kitty_virtual_file(
                    &encoder,
                    KittyPayloadFormat::Png,
                    png,
                    placement,
                    wire_limit,
                    file_transport,
                ) {
                    return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
                }
                if let Ok(sideband) =
                    encoder.encode_kitty_virtual_png(self.image_id, png, placement)
                    && sideband.byte_len() <= wire_limit
                {
                    return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
                }
            }
            if let Some(outcome) = self.try_placement_size_retry(
                image,
                placement_px,
                wire_limit,
                frame_limit,
                compression,
                |encoder, scaled_png| {
                    encoder.encode_kitty_virtual_png(self.image_id, scaled_png, placement)
                },
            )? {
                return Ok(outcome);
            }
            return self
                .encode_scaled_kitty_png(
                    image,
                    png,
                    wire_limit,
                    compression,
                    |encoder, scaled_png| {
                        encoder.encode_kitty_virtual_png(self.image_id, scaled_png, placement)
                    },
                )
                .map(|(sb, w, h)| KittyEncodeOutcome::Encoded(sb, w, h));
        }
        if let Some(sideband) = self.try_encode_kitty_virtual_file(
            &encoder,
            KittyPayloadFormat::Rgba {
                width: orig_w,
                height: orig_h,
            },
            image.rgba(),
            placement,
            wire_limit,
            file_transport,
        ) {
            return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
        }
        if let Ok(sideband) = encoder.encode_kitty_virtual_rgba(
            self.image_id,
            orig_w,
            orig_h,
            image.rgba(),
            placement,
        ) && sideband.byte_len() <= wire_limit
        {
            return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
        }
        let png = encode_rgba_png(orig_w, orig_h, image.rgba())?;
        if png.len() <= self.max_png_bytes
            && let Ok(sideband) = self.kitty_encoder(compression).encode_kitty_virtual_png(
                self.image_id,
                &png,
                placement,
            )
            && sideband.byte_len() <= wire_limit
        {
            return Ok(KittyEncodeOutcome::Encoded(sideband, orig_w, orig_h));
        }
        if let Some(outcome) = self.try_placement_size_retry(
            image,
            placement_px,
            wire_limit,
            frame_limit,
            compression,
            |encoder, scaled_png| {
                encoder.encode_kitty_virtual_png(self.image_id, scaled_png, placement)
            },
        )? {
            return Ok(outcome);
        }
        self.encode_scaled_kitty_png(
            image,
            &png,
            wire_limit,
            compression,
            |encoder, scaled_png| {
                encoder.encode_kitty_virtual_png(self.image_id, scaled_png, placement)
            },
        )
        .map(|(sb, w, h)| KittyEncodeOutcome::Encoded(sb, w, h))
    }

    fn try_encode_kitty_direct_file(
        &self,
        encoder: &Encoder,
        png: &[u8],
        wire_limit: usize,
        file_transport: Option<&std::cell::RefCell<KittyFileTransport>>,
    ) -> Option<FrameSideband> {
        if encoder.transport() != Transport::Direct {
            return None;
        }
        let file_tx = file_transport?;
        let path_bytes =
            file_tx
                .borrow_mut()
                .try_stage_file(self.image_id, png, std::time::Instant::now())?;
        match encoder.encode_kitty_transmit_medium(
            self.image_id,
            KittyPayloadFormat::Png,
            KittyMedium::File { path: &path_bytes },
            false,
        ) {
            Ok(sideband) if sideband.byte_len() <= wire_limit => Some(sideband),
            Ok(_) | Err(_) => {
                file_tx.borrow_mut().abort_staged(self.image_id);
                None
            }
        }
    }

    fn try_encode_kitty_virtual_file(
        &self,
        encoder: &Encoder,
        format: KittyPayloadFormat,
        payload: &[u8],
        placement: CellPlacement,
        wire_limit: usize,
        file_transport: Option<&std::cell::RefCell<KittyFileTransport>>,
    ) -> Option<FrameSideband> {
        if encoder.transport() != Transport::Direct {
            return None;
        }
        let file_tx = file_transport?;
        let path_bytes = file_tx.borrow_mut().try_stage_file(
            self.image_id,
            payload,
            std::time::Instant::now(),
        )?;
        match encoder.encode_kitty_virtual_medium(
            self.image_id,
            format,
            KittyMedium::File { path: &path_bytes },
            false,
            placement,
        ) {
            Ok(sideband) if sideband.byte_len() <= wire_limit => Some(sideband),
            Ok(_) | Err(_) => {
                file_tx.borrow_mut().abort_staged(self.image_id);
                None
            }
        }
    }

    /// Retry encoding once at `placement_px` (the displayed pixel size, GH #51 /
    /// upstream PR #1896).
    ///
    /// Returns:
    /// - `Ok(Some(Encoded(..)))` if the placement-sized copy fits `wire_limit`.
    /// - `Ok(Some(FallbackBlocks))` if a `frame_limit` is active and even the
    ///   placement-sized copy exceeds `frame_limit`.
    /// - `Ok(None)` to let GH #86 proportional scaling fit `max_kitty_frame_bytes`.
    fn try_placement_size_retry<F>(
        &self,
        image: &NativeImage,
        placement_px: (u32, u32),
        wire_limit: usize,
        frame_limit: Option<usize>,
        compression: KittyCompression,
        encode: F,
    ) -> Result<Option<KittyEncodeOutcome>, ImageRenderableError>
    where
        F: Fn(&Encoder, &[u8]) -> Result<FrameSideband, crate::terminal::graphics::EncodeError>,
    {
        let Some(limit) = frame_limit else {
            return Ok(None);
        };
        let orig_w = image.width();
        let orig_h = image.height();
        let (disp_w, disp_h) = (
            placement_px.0.clamp(1, orig_w.max(1)),
            placement_px.1.clamp(1, orig_h.max(1)),
        );
        let rgba = image
            .scaled_crop(Crop::full(orig_w, orig_h), disp_w, disp_h)
            .map_err(ImageRenderableError::Image)?;
        let scaled_png = encode_rgba_png(disp_w, disp_h, &rgba)?;
        // Measure the placement-sized Kitty wire size against `frame_limit`
        // independently of a tighter per-image `max_png_bytes` cap so GH #86
        // proportional scaling still handles images whose placement copy fits
        // `frame_limit` but exceeds `max_png_bytes`.
        let probe_encoder = Encoder::with_max_bytes(
            Protocol::Kitty,
            self.transport,
            self.max_png_bytes.max(scaled_png.len()),
            self.max_sixel_bytes,
        )
        .with_kitty_compression(compression);
        if let Ok(sideband) = encode(&probe_encoder, &scaled_png) {
            if scaled_png.len() <= self.max_png_bytes && sideband.byte_len() <= wire_limit {
                return Ok(Some(KittyEncodeOutcome::Encoded(sideband, disp_w, disp_h)));
            }
            if sideband.byte_len() > limit {
                // Placement-sized copy still exceeds the single-frame output limit:
                // fall back to quadrant blocks (upstream PR #1896).
                return Ok(Some(KittyEncodeOutcome::FallbackBlocks));
            }
            // Fits `frame_limit` but exceeds `self.max_png_bytes` or
            // `self.max_kitty_frame_bytes`: fall through to GH #86 scaling.
            return Ok(None);
        }
        Ok(Some(KittyEncodeOutcome::FallbackBlocks))
    }

    /// Find the largest same-aspect dimensions whose encoded Kitty PNG fits
    /// both `max_png_bytes` and `wire_budget` (GH #86 / upstream #2135).
    fn encode_scaled_kitty_png<F>(
        &self,
        image: &NativeImage,
        unscaled_png: &[u8],
        wire_budget: usize,
        compression: KittyCompression,
        encode: F,
    ) -> Result<(FrameSideband, u32, u32), ImageRenderableError>
    where
        F: Fn(&Encoder, &[u8]) -> Result<FrameSideband, crate::terminal::graphics::EncodeError>,
    {
        let orig_w = image.width();
        let orig_h = image.height();
        let png_budget = self.max_png_bytes;
        let max_dim = orig_w.max(orig_h);
        let encoder = self.kitty_encoder(compression);

        let try_major =
            |major: u32| -> Result<Option<(FrameSideband, u32, u32)>, ImageRenderableError> {
                let scaled_w = u32::try_from(
                    (u64::from(orig_w) * u64::from(major) / u64::from(max_dim)).max(1),
                )
                .unwrap_or(orig_w);
                let scaled_h = u32::try_from(
                    (u64::from(orig_h) * u64::from(major) / u64::from(max_dim)).max(1),
                )
                .unwrap_or(orig_h);
                let rgba = image
                    .scaled_crop(Crop::full(orig_w, orig_h), scaled_w, scaled_h)
                    .map_err(ImageRenderableError::Image)?;
                let scaled_png = encode_rgba_png(scaled_w, scaled_h, &rgba)?;
                if scaled_png.len() > png_budget {
                    return Ok(None);
                }
                match encode(&encoder, &scaled_png) {
                    Ok(sideband) if sideband.byte_len() <= wire_budget => {
                        Ok(Some((sideband, scaled_w, scaled_h)))
                    }
                    Ok(_) | Err(_) => Ok(None),
                }
            };

        if max_dim > 1 && png_budget > 0 && wire_budget > 0 {
            let target_png = png_budget.min(wire_budget.saturating_mul(3) / 4).max(1);
            let ratio = (target_png as f64 / unscaled_png.len().max(1) as f64)
                .sqrt()
                .clamp(0.05, 0.95);
            let mut lo = 1_u32;
            let mut hi = max_dim.saturating_sub(1).max(1);
            let mut best: Option<(FrameSideband, u32, u32)> = None;

            let est = ((f64::from(max_dim) * ratio).round() as u32).clamp(lo, hi);
            if let Some(found) = try_major(est)? {
                best = Some(found);
                lo = est.saturating_add(1);
            } else {
                hi = est.saturating_sub(1);
            }

            for _ in 0..8 {
                if lo > hi {
                    break;
                }
                let mid = lo + (hi - lo) / 2;
                if let Some(found) = try_major(mid)? {
                    best = Some(found);
                    lo = mid.saturating_add(1);
                } else {
                    if mid == 0 {
                        break;
                    }
                    hi = mid - 1;
                }
            }

            if let Some(found) = best {
                return Ok(found);
            }
        }

        // Even 1x1 did not fit within the configured budget; surface the
        // encoder's PayloadTooLarge error without returning an over-budget frame.
        let strict_cap = png_budget
            .min(wire_budget.saturating_mul(3) / 4)
            .min(unscaled_png.len().saturating_sub(1));
        let strict = Encoder::with_max_bytes(
            Protocol::Kitty,
            self.transport,
            strict_cap,
            self.max_sixel_bytes,
        )
        .with_kitty_compression(compression);
        let sideband = encode(&strict, unscaled_png).map_err(ImageRenderableError::Encode)?;
        Ok((sideband, orig_w, orig_h))
    }

    /// Send the image as Sixel at `rect` moved by the pass origin, cut in
    /// whole cells to the pass clip and to row and column 0. The raster
    /// loses the pixel rows and columns of the cut cells. When the visible
    /// cells differ from the last ones drawn, the old cells are erased
    /// before the frame's cells, as Sixel has no delete command.
    ///
    /// On an unchanged frame (same visible cells, cut, source revision, crop,
    /// cell pixel size, and palette limit), nothing is emitted in
    /// `after_cells`; instead the image rectangle is reserved and the cached
    /// Sixel bytes are attached to `on_full_repaint` so full repaints and
    /// overlapping cell diffs restore the picture automatically.
    pub(super) fn emit_sixel(
        &mut self,
        rect: CellRect,
        pass: SidebandPass<'_>,
        out: &mut FrameSideband,
    ) {
        // `rect` is in content cells; a scroll box moves the pass origin and
        // sets the clip to its viewport.
        let left = i64::from(rect.x.saturating_add(pass.origin.0));
        let top = i64::from(rect.y.saturating_add(pass.origin.1));
        let (clip_left, clip_top, clip_right, clip_bottom) =
            pass.clip.map_or((0, 0, i64::MAX, i64::MAX), |clip| {
                (
                    i64::from(clip.x),
                    i64::from(clip.y),
                    i64::from(clip.x) + i64::from(clip.width),
                    i64::from(clip.y) + i64::from(clip.height),
                )
            });
        let first_column = left.max(clip_left);
        let first_row = top.max(clip_top);
        let end_column = (left + i64::from(rect.width)).min(clip_right);
        let end_row = (top + i64::from(rect.height)).min(clip_bottom);
        let visible = if self.state.visible
            && pass.ancestors_visible
            && first_column < end_column
            && first_row < end_row
        {
            let fields = (
                u16::try_from(first_column),
                u16::try_from(first_row),
                u16::try_from(end_column - first_column),
                u16::try_from(end_row - first_row),
            );
            let (Ok(column), Ok(row), Ok(width), Ok(height)) = fields else {
                self.record_render_error(ImageRenderableError::PlacementInvalid);
                return;
            };
            let Ok(cells) = CellPlacement::new(column, row, width, height) else {
                self.record_render_error(ImageRenderableError::PlacementInvalid);
                return;
            };
            Some(cells)
        } else {
            None
        };
        if self.sixel_cells != visible {
            if let Some(old) = self.sixel_cells {
                out.append(FrameSideband::new(erase_rect(old), Vec::new()));
            }
            self.sixel_cells = None;
            self.sixel_cache.entry = None;
        }
        let Some(placement) = visible else {
            return;
        };
        let region = Rect::new(
            u32::from(placement.column),
            u32::from(placement.row),
            u32::from(placement.width),
            u32::from(placement.height),
        );
        let pixels_per_cell = Self::sixel_pixels_per_cell(pass);
        let cut_columns = u32::try_from(first_column - left).unwrap_or(0);
        let cut_rows = u32::try_from(first_row - top).unwrap_or(0);
        let palette_limit = pass
            .capabilities
            .sixel_color_registers
            .unwrap_or(256)
            .clamp(1, 256) as usize;
        let cache_key = self
            .effective_crop()
            .map(|crop| super::options::SixelCacheKey {
                revision: self.revision,
                rect_width: rect.width,
                rect_height: rect.height,
                crop,
                placement,
                cut_columns,
                cut_rows,
                pixels_per_cell,
                palette_limit,
                transport: self.transport,
                max_sixel_bytes: self.max_sixel_bytes,
                aspect_bits: self.effective_cell_aspect_ratio.to_bits(),
            });
        if let Some(key) = cache_key
            && let Some((cached_key, cached_sideband)) = self.sixel_cache.entry.as_ref()
            && *cached_key == key
        {
            self.sixel_cache.hits = self.sixel_cache.hits.saturating_add(1);
            self.sixel_cells = Some(placement);
            out.reserve_region(region);
            out.push_full_repaint(cached_sideband.after_cells());
            self.clear_error();
            return;
        }
        let (width, height, rgba) = match self.scaled_pixels(rect, pixels_per_cell) {
            Ok(pixels) => pixels,
            Err(error) => {
                self.record_render_error(error);
                return;
            }
        };
        if pass
            .capabilities
            .sixel_max_geometry
            .is_some_and(|(max_width, max_height)| width > max_width || height > max_height)
        {
            return;
        }
        // The raster has a whole number of pixels per cell, so the cut
        // cells map to whole pixel rows and columns.
        let pixels_per_column = width / rect.width.max(1);
        let pixels_per_row = height / rect.height.max(1);
        let crop_x = cut_columns * pixels_per_column;
        let crop_y = cut_rows * pixels_per_row;
        let crop_width = u32::from(placement.width) * pixels_per_column;
        let crop_height = u32::from(placement.height) * pixels_per_row;
        let rgba = crop_rgba(&rgba, width, crop_x, crop_y, crop_width, crop_height);
        let quantized = match quantize::quantize_rgba8(
            crop_width,
            crop_height,
            &rgba,
            quantize::QuantizePolicy {
                alpha: quantize::AlphaPolicy::CompositeOpaque {
                    background: [0, 0, 0],
                },
                palette_limit,
            },
        ) {
            Ok(quantized) => quantized,
            Err(error) => {
                self.record_render_error(ImageRenderableError::Quantize(error));
                return;
            }
        };
        match self
            .encoder(Protocol::Sixel)
            .encode_indexed(&quantized.raster, placement)
        {
            Ok(sideband) => {
                self.sixel_cache.misses = self.sixel_cache.misses.saturating_add(1);
                if let Some(key) = cache_key {
                    self.sixel_cache.entry = Some((key, sideband.clone()));
                }
                if let Some(budget) = pass.budget {
                    budget.deduct_saturating(sideband.byte_len());
                }
                out.append(sideband);
                out.reserve_region(region);
                self.sixel_cells = Some(placement);
                self.clear_error();
            }
            Err(error) => self.record_render_error(ImageRenderableError::Encode(error)),
        }
    }
}

#[derive(Debug)]
enum KittyEncodeOutcome {
    Encoded(FrameSideband, u32, u32),
    FallbackBlocks,
}

#[cfg(test)]
#[path = "sideband_tests.rs"]
mod tests;
