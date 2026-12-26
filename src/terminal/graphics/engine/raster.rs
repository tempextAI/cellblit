use std::fmt;

const MAX_RASTER_SIDE: u32 = 4096;

/// Caller-owned indexed raster: dimensions, an RGBA palette, and row-major palette indices.
///
/// Validated on construction and suitable for rendering to a SIXEL stream via
/// [`crate::terminal::graphics::Encoder::encode_indexed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedRaster {
    width: u32,
    height: u32,
    palette: Vec<[u8; 4]>,
    pixels: Vec<u8>,
}

impl IndexedRaster {
    /// Construct an indexed raster from dimensions, an RGBA palette, and
    /// row-major palette indices. Width and height must each be in `1..=4096`,
    /// the palette must have `1..=256` entries, the pixel buffer length must
    /// equal `width * height`, and every index must reference a palette entry.
    pub fn new(
        width: u32,
        height: u32,
        palette: Vec<[u8; 4]>,
        pixels: Vec<u8>,
    ) -> Result<Self, RasterError> {
        if width == 0 {
            return Err(RasterError::ZeroWidth);
        }
        if height == 0 {
            return Err(RasterError::ZeroHeight);
        }
        if width > MAX_RASTER_SIDE {
            return Err(RasterError::WidthTooLarge { width });
        }
        if height > MAX_RASTER_SIDE {
            return Err(RasterError::HeightTooLarge { height });
        }
        let palette_len = palette.len();
        if palette_len == 0 {
            return Err(RasterError::PaletteEmpty);
        }
        if palette_len > 256 {
            return Err(RasterError::PaletteTooLarge { len: palette_len });
        }
        // Width and height are validated <= 4096, so this cannot overflow.
        let expected = (width as usize) * (height as usize);
        if pixels.len() != expected {
            return Err(RasterError::PixelCountMismatch {
                expected,
                actual: pixels.len(),
            });
        }
        for &index in &pixels {
            if index as usize >= palette_len {
                return Err(RasterError::IndexOutOfRange { index, palette_len });
            }
        }
        Ok(Self {
            width,
            height,
            palette,
            pixels,
        })
    }

    /// Raster width in pixels.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Raster height in pixels.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// RGBA palette entries as `[red, green, blue, alpha]` triples.
    #[must_use]
    pub fn palette(&self) -> &[[u8; 4]] {
        &self.palette
    }

    /// Row-major palette indices, top row first.
    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    /// Straight, non-premultiplied, top-row-first RGBA8 bytes. Each used pixel
    /// emits its palette entry verbatim, so partial-alpha entries are preserved
    /// here even though SIXEL encoding rejects them.
    #[must_use]
    pub fn rgba_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels.len() * 4);
        for &index in &self.pixels {
            let [red, green, blue, alpha] = self.palette[index as usize];
            out.push(red);
            out.push(green);
            out.push(blue);
            out.push(alpha);
        }
        out
    }

    /// Whether every used palette entry is fully opaque. Unused entries are
    /// ignored, so a half-alpha entry that no pixel references does not make
    /// the raster non-opaque.
    #[must_use]
    pub fn is_opaque(&self) -> bool {
        let mut used = vec![false; self.palette.len()];
        for &index in &self.pixels {
            used[index as usize] = true;
        }
        for (entry_index, is_used) in used.iter().enumerate() {
            if *is_used && self.palette[entry_index][3] != 255 {
                return false;
            }
        }
        true
    }
}

/// Indexed raster construction failure.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RasterError {
    /// Width is zero.
    ZeroWidth,
    /// Height is zero.
    ZeroHeight,
    /// Width exceeds the per-side ceiling.
    WidthTooLarge {
        /// Offending width.
        width: u32,
    },
    /// Height exceeds the per-side ceiling.
    HeightTooLarge {
        /// Offending height.
        height: u32,
    },
    /// Palette has no entries.
    PaletteEmpty,
    /// Palette exceeds 256 entries.
    PaletteTooLarge {
        /// Offending length.
        len: usize,
    },
    /// Pixel buffer length does not equal `width * height`.
    PixelCountMismatch {
        /// Expected length.
        expected: usize,
        /// Actual length.
        actual: usize,
    },
    /// A pixel index does not reference a palette entry.
    IndexOutOfRange {
        /// Offending index.
        index: u8,
        /// Palette length.
        palette_len: usize,
    },
}

impl fmt::Display for RasterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroWidth => f.write_str("indexed raster width must be non-zero"),
            Self::ZeroHeight => f.write_str("indexed raster height must be non-zero"),
            Self::WidthTooLarge { width } => {
                write!(f, "indexed raster width {width} exceeds {MAX_RASTER_SIDE}")
            }
            Self::HeightTooLarge { height } => {
                write!(
                    f,
                    "indexed raster height {height} exceeds {MAX_RASTER_SIDE}"
                )
            }
            Self::PaletteEmpty => f.write_str("indexed raster palette must be non-empty"),
            Self::PaletteTooLarge { len } => {
                write!(f, "indexed raster palette of {len} entries exceeds 256")
            }
            Self::PixelCountMismatch { expected, actual } => {
                write!(
                    f,
                    "indexed raster pixel count {actual} does not equal width*height ({expected})"
                )
            }
            Self::IndexOutOfRange { index, palette_len } => write!(
                f,
                "indexed raster pixel index {index} is out of range for palette length {palette_len}"
            ),
        }
    }
}

impl std::error::Error for RasterError {}
