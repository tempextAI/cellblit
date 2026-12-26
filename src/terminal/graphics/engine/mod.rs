//! Bounded terminal image protocol encoding for the Genesis rendering stack.
//!
//! This crate turns caller-owned PNG bytes and zero-based cell placements into
//! trusted terminal control bytes, turns caller-owned indexed rasters into
//! bounded SIXEL streams, and converts caller-owned straight RGBA8 pixel
//! buffers into indexed rasters through the deterministic pure-CPU [`quantize`]
//! module. It does not read files, probe stdin, write to a terminal, rasterize
//! images, decode PNG, or depend on a TUI framework.
//!
//! Kitty transfers are emitted before ordinary cell output and placements after
//! cell output. A Kitty *virtual* placement is the exception: transfer and
//! placement both go before cells and the caller paints U+10EEEE placeholder
//! cells itself — see [`Encoder::encode_kitty_virtual_png`] and
//! [`kitty_virtual`]. iTerm2's combined transfer/placement is emitted after cells.
//! Indexed-raster SIXEL is emitted after cell output, cursor-addressed like the
//! other placements. This maps directly onto renderers with a serialized
//! frame-sideband seam.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use std::fmt;
use std::num::NonZeroU32;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

mod kitty_direct;
mod kitty_medium;
pub mod kitty_virtual;
pub mod quantize;
mod raster;
mod sixel;

pub use kitty_direct::{KITTY_PLACE_DEFAULT_Z, SourceRect};
pub use kitty_medium::{KittyMedium, KittyPayloadFormat};
pub use raster::{IndexedRaster, RasterError};

const ESC: u8 = 0x1b;
const KITTY_RAW_CHUNK_BYTES: usize = 3_072;
/// Rows encoded per SIXEL band (six rows of dots per sixel character).
const SIXEL_ROWS_PER_BAND: usize = 6;

/// Default maximum accepted PNG size (32 MiB).
pub const DEFAULT_MAX_PNG_BYTES: usize = 32 * 1024 * 1024;

/// Default ceiling on the complete SIXEL frame returned by [`crate::terminal::graphics::Encoder::encode_indexed`] (32 MiB).
///
/// This bounds the entire `after_cells` buffer, including cursor save/CUP/restore,
/// the DCS body, and tmux passthrough wrapper bytes (doubled inner escapes under tmux).
pub const DEFAULT_MAX_SIXEL_BYTES: usize = 32 * 1024 * 1024;

/// Native terminal image protocol selected by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Protocol {
    /// Kitty graphics protocol.
    Kitty,
    /// iTerm2 OSC 1337 inline image protocol.
    Iterm2,
    /// Sixel protocol. Indexed-raster encoding is implemented via
    /// [`crate::terminal::graphics::Encoder::encode_indexed`]; PNG input remains explicitly unsupported.
    Sixel,
}

/// How graphics control sequences reach the terminal emulator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Transport {
    /// Emit protocol sequences directly.
    #[default]
    Direct,
    /// Wrap protocol sequences in tmux DCS passthrough with doubled escapes.
    TmuxPassthrough,
}

/// Payload compression policy for Kitty graphics transmissions (`o=z`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum KittyCompression {
    /// Send Kitty payloads uncompressed without an `o=` control key.
    #[default]
    None,
    /// Deflate Kitty payloads with RFC-1950 zlib (`o=z`) when the compressed
    /// payload is strictly smaller than the raw input; otherwise transmit
    /// uncompressed without `o=z`.
    #[cfg(feature = "kitty-zlib")]
    Zlib,
}

/// Pure environment hints used for non-blocking protocol selection.
///
/// This is an inference seam, not capability proof. Multiplexers can hide the
/// outer terminal and tmux passthrough may be disabled. Callers that need proof
/// must perform a bounded terminal query outside this crate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnvironmentHints<'a> {
    /// `TERM`.
    pub term: Option<&'a str>,
    /// `TERM_PROGRAM`.
    pub term_program: Option<&'a str>,
    /// `LC_TERMINAL`.
    pub lc_terminal: Option<&'a str>,
    /// `KITTY_WINDOW_ID`.
    pub kitty_window_id: Option<&'a str>,
}

