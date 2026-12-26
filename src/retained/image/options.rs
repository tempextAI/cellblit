use std::cell::RefCell;
use std::fmt;

use crate::buffer::PixelBuffer;
use crate::image::{Crop, ImageError, ImageSource, NativeImage};
use crate::renderer::FrameSideband;
use crate::retained::base::{RenderableOptions, RenderableState};
use crate::retained::kitty_direct::DirectPlacement;
use crate::retained::surface::SurfacePlacement;
use crate::terminal::Capabilities;
use crate::terminal::graphics::{
    CellPlacement, DEFAULT_MAX_PNG_BYTES, DEFAULT_MAX_SIXEL_BYTES, EncodeError, ImageId,
    KittyCompression, Transport, quantize,
};

/// Default single-frame Kitty graphics wire byte budget (GH #86 / upstream #2135).
///
/// Images whose unscaled Kitty PNG upload exceeds this budget are sent once as
/// a proportionally scaled copy at the largest same-aspect dimensions that fit.
pub const DEFAULT_KITTY_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Render cache hit and miss counts for [`ImageRenderable`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageRenderCacheStats {
    /// Blocks draws served from the cached scaled [`PixelBuffer`].
    pub blocks_hits: u64,
    /// Blocks draws that resampled and built a fresh [`PixelBuffer`].
    pub blocks_misses: u64,
    /// Sixel sideband passes served from the cached encoded [`FrameSideband`].
    pub sixel_hits: u64,
    /// Sixel sideband passes that scaled, quantized, and encoded fresh Sixel bytes.
    pub sixel_misses: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BlocksCacheKey {
    pub(super) revision: u64,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) crop: Crop,
    pub(super) aspect_bits: u64,
}

#[derive(Debug, Default)]
pub(super) struct BlocksCacheState {
    pub(super) entry: Option<(BlocksCacheKey, PixelBuffer)>,
    pub(super) hits: u64,
    pub(super) misses: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SixelCacheKey {
    pub(super) revision: u64,
    pub(super) rect_width: u32,
    pub(super) rect_height: u32,
    pub(super) crop: Crop,
    pub(super) placement: CellPlacement,
    pub(super) cut_columns: u32,
    pub(super) cut_rows: u32,
    pub(super) pixels_per_cell: (u32, u32),
    pub(super) palette_limit: usize,
    pub(super) transport: Transport,
    pub(super) max_sixel_bytes: usize,
    pub(super) aspect_bits: u64,
}

#[derive(Debug, Default)]
pub(super) struct SixelCacheState {
    pub(super) entry: Option<(SixelCacheKey, FrameSideband)>,
    pub(super) hits: u64,
    pub(super) misses: u64,
}

/// Cached `(revision, rect, frame_limit)` that already fell back to
/// `Blocks` because even the placement-sized Kitty copy exceeded the frame
/// limit, avoiding per-frame PNG re-encodes on steady-state frames (GH #51).
pub(super) type FallbackBlocksCache = Option<(u64, CellRect, usize)>;

/// Source-pixel rectangle to display from a decoded image (GH #52 / upstream PR #1888).
///
/// [`ImageFit`] applies to this region rather than the entire source image.
/// An all-zero rectangle (`left == 0 && top == 0 && width == 0 && height == 0`)
/// clears the crop back to the full source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageCrop {
    /// Left source-pixel coordinate.
    pub left: u32,
    /// Top source-pixel coordinate.
    pub top: u32,
    /// Visible source-pixel width.
    pub width: u32,
    /// Visible source-pixel height.
    pub height: u32,
}

/// How an image is fitted into its retained cell rectangle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFit {
    /// Preserve aspect ratio and keep the complete image visible.
    #[default]
    Fit,
    /// Preserve aspect ratio and crop the centered excess.
    Cover,
    /// Stretch the image to fill the rectangle.
    Fill,
}

