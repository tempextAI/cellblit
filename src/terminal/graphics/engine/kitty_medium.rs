//! Out-of-band Kitty graphics medium transport (`t=f`, `t=t`, `t=s`) and
//! local-pane capability probing (`a=q`).
//!
//! Direct inline transfers (`t=d`) carry base64-encoded image bytes through the
//! PTY stream. When the terminal shares a filesystem or POSIX shared memory
//! namespace with the caller, Kitty also accepts a path or shared memory object
//! name in the APC payload (`t=f`, `t=t`, or `t=s`) and reads the image bytes
//! out of band.
//!
//! This module only validates metadata and formats terminal escape bytes. It
//! performs zero filesystem or shared memory I/O; the caller owns creating,
//! writing, pre-compressing (`o=z`), and cleaning up files or shared memory
//! objects.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::{CellPlacement, EncodeError, Encoder, GraphicsFrame, ImageId, KITTY_PLACE_DEFAULT_Z};

const MAX_MEDIUM_PATH_BYTES: usize = 4_096;
const MAX_SHARED_MEMORY_NAME_BYTES: usize = 255;
const TEMP_FILE_PROTOCOL_TAG: &[u8] = b"tty-graphics-protocol";

/// Payload format of an out-of-band Kitty medium transfer or query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KittyPayloadFormat {
    /// PNG image bytes (`f=100`).
    Png,
    /// Straight, non-premultiplied RGBA8 pixels (`f=32,s=<width>,v=<height>`).
    Rgba {
        /// Pixel width (`s=`). Must be non-zero.
        width: u32,
        /// Pixel height (`v=`). Must be non-zero.
        height: u32,
    },
}

/// Out-of-band Kitty transmission medium (`t=f`, `t=t`, or `t=s`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KittyMedium<'a> {
    /// Regular filesystem path (`t=f`). The terminal reads the file without
    /// deleting it.
    File {
        /// Raw path bytes encoded as base64 in the Kitty APC payload.
        path: &'a [u8],
    },
    /// Temporary filesystem path (`t=t`). The terminal deletes the file after
    /// reading it; the Kitty graphics protocol requires the path to contain
    /// `tty-graphics-protocol`.
    TempFile {
        /// Raw path bytes encoded as base64 in the Kitty APC payload.
        path: &'a [u8],
    },
    /// POSIX shared memory object (`t=s,S=<size>`). The terminal unlinks the
    /// object after reading `size` bytes.
    SharedMemory {
        /// Raw shared memory object name encoded as base64 in the Kitty APC
        /// payload.
        name: &'a [u8],
        /// Payload size in bytes (`S=`). Must be within `1..=max_png_bytes`.
        size: usize,
    },
}

impl Encoder {
    /// Encode one Kitty out-of-band medium transfer (`a=t`) with no placement.
    ///
    /// Emits `\x1b_Gq=2,i=<id>,a=t,<format>[,o=z],t=<f|t|s>[,S=<size>];<base64>\x1b\`
    /// in `before_cells` and leaves `after_cells` empty. Setting `compressed`
    /// to `true` emits `,o=z` to declare that the caller already zlib-compressed
    /// the bytes written to the file or shared memory object; this works
    /// regardless of whether the `zlib` Cargo feature is enabled.
    ///
    /// Only [`super::Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`].
    pub fn encode_kitty_transmit_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.require_kitty("transmit medium without placement")?;
        validate_medium_request(format, medium, compressed, self.max_png_bytes)?;

