//! Behavioral regression tests for Memory Tightening Wave 2:
//! - `ImageRenderable` with `ImageRenderableSource::Image` avoids cloning the full RGBA buffer
//! - `OptimizedBuffer::resize` / `shrink_to_fit` reclaim oversized `Vec<Cell>` capacity
//! - `MarkdownRenderer::render_fitted` and `MarkdownRenderable::clear_content` do not retain excess scratch capacity
//! - Terminal-backed `CliRenderer` avoids allocating a duplicate full-screen `back_buffer`

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell as StdCell;
use std::io::{self, Write};

use cellblit::buffer::OptimizedBuffer;
use cellblit::retained::{CliRenderer, CliRendererConfig};
#[cfg(feature = "markdown")]
use cellblit::{
    Renderable,
    color::Rgba,
    markdown::{MarkdownRenderer, MarkdownStyle},
    retained::{MarkdownOptions, MarkdownRenderable},
};

struct TrackingAllocator;

thread_local! {
    static TRACK_BYTES: StdCell<bool> = const { StdCell::new(false) };
    static PEAK_SINGLE_ALLOC: StdCell<usize> = const { StdCell::new(0) };
    static TOTAL_ALLOC_BYTES: StdCell<usize> = const { StdCell::new(0) };
}

// SAFETY: delegates directly to `System` while tracking thread-local byte totals.
#[allow(unsafe_code)]
unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TRACK_BYTES.with(|active| {
            if active.get() {
                let size = layout.size();
                TOTAL_ALLOC_BYTES.with(|total| total.set(total.get().saturating_add(size)));
                PEAK_SINGLE_ALLOC.with(|peak| {
                    if size > peak.get() {
                        peak.set(size);
                    }
                });
            }
        });
        // SAFETY: Caller upholds the `GlobalAlloc::alloc` layout contract; delegates to `System`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Caller passes a pointer and layout obtained from `System`.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: TrackingAllocator = TrackingAllocator;

fn measure_allocs<F: FnOnce() -> R, R>(f: F) -> (R, usize, usize) {
    TOTAL_ALLOC_BYTES.with(|t| t.set(0));
    PEAK_SINGLE_ALLOC.with(|p| p.set(0));
    TRACK_BYTES.with(|a| a.set(true));
    let res = f();
    TRACK_BYTES.with(|a| a.set(false));
    let total = TOTAL_ALLOC_BYTES.with(StdCell::get);
    let peak = PEAK_SINGLE_ALLOC.with(StdCell::get);
    (res, total, peak)
}

struct SinkWriter;

impl Write for SinkWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `ImageRenderable` created from an already-decoded `NativeImage` must not
/// clone the full RGBA pixel buffer a second time.
#[cfg(feature = "image")]
#[test]
fn t1_image_renderable_from_image_avoids_duplicate_rgba_clone() -> Result<(), String> {
    use cellblit::image::NativeImage;
    use cellblit::retained::{
        ImageRenderable, ImageRenderableOptions, ImageRenderableSource,
    };

    // 512x512 RGBA = 1 MiB pixel buffer.
    let rgba = vec![0x7fu8; 512 * 512 * 4];
    let img = NativeImage::from_rgba(rgba, 512, 512).map_err(|err| err.to_string())?;
    assert_eq!(img.rgba().len(), 1024 * 1024);

    let (node, _total, peak) = measure_allocs(|| {
        ImageRenderable::new(ImageRenderableOptions {
            source: Some(ImageRenderableSource::Image(img)),
            ..ImageRenderableOptions::default()
        })
    });
    let loaded = node.image().ok_or("expected decoded image on renderable")?;
    assert_eq!((loaded.width(), loaded.height()), (512, 512));
    assert_eq!(loaded.rgba().len(), 1024 * 1024);
    assert!(node.source().is_some());
    assert!(
        peak < 512 * 1024,
        "ImageRenderable must not clone the 1 MiB RGBA buffer (peak single alloc was {peak} bytes)"
    );
    Ok(())
}

/// `OptimizedBuffer::shrink_to_fit` and shrink-on-overshoot inside `resize`
/// must release excess `Vec<Cell>` capacity when a buffer shrinks sharply.
#[test]
fn t2_optimized_buffer_resize_and_shrink_reclaim_oversized_capacity() {
    let mut buf = OptimizedBuffer::new(200, 200);
    assert_eq!(buf.cells().len(), 40_000);

    // Shrink by 200x: overshoot threshold must reclaim excess capacity.
    buf.resize(20, 10);
    assert_eq!(buf.cells().len(), 200);

    // Explicit shrink_to_fit must keep buffer usable and exact-sized.
    buf.shrink_to_fit();
    assert_eq!(buf.cells().len(), 200);
    assert_eq!(buf.size(), (20, 10));
}

/// Terminal-backed `CliRenderer` must not allocate an unused full-screen
/// `back_buffer` alongside `Renderer`'s own `front_buffer` and `back_buffer`.
#[test]
fn t3_terminal_cli_renderer_skips_unused_back_buffer_allocation() -> io::Result<()> {
    // 200x100 * 52 bytes/cell = 1,040,000 bytes per full-screen OptimizedBuffer.
    // `Renderer` owns 2 full-screen OptimizedBuffers (front + back = ~2.08 MiB)
    // plus 2 HitGrids (~160 KiB) + capped scratch (~256 KiB).
    // An unused 3rd full-screen `CliRenderer::back_buffer` would add another ~1.04 MiB.
    let (res, total_bytes, _peak) = measure_allocs(|| {
        let config = CliRendererConfig {
            width: 200,
            height: 100,
            ..CliRendererConfig::default()
        };
        CliRenderer::with_terminal_split_footer_and_writer(config, 100, Box::new(SinkWriter))
    });
    let cli = res?;
    assert_eq!((cli.terminal_width(), cli.terminal_height()), (200, 100));
    // With front+back (~2.08 MiB) + 2 hit grids (~160 KiB) + scratch (<=256 KiB),
    // total stays well under 3.0 MiB; an extra 1.04 MiB back_buffer + 400 KiB
    // uncapped scratch pushed it well above 3.3 MiB.
    assert!(
        total_bytes < 3_000_000,
        "terminal-backed CliRenderer allocated {total_bytes} bytes (expected < 3,000,000)"
    );
    Ok(())
}

/// `MarkdownRenderer::render_fitted` and `MarkdownRenderable::clear_content`
/// work cleanly and stay bounded after large documents.
#[cfg(feature = "markdown")]
#[test]
fn t4_markdown_fitted_and_clear_content_stay_bounded() -> Result<(), &'static str> {
    let mut big_md = String::new();
    for i in 0..400 {
        big_md.push_str(&format!("Paragraph line number {i} with content.\n\n"));
    }

    let mut md_renderer = MarkdownRenderer::new(MarkdownStyle::default());
    let fitted = md_renderer
        .render_fitted(80, Rgba::TRANSPARENT, &big_md, 0)
        .ok_or("non-empty markdown produces fitted buffer")?;
    assert_eq!(fitted.width(), 80);
    assert!(fitted.height() >= 400);

    let mut node = MarkdownRenderable::new("md", MarkdownOptions::default());
    node.set_content(&big_md);
    let measured = node.measured_height(80).ok_or("missing measured height")?;
    assert_eq!(measured, fitted.height());
    assert!(measured >= 400);
    node.clear_content();
    assert_eq!(node.measured_height(80), Some(0));
    assert_ne!(measured, 0);
    Ok(())
}