impl EnvironmentHints<'_> {
    /// Infer a likely native image protocol without reading process state.
    #[must_use]
    pub fn infer_protocol(self) -> Option<Protocol> {
        let term = self.term.unwrap_or_default().to_ascii_lowercase();
        let term_program = self.term_program.unwrap_or_default().to_ascii_lowercase();
        let lc_terminal = self.lc_terminal.unwrap_or_default().to_ascii_lowercase();

        // JCode's proven path uses iTerm2 for WezTerm because its Kitty Unicode
        // placeholder support is incomplete.
        if term_program.contains("wezterm") || lc_terminal.contains("wezterm") {
            return Some(Protocol::Iterm2);
        }
        if self
            .kitty_window_id
            .is_some_and(|value| !value.trim().is_empty())
            || term.contains("kitty")
            || term_program.contains("kitty")
            || term_program.contains("ghostty")
            || term_program.contains("handterm")
        {
            return Some(Protocol::Kitty);
        }
        if term.contains("iterm") || term_program.contains("iterm") || lc_terminal.contains("iterm")
        {
            return Some(Protocol::Iterm2);
        }
        term.contains("sixel").then_some(Protocol::Sixel)
    }
}

/// Non-zero terminal image identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(NonZeroU32);

impl ImageId {
    /// Construct an image identifier.
    pub fn new(value: u32) -> Result<Self, ImageIdError> {
        NonZeroU32::new(value).map(Self).ok_or(ImageIdError)
    }

    /// Return the encoded integer identifier.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0.get()
    }
}

/// A zero image identifier is invalid in this crate's lifecycle contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImageIdError;

impl fmt::Display for ImageIdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("terminal image id must be non-zero")
    }
}

impl std::error::Error for ImageIdError {}

/// A zero-based terminal-cell placement rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CellPlacement {
    /// Zero-based column.
    pub column: u16,
    /// Zero-based row.
    pub row: u16,
    /// Width in terminal cells.
    pub width: u16,
    /// Height in terminal cells.
    pub height: u16,
}

impl CellPlacement {
    /// Construct a non-empty cell rectangle.
    pub fn new(column: u16, row: u16, width: u16, height: u16) -> Result<Self, PlacementError> {
        if width == 0 || height == 0 {
            return Err(PlacementError);
        }
        Ok(Self {
            column,
            row,
            width,
            height,
        })
    }
}

/// A terminal image placement must occupy at least one cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementError;

impl fmt::Display for PlacementError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("terminal image placement width and height must be non-zero")
    }
}

impl std::error::Error for PlacementError {}

/// Trusted bytes to emit around a renderer's ordinary cell output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphicsFrame {
    /// Transmissions and cleanup commands emitted before cell ANSI.
    pub before_cells: Vec<u8>,
    /// Cursor-addressed placements emitted after cell ANSI.
    pub after_cells: Vec<u8>,
}

impl GraphicsFrame {
    /// Append another graphics plan while preserving its frame ordering.
    pub fn append(&mut self, mut other: Self) {
        self.before_cells.append(&mut other.before_cells);
        self.after_cells.append(&mut other.after_cells);
    }

    /// Return whether neither side of the frame has protocol output.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.before_cells.is_empty() && self.after_cells.is_empty()
    }
}

/// Deterministic PNG protocol encoder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encoder {
    protocol: Protocol,
    transport: Transport,
    max_png_bytes: usize,
    max_sixel_bytes: usize,
    kitty_compression: KittyCompression,
}

impl Encoder {
    /// Construct an encoder with [`DEFAULT_MAX_PNG_BYTES`] and
    /// [`DEFAULT_MAX_SIXEL_BYTES`].
    #[must_use]
    pub const fn new(protocol: Protocol, transport: Transport) -> Self {
        Self::with_max_bytes(
            protocol,
            transport,
            DEFAULT_MAX_PNG_BYTES,
            DEFAULT_MAX_SIXEL_BYTES,
        )
    }

    /// Construct an encoder with an explicit PNG byte ceiling and the default
    /// SIXEL output ceiling.
    #[must_use]
    pub const fn with_max_png_bytes(
        protocol: Protocol,
        transport: Transport,
        max_png_bytes: usize,
    ) -> Self {
        Self::with_max_bytes(protocol, transport, max_png_bytes, DEFAULT_MAX_SIXEL_BYTES)
    }