        let quiet_and_action = format!("q=2,i={},a=t", id.get());
        Ok(GraphicsFrame {
            before_cells: self.encode_medium_apc(&quiet_and_action, format, medium, compressed),
            after_cells: Vec::new(),
        })
    }

    /// Encode one Kitty out-of-band medium transfer and cursor-addressed direct
    /// cell placement.
    ///
    /// Emits the medium transfer in `before_cells` and a cursor-addressed
    /// `a=p` placement at [`KITTY_PLACE_DEFAULT_Z`] in `after_cells`.
    ///
    /// Only [`super::Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`].
    pub fn encode_kitty_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.require_kitty("encode medium image")?;
        validate_medium_request(format, medium, compressed, self.max_png_bytes)?;

        let quiet_and_action = format!("q=2,i={},a=t", id.get());
        let before_cells = self.encode_medium_apc(&quiet_and_action, format, medium, compressed);
        let display = format!(
            "\x1b_Gq=2,a=p,i={},c={},r={},C=1,z={}\x1b\\",
            id.get(),
            placement.width,
            placement.height,
            KITTY_PLACE_DEFAULT_Z
        );
        Ok(GraphicsFrame {
            before_cells,
            after_cells: self.positioned_command(placement, display.as_bytes()),
        })
    }

    /// Encode one Kitty out-of-band medium transfer and a Kitty *virtual*
    /// placement (`a=p,U=1`).
    ///
    /// Both the medium transfer and the virtual placement registration go in
    /// `before_cells`; `after_cells` stays empty and the caller paints U+10EEEE
    /// placeholder cells via [`super::kitty_virtual::placeholder_cell`].
    ///
    /// Only [`super::Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`]. A placement exceeding
    /// [`super::kitty_virtual::DIACRITICS`] on either axis returns
    /// [`EncodeError::VirtualPlacementTooLarge`].
    pub fn encode_kitty_virtual_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.check_virtual_placement(placement)?;
        validate_medium_request(format, medium, compressed, self.max_png_bytes)?;

        let quiet_and_action = format!("q=2,i={},a=t", id.get());
        let mut before_cells =
            self.encode_medium_apc(&quiet_and_action, format, medium, compressed);
        before_cells.extend(self.virtual_placement_register(id, placement));
        Ok(GraphicsFrame {
            before_cells,
            after_cells: Vec::new(),
        })
    }

    /// Encode one Kitty out-of-band medium capability query (`a=q`).
    ///
    /// Emits `\x1b_Gi=<id>,a=q,<format>,t=<f|t|s>[,S=<size>];<base64>\x1b\` in
    /// `before_cells` and leaves `after_cells` empty. Unlike transfer commands,
    /// this query omits `q=2` suppression so the terminal responds with an OK
    /// or error status for local-pane `t=f`/`t=t`/`t=s` probing.
    ///
    /// Only [`super::Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`].
    pub fn encode_kitty_query_medium(
        &self,
        id: ImageId,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.require_kitty("query medium support")?;
        validate_medium_request(format, medium, false, self.max_png_bytes)?;

        let action = format!("i={},a=q", id.get());
        Ok(GraphicsFrame {
            before_cells: self.encode_medium_apc(&action, format, medium, false),
            after_cells: Vec::new(),
        })
    }

    fn encode_medium_apc(
        &self,
        quiet_and_action: &str,
        format: KittyPayloadFormat,
        medium: KittyMedium<'_>,
        compressed: bool,
    ) -> Vec<u8> {
        let fmt = format_field(format);
        let compression = if compressed { ",o=z" } else { "" };
        let (medium_ctrl, payload) = medium_fields(medium);
        let encoded = STANDARD.encode(payload);
        let command =
            format!("\x1b_G{quiet_and_action},{fmt}{compression},{medium_ctrl};{encoded}\x1b\\");
        self.wrap_protocol(command.as_bytes())
    }
}

fn is_valid_medium_bytes(bytes: &[u8], max_len: usize) -> bool {
    !bytes.is_empty() && bytes.len() <= max_len && !bytes.iter().any(|&b| b < 0x20 || b == 0x7f)
}

fn contains_protocol_tag(path: &[u8]) -> bool {
    path.windows(TEMP_FILE_PROTOCOL_TAG.len())
        .any(|window| window == TEMP_FILE_PROTOCOL_TAG)
}

fn rgba_byte_len(width: u32, height: u32) -> Option<usize> {
    (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(4))
}

fn validate_payload_format(format: KittyPayloadFormat) -> Result<(), EncodeError> {
    if let KittyPayloadFormat::Rgba { width, height } = format
        && (width == 0 || height == 0)
    {
        return Err(EncodeError::RgbaZeroDimension { width, height });
    }
    Ok(())
}

fn validate_shared_memory(
    format: KittyPayloadFormat,
    name: &[u8],
    size: usize,
    compressed: bool,
    max_bytes: usize,
) -> Result<(), EncodeError> {
    if !is_valid_medium_bytes(name, MAX_SHARED_MEMORY_NAME_BYTES) {
        return Err(EncodeError::InvalidSharedMemoryName);
    }
    if size == 0 || size > max_bytes {
        return Err(EncodeError::SharedMemorySizeInvalid {
            actual: size,
            limit: max_bytes,
        });
    }
    if !compressed && let KittyPayloadFormat::Rgba { width, height } = format {
        let expected = rgba_byte_len(width, height);
        if expected != Some(size) {
            return Err(EncodeError::RgbaLengthMismatch {
                expected: expected.unwrap_or(usize::MAX),
                actual: size,
            });
        }
    }
    Ok(())
}

