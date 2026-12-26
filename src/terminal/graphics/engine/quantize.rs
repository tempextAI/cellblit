//! Deterministic pure-CPU conversion from top-row-first straight RGBA8 pixel
//! buffers to [`IndexedRaster`].
//!
//! This is the canonical reference converter required by `gl-xi7c6o.2` (see
//! quantizer precision limits). Any future GPU
//! palette path is non-canonical: bytes that enter SIXEL or another
//! deterministic artifact must match this CPU reference exactly.
//!
//! Pinned contract:
//!
//! - Input is straight (non-premultiplied) RGBA8, top row first. Dimensions,
//!   buffer length (`width * height * 4`, checked), and the palette limit are
//!   validated before any significant allocation.
//! - [`AlphaPolicy::BinaryTransparency`] accepts only alpha 0 and 255. When at
//!   least one transparent pixel exists, palette index 0 is the reserved
//!   transparent entry `[0, 0, 0, 0]`; every transparent pixel maps to it
//!   regardless of its RGB bytes, and opaque entries start at index 1.
//! - [`AlphaPolicy::CompositeOpaque`] composites every pixel over the
//!   caller-owned background with one pinned integer rule per channel:
//!   `v = (a*c + (255 - a)*b + 127) / 255` (round to nearest; an exact half
//!   cannot occur with integer operands).
//! - When the number of distinct opaque colors fits the available slots, those
//!   colors are preserved exactly in ascending RGB order. Otherwise a fixed
//!   5-bit-per-channel histogram (32^3 cells, independent of the distinct
//!   color count) feeds a deterministic weighted median split. No map
//!   proportional to the 24-bit color space or to the distinct color count is
//!   ever allocated.
//! - Palette entries are ordered by `(red, green, blue, split lineage id)`.
//!   The palette is global to the complete input raster for this invocation;
//!   this converter does not construct independent tile palettes.
//!   Box selection prefers the largest total weight, ties broken by lowest
//!   lineage id. The split channel is the widest 5-bit channel range, ties
//!   broken in fixed red, green, blue order. The split point is the first bin
//!   (in channel order, then bin index) whose cumulative weight reaches
//!   `ceil(total / 2)`, clamped so both sides stay non-empty. Entry colors are
//!   per-channel weighted means with `(sum + count / 2) / count` (round to
//!   nearest, exact halves up).
//! - Pixel assignment uses integer squared sRGB-byte distance
//!   `dr*dr + dg*dg + db*db`; equal distances resolve to the lowest palette
//!   index.
//! - No dithering in v1. Error metrics are integers; there is no
//!   floating-point canonical state anywhere in the conversion.

use std::collections::{BTreeSet, HashMap};
use std::fmt;

use super::{IndexedRaster, RasterError};

/// Per-side pixel dimension ceiling, matching [`IndexedRaster`].
const MAX_SIDE: u32 = 4096;
/// Fixed histogram cells; independent of the input's distinct color count.
const HIST_BINS: usize = 32 * 32 * 32;
/// Maximum nearest-palette comparisons for one conversion.
///
/// This equals four full 4096-by-4096 raster passes and bounds the reference
/// path's worst-case CPU work independently of the encoded-output ceiling.
pub const MAX_DISTANCE_EVALUATIONS: u64 = 1 << 26;

/// Most distinct colours whose nearest palette entry pass 2 remembers. A
/// colour seen after the table is full is still matched, by a full scan.
const NEAREST_MEMO_LIMIT: usize = 1 << 16;

/// How source alpha is handled during conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlphaPolicy {
    /// Only fully transparent (alpha 0) and fully opaque (alpha 255) pixels
    /// are accepted; any alpha in `1..=254` fails with
    /// [`QuantizeError::PartialAlpha`] naming the first offending pixel in
    /// row-major order. When at least one transparent pixel exists, palette
    /// index 0 is the reserved transparent entry `[0, 0, 0, 0]`, leaving
    /// `palette_limit - 1` opaque slots.
    BinaryTransparency,
    /// Every pixel is composited over the caller-owned opaque background and
    /// the output is fully opaque. Per channel, with source byte `c`, alpha
    /// `a`, and background byte `b`:
    ///
    /// ```text
    /// v = (a*c + (255 - a)*b + 127) / 255
    /// ```
    ///
    /// in integer arithmetic. This is the single pinned compositing rule.
    CompositeOpaque {
        /// Caller-owned opaque background RGB.
        background: [u8; 3],
    },
}