    /// Construct an encoder with explicit PNG and SIXEL byte ceilings. This is
    /// the configuration seam for callers that need to bound SIXEL output
    /// differently from PNG input. The SIXEL ceiling bounds the complete
    /// returned SIXEL frame (the whole `after_cells` buffer: cursor
    /// save/CUP/restore, DCS body, and tmux wrapper bytes).
    #[must_use]
    pub const fn with_max_bytes(
        protocol: Protocol,
        transport: Transport,
        max_png_bytes: usize,
        max_sixel_bytes: usize,
    ) -> Self {
        Self {
            protocol,
            transport,
            max_png_bytes,
            max_sixel_bytes,
            kitty_compression: KittyCompression::None,
        }
    }

    /// Return a copy of this encoder with the given Kitty payload compression
    /// policy (`o=z` when smaller).
    #[must_use]
    pub const fn with_kitty_compression(mut self, compression: KittyCompression) -> Self {
        self.kitty_compression = compression;
        self
    }

    /// Configured Kitty payload compression policy.
    #[must_use]
    pub const fn kitty_compression(self) -> KittyCompression {
        self.kitty_compression
    }

    /// Configured SIXEL ceiling in bytes. This bounds the complete SIXEL frame
    /// returned in `after_cells`, not just the raw DCS body.
    #[must_use]
    pub const fn max_sixel_bytes(self) -> usize {
        self.max_sixel_bytes
    }

    /// Protocol this encoder was constructed with.
    ///
    /// Callers that must choose their input form ahead of encoding read this:
    /// [`Protocol::Kitty`] and [`Protocol::Iterm2`] take PNG bytes through
    /// [`Encoder::encode_png`], while [`Protocol::Sixel`] takes an
    /// [`IndexedRaster`] through [`Encoder::encode_indexed`].
    #[must_use]
    pub const fn protocol(self) -> Protocol {
        self.protocol
    }

    /// Transport this encoder was constructed with.
    ///
    /// [`Transport::TmuxPassthrough`] wraps every protocol sequence in a tmux
    /// passthrough DCS with doubled escape bytes; [`Transport::Direct`] emits
    /// the sequences unchanged.
    #[must_use]
    pub const fn transport(self) -> Transport {
        self.transport
    }

    /// Encode one PNG transfer and cell placement.
    pub fn encode_png(
        &self,
        id: ImageId,
        png: &[u8],
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        validate_png(png, self.max_png_bytes)?;
        match self.protocol {
            Protocol::Kitty => Ok(self.encode_kitty_png(id, png, placement)),
            Protocol::Iterm2 => Ok(self.encode_iterm2_png(png, placement)),
            Protocol::Sixel => Err(EncodeError::UnsupportedOperation {
                protocol: Protocol::Sixel,
                operation: "encode PNG",
            }),
        }
    }

    /// Encode one PNG transfer and a Kitty *virtual* placement.
    ///
    /// A virtual placement never addresses the cursor. The transfer and the
    /// `a=p,U=1` registration both go in `before_cells`; `after_cells` stays
    /// empty. The terminal shows the image wherever the caller writes U+10EEEE
    /// placeholder cells, which it builds with
    /// [`kitty_virtual::placeholder_cell`]. Because the placeholders are
    /// ordinary text, the image survives tmux and zellij.
    ///
    /// Only [`Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`]. A placement wider or taller than
    /// [`kitty_virtual::DIACRITICS`] cannot be addressed by the placeholder
    /// encoding and is refused with [`EncodeError::VirtualPlacementTooLarge`]
    /// before anything proportional to the image is allocated.
    pub fn encode_kitty_virtual_png(
        &self,
        id: ImageId,
        png: &[u8],
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.check_virtual_placement(placement)?;
        validate_png(png, self.max_png_bytes)?;

        let mut before_cells = self.kitty_transmit(id, png);
        before_cells.extend(self.virtual_placement_register(id, placement));
        Ok(GraphicsFrame {
            before_cells,
            after_cells: Vec::new(),
        })
    }

