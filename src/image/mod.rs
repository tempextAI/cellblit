//! Image decoding and pixel transforms for the optional `image` feature.

use std::fmt;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use moxcms::{ColorProfile, Layout, TransformOptions};

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 25_000_000;
const MAX_DECODED_BYTES: u64 = 100 * 1024 * 1024;

/// Encoded or raw image format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageFormat {
    /// Portable Network Graphics.
    Png,
    /// Joint Photographic Experts Group.
    Jpeg,
    /// WebP still image.
    WebP,
    /// First frame of a Graphics Interchange Format image.
    Gif,
    /// Caller-supplied straight RGBA8 pixels.
    RawRgba,
}

/// Decoded image metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageInfo {
    /// Display width after EXIF orientation.
    pub width: u32,
    /// Display height after EXIF orientation.
    pub height: u32,
    /// Width in the encoded image before orientation.
    pub source_width: u32,
    /// Height in the encoded image before orientation.
    pub source_height: u32,
    /// Recognized source format.
    pub format: ImageFormat,
    /// EXIF orientation reported by the encoded source.
    pub source_orientation: u8,
    /// Whether any decoded pixel is not fully opaque.
    pub has_alpha: bool,
    /// Whether an ICC profile was converted to sRGB.
    pub converted_to_srgb: bool,
}

/// An image source accepted by [`NativeImage::load`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageSource {
    /// Encoded bytes. The format is recognized by signature.
    Bytes(Vec<u8>),
    /// A local file path.
    Path(PathBuf),
    /// Straight, top-row-first RGBA8 pixels.
    Rgba {
        /// Width in pixels.
        width: u32,
        /// Height in pixels.
        height: u32,
        /// Exactly `width * height * 4` bytes.
        bytes: Vec<u8>,
    },
}

impl From<Vec<u8>> for ImageSource {
    fn from(value: Vec<u8>) -> Self {
        Self::Bytes(value)
    }
}

impl From<PathBuf> for ImageSource {
    fn from(value: PathBuf) -> Self {
        Self::Path(value)
    }
}

impl From<&Path> for ImageSource {
    fn from(value: &Path) -> Self {
        Self::Path(value.to_owned())
    }
}

/// Image loading, decoding, color conversion, or transform failure.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ImageError {
    /// The encoded input exceeded the 64 MiB ceiling.
    EncodedTooLarge {
        /// Size of the input in bytes; `usize::MAX` when the size of a file does not
        /// fit in `usize`.
        actual: usize,
    },
    /// The byte signature is not one of the supported formats.
    UnsupportedFormat,
    /// The image uses a supported container with an unsupported feature.
    UnsupportedFeature(&'static str),
    /// Dimensions are zero or exceed the bounded decode limits.
    DimensionLimit {
        /// Rejected width in pixels: of the image, the resize target or the crop.
        /// `u32::MAX` stands for an encoded width that does not fit in `u32`.
        width: u32,
        /// Rejected height in pixels: of the image, the resize target or the crop.
        /// `u32::MAX` stands for an encoded height that does not fit in `u32`.
        height: u32,
    },
    /// The decoded RGBA allocation would exceed the 100 MiB ceiling.
    MemoryLimit,
    /// Encoded data is malformed.
    MalformedData(String),
    /// An embedded ICC profile is invalid or unsupported.
    ColorProfile(String),
    /// Raw RGBA byte length does not match its dimensions.
    RgbaLength {
        /// Required length in bytes, `width * height * 4`.
        expected: usize,
        /// Length in bytes of the supplied pixel buffer.
        actual: usize,
    },
    /// A local file could not be read.
    FileRead {
        /// Path of the file that could not be inspected or read.
        path: PathBuf,
        /// Text of the underlying I/O error.
        message: String,
    },
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EncodedTooLarge { actual } => write!(
                f,
                "encoded image is {actual} bytes, exceeding {MAX_ENCODED_BYTES}"
            ),
            Self::UnsupportedFormat => f.write_str("unsupported image format"),
            Self::UnsupportedFeature(feature) => {
                write!(f, "unsupported image feature: {feature}")
            }
            Self::DimensionLimit { width, height } => {
                write!(f, "image dimensions {width}x{height} exceed decode limits")
            }
            Self::MemoryLimit => f.write_str("decoded image exceeds the memory limit"),
            Self::MalformedData(message) => write!(f, "malformed image data: {message}"),
            Self::ColorProfile(message) => write!(f, "image color profile failed: {message}"),
            Self::RgbaLength { expected, actual } => {
                write!(f, "RGBA buffer has {actual} bytes, expected {expected}")
            }
            Self::FileRead { path, message } => {
                write!(f, "failed to read image {}: {message}", path.display())
            }
        }
    }
}

