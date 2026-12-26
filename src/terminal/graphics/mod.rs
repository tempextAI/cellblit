//! Bounded terminal image protocol encoding.
//!
//! This module converts caller-owned PNG bytes and zero-based cell placements
//! into [`FrameSideband`] output. It does not read files, query terminal input,
//! write to the terminal, or rasterize images.
//!
//! Kitty transfers are emitted before ordinary cell output and placements are
//! emitted afterward. iTerm2's combined transfer and placement is emitted after
//! cell output. The iTerm2 encoder uses the documented single-file form; callers
//! using older tmux versions should select a smaller byte limit because multipart
//! iTerm2 transfer is not implemented.
//!
//! # What each protocol can do here
//!
//! This table describes this crate, not the protocols. A row marked "no" is a
//! feature this crate has not implemented, whatever the protocol allows.
//!
//! | | [`Protocol::Kitty`] | [`Protocol::Iterm2`] | [`Protocol::Sixel`] |
//! | --- | --- | --- | --- |
//! | [`Encoder::encode_png`] | yes, chunked base64 transfer plus a placement | yes, one combined transfer and placement | **no** — returns [`EncodeError::UnsupportedOperation`]; SIXEL takes an [`IndexedRaster`], not PNG |
//! | [`Encoder::encode_indexed`] | **no** — returns [`EncodeError::UnsupportedOperation`] | **no**, same error | yes, a bounded SIXEL stream |
//! | [`Encoder::delete`] | yes (`a=d`) | **no** — returns [`EncodeError::UnsupportedOperation`]; the protocol has no delete | **no**, same error |
//! | [`Encoder::encode_kitty_virtual_png`], [`Encoder::encode_kitty_virtual_rgba`] | yes, a transfer plus a virtual placement shown through [`kitty_virtual`] placeholder cells | **no** — returns [`EncodeError::UnsupportedOperation`] | **no**, same error |
//! | [`Encoder::encode_kitty_transmit_png`] | yes, a PNG transfer with no placement | **no** — returns [`EncodeError::UnsupportedOperation`] | **no**, same error |
//! | [`Encoder::encode_kitty_place`] | yes, a cursor-addressed `a=p` placement of a [`SourceRect`]; the same image and placement id replaces the earlier placement | **no** — returns [`EncodeError::UnsupportedOperation`] | **no**, same error |
//! | [`Encoder::delete_placement`] | yes (`a=d,d=i` with a placement id); the image stays held | **no** — returns [`EncodeError::UnsupportedOperation`] | **no**, same error |
//! | Raw RGBA transfer without a placement | **no** — only the virtual placement path takes raw RGBA | not applicable | not applicable |
//! | [`Encoder::with_kitty_compression`] | opt-in RFC-1950 zlib (`o=z` when smaller, requires `kitty-zlib` or `image` feature) | not applicable | not applicable |
//! | [`Encoder::encode_kitty_transmit_medium`], [`Encoder::encode_kitty_medium`], [`Encoder::encode_kitty_virtual_medium`], [`Encoder::encode_kitty_query_medium`] | out-of-band medium transfer (`t=f`, `t=t`, `t=s`) and capability query (`a=q`) | **no** — returns [`EncodeError::UnsupportedOperation`] | **no**, same error |
//! | Multipart transfer | yes, 3072-byte raw chunks | **no** — one sequence, so a large PNG needs a smaller [`Encoder::with_max_png_bytes`] ceiling under older tmux | not applicable |
//! | [`Transport::TmuxPassthrough`] | yes | yes | yes, wraps SIXEL sequences in DCS tmux passthrough |
//! | Inferred by [`EnvironmentHints::infer_protocol`] | `KITTY_WINDOW_ID`, kitty in `TERM` or `TERM_PROGRAM`, or ghostty or handterm in `TERM_PROGRAM` only | `WezTerm` or iTerm2 | only a `TERM` containing `sixel` |
//! | Image formats | PNG only; the signature is checked, the chunk structure is not | PNG only, same check | indexed rasters only, through [`Encoder::encode_indexed`] |
//! | Rasterizing, scaling, decoding | no, for every protocol: callers own the pixels | | |
//!
//! [`Protocol::Sixel`] has an encoder in this crate: [`Encoder::encode_indexed`]
//! converts a caller-owned [`IndexedRaster`] into a bounded SIXEL stream. There
//! is still no PNG-to-SIXEL path; a caller with only PNG bytes must decode and
//! quantize the pixels itself, for example with [`quantize::quantize_rgba8`],
//! before it has an [`IndexedRaster`] to encode.
//!
//! # Reported limits
//!
//! None of the three encode paths consults terminal limits; nothing here
//! refuses an image because the terminal said it is too large. The SIXEL path
//! does enforce its own configured ceiling ([`DEFAULT_MAX_SIXEL_BYTES`] by
//! default), but that is a caller-chosen byte budget, not a reported terminal
//! limit. What the terminal reported is recorded for the caller to check:
//!
//! - [`Capabilities::sixel`](crate::terminal::Capabilities::sixel) — sixel
//!   support, from DA1 parameter 4.
//! - [`Capabilities::sixel_max_geometry`](crate::terminal::Capabilities::sixel_max_geometry)
//!   and
//!   [`Capabilities::sixel_color_registers`](crate::terminal::Capabilities::sixel_color_registers)
//!   — from an XTSMGRAPHICS reply. `None` means the terminal was not asked or
//!   did not answer, never that it has no limit.
//! - [`Capabilities::kitty_graphics`](crate::terminal::Capabilities::kitty_graphics)
//!   — kitty graphics support. The kitty protocol reports no geometry limits,
//!   so none are recorded.
//!
//! iTerm2 advertises no limits through any query this crate sends, so a caller
//! targeting it has only [`Encoder::with_max_png_bytes`], its own ceiling.
//!
//! # Provenance
//!
//! In-tree terminal graphics encoder brought
//! in-tree under `src/terminal/graphics/engine/` so `cellblit` has zero
//! external private-registry graphics dependency. This module re-exports its
//! public items and wraps [`Encoder`] so every return type stays
//! [`FrameSideband`], this crate's own sideband type, instead of
//! [`GraphicsFrame`].

