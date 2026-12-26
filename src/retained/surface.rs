//! SurfaceRenderable — shows a pixel image in the terminal.
//!
//! It uses a Kitty virtual or direct placement where the terminal has Kitty
//! graphics, and an iTerm2 inline image or a Sixel image elsewhere.

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::renderer::{FrameSideband, Rect};
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, SidebandPass, options_to_state_with_default_id,
};
use crate::retained::kitty_direct::{
    DIRECT_PLACEMENT_ID, DirectPlacement, InlinePlacement, PlacementMode,
};
use crate::style::Style;
use crate::terminal::Capabilities;
use crate::terminal::graphics::{
    DEFAULT_MAX_PNG_BYTES, EncodeError, Encoder, ImageId, KittyCompression, Protocol, Transport,
    kitty_virtual,
};

mod damage;
mod direct;
mod inline;
mod sixel;
mod virtual_placement;

/// Maximum number of distinct pending damage rectangles tracked per
/// [`SurfaceRenderable`] before coalescing into full-surface damage.
pub const MAX_DAMAGE_RECTS: usize = 64;

/// The pixel data a [`SurfaceRenderable`] shows.
///
/// `Png` is the only variant today; an [`Rgba`]-backed source is planned
/// separately and is not stubbed here.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PixelSource {
    /// Encoded PNG bytes, passed through to the terminal image encoder
    /// unchanged. The PNG signature is checked; the chunk structure is not.
    Png(Vec<u8>),
    /// Raw RGBA pixels, `width * height * 4` bytes, transmitted as Kitty
    /// f=32 with no PNG codec. For image sources that are already pixels
    /// (for example a rasterized diagram); a mismatched length or a zero
    /// dimension is refused by the encoder with a typed error.
    Rgba {
        /// Image width in pixels.
        width: u32,
        /// Image height in pixels.
        height: u32,
        /// `width * height * 4` bytes of RGBA8.
        bytes: Vec<u8>,
    },
}

/// How a [`SurfaceRenderable`] shows its image on a Kitty graphics terminal.
///
/// A virtual placement draws through U+10EEEE placeholder cells that the
/// renderable paints into the frame, so the picture moves, scrolls, and clips
/// with the cells, survives in committed scrollback, and passes through tmux.
/// A direct placement is a cursor-addressed `a=p` command in absolute screen
/// cells. It needs no placeholder glyphs, so it shows in a terminal that
/// takes Kitty graphics but does not draw placeholder cells (GenTerm before
/// 0.4.53, its bug ).
///
/// A direct placement carries z=-1073741824, so cell text draws over the
/// picture, as upstream does. A virtual placement carries no z-index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SurfacePlacement {
    /// Choose per frame from the frame's capabilities: a virtual placement
    /// when [`Capabilities::kitty_unicode_placeholders`] or
    /// [`Capabilities::tmux`] is true (tmux does not carry direct
    /// placements), a direct placement otherwise.
    #[default]
    Auto,
    /// Always a virtual placement shown through placeholder cells.
    KittyVirtual,
    /// Always a direct placement, even under tmux, which drops it.
    KittyDirect,
}

impl SurfacePlacement {
    /// The placement this choice makes on a terminal with `capabilities`:
    /// [`SurfacePlacement::KittyVirtual`] or
    /// [`SurfacePlacement::KittyDirect`], never
    /// [`SurfacePlacement::Auto`].
    #[must_use]
    pub const fn resolve(self, capabilities: &Capabilities) -> Self {
        match self {
            Self::Auto => {
                if capabilities.kitty_unicode_placeholders || capabilities.tmux {
                    Self::KittyVirtual
                } else {
                    Self::KittyDirect
                }
            }
            other => other,
        }
    }
}