impl std::error::Error for ImageError {}

/// A decoded, oriented, straight RGBA8 image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeImage {
    info: ImageInfo,
    rgba: Vec<u8>,
    passthrough_png: Option<Vec<u8>>,
}

impl NativeImage {
    /// Decode PNG, JPEG, WebP, or the first GIF frame by file signature.
    pub fn decode(data: &[u8]) -> Result<Self, ImageError> {
        validate_encoded_len(data)?;
        if data.starts_with(PNG_SIGNATURE) {
            decode_png(data)
        } else if data.starts_with(&[0xff, 0xd8]) {
            decode_jpeg(data)
        } else if data.len() >= 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP" {
            decode_webp(data)
        } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
            decode_gif(data)
        } else {
            Err(ImageError::UnsupportedFormat)
        }
    }

    /// Load encoded bytes, a local path, or raw RGBA pixels.
    pub fn load(source: ImageSource) -> Result<Self, ImageError> {
        match source {
            ImageSource::Bytes(bytes) => Self::decode(&bytes),
            ImageSource::Path(path) => {
                use std::io::Read as _;
                let file = fs::File::open(&path).map_err(|error| ImageError::FileRead {
                    path: path.clone(),
                    message: error.to_string(),
                })?;
                let metadata = file.metadata().map_err(|error| ImageError::FileRead {
                    path: path.clone(),
                    message: error.to_string(),
                })?;
                if !metadata.is_file() {
                    return Err(ImageError::FileRead {
                        path,
                        message: "image source must be a regular file".to_owned(),
                    });
                }
                if metadata.len() > MAX_ENCODED_BYTES as u64 {
                    return Err(ImageError::EncodedTooLarge {
                        actual: usize::try_from(metadata.len()).unwrap_or(usize::MAX),
                    });
                }
                let mut bytes = Vec::with_capacity(
                    usize::try_from(metadata.len())
                        .unwrap_or(0)
                        .min(MAX_ENCODED_BYTES),
                );
                file.take(MAX_ENCODED_BYTES as u64 + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|error| ImageError::FileRead {
                        path,
                        message: error.to_string(),
                    })?;
                if bytes.len() > MAX_ENCODED_BYTES {
                    return Err(ImageError::EncodedTooLarge {
                        actual: bytes.len(),
                    });
                }
                Self::decode(&bytes)
            }
            ImageSource::Rgba {
                width,
                height,
                bytes,
            } => Self::from_rgba(bytes, width, height),
        }
    }

    /// Build an image from straight, top-row-first RGBA8 pixels.
    pub fn from_rgba(rgba: Vec<u8>, width: u32, height: u32) -> Result<Self, ImageError> {
        let expected = checked_rgba_len(width, height)?;
        if rgba.len() != expected {
            return Err(ImageError::RgbaLength {
                expected,
                actual: rgba.len(),
            });
        }
        Ok(Self {
            info: ImageInfo {
                width,
                height,
                source_width: width,
                source_height: height,
                format: ImageFormat::RawRgba,
                source_orientation: 1,
                has_alpha: has_transparency(&rgba),
                converted_to_srgb: true,
            },
            rgba,
            passthrough_png: None,
        })
    }

    /// Build an image from straight, top-row-first RGBA8 pixels after reserving
    /// its decoded byte size in a per-viewport
    /// [`crate::media_budget::ViewportMediaBudget`].
    ///
    /// Accounting happens before validating or storing the image so an
    /// oversized asset is rejected without evicting live entries.
    pub fn from_rgba_within_budget(
        rgba: Vec<u8>,
        width: u32,
        height: u32,
        key: crate::media_budget::MediaAssetKey,
        budget: &mut crate::media_budget::ViewportMediaBudget,
    ) -> Result<
        (Self, Vec<crate::media_budget::MediaEviction>),
        crate::media_budget::MediaAllocError<ImageError>,
    > {
        let planned = checked_rgba_len(width, height)
            .map_err(crate::media_budget::MediaAllocError::Allocate)?;
        budget.reserve_and_allocate(key, planned, || Self::from_rgba(rgba, width, height))
    }

    /// Return total decoded resident bytes held by this image (RGBA buffer plus
    /// any retained passthrough PNG payload).
    #[must_use]
    pub fn decoded_bytes(&self) -> usize {
        self.rgba
            .len()
            .saturating_add(self.passthrough_png.as_ref().map_or(0, Vec::len))
    }

    /// Return decoded metadata.
    #[must_use]
    pub const fn info(&self) -> ImageInfo {
        self.info
    }

    /// Display width after orientation.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.info.width
    }

    /// Display height after orientation.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.info.height
    }

    /// Straight, top-row-first RGBA8 pixels.
    #[must_use]
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// Original PNG bytes suitable for unchanged Kitty transfer.
    ///
    /// This is available only when no ICC conversion or orientation changed
    /// the decoded pixels.
    #[must_use]
    pub fn passthrough_png(&self) -> Option<&[u8]> {
        self.passthrough_png.as_deref()
    }

    /// Return a bilinearly scaled copy of the complete image.
    pub fn resize(&self, width: u32, height: u32) -> Result<Self, ImageError> {
        let rgba = scale_bilinear(
            &self.rgba,
            self.width(),
            self.height(),
            Crop::full(self.width(), self.height()),
            width,
            height,
        )?;
        Self::from_rgba(rgba, width, height)
    }

    pub(crate) fn scaled_crop(
        &self,
        crop: Crop,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, ImageError> {
        scale_bilinear(&self.rgba, self.width(), self.height(), crop, width, height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Crop {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

impl Crop {
    pub(crate) const fn full(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }
}

fn validate_encoded_len(data: &[u8]) -> Result<(), ImageError> {
    if data.len() > MAX_ENCODED_BYTES {
        return Err(ImageError::EncodedTooLarge { actual: data.len() });
    }
    if data.is_empty() {
        return Err(ImageError::UnsupportedFormat);
    }
    Ok(())
}

fn checked_rgba_len(width: u32, height: u32) -> Result<usize, ImageError> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(ImageError::DimensionLimit { width, height });
    }
    let pixels = u64::from(width) * u64::from(height);
    if pixels > MAX_PIXELS {
        return Err(ImageError::DimensionLimit { width, height });
    }
    let bytes = pixels.checked_mul(4).ok_or(ImageError::MemoryLimit)?;
    if bytes > MAX_DECODED_BYTES || bytes > usize::MAX as u64 {
        return Err(ImageError::MemoryLimit);
    }
    Ok(bytes as usize)
}

fn decode_png(data: &[u8]) -> Result<NativeImage, ImageError> {
    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(data),
        png::Limits {
            bytes: MAX_DECODED_BYTES as usize,
        },
    );
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder
        .read_info()
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    let source_width = reader.info().width;
    let source_height = reader.info().height;
    checked_rgba_len(source_width, source_height)?;
    let icc = reader.info().icc_profile.as_deref().map(<[u8]>::to_vec);
    let orientation = reader
        .info()
        .exif_metadata
        .as_deref()
        .map_or(1, parse_exif_orientation);
    let passthrough = (icc.is_none() && orientation == 1).then(|| data.to_vec());
    let output_len = reader.output_buffer_size().ok_or(ImageError::MemoryLimit)?;
    let mut decoded = vec![0; output_len];
    let output = reader
        .next_frame(&mut decoded)
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    decoded.truncate(output.buffer_size());
    let mut rgba = expand_to_rgba(&decoded, output.color_type)?;
    let converted = apply_icc(icc.as_deref(), &mut rgba)?;
    let (rgba, width, height) = apply_orientation(&rgba, source_width, source_height, orientation)?;
    Ok(NativeImage {
        info: ImageInfo {
            width,
            height,
            source_width,
            source_height,
            format: ImageFormat::Png,
            source_orientation: orientation,
            has_alpha: has_transparency(&rgba),
            converted_to_srgb: converted || reader.info().srgb.is_some(),
        },
        rgba,
        passthrough_png: passthrough,
    })
}

fn decode_jpeg(data: &[u8]) -> Result<NativeImage, ImageError> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;

    let options = DecoderOptions::new_safe()
        .set_max_width(MAX_SIDE as usize)
        .set_max_height(MAX_SIDE as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    decoder
        .decode_headers()
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    let (source_width, source_height) = decoder
        .dimensions()
        .ok_or_else(|| ImageError::MalformedData("JPEG dimensions are absent".to_owned()))?;
    let source_width = u32::try_from(source_width).map_err(|_| ImageError::DimensionLimit {
        width: u32::MAX,
        height: u32::try_from(source_height).unwrap_or(u32::MAX),
    })?;
    let source_height = u32::try_from(source_height).map_err(|_| ImageError::DimensionLimit {
        width: source_width,
        height: u32::MAX,
    })?;
    checked_rgba_len(source_width, source_height)?;
    let orientation = decoder
        .exif()
        .map_or(1, |bytes| parse_exif_orientation(bytes));
    let icc = decoder.icc_profile();
    let mut rgba = decoder
        .decode()
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    let converted = apply_icc(icc.as_deref(), &mut rgba)?;
    let (rgba, width, height) = apply_orientation(&rgba, source_width, source_height, orientation)?;
    Ok(NativeImage {
        info: ImageInfo {
            width,
            height,
            source_width,
            source_height,
            format: ImageFormat::Jpeg,
            source_orientation: orientation,
            has_alpha: false,
            converted_to_srgb: converted,
        },
        rgba,
        passthrough_png: None,
    })
}

fn decode_webp(data: &[u8]) -> Result<NativeImage, ImageError> {
    let mut decoder = image_webp::WebPDecoder::new(Cursor::new(data))
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    if decoder.is_animated() {
        return Err(ImageError::UnsupportedFeature("animated WebP"));
    }
    decoder.set_memory_limit(MAX_DECODED_BYTES as usize);
    let (width, height) = decoder.dimensions();
    checked_rgba_len(width, height)?;
    let icc = decoder
        .icc_profile()
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    let has_alpha_channel = decoder.has_alpha();
    let output_len = decoder
        .output_buffer_size()
        .ok_or(ImageError::MemoryLimit)?;
    let mut decoded = vec![0; output_len];
    decoder
        .read_image(&mut decoded)
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    let mut rgba = if has_alpha_channel {
        decoded
    } else {
        expand_rgb(&decoded)
    };
    let converted = apply_icc(icc.as_deref(), &mut rgba)?;
    Ok(NativeImage {
        info: ImageInfo {
            width,
            height,
            source_width: width,
            source_height: height,
            format: ImageFormat::WebP,
            source_orientation: 1,
            has_alpha: has_transparency(&rgba),
            converted_to_srgb: converted,
        },
        rgba,
        passthrough_png: None,
    })
}

fn decode_gif(data: &[u8]) -> Result<NativeImage, ImageError> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    options.set_memory_limit(gif::MemoryLimit::Bytes(
        std::num::NonZeroU64::new(MAX_DECODED_BYTES).ok_or(ImageError::MemoryLimit)?,
    ));
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    let mut decoder = options
        .read_info(Cursor::new(data))
        .map_err(|error| ImageError::MalformedData(error.to_string()))?;
    let width = u32::from(decoder.width());
    let height = u32::from(decoder.height());
    let len = checked_rgba_len(width, height)?;
    let mut rgba = vec![0; len];
    let first = decoder
        .read_next_frame()
        .map_err(|error| ImageError::MalformedData(error.to_string()))?
        .ok_or_else(|| ImageError::MalformedData("GIF has no frame".to_owned()))?
        .clone();
    copy_gif_frame(&mut rgba, width, height, &first);
    while decoder
        .read_next_frame()
        .map_err(|error| ImageError::MalformedData(error.to_string()))?
        .is_some()
    {}
    let converted = apply_icc(decoder.icc_profile(), &mut rgba)?;
    Ok(NativeImage {
        info: ImageInfo {
            width,
            height,
            source_width: width,
            source_height: height,
            format: ImageFormat::Gif,
            source_orientation: 1,
            has_alpha: has_transparency(&rgba),
            converted_to_srgb: converted,
        },
        rgba,
        passthrough_png: None,
    })
}

