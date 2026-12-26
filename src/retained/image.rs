//! Retained image rendering with Kitty, Sixel, and quadrant-block output.

mod helpers;
mod options;
mod rendering;
mod sideband;
mod state;

pub use options::{
    ImageCrop, ImageErrorCallback, ImageFit, ImageLoadCallback, ImageProtocol,
    ImageRenderCacheStats, ImageRenderable, ImageRenderableError, ImageRenderableOptions,
    ImageRenderableSource, resolve_image_protocol,
};

#[cfg(test)]
mod tests;