/// Conversion policy: alpha handling plus the palette entry budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuantizePolicy {
    /// Alpha handling rule.
    pub alpha: AlphaPolicy,
    /// Maximum palette entries, `1..=256`. Under
    /// [`AlphaPolicy::BinaryTransparency`] with transparent input pixels this
    /// budget includes the reserved transparent entry.
    pub palette_limit: usize,
}

/// Integer quantization error in the pinned squared sRGB-byte distance `dr*dr + dg*dg + db*db`.
///
/// Under [`AlphaPolicy::CompositeOpaque`] the error is measured against the
/// composited source color. Preserved transparent pixels are exact and
/// contribute zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuantizeMetrics {
    /// Largest per-pixel squared error.
    pub max_squared_error: u32,
    /// Sum of per-pixel squared errors.
    pub total_squared_error: u64,
    /// Number of pixels measured (`width * height`).
    pub pixel_count: u64,
}

impl QuantizeMetrics {
    /// Integer mean squared error (`total / pixel_count`, truncated). A
    /// zero-pixel metric (never produced by [`quantize_rgba8`]) reports 0.
    #[must_use]
    pub const fn mean_squared_error(&self) -> u64 {
        match self.total_squared_error.checked_div(self.pixel_count) {
            Some(mean) => mean,
            None => 0,
        }
    }
}

/// Conversion result: the validated indexed raster plus its error metrics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuantizedRaster {
    /// Indexed raster ready for [`crate::terminal::graphics::Encoder::encode_indexed`].
    pub raster: IndexedRaster,
    /// Integer error metrics for the conversion.
    pub metrics: QuantizeMetrics,
}

/// RGBA8 to indexed conversion failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuantizeError {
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
    /// Buffer length does not equal `width * height * 4`.
    PixelDataLengthMismatch {
        /// Expected byte length.
        expected: usize,
        /// Actual byte length.
        actual: usize,
    },
    /// Palette limit is zero.
    PaletteLimitZero,
    /// Palette limit exceeds 256.
    PaletteLimitTooLarge {
        /// Offending limit.
        limit: usize,
    },
    /// [`AlphaPolicy::BinaryTransparency`] saw alpha in `1..=254`.
    PartialAlpha {
        /// First offending pixel in row-major order.
        pixel: usize,
        /// Offending alpha value.
        alpha: u8,
    },
    /// Transparent pixels reserve the only palette slot the limit allows, so
    /// no opaque slot remains for the opaque pixels that are present.
    NoOpaquePaletteSlot,
    /// Nearest-palette assignment would exceed the fixed CPU work ceiling.
    WorkLimitExceeded {
        /// Comparisons required by this raster and palette.
        evaluations: u64,
        /// Fixed comparison ceiling.
        limit: u64,
    },
    /// Internal invariant: an exact-palette source color was not retained.
    ExactColorMissing {
        /// Source RGB that was absent from the exact palette.
        color: [u8; 3],
    },
    /// Internal invariant: the produced raster failed validation.
    Raster(RasterError),
}

impl fmt::Display for QuantizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroWidth => f.write_str("quantizer width must be non-zero"),
            Self::ZeroHeight => f.write_str("quantizer height must be non-zero"),
            Self::WidthTooLarge { width } => {
                write!(f, "quantizer width {width} exceeds {MAX_SIDE}")
            }
            Self::HeightTooLarge { height } => {
                write!(f, "quantizer height {height} exceeds {MAX_SIDE}")
            }
            Self::PixelDataLengthMismatch { expected, actual } => write!(
                f,
                "RGBA8 buffer of {actual} bytes does not equal width*height*4 ({expected})"
            ),
            Self::PaletteLimitZero => f.write_str("quantizer palette limit must be non-zero"),
            Self::PaletteLimitTooLarge { limit } => {
                write!(f, "quantizer palette limit {limit} exceeds 256")
            }
            Self::PartialAlpha { pixel, alpha } => write!(
                f,
                "binary transparency rejects partial alpha {alpha} at pixel {pixel}"
            ),
            Self::NoOpaquePaletteSlot => f.write_str(
                "reserved transparent entry leaves no palette slot for the opaque pixels present",
            ),
            Self::WorkLimitExceeded { evaluations, limit } => write!(
                f,
                "quantizer needs {evaluations} palette comparisons, exceeding the {limit} work ceiling"
            ),
            Self::ExactColorMissing { color } => {
                write!(f, "exact quantizer palette is missing source RGB {color:?}")
            }
            Self::Raster(error) => write!(f, "produced indexed raster is invalid: {error}"),
        }
    }
}