/// Options for creating a [`SurfaceRenderable`].
///
/// `#[non_exhaustive]`: construct with [`SurfaceOptions::new`] and the
/// `with_*` builder methods rather than a struct literal, so a later field
/// addition here is not a breaking change.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct SurfaceOptions {
    /// Shared renderable options: position, size, visibility, and the rest.
    /// The rect this places is `width` by `height` cells.
    pub renderable: RenderableOptions,
    /// The pixel data to show.
    pub source: PixelSource,
    /// An explicit image id, or `None` to allocate one from a crate-private
    /// counter. A caller mixing its own ids with allocated ones owns any
    /// collision.
    pub image_id: Option<ImageId>,
    /// How the encoded protocol bytes reach the terminal.
    pub transport: Transport,
    /// The encoder's PNG byte ceiling. Defaults to
    /// [`DEFAULT_MAX_PNG_BYTES`].
    pub max_png_bytes: usize,
    /// Keep the transmitted image in the terminal when this surface is
    /// removed or destroyed, instead of scheduling a delete. For a caller
    /// that has committed the placeholder cells into an immutable scrollback
    /// snapshot and then drops the node: the committed cells keep drawing
    /// only while the image id lives. The caller then owns the id and
    /// deletes it through [`SurfaceRenderable::delete_sideband`] when the
    /// committed content is evicted. Defaults to `false`.
    ///
    /// A direct placement has no committed cells to keep alive. With a
    /// direct placement, retaining keeps only the held image: the placement
    /// stays on screen where it was until the caller deletes the image with
    /// [`SurfaceRenderable::delete_sideband`], which removes its placements
    /// too.
    pub retain_image_on_remove: bool,
    /// How the image is shown on a Kitty graphics terminal. Defaults to
    /// [`SurfacePlacement::Auto`].
    pub placement: SurfacePlacement,
    /// Kitty payload compression policy (`o=z` when deflated payload is
    /// strictly smaller). Defaults to [`KittyCompression::None`].
    pub kitty_compression: KittyCompression,
}

impl SurfaceOptions {
    /// Start from a pixel source with every other option at its default:
    /// no explicit renderable options, an allocated image id,
    /// [`Transport::Direct`], [`DEFAULT_MAX_PNG_BYTES`],
    /// [`SurfacePlacement::Auto`], and [`KittyCompression::None`].
    #[must_use]
    pub fn new(source: PixelSource) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            source,
            image_id: None,
            transport: Transport::Direct,
            max_png_bytes: DEFAULT_MAX_PNG_BYTES,
            retain_image_on_remove: false,
            placement: SurfacePlacement::Auto,
            kitty_compression: KittyCompression::None,
        }
    }

    /// Set the shared renderable options (position, size, visibility).
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Use an explicit image id instead of allocating one.
    #[must_use]
    pub fn with_image_id(mut self, image_id: ImageId) -> Self {
        self.image_id = Some(image_id);
        self
    }

    /// Set how the encoded protocol bytes reach the terminal.
    #[must_use]
    pub fn with_transport(mut self, transport: Transport) -> Self {
        self.transport = transport;
        self
    }

    /// Set the encoder's PNG byte ceiling.
    #[must_use]
    pub fn with_max_png_bytes(mut self, max_png_bytes: usize) -> Self {
        self.max_png_bytes = max_png_bytes;
        self
    }

    /// Keep the image alive in the terminal after removal or destruction;
    /// see [`SurfaceOptions::retain_image_on_remove`].
    #[must_use]
    pub fn with_retain_image_on_remove(mut self, retain: bool) -> Self {
        self.retain_image_on_remove = retain;
        self
    }

    /// Choose how the image is shown; see [`SurfacePlacement`].
    #[must_use]
    pub fn with_placement(mut self, placement: SurfacePlacement) -> Self {
        self.placement = placement;
        self
    }

    /// Set Kitty payload compression (`o=z` when smaller); see [`KittyCompression`].
    #[must_use]
    pub const fn with_kitty_compression(mut self, compression: KittyCompression) -> Self {
        self.kitty_compression = compression;
        self
    }
}