    /// Encode one raw RGBA8 transfer and a Kitty *virtual* placement.
    ///
    /// A sibling of [`Encoder::encode_kitty_virtual_png`] for callers that
    /// already hold straight, non-premultiplied RGBA8 pixels and want to skip
    /// a PNG encode: it transmits with `f=32` (raw pixels) instead of `f=100`
    /// (PNG), carrying the mandatory `s=<width>,v=<height>` pixel dimensions
    /// the protocol requires for raw transfers, and chunks the base64 payload
    /// with the same `m=1`/`m=0` continuation scheme as the PNG path. Virtual
    /// placement, delete, and lifecycle semantics are otherwise identical:
    /// transfer and the `a=p,U=1` registration both go in `before_cells`,
    /// `after_cells` stays empty, and the caller paints U+10EEEE placeholder
    /// cells itself with [`kitty_virtual::placeholder_cell`].
    ///
    /// `width` and `height` must both be non-zero; either being zero is
    /// refused with [`EncodeError::RgbaZeroDimension`] before anything is
    /// transmitted, since a zero-length buffer would otherwise register a
    /// placement for an image that was never sent. `rgba` must otherwise be
    /// exactly `width * height * 4` bytes; a shorter or longer buffer is
    /// refused with [`EncodeError::RgbaLengthMismatch`], also before anything
    /// is transmitted. The same byte ceiling that bounds PNG input (the
    /// encoder's configured `max_png_bytes`) bounds the raw RGBA buffer; an
    /// oversize buffer is refused with [`EncodeError::PngTooLarge`], the same
    /// error the PNG path returns for its own oversize input.
    ///
    /// Only [`Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`]. A placement wider or taller than
    /// [`kitty_virtual::DIACRITICS`] cannot be addressed by the placeholder
    /// encoding and is refused with [`EncodeError::VirtualPlacementTooLarge`]
    /// before anything proportional to the image is allocated.
    pub fn encode_kitty_virtual_rgba(
        &self,
        id: ImageId,
        width: u32,
        height: u32,
        rgba: &[u8],
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.check_virtual_placement(placement)?;
        validate_rgba(rgba, width, height, self.max_png_bytes)?;

        let mut before_cells = self.kitty_transmit_rgba(id, rgba, width, height);
        before_cells.extend(self.virtual_placement_register(id, placement));
        Ok(GraphicsFrame {
            before_cells,
            after_cells: Vec::new(),
        })
    }

    /// Guard shared by the two Kitty virtual-placement entry points: only
    /// [`Protocol::Kitty`] supports a virtual placement, and the placement
    /// must fit within [`kitty_virtual::DIACRITICS`] on both axes since the
    /// placeholder encoding cannot address a cell past the table.
    fn check_virtual_placement(&self, placement: CellPlacement) -> Result<(), EncodeError> {
        if self.protocol != Protocol::Kitty {
            return Err(EncodeError::UnsupportedOperation {
                protocol: self.protocol,
                operation: "encode virtual placement",
            });
        }
        let limit = kitty_virtual::DIACRITICS.len();
        if usize::from(placement.width) > limit || usize::from(placement.height) > limit {
            return Err(EncodeError::VirtualPlacementTooLarge {
                width: placement.width,
                height: placement.height,
                limit,
            });
        }
        Ok(())
    }

    /// The `a=p,U=1` virtual-placement registration, identical for the PNG
    /// and RGBA entry points since it carries only the id and the placement's
    /// cell extent, never the transmitted format.
    fn virtual_placement_register(&self, id: ImageId, placement: CellPlacement) -> Vec<u8> {
        let register = format!(
            "\x1b_Ga=p,U=1,i={},c={},r={},q=2\x1b\\",
            id.get(),
            placement.width,
            placement.height
        );
        self.wrap_protocol(register.as_bytes())
    }

    /// Encode lifecycle cleanup for one terminal image allocation.
    pub fn delete(&self, id: ImageId) -> Result<GraphicsFrame, EncodeError> {
        match self.protocol {
            Protocol::Kitty => {
                let command = format!("\x1b_Gq=2,a=d,d=I,i={}\x1b\\", id.get());
                Ok(GraphicsFrame {
                    before_cells: self.wrap_protocol(command.as_bytes()),
                    after_cells: Vec::new(),
                })
            }
            protocol => Err(EncodeError::UnsupportedOperation {
                protocol,
                operation: "delete one image",
            }),
        }
    }