fn copy_gif_frame(destination: &mut [u8], width: u32, height: u32, frame: &gif::Frame<'_>) {
    let frame_width = u32::from(frame.width);
    let frame_height = u32::from(frame.height);
    let left = u32::from(frame.left);
    let top = u32::from(frame.top);
    for y in 0..frame_height {
        if top + y >= height {
            break;
        }
        for x in 0..frame_width {
            if left + x >= width {
                break;
            }
            let source = ((y * frame_width + x) * 4) as usize;
            let target = (((top + y) * width + left + x) * 4) as usize;
            if source + 4 <= frame.buffer.len() && target + 4 <= destination.len() {
                destination[target..target + 4].copy_from_slice(&frame.buffer[source..source + 4]);
            }
        }
    }
}

fn expand_to_rgba(bytes: &[u8], color: png::ColorType) -> Result<Vec<u8>, ImageError> {
    match color {
        png::ColorType::Rgba => Ok(bytes.to_vec()),
        png::ColorType::Rgb => Ok(expand_rgb(bytes)),
        png::ColorType::Grayscale => Ok(bytes
            .iter()
            .flat_map(|&value| [value, value, value, 255])
            .collect()),
        png::ColorType::GrayscaleAlpha => Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|pixel| [pixel[0], pixel[0], pixel[0], pixel[1]])
            .collect()),
        png::ColorType::Indexed => Err(ImageError::MalformedData(
            "PNG palette was not expanded".to_owned(),
        )),
    }
}