impl std::error::Error for QuantizeError {}

/// Convert a top-row-first straight RGBA8 buffer into an indexed raster under `policy`.
///
/// All dimension, length, and palette-limit validation happens before any
/// significant allocation. Output is a pure function of the input bytes and
/// the policy: repeated runs and any candidate collection order produce
/// byte-identical palettes and indices.
pub fn quantize_rgba8(
    width: u32,
    height: u32,
    rgba: &[u8],
    policy: QuantizePolicy,
) -> Result<QuantizedRaster, QuantizeError> {
    quantize_impl(width, height, rgba, policy, false)
}

fn quantize_impl(
    width: u32,
    height: u32,
    rgba: &[u8],
    policy: QuantizePolicy,
    reverse_candidates: bool,
) -> Result<QuantizedRaster, QuantizeError> {
    // Every bound is validated before any significant allocation.
    if width == 0 {
        return Err(QuantizeError::ZeroWidth);
    }
    if height == 0 {
        return Err(QuantizeError::ZeroHeight);
    }
    if width > MAX_SIDE {
        return Err(QuantizeError::WidthTooLarge { width });
    }
    if height > MAX_SIDE {
        return Err(QuantizeError::HeightTooLarge { height });
    }
    if policy.palette_limit == 0 {
        return Err(QuantizeError::PaletteLimitZero);
    }
    if policy.palette_limit > 256 {
        return Err(QuantizeError::PaletteLimitTooLarge {
            limit: policy.palette_limit,
        });
    }
    // width and height are each <= 4096, so these products cannot overflow.
    let pixel_count = (width as usize) * (height as usize);
    let expected = pixel_count * 4;
    if rgba.len() != expected {
        return Err(QuantizeError::PixelDataLengthMismatch {
            expected,
            actual: rgba.len(),
        });
    }

    // Pass 1: fixed-memory 5-bit-per-channel histogram. The histogram holds
    // per-bin pixel counts and per-channel sums (for weighted means); its
    // size never depends on the number of distinct 24-bit input colors.
    let mut counts = vec![0u64; HIST_BINS];
    let mut sum_r = vec![0u64; HIST_BINS];
    let mut sum_g = vec![0u64; HIST_BINS];
    let mut sum_b = vec![0u64; HIST_BINS];
    let mut has_transparent = false;
    let mut opaque_count = 0usize;

    for (pixel, chunk) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let Some(color) = resolve_color(chunk.as_slice(), policy.alpha, pixel)? else {
            has_transparent = true;
            continue;
        };
        opaque_count += 1;
        let bin = bin_index(color);
        counts[bin] += 1;
        sum_r[bin] += u64::from(color[0]);
        sum_g[bin] += u64::from(color[1]);
        sum_b[bin] += u64::from(color[2]);
    }

    let transparent_reserved =
        matches!(policy.alpha, AlphaPolicy::BinaryTransparency) && has_transparent;
    let opaque_slots = policy.palette_limit - usize::from(transparent_reserved);
    if opaque_count > 0 && opaque_slots == 0 {
        return Err(QuantizeError::NoOpaquePaletteSlot);
    }

    // Nonempty histogram bins in ascending index order. `reverse_candidates`
    // is exercised by tests: the ascending sort below is the stabilization
    // that makes the collection order irrelevant.
    let mut bins: Vec<u32> = (0..HIST_BINS as u32)
        .filter(|&bin| counts[bin as usize] > 0)
        .collect();
    if reverse_candidates {
        bins.reverse();
    }
    bins.sort_unstable();

    // Palette entries as (RGB, split lineage id). The lineage id is the final
    // ordering tiebreak so equal means from different boxes order stably.
    let mut entries: Vec<([u8; 3], u64)> = Vec::new();
    let mut exact_palette = false;
    if opaque_count > 0 {
        if bins.len() <= opaque_slots {
            // Candidate exact path: the bin count fits the slots, so the
            // distinct color count might. Retain at most one more color than
            // the slot budget, so exact-path discovery stays fixed-memory.
            let mut colors = BTreeSet::new();
            for (pixel, chunk) in rgba.as_chunks::<4>().0.iter().enumerate() {
                let Some(color) = resolve_color(chunk.as_slice(), policy.alpha, pixel)? else {
                    continue;
                };
                colors.insert(pack_color(color));
                if colors.len() > opaque_slots {
                    break;
                }
            }
            if colors.len() <= opaque_slots {
                let mut candidates: Vec<u32> = colors.into_iter().collect();
                if reverse_candidates {
                    candidates.reverse();
                }
                candidates.sort_unstable();
                entries = candidates
                    .into_iter()
                    .enumerate()
                    .map(|(index, packed)| (unpack_color(packed), index as u64))
                    .collect();
                exact_palette = true;
            }
        }
        if !exact_palette {
            entries = median_cut(&counts, &sum_r, &sum_g, &sum_b, &bins, opaque_slots);
        }
        entries.sort_by_key(|&(color, id)| (pack_color(color), id));
    }

    let distance_evaluations = (pixel_count as u64) * (entries.len() as u64);
    if !exact_palette && distance_evaluations > MAX_DISTANCE_EVALUATIONS {
        return Err(QuantizeError::WorkLimitExceeded {
            evaluations: distance_evaluations,
            limit: MAX_DISTANCE_EVALUATIONS,
        });
    }

    // Pass 2: assign each pixel its nearest entry in integer squared sRGB-byte
    // distance; equal distances resolve to the lowest palette index because
    // entries are scanned in ascending order with a strict comparison. The
    // nearest entry depends only on the exact colour, so the scan runs once
    // per distinct colour, up to NEAREST_MEMO_LIMIT colours (gl-yerpv6.60).
    let opaque_base = usize::from(transparent_reserved);
    let mut pixels = vec![0u8; pixel_count];
    let mut max_squared_error = 0u32;
    let mut total_squared_error = 0u64;
    let mut nearest: HashMap<u32, (usize, u32)> = HashMap::new();

    for (pixel, chunk) in rgba.as_chunks::<4>().0.iter().enumerate() {
        let Some(color) = resolve_color(chunk.as_slice(), policy.alpha, pixel)? else {
            // Reserved transparent index 0; exact by construction.
            continue;
        };
        let (best, best_error) = if exact_palette {
            let packed = pack_color(color);
            let index = entries
                .binary_search_by_key(&packed, |&(entry, _)| pack_color(entry))
                .map_err(|_| QuantizeError::ExactColorMissing { color })?;
            (index, 0)
        } else {
            let packed = pack_color(color);
            if let Some(&found) = nearest.get(&packed) {
                found
            } else {
                let found = nearest_entry(color, &entries);
                if nearest.len() < NEAREST_MEMO_LIMIT {
                    nearest.insert(packed, found);
                }
                found
            }
        };
        pixels[pixel] = (opaque_base + best) as u8;
        max_squared_error = max_squared_error.max(best_error);
        total_squared_error += u64::from(best_error);
    }

    let mut palette = Vec::with_capacity(opaque_base + entries.len());
    if transparent_reserved {
        palette.push([0, 0, 0, 0]);
    }
    for &(color, _) in &entries {
        palette.push([color[0], color[1], color[2], 255]);
    }

    let raster =
        IndexedRaster::new(width, height, palette, pixels).map_err(QuantizeError::Raster)?;
    Ok(QuantizedRaster {
        raster,
        metrics: QuantizeMetrics {
            max_squared_error,
            total_squared_error,
            pixel_count: pixel_count as u64,
        },
    })
}

