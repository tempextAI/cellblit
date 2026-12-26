use super::helpers::{allocate_image_id, fitted_size};
use super::options::{
    BlocksCacheState, CellRect, DEFAULT_KITTY_FRAME_BYTES, ImageCrop, ImageFit, ImageProtocol,
    ImageRenderCacheStats, ImageRenderable, ImageRenderableError, ImageRenderableOptions,
    ImageRenderableSource, SixelCacheState,
};

use std::cell::RefCell;

use crate::image::{Crop, NativeImage};
use crate::retained::base::{Renderable, SidebandPass, options_to_state_with_default_id};
use crate::retained::surface::SurfacePlacement;
use crate::terminal::graphics::{CellPlacement, Encoder, KittyCompression, Protocol};

#[cfg(feature = "kitty-zlib")]
const fn merge_kitty_compression(
    own: KittyCompression,
    pass: KittyCompression,
) -> KittyCompression {
    if matches!(own, KittyCompression::Zlib) || matches!(pass, KittyCompression::Zlib) {
        KittyCompression::Zlib
    } else {
        KittyCompression::None
    }
}

#[cfg(not(feature = "kitty-zlib"))]
const fn merge_kitty_compression(
    _own: KittyCompression,
    _pass: KittyCompression,
) -> KittyCompression {
    KittyCompression::None
}

impl ImageRenderable {
    /// Create an image renderable and synchronously load its initial source.
    #[must_use]
    pub fn new(options: ImageRenderableOptions) -> Self {
        let ImageRenderableOptions {
            renderable,
            source,
            fit,
            protocol,
            has_pixel_resolution,
            cell_aspect_ratio,
            transport,
            max_png_bytes,
            max_sixel_bytes,
            on_load,
            on_error,
        } = options;
        let mut image = Self {
            state: options_to_state_with_default_id(renderable),
            source: None,
            image: None,
            fit,
            user_crop: None,
            protocol,
            effective_protocol: ImageProtocol::Blocks,
            has_pixel_resolution,
            cell_aspect_ratio: cell_aspect_ratio.filter(|ratio| ratio.is_finite() && *ratio > 0.0),
            effective_cell_aspect_ratio: 2.0,
            transport,
            max_png_bytes,
            max_kitty_frame_bytes: DEFAULT_KITTY_FRAME_BYTES,
            max_sixel_bytes,
            image_id: allocate_image_id(),
            revision: 0,
            transmitted: None,
            pending_delete: false,
            kitty_placement: None,
            kitty_placement_choice: SurfacePlacement::Auto,
            kitty_compression: KittyCompression::None,
            direct_placed: None,
            sixel_cells: None,
            kitty_resume_count: 0,
            fallback_blocks_cache: None,
            blocks_cache: RefCell::new(BlocksCacheState::default()),
            sixel_cache: SixelCacheState::default(),
            last_error: RefCell::new(None),
            on_load,
            on_error,
        };
        if let Some(source) = source {
            image.set_source(Some(source));
        }
        image
    }

    /// Current source, if any.
    #[must_use]
    pub fn source(&self) -> Option<&ImageRenderableSource> {
        self.source.as_ref()
    }

    /// Current decoded image, if loading succeeded.
    #[must_use]
    pub const fn image(&self) -> Option<&NativeImage> {
        Self::image_from(self.source.as_ref(), self.image.as_ref())
    }