fn expand_rgb(bytes: &[u8]) -> Vec<u8> {
    bytes
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
        .collect()
}

fn apply_icc(profile: Option<&[u8]>, rgba: &mut Vec<u8>) -> Result<bool, ImageError> {
    let Some(profile) = profile else {
        return Ok(false);
    };
    let source = ColorProfile::new_from_slice(profile)
        .map_err(|error| ImageError::ColorProfile(error.to_string()))?;
    let target = ColorProfile::new_srgb();
    let transform = source
        .create_transform_8bit(
            Layout::Rgba,
            &target,
            Layout::Rgba,
            TransformOptions::default(),
        )
        .map_err(|error| ImageError::ColorProfile(error.to_string()))?;
    let mut converted = vec![0; rgba.len()];
    transform
        .transform(rgba, &mut converted)
        .map_err(|error| ImageError::ColorProfile(error.to_string()))?;
    *rgba = converted;
    Ok(true)
}

fn parse_exif_orientation(data: &[u8]) -> u8 {
    let data = data.strip_prefix(b"Exif\0\0").unwrap_or(data);
    if data.len() < 8 {
        return 1;
    }
    let little = match &data[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return 1,
    };
    let read_u16 = |bytes: &[u8]| {
        if little {
            u16::from_le_bytes([bytes[0], bytes[1]])
        } else {
            u16::from_be_bytes([bytes[0], bytes[1]])
        }
    };
    let read_u32 = |bytes: &[u8]| {
        if little {
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        } else {
            u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
        }
    };
    if read_u16(&data[2..4]) != 42 {
        return 1;
    }
    let offset = read_u32(&data[4..8]) as usize;
    if offset + 2 > data.len() {
        return 1;
    }
    let count = usize::from(read_u16(&data[offset..offset + 2]));
    for index in 0..count {
        let entry = offset + 2 + index * 12;
        if entry + 12 > data.len() {
            return 1;
        }
        if read_u16(&data[entry..entry + 2]) == 0x0112
            && read_u16(&data[entry + 2..entry + 4]) == 3
            && read_u32(&data[entry + 4..entry + 8]) >= 1
        {
            let value = read_u16(&data[entry + 8..entry + 10]) as u8;
            return if (1..=8).contains(&value) { value } else { 1 };
        }
    }
    1
}