/// A terminal image transfer or delete was refused, or the placement does
/// not fit the addressable Kitty virtual placement grid.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SurfaceError {
    /// The terminal image encoder refused the transfer or delete.
    Encode(EncodeError),
    /// The placement rectangle is wider or taller than a Kitty virtual
    /// placement can address (297 cells per axis, one per
    /// [`kitty_virtual::DIACRITICS`] entry), or than a direct placement's
    /// 16-bit cell fields can address.
    PlacementTooLarge {
        /// Requested width in cells.
        width: u32,
        /// Requested height in cells.
        height: u32,
    },
    /// The renderable's width or height was never resolved to a concrete
    /// cell count (`None`). A resolved rect of zero cells is not this: it
    /// draws nothing without recording an error.
    RectUnresolved,
    /// A direct placement needs a transfer without a placement, and
    /// The in-tree graphics encoder supports that for PNG. A
    /// [`PixelSource::Rgba`] surface therefore cannot use a direct
    /// placement; nothing is sent.
    DirectRgbaUnsupported,
    /// A direct placement names the whole image as its pixel rectangle, read
    /// from the PNG's `IHDR` chunk. The PNG has no valid signature, no
    /// `IHDR` chunk first, or a zero width or height there.
    PngHeaderInvalid,
    /// An iTerm2 inline image carries PNG bytes only, so a
    /// [`PixelSource::Rgba`] surface on a terminal with iTerm2 images and no
    /// Kitty graphics shows nothing; nothing is sent.
    InlineRgbaUnsupported,
    /// A Sixel image from a [`PixelSource::Png`] source needs the PNG
    /// decoded, and the decoder is built only with the `image` feature.
    SixelPngNeedsImageFeature,
    /// A Sixel image's PNG source did not decode.
    #[cfg(feature = "image")]
    SixelDecode(crate::image::ImageError),
    /// A Sixel image's pixels did not reduce to a palette.
    SixelQuantize(crate::terminal::graphics::quantize::QuantizeError),
}

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encode(err) => write!(f, "{err}"),
            Self::PlacementTooLarge { width, height } => write!(
                f,
                "surface placement {width}x{height} exceeds the addressable Kitty placement size"
            ),
            Self::RectUnresolved => {
                f.write_str("surface has no resolved width or height to place an image in")
            }
            Self::DirectRgbaUnsupported => f.write_str(
                "a raw RGBA surface cannot use a Kitty direct placement; supply PNG bytes",
            ),
            Self::PngHeaderInvalid => {
                f.write_str("surface PNG has no readable IHDR width and height")
            }
            Self::InlineRgbaUnsupported => f.write_str(
                "a raw RGBA surface cannot show as an iTerm2 inline image; supply PNG bytes",
            ),
            Self::SixelPngNeedsImageFeature => {
                f.write_str("a PNG surface needs the `image` feature to show as a Sixel image")
            }
            #[cfg(feature = "image")]
            Self::SixelDecode(err) => write!(f, "surface PNG did not decode for Sixel: {err}"),
            Self::SixelQuantize(err) => write!(f, "surface pixels did not quantize: {err}"),
        }
    }
}

impl std::error::Error for SurfaceError {}

/// Combine a renderable's own Kitty compression setting with the frame pass's
/// requested compression policy.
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

/// Allocate the next crate-private image id, skipping zero and reserved Kitty probe ids.
fn allocate_image_id() -> ImageId {
    crate::terminal::graphics::allocate_kitty_image_id()
}