    /// Encode one indexed raster and cell placement. Only [`Protocol::Sixel`] is
    /// supported; Kitty and iTerm2 return [`EncodeError::UnsupportedOperation`].
    /// PNG input remains unsupported for Sixel; use [`Encoder::encode_png`] only
    /// with Kitty or iTerm2.
    ///
    /// The complete SIXEL frame written into `after_cells` (cursor save/CUP/
    /// restore plus DCS body, including tmux wrapper bytes) is bounded by
    /// [`Encoder::max_sixel_bytes`]; if any append would exceed that ceiling,
    /// encoding aborts and returns [`EncodeError::SixelTooLarge`] before the
    /// limit is exceeded, so a returned frame is always within the ceiling.
    /// The raster already carries its pixel dimensions; `placement.width` and
    /// `placement.height` describe the occupied cell rectangle to the caller
    /// but do not request scaling from the SIXEL encoder.
    pub fn encode_indexed(
        &self,
        raster: &IndexedRaster,
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        match self.protocol {
            Protocol::Sixel => {
                let after_cells = self.encode_sixel_frame(raster, placement)?;
                Ok(GraphicsFrame {
                    before_cells: Vec::new(),
                    after_cells,
                })
            }
            protocol => Err(EncodeError::UnsupportedOperation {
                protocol,
                operation: "encode indexed raster",
            }),
        }
    }

    /// Chunked `a=t` transfer of one payload, shared by every Kitty
    /// transmission path (PNG and raw RGBA, direct and virtual placement) so
    /// none of them can diverge on the chunking wire format. `format_field`
    /// carries the first chunk's format-specific key=value pairs (`f=100` for
    /// PNG; `f=32,s=<width>,v=<height>` for raw RGBA).
    ///
    /// When [`KittyCompression::Zlib`] is selected (under the `kitty-zlib` feature),
    /// the payload is deflated with RFC-1950 zlib and `,o=z` is emitted on the
    /// first chunk only when the deflated form is strictly smaller than the
    /// original payload.
    fn kitty_transmit_chunks(&self, id: ImageId, payload: &[u8], format_field: &str) -> Vec<u8> {
        #[cfg(feature = "kitty-zlib")]
        let compressed = match self.kitty_compression {
            KittyCompression::None => None,
            KittyCompression::Zlib => try_zlib_compress(payload),
        };
        #[cfg(not(feature = "kitty-zlib"))]
        let compressed: Option<Vec<u8>> = None;

        let (wire_payload, compression_field) = compressed
            .as_deref()
            .map_or((payload, ""), |bytes| (bytes, ",o=z"));

        let chunk_count = wire_payload.len().div_ceil(KITTY_RAW_CHUNK_BYTES);
        let mut before_cells = Vec::with_capacity(wire_payload.len().saturating_mul(2));
        for (index, chunk) in wire_payload.chunks(KITTY_RAW_CHUNK_BYTES).enumerate() {
            let more = usize::from(index + 1 < chunk_count);
            let control = if index == 0 {
                format!(
                    "q=2,i={},a=t,{format_field}{compression_field},t=d,m={more}",
                    id.get()
                )
            } else {
                format!("q=2,m={more}")
            };
            let command = format!("\x1b_G{control};{}\x1b\\", STANDARD.encode(chunk));
            before_cells.extend(self.wrap_protocol(command.as_bytes()));
        }
        before_cells
    }

    /// Chunked `a=t` transfer of one PNG, shared by the direct and virtual
    /// placement paths so the two can never diverge on the wire.
    fn kitty_transmit(&self, id: ImageId, png: &[u8]) -> Vec<u8> {
        self.kitty_transmit_chunks(id, png, "f=100")
    }

    /// Chunked `a=t` transfer of one raw RGBA8 buffer. `f=32` tells the
    /// terminal the payload is raw pixels rather than PNG; `s=`/`v=` carry the
    /// pixel dimensions the protocol requires for that format.
    fn kitty_transmit_rgba(&self, id: ImageId, rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
        self.kitty_transmit_chunks(id, rgba, &format!("f=32,s={width},v={height}"))
    }

    fn encode_kitty_png(&self, id: ImageId, png: &[u8], placement: CellPlacement) -> GraphicsFrame {
        let before_cells = self.kitty_transmit(id, png);
        // z puts the image under the cell text, like every direct placement.
        let display = format!(
            "\x1b_Gq=2,a=p,i={},c={},r={},C=1,z={}\x1b\\",
            id.get(),
            placement.width,
            placement.height,
            KITTY_PLACE_DEFAULT_Z
        );
        GraphicsFrame {
            before_cells,
            after_cells: self.positioned_command(placement, display.as_bytes()),
        }
    }