fn apply_orientation(
    source: &[u8],
    source_width: u32,
    source_height: u32,
    orientation: u8,
) -> Result<(Vec<u8>, u32, u32), ImageError> {
    if orientation == 1 {
        return Ok((source.to_vec(), source_width, source_height));
    }
    let swap = (5..=8).contains(&orientation);
    let width = if swap { source_height } else { source_width };
    let height = if swap { source_width } else { source_height };
    let mut output = vec![0; checked_rgba_len(width, height)?];
    for dy in 0..height {
        for dx in 0..width {
            let (sx, sy) = match orientation {
                2 => (source_width - 1 - dx, dy),
                3 => (source_width - 1 - dx, source_height - 1 - dy),
                4 => (dx, source_height - 1 - dy),
                5 => (dy, dx),
                6 => (dy, source_height - 1 - dx),
                7 => (source_width - 1 - dy, source_height - 1 - dx),
                8 => (source_width - 1 - dy, dx),
                _ => return Ok((source.to_vec(), source_width, source_height)),
            };
            let source_offset = ((sy * source_width + sx) * 4) as usize;
            let target_offset = ((dy * width + dx) * 4) as usize;
            output[target_offset..target_offset + 4]
                .copy_from_slice(&source[source_offset..source_offset + 4]);
        }
    }
    Ok((output, width, height))
}