/// A renderable that shows a pixel image through the Kitty graphics
/// protocol.
///
/// [`SurfaceOptions::placement`] chooses between a virtual placement, drawn
/// through placeholder cells, and a direct placement, a cursor-addressed
/// command; see [`SurfacePlacement`]. The default chooses per frame from the
/// terminal's capabilities.
///
/// This is a primitive, not a widget: no focus, no input, no scrolling, and
/// no children handling beyond the default. It draws one thing — an image —
/// the way [`TextRenderable`](crate::retained::TextRenderable) draws one
/// string.
///
/// The image transfers lazily, on the render pass's sideband walk
/// ([`Renderable::emit_sideband`]), because it must check that frame's
/// terminal capabilities before it emits Kitty protocol bytes. Off a Kitty
/// terminal, this renders no cells. It emits the delete of a direct
/// placement sent while the capabilities still reported Kitty graphics, and,
/// when [`Capabilities::iterm2_images`] or [`Capabilities::sixel`] is true,
/// an iTerm2 inline image or a Sixel image (see below).
///
/// # Cleanup after removal
///
/// [`Renderable::on_remove`] and [`Renderable::destroy`] cannot emit bytes;
/// only [`Renderable::emit_sideband`] can, and it runs only on renderables
/// still in the tree. Each frame the retained renderer also records this
/// surface's [`Renderable::teardown_sideband`]: the delete for the image,
/// or for the direct placement alone when the image is retained. When the
/// surface leaves the tree, or its own parent is removed, the renderer sends
/// that delete in the next rendered frame, before the frame's other
/// sideband output. A destroyed surface that stays attached deletes once
/// through its own sideband walk and then stays silent. A surface removed
/// with no frame rendered after it, such as at program exit, leaves its
/// image in the terminal until the terminal's own cleanup.
///
/// # Committed placeholders outlive the node
///
/// Cells committed into an immutable scrollback snapshot keep drawing the
/// image wherever they scroll, because a Kitty virtual placement is
/// position-independent — but only while the image id lives. A surface
/// built with [`SurfaceOptions::with_retain_image_on_remove`] therefore
/// schedules no delete on removal or destruction; the caller owns the id
/// and deletes it with [`SurfaceRenderable::delete_sideband`] when the
/// committed content is evicted. Ids are finite (the crate-private
/// allocator wraps at `u32::MAX`, and a placeholder cell encodes the id
/// in its colour), so a long transcript needs eviction, not only retention.
///
/// # Direct placements
///
/// A direct placement transfers the PNG once with no placement, then places
/// all of it with one short command after the frame's cells.
/// [`Renderable::render`] draws no cells for it. The placement is sent again
/// only when the visible rect moves or changes size, after a new transfer,
/// or when the render size changes, because a resize clears the screen. An
/// unchanged frame sends nothing and keeps clean-frame reuse. A size change
/// is a new placement with new cell counts, not a new transfer.
///
/// Because no cells hold the picture, the sideband walk shows and hides it.
/// A surface that is hidden, has a hidden ancestor, is fully transparent,
/// has a zero-size rect, or is entirely above or left of the screen or
/// outside its clip gets its placement deleted, and the image stays held for
/// when it shows again. Cells above or left of the screen or outside the clip
/// are cut off, with the matching share of the pixels.
///
/// Limits of a direct placement:
///
/// - Its position is [`Renderable::left`] and [`Renderable::top`] moved by
///   [`SidebandPass::origin`](crate::retained::SidebandPass::origin) and cut
///   to [`SidebandPass::clip`](crate::retained::SidebandPass::clip). Inside a
///   [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable) the
///   placement moves with the scroll and is cut to the viewport, as the
///   surface's cells are; a part outside is cut off with the matching share
///   of the pixels, and a placement wholly outside is deleted and placed
///   again when it scrolls back, without a new transfer. In split-footer mode
///   the placement goes on the footer's rows, where the footer draws the
///   surface's cells, and is cut to them. A frame drawn before the footer's
///   rows are known (before the footer is first on screen, while a resize
///   waits for a cursor report, or when the footer's height changes) places
///   nothing; a later frame places it.
/// - Removal cannot send bytes (see above), so a removed surface's
///   placement stays on screen. Hide the surface for one rendered frame
///   before removing it to take the placement down cleanly.
/// - The pixel source must be PNG ([`SurfaceError::DirectRgbaUnsupported`]).
///
/// # iTerm2 and Sixel images
///
/// Without Kitty graphics but with [`Capabilities::iterm2_images`], a PNG
/// source shows as an iTerm2 inline image (OSC 1337) placed after the
/// frame's cells, at [`Renderable::left`] and [`Renderable::top`] plus the
/// pass's origin, sized [`Renderable::width`] by [`Renderable::height`]
/// cells. So inside a [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable)
/// it moves with the scroll, and in split-footer mode it goes on the
/// footer's rows. The bound is the pass's clip (a scroll box's viewport, or
/// the footer's rows) when it has one, else the render area. The image is
/// sent again only when the source, the visible cells, the cut, or the
/// render size changes, or when the surface shows again after being hidden;
/// an unchanged frame sends nothing. An iTerm2 image cannot be cut, so one
/// not wholly inside the bound, or a pass with no render size, counts as
/// hidden: an image past the bottom row would scroll the screen. A
/// [`PixelSource::Rgba`] source records
/// [`SurfaceError::InlineRgbaUnsupported`] and sends nothing, unless the
/// terminal has Sixel. With [`Capabilities::sixel`], no tmux, and a known
/// cell pixel size, other sources show as a Sixel image scaled to the
/// rect's pixels and cut to the bound in whole cells: only the visible
/// cells' pixels are sent, at the first visible cell. It is sent on the
/// same changes and also when the cell pixel size changes; a rect wholly
/// outside the bound, or a whole rect larger than the reported Sixel
/// geometry, counts as hidden.
///
/// Neither protocol has a delete command, and the surface draws no cells,
/// so it erases the image's rect itself (cursor moves and erase-characters,
/// before the frame's cells) when the surface is hidden, has a hidden
/// ancestor, moves, changes size, or changes protocol, and, through
/// [`Renderable::teardown_sideband`], after removal. On every visible frame
/// the surface reserves its screen cell rectangle in [`FrameSideband`] and,
/// when unchanged, attaches its cached encoded payload to
/// [`FrameSideband::on_full_repaint`]. Unrelated incremental diffs leave the
/// reserved region untouched and emit zero image bytes, while full repaints
/// and diffs that touch cells inside the reserved region automatically
/// restore the image after cell output. The erase uses the terminal's default
/// background, so a non-default renderer background shows as default in that
/// rect until those cells change.
#[derive(Debug)]
pub struct SurfaceRenderable {
    /// Shared renderable state: ID, position, size, visibility and children. Width and height in cells set the image rectangle; when either is `None`, Kitty output records [`SurfaceError::RectUnresolved`] and sends no image.
    pub state: RenderableState,
    source: PixelSource,
    image_id: ImageId,
    owns_id: bool,
    transport: Transport,
    max_png_bytes: usize,
    retain_image_on_remove: bool,
    placement: SurfacePlacement,
    kitty_compression: KittyCompression,
    active: bool,
    transmitted: bool,
    /// The placement the current transfer was sent for; `Some` exactly when
    /// `transmitted` is true.
    transmitted_mode: Option<PlacementMode>,
    /// Virtual placements only: the cell grid fixed at transfer time.
    transmitted_size: Option<(u16, u16)>,
    /// Direct placements only: the transferred PNG's pixel size.
    image_pixels: Option<(u32, u32)>,
    /// Direct placements only: the placement on screen, if any.
    placed: Option<DirectPlacement>,
    /// [`SidebandPass::resume_count`] of the last Kitty walk. When the image
    /// is transferred and a later walk's count differs, the process resumed
    /// since and the terminal may have dropped the image, so it is sent again.
    transmitted_resume_count: usize,
    pending_delete: Option<ImageId>,
    last_error: Option<SurfaceError>,
    /// Counts [`SurfaceRenderable::set_source`] calls, so an inline image
    /// is sent again for a new source.
    source_revision: u64,
    /// Inline images only: the image last sent while it stays shown.
    inline_sent: Option<InlinePlacement>,
    /// Inline images only: cached `after_cells` bytes of the image last sent,
    /// attached to `on_full_repaint` on unchanged frames.
    inline_sent_bytes: Option<Vec<u8>>,
    /// Bounded caller-marked damaged rectangles in surface-local cell
    /// coordinates (`0..width`, `0..height`).
    pending_damage: Vec<Rect>,
    /// Whether caller-marked damage covers the entire surface.
    full_damage: bool,
}