/// Resolve one pixel to its opaque conversion color, or `None` for a
/// transparent pixel under [`AlphaPolicy::BinaryTransparency`].
fn resolve_color(
    chunk: &[u8],
    policy: AlphaPolicy,
    pixel: usize,
) -> Result<Option<[u8; 3]>, QuantizeError> {
    let [red, green, blue, alpha] = [chunk[0], chunk[1], chunk[2], chunk[3]];
    match policy {
        AlphaPolicy::BinaryTransparency => match alpha {
            0 => Ok(None),
            255 => Ok(Some([red, green, blue])),
            alpha => Err(QuantizeError::PartialAlpha { pixel, alpha }),
        },
        AlphaPolicy::CompositeOpaque { background } => Ok(Some([
            composite_channel(red, alpha, background[0]),
            composite_channel(green, alpha, background[1]),
            composite_channel(blue, alpha, background[2]),
        ])),
    }
}

/// The single pinned compositing rule: `(a*c + (255-a)*b + 127) / 255` in
/// integer arithmetic (round to nearest; an exact half cannot occur).
fn composite_channel(color: u8, alpha: u8, background: u8) -> u8 {
    // Maximum is 255*255 + 255*255 + 127 = 130177, which fits u32.
    ((u32::from(alpha) * u32::from(color) + u32::from(255 - alpha) * u32::from(background) + 127)
        / 255) as u8
}

