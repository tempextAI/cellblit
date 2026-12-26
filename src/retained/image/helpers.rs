use super::options::CellRect;
use crate::image::Crop;
use crate::retained::base::SidebandPass;
use crate::terminal::graphics::SourceRect;

use super::options::{ImageFit, ImageRenderableError};

use crate::terminal::graphics::ImageId;

pub(super) fn fitted_size(
    fit: ImageFit,
    target_width: u32,
    target_height: u32,
    cell_aspect_ratio: f64,
    source_width: u32,
    source_height: u32,
) -> (u32, u32) {
    if source_width == 0
        || source_height == 0
        || target_width == 0
        || target_height == 0
        || !cell_aspect_ratio.is_finite()
        || cell_aspect_ratio <= 0.0
    {
        return (0, 0);
    }
    if fit == ImageFit::Fill {
        return (target_width, target_height);
    }
    let display_aspect = f64::from(source_width) / f64::from(source_height) * cell_aspect_ratio;
    let width_scale = f64::from(target_width) / display_aspect;
    let height_scale = f64::from(target_height);
    let scale = if fit == ImageFit::Fit {
        width_scale.min(height_scale)
    } else {
        width_scale.max(height_scale)
    };
    (
        (display_aspect * scale).round().max(1.0) as u32,
        scale.round().max(1.0) as u32,
    )
}

/// Encode RGBA8 pixels as a PNG for a Kitty transfer without a placement,
/// which takes PNG only.
pub(super) fn encode_rgba_png(
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<Vec<u8>, ImageRenderableError> {
    let failed = |error: png::EncodingError| ImageRenderableError::PngEncode(error.to_string());
    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(failed)?;
    writer.write_image_data(rgba).map_err(failed)?;
    writer.finish().map_err(failed)?;
    Ok(png)
}

/// The `width` by `height` pixels at (`x`, `y`) of an RGBA raster that is
/// `raster_width` pixels wide, row by row. Rows past the raster's end are
/// left out.
pub(super) fn crop_rgba(
    rgba: &[u8],
    raster_width: u32,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    let stride = raster_width as usize * 4;
    let row_bytes = width as usize * 4;
    let mut cropped = Vec::with_capacity(row_bytes * height as usize);
    for row in y..y.saturating_add(height) {
        let start = row as usize * stride + x as usize * 4;
        if let Some(line) = rgba.get(start..start + row_bytes) {
            cropped.extend_from_slice(line);
        }
    }
    cropped
}

pub(super) fn allocate_image_id() -> ImageId {
    crate::terminal::graphics::allocate_kitty_image_id()
}

/// Displayed pixel size of an image in `rect` for placement-size retry
/// (GH #51 / upstream PR #1896), clamped to not upscale beyond `(source_w, source_h)`.
pub(super) fn placement_pixel_size(
    rect: CellRect,
    pass: SidebandPass<'_>,
    source_w: u32,
    source_h: u32,
    fit: ImageFit,
) -> (u32, u32) {
    let (cell_w, cell_h) = pass.cell_pixel_size.unwrap_or((8, 16));
    let box_w = rect.width.saturating_mul(cell_w).max(1);
    let box_h = rect.height.saturating_mul(cell_h).max(1);
    let (target_w, target_h) = if fit == ImageFit::Fit {
        let scale_w = f64::from(box_w) / f64::from(source_w.max(1));
        let scale_h = f64::from(box_h) / f64::from(source_h.max(1));
        let scale = scale_w.min(scale_h).min(1.0);
        (
            (f64::from(source_w) * scale).round().max(1.0) as u32,
            (f64::from(source_h) * scale).round().max(1.0) as u32,
        )
    } else {
        (box_w.min(source_w.max(1)), box_h.min(source_h.max(1)))
    };
    (
        target_w.clamp(1, source_w.max(1)),
        target_h.clamp(1, source_h.max(1)),
    )
}

/// Map `crop` from original source pixel coordinates `original` into the
/// pixel coordinates of a proportionally scaled Kitty upload `uploaded` (GH #86).
pub(super) fn scale_source_rect(
    crop: Crop,
    original: (u32, u32),
    uploaded: (u32, u32),
) -> Option<SourceRect> {
    if uploaded == original {
        return SourceRect::new(crop.x, crop.y, crop.width, crop.height).ok();
    }
    let (orig_w, orig_h) = (original.0.max(1), original.1.max(1));
    let (up_w, up_h) = (uploaded.0.max(1), uploaded.1.max(1));
    let x = u32::try_from(u64::from(crop.x) * u64::from(up_w) / u64::from(orig_w))
        .unwrap_or(0)
        .min(up_w.saturating_sub(1));
    let y = u32::try_from(u64::from(crop.y) * u64::from(up_h) / u64::from(orig_h))
        .unwrap_or(0)
        .min(up_h.saturating_sub(1));
    let width = u32::try_from(u64::from(crop.width) * u64::from(up_w) / u64::from(orig_w))
        .unwrap_or(up_w)
        .max(1)
        .min(up_w.saturating_sub(x));
    let height = u32::try_from(u64::from(crop.height) * u64::from(up_h) / u64::from(orig_h))
        .unwrap_or(up_h)
        .max(1)
        .min(up_h.saturating_sub(y));
    SourceRect::new(x, y, width, height).ok()
}