impl SurfaceRenderable {
    /// Create a surface. Allocates an [`ImageId`] from a crate-private
    /// counter when `options.image_id` is `None`.
    #[must_use]
    pub fn new(options: SurfaceOptions) -> Self {
        let SurfaceOptions {
            renderable,
            source,
            image_id,
            transport,
            max_png_bytes,
            retain_image_on_remove,
            placement,
            kitty_compression,
        } = options;
        let (image_id, owns_id) =
            image_id.map_or_else(|| (allocate_image_id(), true), |id| (id, false));
        Self {
            state: options_to_state_with_default_id(renderable),
            source,
            image_id,
            owns_id,
            transport,
            max_png_bytes,
            retain_image_on_remove,
            placement,
            kitty_compression,
            active: false,
            transmitted: false,
            transmitted_mode: None,
            transmitted_size: None,
            image_pixels: None,
            placed: None,
            transmitted_resume_count: 0,
            pending_delete: None,
            last_error: None,
            source_revision: 0,
            inline_sent: None,
            inline_sent_bytes: None,
            pending_damage: Vec::new(),
            full_damage: false,
        }
    }

    /// Replace the pixel source.
    ///
    /// Schedules a delete of the previously transmitted image, if any,
    /// before the new source transfers on the next sideband walk. When this
    /// surface allocated its own id, the replacement gets a freshly
    /// allocated one; a caller-supplied id is kept and re-transmitted under
    /// itself.
    pub fn set_source(&mut self, source: PixelSource) {
        self.source = source;
        self.source_revision = self.source_revision.wrapping_add(1);
        if self.transmitted {
            self.pending_delete = Some(self.image_id);
        }
        if self.owns_id {
            self.image_id = allocate_image_id();
        }
        self.forget_transmission();
        self.mark_dirty();
    }