/// Histogram bin for a color: the 5 most-significant bits per channel.
const fn bin_index(color: [u8; 3]) -> usize {
    (((color[0] as usize) >> 3) << 10)
        | (((color[1] as usize) >> 3) << 5)
        | ((color[2] as usize) >> 3)
}

/// 5-bit channel value of a histogram bin.
const fn channel_value(bin: u32, channel: usize) -> u32 {
    match channel {
        0 => (bin >> 10) & 31,
        1 => (bin >> 5) & 31,
        _ => bin & 31,
    }
}

/// Pack RGB into a sortable integer (ascending pack order == ascending RGB).
const fn pack_color(color: [u8; 3]) -> u32 {
    ((color[0] as u32) << 16) | ((color[1] as u32) << 8) | color[2] as u32
}

const fn unpack_color(packed: u32) -> [u8; 3] {
    [(packed >> 16) as u8, (packed >> 8) as u8, packed as u8]
}

/// Integer squared sRGB-byte distance. Maximum is 3 * 255^2 = 195075.
/// The index of the entry nearest `color` and its squared distance; the
/// lowest index wins a tie.
fn nearest_entry(color: [u8; 3], entries: &[([u8; 3], u64)]) -> (usize, u32) {
    let mut best = 0usize;
    let mut best_error = u32::MAX;
    for (index, &(entry, _)) in entries.iter().enumerate() {
        let error = squared_distance(color, entry);
        if error < best_error {
            best_error = error;
            best = index;
        }
    }
    (best, best_error)
}

fn squared_distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    let channel = |x: u8, y: u8| {
        let delta = i32::from(x) - i32::from(y);
        (delta * delta) as u32
    };
    channel(a[0], b[0]) + channel(a[1], b[1]) + channel(a[2], b[2])
}

/// One median-split box: a set of histogram bins, their total pixel weight,
/// and a lineage id recording creation order for stable tie-breaking.
struct PaletteBox {
    bins: Vec<u32>,
    weight: u64,
    id: u64,
}