#![forbid(unsafe_code)]

mod engine;

pub use engine::{
    CellPlacement, DEFAULT_MAX_PNG_BYTES, DEFAULT_MAX_SIXEL_BYTES, EncodeError, EnvironmentHints,
    GraphicsFrame, ImageId, ImageIdError, IndexedRaster, KITTY_PLACE_DEFAULT_Z, KittyCompression,
    KittyMedium, KittyPayloadFormat, PlacementError, Protocol, RasterError, SourceRect, Transport,
};
pub use engine::{kitty_virtual, quantize};

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::renderer::FrameSideband;

/// Canonical Kitty graphics direct capability probe ID (`a=q,t=d`, `i=31`).
pub const KITTY_CAPABILITY_PROBE_IMAGE_ID: u32 = 31;
/// Canonical Kitty graphics local-pane file probe ID (`a=q,t=f`, `i=0x7fff_fffe`).
pub const KITTY_FILE_PROBE_IMAGE_ID: u32 = 0x7fff_fffe;

static NEXT_KITTY_IMAGE_ID: AtomicU32 = AtomicU32::new(1_000);

/// Allocate a crate-wide unique Kitty [`ImageId`], skipping `0` and the reserved
/// capability/file probe IDs ([`KITTY_CAPABILITY_PROBE_IMAGE_ID`] and
/// [`KITTY_FILE_PROBE_IMAGE_ID`]).
pub(crate) fn allocate_kitty_image_id() -> ImageId {
    loop {
        let value = NEXT_KITTY_IMAGE_ID.fetch_add(1, Ordering::Relaxed);
        if value == KITTY_CAPABILITY_PROBE_IMAGE_ID || value == KITTY_FILE_PROBE_IMAGE_ID {
            continue;
        }
        if let Ok(id) = ImageId::new(value) {
            return id;
        }
    }
}