    /// How this surface shows its image; see [`SurfacePlacement`].
    #[must_use]
    pub const fn placement(&self) -> SurfacePlacement {
        self.placement
    }

    /// Change how this surface shows its image. When the placement actually
    /// used changes, the next sideband walk replaces the transmitted image:
    /// a delete, then a transfer for the new placement.
    pub fn set_placement(&mut self, placement: SurfacePlacement) {
        if self.placement != placement {
            self.placement = placement;
            self.mark_dirty();
        }
    }

    /// Configured Kitty payload compression policy.
    #[must_use]
    pub const fn kitty_compression(&self) -> KittyCompression {
        self.kitty_compression
    }

    /// Change Kitty payload compression. When changed after transmission, the
    /// next sideband walk deletes and re-transmits the image.
    pub fn set_kitty_compression(&mut self, compression: KittyCompression) {
        if self.kitty_compression != compression {
            self.kitty_compression = compression;
            if self.transmitted {
                self.pending_delete = Some(self.image_id);
                self.forget_transmission();
            }
            self.mark_dirty();
        }
    }

    /// This surface's image id.
    #[must_use]
    pub const fn image_id(&self) -> ImageId {
        self.image_id
    }

    /// This surface's current pixel source.
    #[must_use]
    pub fn source(&self) -> &PixelSource {
        &self.source
    }

    /// The most recent encoder refusal or oversized-placement error, if any.
    /// Cleared the next time a transfer succeeds.
    #[must_use]
    pub fn last_error(&self) -> Option<&SurfaceError> {
        self.last_error.as_ref()
    }