/// Requested terminal image protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageProtocol {
    /// Choose from terminal capabilities.
    #[default]
    Auto,
    /// Kitty graphics. The placement, virtual through Unicode placeholder
    /// cells or direct, follows [`ImageRenderable::set_kitty_placement`].
    Kitty,
    /// Sixel cursor-addressed output.
    Sixel,
    /// Unicode quadrant blocks.
    Blocks,
}

/// Resolve one requested protocol against terminal capabilities.
#[must_use]
pub fn resolve_image_protocol(
    requested: ImageProtocol,
    capabilities: Option<&Capabilities>,
    has_pixel_resolution: bool,
) -> ImageProtocol {
    // Upstream PR #2302 (`10e31bf1`): inside tmux, forced Kitty draws at the
    // outer terminal's cursor and leaves tmux's own cells empty; fall back to
    // blocks while keeping explicit Sixel opt-in intact.
    if requested != ImageProtocol::Sixel && capabilities.is_some_and(|caps| caps.tmux) {
        return ImageProtocol::Blocks;
    }
    match requested {
        ImageProtocol::Kitty => return ImageProtocol::Kitty,
        ImageProtocol::Sixel => {
            return if has_pixel_resolution && capabilities.is_some_and(|caps| caps.sixel) {
                ImageProtocol::Sixel
            } else {
                ImageProtocol::Blocks
            };
        }
        ImageProtocol::Blocks => return ImageProtocol::Blocks,
        ImageProtocol::Auto => {}
    }
    let Some(capabilities) = capabilities else {
        return ImageProtocol::Blocks;
    };
    if capabilities.kitty_graphics && !capabilities.xterm_js {
        ImageProtocol::Kitty
    } else if capabilities.sixel && has_pixel_resolution {
        ImageProtocol::Sixel
    } else {
        ImageProtocol::Blocks
    }
}

/// Encoded, file-backed, raw, or already-decoded image source.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageRenderableSource {
    /// A source that must be loaded and decoded.
    Source(ImageSource),
    /// An already-decoded image.
    Image(NativeImage),
}

impl From<ImageSource> for ImageRenderableSource {
    fn from(value: ImageSource) -> Self {
        Self::Source(value)
    }
}

impl From<NativeImage> for ImageRenderableSource {
    fn from(value: NativeImage) -> Self {
        Self::Image(value)
    }
}

impl From<Vec<u8>> for ImageRenderableSource {
    fn from(value: Vec<u8>) -> Self {
        Self::Source(ImageSource::Bytes(value))
    }
}

/// Callback after an image is decoded and installed.
pub type ImageLoadCallback = Box<dyn FnMut(&NativeImage)>;
/// Callback after loading or rendering fails.
pub type ImageErrorCallback = Box<dyn FnMut(&ImageRenderableError)>;

/// Options for [`ImageRenderable`].
pub struct ImageRenderableOptions {
    /// Shared retained position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// Initial source. `None` creates an empty renderable.
    pub source: Option<ImageRenderableSource>,
    /// Fit policy. Default: [`ImageFit::Fit`].
    pub fit: ImageFit,
    /// Requested protocol. Default: [`ImageProtocol::Auto`].
    pub protocol: ImageProtocol,
    /// Whether Sixel has usable terminal pixel resolution.
    ///
    /// A sideband pass with a cell pixel size allows Sixel by itself; this
    /// allows it when the pass has none, and defaults to false. A Sixel
    /// image is drawn at the pass's cell pixel size, else at 2x2 pixels per
    /// cell, also when this is true.
    pub has_pixel_resolution: bool,
    /// Terminal cell height divided by cell width. `None` derives it from the
    /// sideband pass and otherwise falls back to 2.
    pub cell_aspect_ratio: Option<f64>,
    /// Terminal graphics transport.
    pub transport: Transport,
    /// Maximum Kitty payload bytes.
    pub max_png_bytes: usize,
    /// Maximum complete Sixel frame bytes.
    pub max_sixel_bytes: usize,
    /// Called after a source loads successfully.
    pub on_load: Option<ImageLoadCallback>,
    /// Called after source loading fails.
    pub on_error: Option<ImageErrorCallback>,
}