fn validate_medium_request(
    format: KittyPayloadFormat,
    medium: KittyMedium<'_>,
    compressed: bool,
    max_bytes: usize,
) -> Result<(), EncodeError> {
    validate_payload_format(format)?;
    match medium {
        KittyMedium::File { path } => {
            if !is_valid_medium_bytes(path, MAX_MEDIUM_PATH_BYTES) {
                return Err(EncodeError::InvalidMediumPath);
            }
            Ok(())
        }
        KittyMedium::TempFile { path } => {
            if !is_valid_medium_bytes(path, MAX_MEDIUM_PATH_BYTES) {
                return Err(EncodeError::InvalidMediumPath);
            }
            if !contains_protocol_tag(path) {
                return Err(EncodeError::TempFileMissingProtocolTag);
            }
            Ok(())
        }
        KittyMedium::SharedMemory { name, size } => {
            validate_shared_memory(format, name, size, compressed, max_bytes)
        }
    }
}

fn format_field(format: KittyPayloadFormat) -> String {
    match format {
        KittyPayloadFormat::Png => "f=100".to_string(),
        KittyPayloadFormat::Rgba { width, height } => format!("f=32,s={width},v={height}"),
    }
}

fn medium_fields(medium: KittyMedium<'_>) -> (String, &[u8]) {
    match medium {
        KittyMedium::File { path } => ("t=f".to_string(), path),
        KittyMedium::TempFile { path } => ("t=t".to_string(), path),
        KittyMedium::SharedMemory { name, size } => (format!("t=s,S={size}"), name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_payload_format_rejects_zero_axes_and_accepts_non_zero() {
        assert_eq!(
            validate_payload_format(KittyPayloadFormat::Rgba {
                width: 0,
                height: 4,
            }),
            Err(EncodeError::RgbaZeroDimension {
                width: 0,
                height: 4,
            })
        );
        assert_eq!(
            validate_payload_format(KittyPayloadFormat::Rgba {
                width: 4,
                height: 0,
            }),
            Err(EncodeError::RgbaZeroDimension {
                width: 4,
                height: 0,
            })
        );
        assert_eq!(validate_payload_format(KittyPayloadFormat::Png), Ok(()));
        assert_eq!(
            validate_payload_format(KittyPayloadFormat::Rgba {
                width: 2,
                height: 3,
            }),
            Ok(())
        );
    }

    #[test]
    fn validate_shared_memory_rejects_bad_name_size_and_rgba_mismatch() {
        assert_eq!(
            validate_shared_memory(KittyPayloadFormat::Png, b"", 16, false, 64),
            Err(EncodeError::InvalidSharedMemoryName)
        );
        assert_eq!(
            validate_shared_memory(KittyPayloadFormat::Png, b"/shm\x7f", 16, false, 64),
            Err(EncodeError::InvalidSharedMemoryName)
        );
        assert_eq!(
            validate_shared_memory(KittyPayloadFormat::Png, b"/shm", 0, false, 64),
            Err(EncodeError::SharedMemorySizeInvalid {
                actual: 0,
                limit: 64,
            })
        );
        assert_eq!(
            validate_shared_memory(KittyPayloadFormat::Png, b"/shm", 65, false, 64),
            Err(EncodeError::SharedMemorySizeInvalid {
                actual: 65,
                limit: 64,
            })
        );
        assert_eq!(
            validate_shared_memory(
                KittyPayloadFormat::Rgba {
                    width: 2,
                    height: 2,
                },
                b"/shm",
                12,
                false,
                64,
            ),
            Err(EncodeError::RgbaLengthMismatch {
                expected: 16,
                actual: 12,
            })
        );
        assert_eq!(
            validate_shared_memory(
                KittyPayloadFormat::Rgba {
                    width: 2,
                    height: 2,
                },
                b"/shm",
                12,
                true,
                64,
            ),
            Ok(())
        );
        assert_eq!(
            validate_shared_memory(
                KittyPayloadFormat::Rgba {
                    width: 2,
                    height: 2,
                },
                b"/shm",
                16,
                false,
                64,
            ),
            Ok(())
        );
    }

    #[test]
    fn validate_medium_request_rejects_bad_paths_and_missing_temp_tag() {
        assert_eq!(
            validate_medium_request(
                KittyPayloadFormat::Png,
                KittyMedium::File { path: b"" },
                false,
                64,
            ),
            Err(EncodeError::InvalidMediumPath)
        );
        assert_eq!(
            validate_medium_request(
                KittyPayloadFormat::Png,
                KittyMedium::TempFile {
                    path: b"/tmp/no-tag.png",
                },
                false,
                64,
            ),
            Err(EncodeError::TempFileMissingProtocolTag)
        );
        assert_eq!(
            validate_medium_request(
                KittyPayloadFormat::Png,
                KittyMedium::TempFile {
                    path: b"/tmp/tty-graphics-protocol-ok.png",
                },
                false,
                64,
            ),
            Ok(())
        );
    }
}