/// Deterministic stable weighted median splitting over the fixed histogram.
/// Starts from one box holding every nonempty bin and repeatedly splits the
/// heaviest splittable box until `opaque_slots` boxes exist or no box can
/// split further. Every choice is a function of the histogram alone, never of
/// candidate collection order.
fn median_cut(
    counts: &[u64],
    sum_r: &[u64],
    sum_g: &[u64],
    sum_b: &[u64],
    bins: &[u32],
    opaque_slots: usize,
) -> Vec<([u8; 3], u64)> {
    let total_weight = |box_bins: &[u32]| {
        box_bins
            .iter()
            .map(|&bin| counts[bin as usize])
            .sum::<u64>()
    };

    let mut boxes = vec![PaletteBox {
        bins: bins.to_vec(),
        weight: total_weight(bins),
        id: 0,
    }];
    let mut next_id = 1u64;

    while boxes.len() < opaque_slots {
        // Heaviest splittable box; weight ties resolve to the lowest lineage id.
        let Some(split_at) = boxes
            .iter()
            .enumerate()
            .filter(|(_, candidate)| candidate.bins.len() > 1)
            .max_by(|(_, a), (_, b)| a.weight.cmp(&b.weight).then_with(|| b.id.cmp(&a.id)))
            .map(|(index, _)| index)
        else {
            break;
        };

        let candidate = boxes.remove(split_at);
        let channel = widest_channel(&candidate.bins);
        let mut ordered = candidate.bins;
        ordered.sort_by_key(|&bin| (channel_value(bin, channel), bin));

        // Split before the first bin whose cumulative weight reaches
        // ceil(total / 2), clamped so both sides stay non-empty.
        let total = candidate.weight;
        let half = total.div_ceil(2);
        let mut cumulative = 0u64;
        let mut split = ordered.len() - 1;
        for (index, &bin) in ordered.iter().enumerate() {
            cumulative += counts[bin as usize];
            if cumulative >= half {
                split = index;
                break;
            }
        }
        let split = split.clamp(1, ordered.len() - 1);

        let right_bins = ordered.split_off(split);
        let left_weight = total_weight(&ordered);
        let right_weight = total - left_weight;
        boxes.push(PaletteBox {
            bins: ordered,
            weight: left_weight,
            id: candidate.id,
        });
        boxes.push(PaletteBox {
            bins: right_bins,
            weight: right_weight,
            id: next_id,
        });
        next_id += 1;
    }

    boxes
        .iter()
        .map(|palette_box| {
            let mut count = 0u64;
            let mut red = 0u64;
            let mut green = 0u64;
            let mut blue = 0u64;
            for &bin in &palette_box.bins {
                let index = bin as usize;
                count += counts[index];
                red += sum_r[index];
                green += sum_g[index];
                blue += sum_b[index];
            }
            (mean_color(red, green, blue, count), palette_box.id)
        })
        .collect()
}

/// Widest 5-bit channel range across a box's bins; ties resolve in fixed red,
/// green, blue order. Distinct bins always differ in some channel, so a box
/// with more than one bin always has a positive range somewhere.
fn widest_channel(bins: &[u32]) -> usize {
    let mut best_channel = 0usize;
    let mut best_range = 0u32;
    for channel in 0..3 {
        let mut min = u32::MAX;
        let mut max = 0u32;
        for &bin in bins {
            let value = channel_value(bin, channel);
            min = min.min(value);
            max = max.max(value);
        }
        let range = max - min;
        if range > best_range {
            best_range = range;
            best_channel = channel;
        }
    }
    best_channel
}

/// Per-channel weighted mean with `(sum + count / 2) / count` (round to
/// nearest, exact halves up). Every box has count >= 1. The result is at most
/// 255 because sum <= 255 * count.
fn mean_color(sum_r: u64, sum_g: u64, sum_b: u64, count: u64) -> [u8; 3] {
    let mean = |sum: u64| ((sum + count / 2) / count) as u8;
    [mean(sum_r), mean(sum_g), mean(sum_b)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgba(pixels: &[[u8; 4]]) -> Vec<u8> {
        let mut buffer = Vec::with_capacity(pixels.len() * 4);
        for pixel in pixels {
            buffer.extend_from_slice(pixel);
        }
        buffer
    }

    #[test]
    fn candidate_collection_order_never_changes_output() -> Result<(), Box<dyn std::error::Error>> {
        let policy = QuantizePolicy {
            alpha: AlphaPolicy::BinaryTransparency,
            palette_limit: 64,
        };

        // Median-split path: more histogram bins than palette slots.
        let mut pixels = Vec::with_capacity(300);
        for index in 0..300u32 {
            pixels.push([
                (((index >> 10) & 31) << 3) as u8,
                (((index >> 5) & 31) << 3) as u8,
                ((index & 31) << 3) as u8,
                255,
            ]);
        }
        let buffer = rgba(&pixels);
        let forward = quantize_impl(20, 15, &buffer, policy, false)?;
        let reversed = quantize_impl(20, 15, &buffer, policy, true)?;
        assert_eq!(forward, reversed);

        // Exact path: candidate order changes before the stabilization sort.
        pixels.truncate(32);
        let buffer = rgba(&pixels);
        let exact_policy = QuantizePolicy {
            alpha: AlphaPolicy::BinaryTransparency,
            palette_limit: 32,
        };
        let forward = quantize_impl(32, 1, &buffer, exact_policy, false)?;
        let reversed = quantize_impl(32, 1, &buffer, exact_policy, true)?;
        assert_eq!(forward, reversed);
        assert_eq!(forward.metrics.total_squared_error, 0);
        Ok(())
    }
}