impl From<GraphicsFrame> for FrameSideband {
    fn from(frame: GraphicsFrame) -> Self {
        Self::new(frame.before_cells, frame.after_cells)
    }
}

/// Deterministic PNG protocol encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encoder(engine::Encoder);

impl Encoder {
    /// Construct an encoder with [`DEFAULT_MAX_PNG_BYTES`] and
    /// [`DEFAULT_MAX_SIXEL_BYTES`].
    #[must_use]
    pub const fn new(protocol: Protocol, transport: Transport) -> Self {
        Self(engine::Encoder::new(protocol, transport))
    }

    /// Construct an encoder with an explicit PNG byte ceiling and the default
    /// SIXEL output ceiling.
    #[must_use]
    pub const fn with_max_png_bytes(
        protocol: Protocol,
        transport: Transport,
        max_png_bytes: usize,
    ) -> Self {
        Self(engine::Encoder::with_max_png_bytes(
            protocol,
            transport,
            max_png_bytes,
        ))
    }

    /// Construct an encoder with explicit PNG and SIXEL byte ceilings. The
    /// SIXEL ceiling bounds the complete returned SIXEL frame: cursor
    /// save/CUP/restore, the DCS body, and tmux wrapper bytes.
    #[must_use]
    pub const fn with_max_bytes(
        protocol: Protocol,
        transport: Transport,
        max_png_bytes: usize,
        max_sixel_bytes: usize,
    ) -> Self {
        Self(engine::Encoder::with_max_bytes(
            protocol,
            transport,
            max_png_bytes,
            max_sixel_bytes,
        ))
    }

    /// Return a copy of this encoder with the given Kitty payload compression
    /// policy (`o=z` when deflated bytes are strictly smaller than raw input).
    /// Defaults to [`KittyCompression::None`].
    #[must_use]
    pub const fn with_kitty_compression(self, compression: KittyCompression) -> Self {
        Self(self.0.with_kitty_compression(compression))
    }

    /// Configured Kitty payload compression policy.
    #[must_use]
    pub const fn kitty_compression(self) -> KittyCompression {
        self.0.kitty_compression()
    }

    /// Protocol this encoder was constructed with.
    #[must_use]
    pub const fn protocol(self) -> Protocol {
        self.0.protocol()
    }

    /// Transport this encoder was constructed with.
    #[must_use]
    pub const fn transport(self) -> Transport {
        self.0.transport()
    }

    /// Configured SIXEL frame ceiling in bytes.
    #[must_use]
    pub const fn max_sixel_bytes(self) -> usize {
        self.0.max_sixel_bytes()
    }

    /// Encode one PNG transfer and cell placement.
    ///
    /// Validation checks the configured byte ceiling and PNG signature. It does
    /// not decode or validate the PNG chunk structure.
    pub fn encode_png(
        &self,
        id: ImageId,
        png: &[u8],
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0.encode_png(id, png, placement).map(Into::into)
    }