fn scale_bilinear(
    source: &[u8],
    source_width: u32,
    source_height: u32,
    crop: Crop,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ImageError> {
    let len = checked_rgba_len(width, height)?;
    if crop.width == 0
        || crop.height == 0
        || crop.x.saturating_add(crop.width) > source_width
        || crop.y.saturating_add(crop.height) > source_height
    {
        return Err(ImageError::DimensionLimit {
            width: crop.width,
            height: crop.height,
        });
    }
    let mut output = vec![0; len];
    for y in 0..height {
        let source_y = ((f64::from(y) + 0.5) * f64::from(crop.height) / f64::from(height) - 0.5)
            .clamp(0.0, f64::from(crop.height - 1));
        let y0 = source_y.floor() as u32;
        let y1 = (y0 + 1).min(crop.height - 1);
        let fy = source_y - f64::from(y0);
        for x in 0..width {
            let source_x = ((f64::from(x) + 0.5) * f64::from(crop.width) / f64::from(width) - 0.5)
                .clamp(0.0, f64::from(crop.width - 1));
            let x0 = source_x.floor() as u32;
            let x1 = (x0 + 1).min(crop.width - 1);
            let fx = source_x - f64::from(x0);
            let target = ((y * width + x) * 4) as usize;
            let samples = [
                pixel(source, source_width, crop.x + x0, crop.y + y0),
                pixel(source, source_width, crop.x + x1, crop.y + y0),
                pixel(source, source_width, crop.x + x0, crop.y + y1),
                pixel(source, source_width, crop.x + x1, crop.y + y1),
            ];
            for channel in 0..4 {
                let top = f64::from(samples[0][channel]) * (1.0 - fx)
                    + f64::from(samples[1][channel]) * fx;
                let bottom = f64::from(samples[2][channel]) * (1.0 - fx)
                    + f64::from(samples[3][channel]) * fx;
                output[target + channel] = (top * (1.0 - fy) + bottom * fy).round() as u8;
            }
        }
    }
    Ok(output)
}

fn pixel(source: &[u8], width: u32, x: u32, y: u32) -> &[u8] {
    let offset = ((y * width + x) * 4) as usize;
    &source[offset..offset + 4]
}

fn has_transparency(rgba: &[u8]) -> bool {
    rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] != 255)
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