    fn encode_iterm2_png(&self, png: &[u8], placement: CellPlacement) -> GraphicsFrame {
        let display = format!(
            "\x1b]1337;File=inline=1;size={};width={};height={};preserveAspectRatio=1;doNotMoveCursor=1:{}\x07",
            png.len(),
            placement.width,
            placement.height,
            STANDARD.encode(png)
        );
        GraphicsFrame {
            before_cells: Vec::new(),
            after_cells: self.positioned_command(placement, display.as_bytes()),
        }
    }

    fn positioned_command(&self, placement: CellPlacement, command: &[u8]) -> Vec<u8> {
        let row = u32::from(placement.row) + 1;
        let column = u32::from(placement.column) + 1;
        let mut output = format!("\x1b[s\x1b[{row};{column}H").into_bytes();
        output.extend(self.wrap_protocol(command));
        output.extend_from_slice(b"\x1b[u");
        output
    }

    fn wrap_protocol(&self, command: &[u8]) -> Vec<u8> {
        if self.transport == Transport::Direct {
            return command.to_vec();
        }

        let mut wrapped = Vec::with_capacity(command.len().saturating_add(16));
        wrapped.extend_from_slice(b"\x1bPtmux;");
        for &byte in command {
            if byte == ESC {
                wrapped.push(ESC);
            }
            wrapped.push(byte);
        }
        wrapped.extend_from_slice(b"\x1b\\");
        wrapped
    }
}

/// Terminal graphics encoding failure.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// Input exceeds the caller-selected PNG byte ceiling.
    PngTooLarge {
        /// Actual input bytes.
        actual: usize,
        /// Configured ceiling.
        limit: usize,
    },
    /// Input does not begin with the PNG signature.
    InvalidPng,
    /// The selected protocol is represented but has no encoder.
    UnsupportedProtocol(Protocol),
    /// The selected protocol cannot express the requested lifecycle operation.
    UnsupportedOperation {
        /// Selected protocol.
        protocol: Protocol,
        /// Requested operation.
        operation: &'static str,
    },
    /// The complete returned SIXEL frame would exceed the configured ceiling.
    /// `actual` is the exact total byte length that the failing append would
    /// have required (counting cursor positioning, DCS body, and tmux wrapper
    /// bytes including doubled inner escapes); `limit` is the configured ceiling.
    SixelTooLarge {
        /// Total bytes required by the failed append.
        actual: usize,
        /// Configured SIXEL frame ceiling.
        limit: usize,
    },
    /// The requested Kitty virtual placement is wider or taller than the
    /// placeholder diacritic table can address.
    VirtualPlacementTooLarge {
        /// Requested width in cells.
        width: u16,
        /// Requested height in cells.
        height: u16,
        /// Addressable cells per axis.
        limit: usize,
    },
    /// A used palette entry has partial alpha that SIXEL cannot preserve.
    PartialAlphaUnsupported {
        /// Palette entry index.
        palette_index: u8,
        /// Alpha value in 1..=254.
        alpha: u8,
    },
    /// The raw RGBA8 buffer's length does not equal `width * height * 4`.
    RgbaLengthMismatch {
        /// Expected length: `width * height * 4`, saturated to `usize::MAX`
        /// if that product overflows `usize` (a caller-supplied dimension
        /// pair too large to hold in memory).
        expected: usize,
        /// Actual buffer length.
        actual: usize,
    },
    /// A raw RGBA8 transmission was requested with a zero pixel dimension.
    /// Refused before transmission: an empty transfer for a `(width, height)`
    /// with either axis zero would emit only the virtual-placement
    /// registration for an image that was never transmitted, which risks the
    /// terminal showing a stale image left over from a prior use of the id.
    RgbaZeroDimension {
        /// Requested pixel width.
        width: u32,
        /// Requested pixel height.
        height: u32,
    },
    /// A Kitty `t=f` or `t=t` file path is empty, exceeds 4,096 bytes, or
    /// contains NUL (`0x00`) or an ASCII control byte (`< 0x20` or `0x7f`).
    InvalidMediumPath,
    /// A Kitty `t=t` temporary file path does not contain the Kitty protocol
    /// required `tty-graphics-protocol` substring.
    TempFileMissingProtocolTag,
    /// A Kitty `t=s` shared memory name is empty, exceeds 255 bytes, or
    /// contains NUL (`0x00`) or an ASCII control byte (`< 0x20` or `0x7f`).
    InvalidSharedMemoryName,
    /// A Kitty `t=s` shared memory payload size is zero or exceeds the
    /// encoder's configured byte ceiling.
    SharedMemorySizeInvalid {
        /// Caller-supplied shared memory size in bytes.
        actual: usize,
        /// Configured byte ceiling (`max_png_bytes`).
        limit: usize,
    },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PngTooLarge { actual, limit } => {
                write!(
                    f,
                    "PNG input of {actual} bytes exceeds the {limit}-byte limit"
                )
            }
            Self::InvalidPng => f.write_str("input does not have a PNG signature"),
            Self::UnsupportedProtocol(protocol) => {
                write!(f, "{protocol:?} terminal image encoding is not implemented")
            }
            Self::UnsupportedOperation {
                protocol,
                operation,
            } => write!(f, "{protocol:?} does not support operation: {operation}"),
            Self::SixelTooLarge { actual, limit } => {
                write!(
                    f,
                    "SIXEL output of {actual} bytes exceeds the {limit}-byte limit"
                )
            }
            Self::VirtualPlacementTooLarge {
                width,
                height,
                limit,
            } => write!(
                f,
                "virtual placement of {width}x{height} cells exceeds the {limit}-cell per-axis placeholder limit"
            ),
            Self::PartialAlphaUnsupported {
                palette_index,
                alpha,
            } => write!(
                f,
                "SIXEL cannot preserve partial alpha {alpha} at palette index {palette_index}"
            ),
            Self::RgbaLengthMismatch { expected, actual } => write!(
                f,
                "raw RGBA8 input of {actual} bytes does not match width*height*4 ({expected})"
            ),
            Self::RgbaZeroDimension { width, height } => write!(
                f,
                "raw RGBA8 transmission requested with a zero pixel dimension ({width}x{height})"
            ),
            Self::InvalidMediumPath => f.write_str(
                "Kitty medium path must be 1..=4096 bytes with no NUL or ASCII control bytes",
            ),
            Self::TempFileMissingProtocolTag => f.write_str(
                "Kitty temporary file path (t=t) must contain \"tty-graphics-protocol\"",
            ),
            Self::InvalidSharedMemoryName => f.write_str(
                "Kitty shared memory name must be 1..=255 bytes with no NUL or ASCII control bytes",
            ),
            Self::SharedMemorySizeInvalid { actual, limit } => write!(
                f,
                "Kitty shared memory size of {actual} bytes is outside the 1..={limit}-byte limit"
            ),
        }
    }
}