impl Default for ImageRenderableOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            source: None,
            fit: ImageFit::Fit,
            protocol: ImageProtocol::Auto,
            has_pixel_resolution: false,
            cell_aspect_ratio: None,
            transport: Transport::Direct,
            max_png_bytes: DEFAULT_MAX_PNG_BYTES.max(100 * 1024 * 1024),
            max_sixel_bytes: DEFAULT_MAX_SIXEL_BYTES,
            on_load: None,
            on_error: None,
        }
    }
}

impl fmt::Debug for ImageRenderableOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageRenderableOptions")
            .field("renderable", &self.renderable)
            .field("source", &self.source)
            .field("fit", &self.fit)
            .field("protocol", &self.protocol)
            .field("has_pixel_resolution", &self.has_pixel_resolution)
            .field("cell_aspect_ratio", &self.cell_aspect_ratio)
            .field("transport", &self.transport)
            .field("max_png_bytes", &self.max_png_bytes)
            .field("max_sixel_bytes", &self.max_sixel_bytes)
            .field("on_load", &self.on_load.as_ref().map(|_| "callback"))
            .field("on_error", &self.on_error.as_ref().map(|_| "callback"))
            .finish()
    }
}

/// Image loading or terminal encoding failure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageRenderableError {
    /// Image loading or decoding failed.
    Image(ImageError),
    /// Terminal protocol encoding failed.
    Encode(EncodeError),
    /// RGBA quantization for Sixel failed.
    Quantize(quantize::QuantizeError),
    /// Width or height is not resolved.
    RectUnresolved,
    /// The fitted cell rectangle cannot be encoded as a terminal placement.
    PlacementInvalid,
    /// A Kitty direct placement needs PNG bytes, and encoding the decoded
    /// pixels as PNG failed.
    PngEncode(String),
    /// A requested [`ImageCrop`] has zero area or lies outside the source image.
    InvalidCrop(String),
}

impl fmt::Display for ImageRenderableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Image(error) => error.fmt(f),
            Self::Encode(error) => error.fmt(f),
            Self::Quantize(error) => error.fmt(f),
            Self::RectUnresolved => f.write_str("image has no resolved width or height"),
            Self::PlacementInvalid => f.write_str("image placement is outside terminal bounds"),
            Self::PngEncode(message) => {
                write!(f, "PNG encoding for Kitty transfer failed: {message}")
            }
            Self::InvalidCrop(message) => write!(f, "invalid image crop: {message}"),
        }
    }
}

impl std::error::Error for ImageRenderableError {}