    /// The protocol bytes that delete image `id` from the terminal, for a
    /// caller that kept an image alive past this surface's removal
    /// ([`SurfaceOptions::retain_image_on_remove`]) and now evicts the
    /// committed content. Append the result to the frame's sideband.
    pub fn delete_sideband(
        id: ImageId,
        transport: Transport,
    ) -> Result<FrameSideband, EncodeError> {
        Encoder::new(Protocol::Kitty, transport).delete(id)
    }

    fn encoder(&self) -> Encoder {
        Encoder::with_max_bytes(
            Protocol::Kitty,
            self.transport,
            self.max_png_bytes,
            crate::terminal::graphics::DEFAULT_MAX_SIXEL_BYTES,
        )
    }

    pub(super) fn encoder_for_pass(&self, pass_compression: KittyCompression) -> Encoder {
        let compression = merge_kitty_compression(self.kitty_compression, pass_compression);
        self.encoder().with_kitty_compression(compression)
    }

    /// The rect's size in cells, resolved through the same
    /// [`Renderable::width`]/[`Renderable::height`] accessors every other
    /// leaf reads, or `None` when either dimension was never set.
    fn rect_cells(&self) -> Option<(u32, u32)> {
        match (self.width(), self.height()) {
            (Some(width), Some(height)) => Some((width, height)),
            _ => None,
        }
    }

    /// Forget the transfer, as after a delete: the next walk transmits again.
    const fn forget_transmission(&mut self) {
        self.transmitted = false;
        self.transmitted_mode = None;
        self.transmitted_size = None;
        self.image_pixels = None;
        self.placed = None;
    }

    /// Delete the direct placement on screen, if any. The image stays held.
    fn take_down_placement(&mut self, out: &mut FrameSideband) {
        if self.placed.take().is_some() {
            match self
                .encoder()
                .delete_placement(self.image_id, DIRECT_PLACEMENT_ID)
            {
                Ok(sideband) => out.append(sideband),
                Err(err) => self.last_error = Some(SurfaceError::Encode(err)),
            }
        }
    }

    fn emit_pending_delete(&mut self, out: &mut FrameSideband) {
        if let Some(old_id) = self.pending_delete.take() {
            match self.encoder().delete(old_id) {
                Ok(sideband) => out.append(sideband),
                Err(err) => self.last_error = Some(SurfaceError::Encode(err)),
            }
        }
    }
}

impl Renderable for SurfaceRenderable {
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
        if !pass.capabilities.kitty_graphics {
            if self.active {
                self.active = false;
                self.state.dirty = true;
            }
            // No cells hold a direct placement, so it would stay on screen.
            // Its delete is a Kitty command like the placement it removes,
            // so it is sent only when a Kitty placement was sent.
            self.take_down_placement(out);
            self.emit_inline(&pass, out);
            return;
        }
        // Kitty output replaces any inline image; a later return to inline
        // output sends the image again.
        self.drop_inline(out);
        if !self.active {
            self.active = true;
            self.state.dirty = true;
        }

        // Destroyed while attached: take down what is still on screen once
        // and never transmit again. The renderer sends a stored teardown
        // only for a node that left the tree, so this node sends its own.
        if self.state.destroyed {
            if self.pending_delete.is_some() {
                self.placed = None;
            }
            self.emit_pending_delete(out);
            self.take_down_placement(out);
            self.clear_damage();
            return;
        }

        let Some((width, height)) = self.rect_cells() else {
            self.last_error = Some(SurfaceError::RectUnresolved);
            return;
        };

        // After a resume the terminal may have dropped the image (entering
        // the alternate screen again clears every image), so transfer and
        // place it again. No delete goes out: there may be nothing to delete.
        if self.transmitted && self.transmitted_resume_count != pass.resume_count {
            self.forget_transmission();
            self.state.dirty = true;
        }
        self.transmitted_resume_count = pass.resume_count;