impl std::error::Error for EncodeError {}

#[cfg(feature = "kitty-zlib")]
fn try_zlib_compress(payload: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write as _;

    // Kitty `o=z` mandates RFC-1950 zlib framing (`0x78` header + Adler-32
    // trailer). Send compressed bytes only when strictly smaller than input.
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(payload).ok()?;
    let compressed = encoder.finish().ok()?;
    (compressed.len() < payload.len()).then_some(compressed)
}

fn validate_png(png: &[u8], limit: usize) -> Result<(), EncodeError> {
    if png.len() > limit {
        return Err(EncodeError::PngTooLarge {
            actual: png.len(),
            limit,
        });
    }
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(EncodeError::InvalidPng);
    }
    Ok(())
}

/// Validate a raw RGBA8 buffer against its claimed pixel dimensions and the
/// same byte ceiling `validate_png` enforces for PNG input.
///
/// A zero width or height is refused with [`EncodeError::RgbaZeroDimension`]
/// before the length check, since a zero-length buffer would otherwise pass
/// the length check trivially and produce a frame that never transmits an
/// image. Otherwise the buffer's length must equal `width * height * 4`
/// exactly; that product is computed with `checked_mul` and saturates to
/// `usize::MAX` on overflow (a caller-supplied dimension pair too large to
/// hold in a `usize`), which then fails the length check as a mismatch
/// rather than wrapping or panicking.
fn validate_rgba(rgba: &[u8], width: u32, height: u32, limit: usize) -> Result<(), EncodeError> {
    if width == 0 || height == 0 {
        return Err(EncodeError::RgbaZeroDimension { width, height });
    }
    let expected = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .unwrap_or(usize::MAX);
    if rgba.len() != expected {
        return Err(EncodeError::RgbaLengthMismatch {
            expected,
            actual: rgba.len(),
        });
    }
    if rgba.len() > limit {
        return Err(EncodeError::PngTooLarge {
            actual: rgba.len(),
            limit,
        });
    }
    Ok(())
}