    /// Encode one PNG transfer and a Kitty virtual placement.
    ///
    /// A virtual placement never addresses the cursor: transfer and placement
    /// registration both go before cell output, and the caller paints
    /// [`kitty_virtual`] placeholder cells itself to show the image. Only
    /// [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_virtual_png(
        &self,
        id: ImageId,
        png: &[u8],
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_virtual_png(id, png, placement)
            .map(Into::into)
    }

    /// Encode one raw RGBA transfer (Kitty f=32) and a virtual placement.
    /// The pixels are `width * height * 4` bytes; the encoder refuses a
    /// mismatched length or a zero dimension with a typed
    /// [`EncodeError`].
    pub fn encode_kitty_virtual_rgba(
        &self,
        id: ImageId,
        width: u32,
        height: u32,
        rgba: &[u8],
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_virtual_rgba(id, width, height, rgba, placement)
            .map(Into::into)
    }

    /// Encode one Kitty PNG transfer with no placement.
    ///
    /// The terminal holds the image under `id` until it is deleted; later
    /// frames show it with [`Encoder::encode_kitty_place`]. The transfer
    /// goes before cell output. Only [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_transmit_png(
        &self,
        id: ImageId,
        png: &[u8],
    ) -> Result<FrameSideband, EncodeError> {
        self.0.encode_kitty_transmit_png(id, png).map(Into::into)
    }

    /// Encode one Kitty out-of-band medium transfer (`a=t`, `t=f`/`t=t`/`t=s`)
    /// with no placement.
    ///
    /// Emits the APC command in `before_cells` and leaves `after_cells` empty.
    /// The caller owns creating, writing, and cleaning up any backing file or
    /// shared-memory object. Only [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_transmit_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_transmit_medium(id, format, medium, compressed)
            .map(Into::into)
    }

    /// Encode one Kitty out-of-band medium transfer and cursor-addressed direct
    /// cell placement.
    ///
    /// Only [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_medium(id, format, medium, compressed, placement)
            .map(Into::into)
    }

    /// Encode one Kitty out-of-band medium transfer and Kitty virtual placement
    /// (`a=p,U=1`).
    ///
    /// Only [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_virtual_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_virtual_medium(id, format, medium, compressed, placement)
            .map(Into::into)
    }

    /// Encode one Kitty out-of-band medium capability query (`a=q`, without
    /// `q=2` suppression) so a local terminal answers with `OK` or an error.
    ///
    /// Only [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_query_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_query_medium(id, format, medium)
            .map(Into::into)
    }

    /// Encode one Kitty direct placement of `source`, a pixel rectangle of
    /// an image the terminal already holds, scaled to `placement`'s cells.
    ///
    /// The command is cursor-addressed in absolute screen cells and goes
    /// after cell output. A placement with the same `id` and `placement_id`
    /// replaces the earlier one, so moving a shown image costs one short
    /// command and no pixels. tmux does not carry direct placements; under
    /// tmux use [`Encoder::encode_kitty_virtual_png`]. The command carries
    /// z=[`KITTY_PLACE_DEFAULT_Z`], so cell text draws over the picture.
    /// Only [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_place(
        &self,
        id: ImageId,
        placement_id: NonZeroU32,
        source: SourceRect,
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_place(id, placement_id, source, placement)
            .map(Into::into)
    }

    /// Encode one Kitty direct placement, as [`Encoder::encode_kitty_place`]
    /// does, at the stacking order `z`.
    ///
    /// Kitty draws z of 0 or more over the cell text, z in
    /// `[i32::MIN / 2, 0)` under the text and above non-default cell
    /// backgrounds, and lower z under those backgrounds too. Among
    /// overlapping placements the higher z is drawn on top. Only
    /// [`Protocol::Kitty`] supports this.
    pub fn encode_kitty_place_at_z(
        &self,
        id: ImageId,
        placement_id: NonZeroU32,
        source: SourceRect,
        placement: CellPlacement,
        z: i32,
    ) -> Result<FrameSideband, EncodeError> {
        self.0
            .encode_kitty_place_at_z(id, placement_id, source, placement, z)
            .map(Into::into)
    }

    /// Encode the removal of one Kitty placement. The image stays held, so
    /// it can be placed again without a transfer. Only [`Protocol::Kitty`]
    /// supports this.
    pub fn delete_placement(
        &self,
        id: ImageId,
        placement_id: NonZeroU32,
    ) -> Result<FrameSideband, EncodeError> {
        self.0.delete_placement(id, placement_id).map(Into::into)
    }

    /// Encode one indexed raster and cell placement. Only [`Protocol::Sixel`]
    /// is supported.
    pub fn encode_indexed(
        &self,
        raster: &IndexedRaster,
        placement: CellPlacement,
    ) -> Result<FrameSideband, EncodeError> {
        self.0.encode_indexed(raster, placement).map(Into::into)
    }

    /// Encode lifecycle cleanup for one terminal image allocation.
    pub fn delete(&self, id: ImageId) -> Result<FrameSideband, EncodeError> {
        self.0.delete(id).map(Into::into)
    }
}