/// A retained image primitive with native-protocol and block fallbacks.
///
/// # Kitty placements
///
/// On a Kitty graphics terminal the image is shown as a virtual placement
/// (Unicode placeholder cells) or a direct placement (a cursor-addressed
/// command), as [`ImageRenderable::set_kitty_placement`] chooses. The
/// default, [`SurfacePlacement::Auto`], follows the same rule as
/// [`SurfaceRenderable`](crate::retained::SurfaceRenderable): virtual when
/// [`Capabilities::kitty_unicode_placeholders`] or [`Capabilities::tmux`] is
/// true, direct otherwise. A direct placement transfers the image once as PNG
/// (the original PNG bytes when they pass through unchanged, otherwise the
/// decoded pixels encoded as PNG) and places it with one command. A move, a
/// size change, an [`ImageFit::Cover`] crop, or a resize is a new placement,
/// not a new transfer. A hidden image has its direct placement deleted.
/// As on `SurfaceRenderable`, a direct placement inside a
/// [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable) moves with
/// the scroll and is cut to the box's viewport; one wholly scrolled out is
/// deleted and placed again, with no new transfer, when it scrolls back. In
/// split-footer mode it goes on the footer's rows and is cut to them, and a
/// frame drawn before those rows are known places nothing. The z-index limit
/// documented on `SurfaceRenderable` applies here too.
///
/// # Sixel images
///
/// A Sixel image is drawn at the sideband pass's cell pixel size, else at
/// 2x2 pixels per cell; when that raster exceeds
/// [`Capabilities::sixel_max_geometry`], the image is drawn as blocks
/// instead. Blocks always use 2x2 pixels per cell.
///
/// A Sixel image inside a scroll box also moves with the scroll, and in
/// split-footer mode goes on the footer's rows. It is cut to the box's
/// viewport or the footer's rows in whole cells: the cut cells' pixel rows
/// and columns are dropped from the raster. One wholly outside sends no
/// Sixel. Sixel has no delete command, so when the visible cells change the
/// cells the image left are erased to the default background before the
/// frame's cells are written. The image is sent again on every frame.
pub struct ImageRenderable {
    /// Shared retained-tree state.
    pub state: RenderableState,
    pub(super) source: Option<ImageRenderableSource>,
    pub(super) image: Option<NativeImage>,
    pub(super) fit: ImageFit,
    pub(super) user_crop: Option<ImageCrop>,
    pub(super) protocol: ImageProtocol,
    pub(super) effective_protocol: ImageProtocol,
    pub(super) has_pixel_resolution: bool,
    pub(super) cell_aspect_ratio: Option<f64>,
    pub(super) effective_cell_aspect_ratio: f64,
    pub(super) transport: Transport,
    pub(super) max_png_bytes: usize,
    pub(super) max_kitty_frame_bytes: usize,
    pub(super) max_sixel_bytes: usize,
    pub(super) image_id: ImageId,
    pub(super) revision: u64,
    pub(super) transmitted: Option<Transmission>,
    pub(super) pending_delete: bool,
    pub(super) kitty_placement: Option<CellRect>,
    /// How a Kitty image is placed: virtual, direct, or chosen per frame.
    pub(super) kitty_placement_choice: SurfacePlacement,
    /// Kitty payload compression policy (`o=z` when smaller).
    pub(super) kitty_compression: KittyCompression,
    /// The direct placement on screen, if any.
    pub(super) direct_placed: Option<DirectPlacement>,
    /// The screen cells the last Sixel frame drew, if any, so a move can
    /// erase them.
    pub(super) sixel_cells: Option<CellPlacement>,
    /// [`SidebandPass::resume_count`] of the last Kitty walk. When the image
    /// is transferred and a later walk's count differs, the process resumed
    /// since and the terminal may have dropped the image, so it is sent again.
    pub(super) kitty_resume_count: usize,
    /// Cached `(revision, rect, frame_limit)` that already fell back to
    /// `Blocks` because even the placement-sized Kitty copy exceeded the frame
    /// limit, avoiding per-frame PNG re-encodes on steady-state frames (GH #51).
    pub(super) fallback_blocks_cache: FallbackBlocksCache,
    /// Cached quadrant-block pixel buffer for steady-state `Blocks` renders.
    pub(super) blocks_cache: RefCell<BlocksCacheState>,
    /// Cached encoded Sixel sideband frame for steady-state Sixel redraws.
    pub(super) sixel_cache: SixelCacheState,
    pub(super) last_error: RefCell<Option<ImageRenderableError>>,
    pub(super) on_load: Option<ImageLoadCallback>,
    pub(super) on_error: Option<ImageErrorCallback>,
}

impl fmt::Debug for ImageRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageRenderable")
            .field("state", &self.state)
            .field("source", &self.source)
            .field("image", &self.image())
            .field("fit", &self.fit)
            .field("user_crop", &self.user_crop)
            .field("protocol", &self.protocol)
            .field("effective_protocol", &self.effective_protocol)
            .field("has_pixel_resolution", &self.has_pixel_resolution)
            .field("image_id", &self.image_id)
            .field("revision", &self.revision)
            .field("last_error", &self.last_error.borrow())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Transmission {
    pub(super) revision: u64,
    pub(super) placement: CellRect,
    /// Sent for a direct placement: a transfer with no placement, which
    /// any cell rect can show.
    pub(super) direct: bool,
    /// Pixel dimensions of the uploaded copy (may be downscaled from the source
    /// image to fit the single-frame Kitty budget, GH #86).
    pub(super) uploaded_width: u32,
    pub(super) uploaded_height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CellRect {
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: u32,
    pub(super) height: u32,
}