    /// Resolve the active decoded image without cloning when `source` already
    /// owns a `NativeImage`.
    pub(super) const fn image_from<'a>(
        source: Option<&'a ImageRenderableSource>,
        image: Option<&'a NativeImage>,
    ) -> Option<&'a NativeImage> {
        if let Some(ImageRenderableSource::Image(img)) = source {
            Some(img)
        } else {
            image
        }
    }

    /// Replace or clear the source.
    pub fn set_source(&mut self, source: Option<ImageRenderableSource>) {
        self.schedule_replacement();
        self.source = source;
        self.image = None;
        self.clear_error();
        match self.source.as_ref() {
            Some(ImageRenderableSource::Source(source)) => {
                match NativeImage::load(source.clone()) {
                    Ok(image) => {
                        self.image = Some(image);
                        if let (Some(callback), Some(image)) = (&mut self.on_load, &self.image) {
                            callback(image);
                        }
                    }
                    Err(error) => self.record_load_error(ImageRenderableError::Image(error)),
                }
            }
            Some(ImageRenderableSource::Image(image)) => {
                // Keep the decoded image solely inside `self.source` to avoid
                // duplicating the full RGBA pixel buffer in `self.image`.
                if let Some(callback) = self.on_load.as_mut() {
                    callback(image);
                }
            }
            None => {
                self.mark_dirty();
                return;
            }
        }
        self.mark_dirty();
    }

    /// Whether a source is being loaded. Local Rust loading is synchronous.
    #[must_use]
    pub const fn loading(&self) -> bool {
        false
    }

    /// Current fit policy.
    #[must_use]
    pub const fn fit(&self) -> ImageFit {
        self.fit
    }

    /// Change the fit policy.
    pub fn set_fit(&mut self, fit: ImageFit) {
        if self.fit != fit {
            self.fit = fit;
            self.schedule_replacement();
            self.mark_dirty();
        }
    }

    /// Active user source-pixel crop region, if any (GH #52 / upstream PR #1888).
    #[must_use]
    pub const fn crop(&self) -> Option<ImageCrop> {
        self.user_crop
    }

    /// Set or clear the source-pixel crop region (GH #52 / upstream PR #1888).
    ///
    /// [`ImageFit`] applies to the cropped region rather than the full source
    /// image. Passing `None` or an all-zero `ImageCrop` (`0, 0, 0, 0`) clears
    /// the crop back to the whole source. An invalid crop (zero width/height
    /// when not all-zero, or extending outside the loaded source dimensions)
    /// records an [`ImageRenderableError::InvalidCrop`], invokes `on_error`,
    /// keeps the previous crop intact, and returns `Err`.
    ///
    /// # Errors
    ///
    /// Returns [`ImageRenderableError::InvalidCrop`] when the requested region
    /// is empty (and not all-zero) or outside the loaded image's bounds.
    pub fn set_crop(&mut self, crop: Option<ImageCrop>) -> Result<(), ImageRenderableError> {
        let normalized = match crop {
            None
            | Some(ImageCrop {
                left: 0,
                top: 0,
                width: 0,
                height: 0,
            }) => None,
            Some(region) => {
                if region.width == 0 || region.height == 0 {
                    let error = ImageRenderableError::InvalidCrop(format!(
                        "crop dimensions must be non-zero (got {}x{} at {},{})",
                        region.width, region.height, region.left, region.top
                    ));
                    self.record_load_error(error.clone());
                    return Err(error);
                }
                let (Some(right), Some(bottom)) = (
                    region.left.checked_add(region.width),
                    region.top.checked_add(region.height),
                ) else {
                    let error = ImageRenderableError::InvalidCrop(format!(
                        "crop {}x{}+{},{} overflows u32 coordinates",
                        region.width, region.height, region.left, region.top
                    ));
                    self.record_load_error(error.clone());
                    return Err(error);
                };
                if let Some(image) = self.image()
                    && (region.left >= image.width()
                        || region.top >= image.height()
                        || right > image.width()
                        || bottom > image.height())
                {
                    let error = ImageRenderableError::InvalidCrop(format!(
                        "crop {}x{}+{},{} exceeds image bounds {}x{}",
                        region.width,
                        region.height,
                        region.left,
                        region.top,
                        image.width(),
                        image.height()
                    ));
                    self.record_load_error(error.clone());
                    return Err(error);
                }
                Some(region)
            }
        };
        self.clear_error();
        if self.user_crop != normalized {
            self.user_crop = normalized;
            self.invalidate_raster_caches();
            if !self.transmitted.is_some_and(|sent| sent.direct) {
                // Non-direct paths (Kitty virtual, Sixel, Blocks) must rebuild
                // their transmitted/rendered raster. Direct Kitty placements
                // keep `self.direct_placed` intact so hiding before the next
                // frame still emits `delete_placement`, while a visible frame
                // updates the placement in place when `source` or `cells` differ.
                self.schedule_replacement();
            }
            self.mark_dirty();
        }
        Ok(())
    }

    /// Requested protocol.
    #[must_use]
    pub const fn protocol(&self) -> ImageProtocol {
        self.protocol
    }

    /// Change the requested protocol.
    pub fn set_protocol(&mut self, protocol: ImageProtocol) {
        if self.protocol != protocol {
            self.protocol = protocol;
            self.schedule_replacement();
            self.mark_dirty();
        }
    }

    /// How a Kitty image is placed; see [`SurfacePlacement`].
    #[must_use]
    pub const fn kitty_placement(&self) -> SurfacePlacement {
        self.kitty_placement_choice
    }

    /// Choose how a Kitty image is placed. The default,
    /// [`SurfacePlacement::Auto`], chooses per frame from the terminal's
    /// capabilities. When the placement actually used changes, the next
    /// sideband pass deletes the image and transfers it again.
    pub fn set_kitty_placement(&mut self, placement: SurfacePlacement) {
        if self.kitty_placement_choice != placement {
            self.kitty_placement_choice = placement;
            self.mark_dirty();
        }
    }

    /// Configured Kitty payload compression policy (`o=z` when smaller).
    #[must_use]
    pub const fn kitty_compression(&self) -> KittyCompression {
        self.kitty_compression
    }

    /// Set the Kitty payload compression policy (`o=z` when smaller).
    ///
    /// Changing compression schedules a replacement transfer on the next
    /// sideband pass.
    pub fn set_kitty_compression(&mut self, compression: KittyCompression) {
        if self.kitty_compression != compression {
            self.kitty_compression = compression;
            self.schedule_replacement();
            self.mark_dirty();
        }
    }

    /// Maximum Kitty single-frame upload wire bytes before proportional downscaling (GH #86).
    #[must_use]
    pub const fn max_kitty_frame_bytes(&self) -> usize {
        self.max_kitty_frame_bytes
    }

    /// Set the single-frame Kitty upload wire byte budget (GH #86).
    ///
    /// Uploads exceeding this budget are downscaled proportionally to the
    /// largest same-aspect dimensions that fit and reused across subsequent
    /// placements.
    pub fn set_max_kitty_frame_bytes(&mut self, max_bytes: usize) {
        if self.max_kitty_frame_bytes != max_bytes {
            self.max_kitty_frame_bytes = max_bytes;
            self.schedule_replacement();
            self.mark_dirty();
        }
    }

    /// Concrete protocol selected during the latest sideband pass.
    #[must_use]
    pub const fn effective_protocol(&self) -> ImageProtocol {
        self.effective_protocol
    }

    /// Declare whether a usable terminal pixel resolution is available.
    pub fn set_has_pixel_resolution(&mut self, available: bool) {
        if self.has_pixel_resolution != available {
            self.has_pixel_resolution = available;
            self.schedule_replacement();
            self.mark_dirty();
        }
    }

    /// Terminal cell height divided by cell width.
    #[must_use]
    pub const fn cell_aspect_ratio(&self) -> f64 {
        self.effective_cell_aspect_ratio
    }

    /// Set the terminal cell aspect ratio. Invalid values reset it to 2.
    pub fn set_cell_aspect_ratio(&mut self, ratio: f64) {
        let ratio = if ratio.is_finite() && ratio > 0.0 {
            ratio
        } else {
            2.0
        };
        if self.cell_aspect_ratio.map(f64::to_bits) != Some(ratio.to_bits()) {
            self.cell_aspect_ratio = Some(ratio);
            self.effective_cell_aspect_ratio = ratio;
            self.schedule_replacement();
            self.mark_dirty();
        }
    }

    /// Return the latest loading or protocol error.
    #[must_use]
    pub fn load_error(&self) -> Option<ImageRenderableError> {
        self.last_error.borrow().clone()
    }

    /// Cache hit and miss counts for steady-state Blocks and Sixel rendering.
    #[must_use]
    pub fn cache_stats(&self) -> ImageRenderCacheStats {
        let blocks = self.blocks_cache.borrow();
        ImageRenderCacheStats {
            blocks_hits: blocks.hits,
            blocks_misses: blocks.misses,
            sixel_hits: self.sixel_cache.hits,
            sixel_misses: self.sixel_cache.misses,
        }
    }

    pub(super) fn invalidate_raster_caches(&mut self) {
        self.blocks_cache.get_mut().entry = None;
        self.sixel_cache.entry = None;
    }

    /// Compute fitted cell dimensions for the current image (honoring any
    /// active [`crop`](Self::crop) region).
    #[must_use]
    pub fn get_fitted_size(
        &self,
        target_width: u32,
        target_height: u32,
        cell_aspect_ratio: f64,
    ) -> (u32, u32) {
        let Some(region) = self.source_region() else {
            return (0, 0);
        };
        fitted_size(
            self.fit,
            target_width,
            target_height,
            cell_aspect_ratio,
            region.width,
            region.height,
        )
    }

    /// Compute fitted cell dimensions for explicit source dimensions.
    #[must_use]
    pub fn get_fitted_size_for(
        fit: ImageFit,
        target_width: u32,
        target_height: u32,
        cell_aspect_ratio: f64,
        source_width: u32,
        source_height: u32,
    ) -> (u32, u32) {
        fitted_size(
            fit,
            target_width,
            target_height,
            cell_aspect_ratio,
            source_width,
            source_height,
        )
    }

    pub(super) fn schedule_replacement(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        if self.transmitted.take().is_some() {
            self.pending_delete = true;
        }
        self.kitty_placement = None;
        self.direct_placed = None;
        self.fallback_blocks_cache = None;
        self.invalidate_raster_caches();
    }

    pub(super) fn clear_error(&self) {
        *self.last_error.borrow_mut() = None;
    }

    pub(super) fn record_load_error(&mut self, error: ImageRenderableError) {
        *self.last_error.borrow_mut() = Some(error.clone());
        if let Some(callback) = &mut self.on_error {
            callback(&error);
        }
    }

    pub(super) fn record_render_error(&self, error: ImageRenderableError) {
        *self.last_error.borrow_mut() = Some(error);
    }

    pub(super) fn cell_rect(&self) -> Option<CellRect> {
        let region = self.source_region()?;
        let width = self.width()?;
        let height = self.height()?;
        if width == 0 || height == 0 {
            return None;
        }
        let (fitted_width, fitted_height) = if self.fit == ImageFit::Cover {
            (width, height)
        } else {
            fitted_size(
                self.fit,
                width,
                height,
                self.effective_cell_aspect_ratio,
                region.width,
                region.height,
            )
        };
        Some(CellRect {
            x: self.left() + (i64::from(width) - i64::from(fitted_width)).div_euclid(2) as i32,
            y: self.top() + (i64::from(height) - i64::from(fitted_height)).div_euclid(2) as i32,
            width: fitted_width,
            height: fitted_height,
        })
    }

    /// Validated user crop region, or the full source image when unset or when
    /// a previously set crop no longer fits a newly loaded smaller source.
    pub(super) fn source_region(&self) -> Option<Crop> {
        let image = self.image()?;
        if let Some(region) = self.user_crop
            && region.width > 0
            && region.height > 0
            && region.left < image.width()
            && region.top < image.height()
            && region
                .left
                .checked_add(region.width)
                .is_some_and(|right| right <= image.width())
            && region
                .top
                .checked_add(region.height)
                .is_some_and(|bottom| bottom <= image.height())
        {
            return Some(Crop {
                x: region.left,
                y: region.top,
                width: region.width,
                height: region.height,
            });
        }
        Some(Crop::full(image.width(), image.height()))
    }

    /// Source-pixel rectangle actually sampled when drawing: starts from
    /// [`source_region`](Self::source_region) and applies [`ImageFit::Cover`]
    /// center-cropping inside it.
    pub(super) fn effective_crop(&self) -> Option<Crop> {
        let region = self.source_region()?;
        if self.fit != ImageFit::Cover {
            return Some(region);
        }
        let width = self.width()?;
        let height = self.height()?;
        if width == 0 || height == 0 {
            return None;
        }
        let target_aspect =
            f64::from(width) / (f64::from(height) * self.effective_cell_aspect_ratio);
        let source_aspect = f64::from(region.width) / f64::from(region.height);
        if source_aspect > target_aspect {
            let crop_width = (f64::from(region.height) * target_aspect).round().max(1.0) as u32;
            let crop_width = crop_width.min(region.width);
            Some(Crop {
                x: region.x.saturating_add((region.width - crop_width) / 2),
                y: region.y,
                width: crop_width,
                height: region.height,
            })
        } else {
            let crop_height = (f64::from(region.width) / target_aspect).round().max(1.0) as u32;
            let crop_height = crop_height.min(region.height);
            Some(Crop {
                x: region.x,
                y: region.y.saturating_add((region.height - crop_height) / 2),
                width: region.width,
                height: crop_height,
            })
        }
    }

    pub(super) fn encoder(&self, protocol: Protocol) -> Encoder {
        Encoder::with_max_bytes(
            protocol,
            self.transport,
            self.max_png_bytes,
            self.max_sixel_bytes,
        )
    }

    pub(super) const fn effective_kitty_compression(
        &self,
        pass_compression: KittyCompression,
    ) -> KittyCompression {
        merge_kitty_compression(self.kitty_compression, pass_compression)
    }

    pub(super) fn kitty_encoder(&self, compression: KittyCompression) -> Encoder {
        self.encoder(Protocol::Kitty)
            .with_kitty_compression(compression)
    }

    pub(super) fn placement(rect: CellRect) -> Result<CellPlacement, ImageRenderableError> {
        if rect.x < 0 || rect.y < 0 {
            return Err(ImageRenderableError::PlacementInvalid);
        }
        let column = u16::try_from(rect.x).map_err(|_| ImageRenderableError::PlacementInvalid)?;
        let row = u16::try_from(rect.y).map_err(|_| ImageRenderableError::PlacementInvalid)?;
        let width =
            u16::try_from(rect.width).map_err(|_| ImageRenderableError::PlacementInvalid)?;
        let height =
            u16::try_from(rect.height).map_err(|_| ImageRenderableError::PlacementInvalid)?;
        match CellPlacement::new(column, row, width, height) {
            Ok(placement) => Ok(placement),
            Err(err) => {
                tracing::debug!(%err, column, row, width, height, "invalid image placement");
                Err(ImageRenderableError::PlacementInvalid)
            }
        }
    }

    /// Pixels per cell (width, height) of a Sixel raster: the pass's cell
    /// pixel size when it is known, else 2x2.
    pub(super) fn sixel_pixels_per_cell(pass: SidebandPass<'_>) -> (u32, u32) {
        pass.cell_pixel_size.unwrap_or((2, 2))
    }

    /// The cropped image scaled to `rect` at `pixels_per_cell` (width,
    /// height) pixels per cell. Blocks use 2x2, as `draw_supersample_buffer`
    /// maps 2x2 pixels to one cell; Sixel uses [`Self::sixel_pixels_per_cell`].
    pub(super) fn scaled_pixels(
        &self,
        rect: CellRect,
        pixels_per_cell: (u32, u32),
    ) -> Result<(u32, u32, Vec<u8>), ImageRenderableError> {
        let image = self.image().ok_or(ImageRenderableError::RectUnresolved)?;
        let crop = self
            .effective_crop()
            .ok_or(ImageRenderableError::RectUnresolved)?;
        let pixel_width = rect.width.saturating_mul(pixels_per_cell.0).max(1);
        let pixel_height = rect.height.saturating_mul(pixels_per_cell.1).max(1);
        let rgba = image
            .scaled_crop(crop, pixel_width, pixel_height)
            .map_err(ImageRenderableError::Image)?;
        Ok((pixel_width, pixel_height, rgba))
    }
}