        // A change of the placement actually used (a capability change, or
        // `set_placement`) replaces the image under the new placement.
        let mode = PlacementMode::for_frame(self.placement, pass.capabilities);
        if self.transmitted && self.transmitted_mode != Some(mode) {
            self.pending_delete = Some(self.image_id);
            self.forget_transmission();
            self.state.dirty = true;
        }

        match mode {
            PlacementMode::Virtual => self.emit_virtual(width, height, pass, out),
            PlacementMode::Direct => self.emit_direct(width, height, pass, out),
            // `for_frame` resolves Kitty placements only.
            PlacementMode::Iterm2 | PlacementMode::Sixel => {}
        }
    }

    /// The delete for whatever this surface has in the terminal: the whole
    /// image when it was transmitted and is not retained, only the direct
    /// placement when the image is retained, the erase of the rect an
    /// iTerm2 or Sixel image fills, and nothing otherwise.
    fn teardown_sideband(&self) -> Option<FrameSideband> {
        if self.inline_sent.is_some() {
            self.inline_teardown()
        } else if self.transmitted && !self.retain_image_on_remove {
            self.encoder().delete(self.image_id).ok()
        } else if self.placed.is_some() {
            self.encoder()
                .delete_placement(self.image_id, DIRECT_PLACEMENT_ID)
                .ok()
        } else {
            None
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        // The terminal draws a direct placement; only a virtual one has cells.
        if !self.active || self.transmitted_mode != Some(PlacementMode::Virtual) {
            return;
        }
        let Some((cols, rows)) = self.transmitted_size else {
            return;
        };

        let left = self.left();
        let top = self.top();

        for row in 0..rows {
            for col in 0..cols {
                let Ok(cell) = kitty_virtual::placeholder_cell(self.image_id, row, col) else {
                    continue;
                };
                let x = left + i32::from(col);
                let y = top + i32::from(row);
                if x < 0 || y < 0 {
                    continue;
                }
                let style = Style {
                    fg: Some(Rgba::from_rgb_u8(
                        cell.fg_rgb[0],
                        cell.fg_rgb[1],
                        cell.fg_rgb[2],
                    )),
                    ..Style::NONE
                };
                buffer.draw_text(x as u32, y as u32, &cell.text(), style);
            }
        }
    }

    fn on_remove(&mut self) {
        self.inline_sent = None;
        self.inline_sent_bytes = None;
        self.clear_damage();
        if self.transmitted {
            if !self.retain_image_on_remove {
                self.pending_delete = Some(self.image_id);
            }
            self.forget_transmission();
        }
    }

    fn destroy(&mut self) {
        let Some(mut listeners) = self.state.begin_destroy() else {
            return;
        };
        listeners.emit(crate::retained::RenderableEvent::Destroyed);
        self.clear_damage();
        if self.transmitted {
            // A retained image keeps its direct placement record so the next
            // sideband walk deletes the placement; an image delete removes
            // the placements with the image.
            let placed = if self.retain_image_on_remove {
                self.placed
            } else {
                self.pending_delete = Some(self.image_id);
                None
            };
            self.forget_transmission();
            self.placed = placed;
        }
        for child in &mut self.state.children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state.children.clear();
    }
}

#[cfg(test)]
mod id_tests {
    use super::*;
    use crate::retained::kitty_file_transport::KITTY_FILE_PROBE_IMAGE_ID;

    #[test]
    fn allocate_image_id_never_collides_with_reserved_kitty_probe_ids() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..64 {
            let id = allocate_image_id().get();
            assert_ne!(id, 0, "image id must never be zero");
            assert_ne!(
                id, 31,
                "image id must never collide with Kitty capability probe id 31"
            );
            assert_ne!(
                id, KITTY_FILE_PROBE_IMAGE_ID,
                "image id must never collide with Kitty file probe id"
            );
            assert!(seen.insert(id), "duplicate image id {id} allocated");
        }
    }
}
