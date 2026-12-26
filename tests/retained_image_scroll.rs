//! Kitty direct placements and Sixel images of `ImageRenderable` inside
//! scroll boxes. A placement goes where the box copies the image's cells,
//! `box + child - scroll`, and is cut to the box's viewport, the same rule
//! `SurfaceRenderable` follows. A Sixel image
//! follows the same rule, is cut in whole cells, and erases the cells it
//! left.

#![cfg(feature = "image")]

use cellblit::image::NativeImage;
use cellblit::renderer::{FrameSideband, Rect, Renderer};
use cellblit::retained::{
    CliRenderer, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions, PixelSource,
    Renderable, RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable, SidebandPass,
    SurfaceOptions, SurfacePlacement, SurfaceRenderable, create_headless_renderer,
};
use cellblit::terminal::Capabilities;
use cellblit::terminal::graphics::ImageId;
use cellblit::{Cell, Style};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};

fn kitty_capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps
}

fn sixel_capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.sixel = true;
    caps
}

/// A direct-placed Kitty image of `pixels` black RGBA pixels, stretched to
/// fill its `width` by `height` cells.
fn image(
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    pixels: (u32, u32),
) -> Result<ImageRenderable, Box<dyn std::error::Error>> {
    let rgba = vec![0; (pixels.0 * pixels.1 * 4) as usize];
    let source = NativeImage::from_rgba(rgba, pixels.0, pixels.1)?;
    let mut image = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            ..Default::default()
        },
        source: Some(source.into()),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Kitty,
        ..Default::default()
    });
    image.set_kitty_placement(SurfacePlacement::KittyDirect);
    Ok(image)
}

/// A Sixel image of the `rgba` source, `pixels` in size, stretched to fill
/// its `width` by `height` cells.
fn sixel_image(
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    pixels: (u32, u32),
) -> Result<ImageRenderable, Box<dyn std::error::Error>> {
    let source = NativeImage::from_rgba(rgba, pixels.0, pixels.1)?;
    Ok(ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            ..Default::default()
        },
        source: Some(source.into()),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Sixel,
        has_pixel_resolution: true,
        ..Default::default()
    }))
}

fn scroll_box(
    id: &str,
    left: i32,
    top: i32,
    size: (u32, u32),
    content: (u32, u32),
) -> ScrollBoxRenderable {
    ScrollBoxRenderable::new(
        id,
        RenderableOptions {
            left,
            top,
            width: Some(size.0),
            height: Some(size.1),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: content.0,
            content_height: content.1,
            ..Default::default()
        },
    )
}

/// A 20x12 headless renderer with Kitty graphics and `child` at the root.
fn renderer_with(child: Box<dyn Renderable>) -> CliRenderer {
    let mut renderer = create_headless_renderer(20, 12);
    renderer.set_headless_capabilities(kitty_capabilities());
    renderer.root().add(child);
    renderer
}

/// Render one headless frame and return the sideband it produced.
fn frame_sideband(renderer: &mut CliRenderer) -> FrameSideband {
    let _ = renderer.render_frame_headless();
    renderer.take_headless_sideband()
}

/// The 1-based row and column of the first cursor move, `ESC[<row>;<col>H`,
/// in `bytes`.
fn cursor(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(bytes).ok()?;
    text.split("\x1b[").find_map(|part| {
        let (row, rest) = part.split_once(';')?;
        let (column, _) = rest.split_once('H')?;
        Some((row.parse().ok()?, column.parse().ok()?))
    })
}

/// The value of `key` in the first Kitty placement command (`a=p`) in
/// `bytes`.
fn field(bytes: &[u8], key: &str) -> Option<u32> {
    let text = std::str::from_utf8(bytes).ok()?;
    let command = &text[text.find("a=p,")?..];
    let command = &command[..command.find('\x1b')?];
    command
        .split(',')
        .find_map(|pair| pair.strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// The pixel width and height in the first Sixel raster attributes,
/// `"1;1;<w>;<h>`, in `bytes`. The first colour declaration `#` follows
/// `<h>` directly.
fn raster(bytes: &[u8]) -> Option<(u32, u32)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let rest = &text[text.find("\"1;1;")? + 5..];
    let (size, _) = rest.split_once('#')?;
    let (width, height) = size.split_once(';')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

/// I1: the consumer's report. An image in a box scrolled by five rows is
/// placed five rows higher, with the whole source.
#[test]
fn image_in_a_box_scrolled_by_five_moves_up_five_rows() -> Result<(), Box<dyn std::error::Error>> {
    let mut at_top = scroll_box("box", 0, 0, (20, 10), (10, 30));
    at_top.add(Box::new(image(2, 8, 4, 2, (40, 20))?));
    let mut at_top = renderer_with(Box::new(at_top));

    let mut scrolled = scroll_box("box", 0, 0, (20, 10), (10, 30));
    scrolled.set_scroll_top(5);
    scrolled.add(Box::new(image(2, 8, 4, 2, (40, 20))?));
    let mut scrolled = renderer_with(Box::new(scrolled));

    let top = frame_sideband(&mut at_top);
    let moved = frame_sideband(&mut scrolled);

    assert_eq!(cursor(top.after_cells()), Some((9, 3)), "scroll 0");
    assert_eq!(cursor(moved.after_cells()), Some((4, 3)), "scroll 5");
    assert_eq!(
        ["x", "y", "w", "h"].map(|key| field(top.after_cells(), key)),
        [Some(0), Some(0), Some(40), Some(20)],
        "scroll 0 places the whole source"
    );
    assert_eq!(
        ["x", "y", "w", "h"].map(|key| field(moved.after_cells(), key)),
        [Some(0), Some(0), Some(40), Some(20)],
        "scroll 5 places the whole source"
    );
    assert_eq!(
        ["c", "r"].map(|key| field(top.after_cells(), key)),
        [Some(4), Some(2)],
        "scroll 0 fills 4x2 cells"
    );
    assert_eq!(
        ["c", "r"].map(|key| field(moved.after_cells(), key)),
        [Some(4), Some(2)],
        "scroll 5 fills 4x2 cells"
    );

    Ok(())
}

/// I2: the viewport ends at row 6, so rows 6 and 7 of the image and the
/// matching 20 source pixels are cut.
#[test]
fn image_below_the_viewport_is_cut_at_its_bottom() -> Result<(), Box<dyn std::error::Error>> {
    let mut boxed = scroll_box("box", 0, 0, (20, 6), (10, 30));
    boxed.add(Box::new(image(2, 4, 4, 4, (40, 40))?));
    let mut renderer = renderer_with(Box::new(boxed));

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((5, 3)), "placed at its own row");
    assert_eq!(
        ["y", "h"].map(|key| field(after, key)),
        [Some(0), Some(20)],
        "the bottom 20 source pixels are cut"
    );
    assert_eq!(
        ["c", "r"].map(|key| field(after, key)),
        [Some(4), Some(2)],
        "two cell rows stay"
    );

    Ok(())
}

/// I3: scrolled wholly out of the clip, the placement is deleted and the
/// image kept; scrolled back, it is placed again with no new transfer. The
/// image id comes from a process-wide counter, so it is read from frame 1.
#[test]
fn image_scrolled_wholly_out_deletes_the_placement_and_back_places_without_a_transfer()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = kitty_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut image = image(2, 8, 4, 2, (40, 20))?;

    let mut first = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(1, &caps).within(0, 0, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(2, &caps).within(0, -20, viewport),
        &mut second,
    );
    let mut third = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(3, &caps).within(0, -5, viewport),
        &mut third,
    );
    let id = field(first.after_cells(), "i").ok_or("frame 1 places nothing")?;
    let delete = format!("\x1b_Gq=2,a=d,d=i,i={id},p=1\x1b\\");

    assert!(
        contains_bytes(second.before_cells(), delete.as_bytes()),
        "frame 2 deletes the placement"
    );
    assert!(
        !contains_bytes(second.after_cells(), b"a=p"),
        "frame 2 places nothing"
    );
    assert_eq!(
        cursor(third.after_cells()),
        Some((4, 3)),
        "frame 3 places at row 3"
    );
    assert!(
        !contains_bytes(third.before_cells(), b"a=t"),
        "frame 3 sends no new transfer"
    );

    Ok(())
}

/// G1: an image outside any scroll box keeps its own screen cells and the
/// whole source.
#[test]
fn image_outside_a_scroll_box_keeps_its_screen_cells() -> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(image(2, 3, 4, 2, (40, 20))?));

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((4, 3)), "placed at its own cells");
    assert_eq!(
        ["x", "y", "w", "h"].map(|key| field(after, key)),
        [Some(0), Some(0), Some(40), Some(20)],
        "the whole source is placed"
    );
    assert_eq!(
        ["c", "r"].map(|key| field(after, key)),
        [Some(4), Some(2)],
        "it fills 4x2 cells"
    );

    Ok(())
}

/// X1: a Sixel image in a box scrolled by five rows is drawn five rows
/// higher, whole, and erases nothing on its first frame.
#[test]
fn sixel_image_in_a_box_scrolled_by_five_moves_up_five_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let mut boxed = scroll_box("box", 0, 0, (20, 10), (10, 30));
    boxed.set_scroll_top(5);
    boxed.add(Box::new(sixel_image(
        2,
        8,
        4,
        2,
        [0, 0, 0, 255].repeat(8 * 4),
        (8, 4),
    )?));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());

    let sideband = frame_sideband(&mut renderer);

    assert_eq!(cursor(sideband.after_cells()), Some((4, 3)), "scroll 5");
    assert_eq!(raster(sideband.after_cells()), Some((8, 4)), "whole raster");
    assert!(
        !contains_bytes(sideband.before_cells(), b"\x1b[0m\x1b[4X"),
        "no erase on the first frame"
    );

    Ok(())
}

/// X2: the top cell row of the image, its red pixel rows, is above the
/// viewport, so the image starts at the box's first row with only blue.
#[test]
fn sixel_image_cut_by_the_top_of_the_viewport_keeps_its_lower_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let mut rgba = [255, 0, 0, 255].repeat(8 * 2);
    rgba.extend([0, 0, 255, 255].repeat(8 * 6));
    let mut boxed = scroll_box("box", 0, 0, (20, 10), (10, 30));
    boxed.set_scroll_top(5);
    boxed.add(Box::new(sixel_image(2, 4, 4, 4, rgba, (8, 8))?));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((1, 3)), "starts at the box's first row");
    assert_eq!(raster(after), Some((8, 6)), "one cell row of pixels is cut");
    assert!(contains_bytes(after, b";2;0;0;100"), "blue is declared");
    assert!(!contains_bytes(after, b";2;100;0;0"), "red is not declared");

    Ok(())
}

/// X3: the viewport ends at row 6, so the image's last two cell rows and
/// their pixel rows are cut.
#[test]
fn sixel_image_below_the_viewport_is_cut_at_its_bottom() -> Result<(), Box<dyn std::error::Error>> {
    let mut boxed = scroll_box("box", 0, 0, (20, 6), (10, 30));
    boxed.add(Box::new(sixel_image(
        2,
        4,
        4,
        4,
        [0, 0, 0, 255].repeat(8 * 8),
        (8, 8),
    )?));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((5, 3)), "drawn at its own row");
    assert_eq!(
        raster(after),
        Some((8, 4)),
        "the bottom two cell rows are cut"
    );

    Ok(())
}

/// X4: scrolled wholly out of the clip, the image erases the cells it left
/// and draws nothing; scrolled back, it is drawn again with no erase, and an
/// unchanged frame sends nothing and holds the image for a full repaint.
#[test]
fn sixel_image_scrolled_wholly_out_erases_its_cells_and_comes_back_placed()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut image = sixel_image(2, 8, 4, 2, [0, 0, 0, 255].repeat(8 * 4), (8, 4))?;

    let mut first = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(1, &caps).within(0, 0, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(2, &caps).within(0, -20, viewport),
        &mut second,
    );
    let mut third = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(3, &caps).within(0, -5, viewport),
        &mut third,
    );
    let mut fourth = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(4, &caps).within(0, -5, viewport),
        &mut fourth,
    );

    assert_eq!(
        String::from_utf8_lossy(second.before_cells()),
        "\x1b[s\x1b[9;3H\x1b[0m\x1b[4X\x1b[10;3H\x1b[0m\x1b[4X\x1b[u",
        "frame 2 erases rows 9 and 10"
    );
    assert!(
        !contains_bytes(second.after_cells(), b"\x1bP"),
        "frame 2 draws nothing"
    );
    assert_eq!(
        cursor(third.after_cells()),
        Some((4, 3)),
        "frame 3 draws at row 4"
    );
    assert_eq!(third.before_cells(), b"", "frame 3 erases nothing");
    assert_eq!(
        cursor(fourth.after_cells()),
        None,
        "frame 4 sends nothing in after_cells"
    );
    assert!(
        !contains_bytes(fourth.after_cells(), b"\x1bP"),
        "frame 4 omits Sixel from after_cells"
    );
    assert_eq!(
        cursor(fourth.on_full_repaint()),
        Some((4, 3)),
        "frame 4 holds the cached placement at row 4 for full repaints"
    );
    assert_eq!(
        fourth.reserved_regions(),
        [Rect::new(2, 3, 4, 2)],
        "frame 4 reserves its screen rectangle"
    );
    assert_eq!(fourth.before_cells(), b"", "frame 4 erases nothing");

    Ok(())
}

/// G1: a Sixel image outside any scroll box keeps its own screen cells and
/// its whole raster, and erases nothing.
#[test]
fn sixel_image_outside_a_scroll_box_keeps_its_screen_cells()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(sixel_image(
        2,
        3,
        4,
        2,
        [0, 0, 0, 255].repeat(8 * 4),
        (8, 4),
    )?));
    renderer.set_headless_capabilities(sixel_capabilities());

    let sideband = frame_sideband(&mut renderer);

    assert_eq!(
        cursor(sideband.after_cells()),
        Some((4, 3)),
        "its own cells"
    );
    assert_eq!(raster(sideband.after_cells()), Some((8, 4)), "whole raster");
    assert!(
        !contains_bytes(sideband.before_cells(), b"\x1b[0m\x1b[4X"),
        "no erase"
    );

    Ok(())
}

/// S1: with a cell pixel size of 10x20, a 4x3-cell Sixel image is drawn at
/// 40x60 pixels at its own cells, and erases nothing on its first frame.
#[test]
fn sixel_image_is_drawn_at_the_cell_pixel_size() -> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(sixel_image(
        2,
        3,
        4,
        3,
        [0, 0, 0, 255].repeat(40 * 60),
        (40, 60),
    )?));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((10, 20)));

    let sideband = frame_sideband(&mut renderer);

    assert_eq!(
        cursor(sideband.after_cells()),
        Some((4, 3)),
        "its own cells"
    );
    assert_eq!(
        raster(sideband.after_cells()),
        Some((40, 60)),
        "10x20 pixels per cell"
    );
    assert!(sideband.before_cells().is_empty(), "no erase");

    Ok(())
}

/// S2: with a cell pixel size of 10x20, the top cell row of the image, its
/// 20 red pixel rows, is above the viewport, so the image starts at the
/// box's first row with 60 pixel rows of blue only.
#[test]
fn sixel_image_cut_by_the_viewport_at_the_cell_pixel_size_keeps_whole_cells()
-> Result<(), Box<dyn std::error::Error>> {
    let mut rgba = [255, 0, 0, 255].repeat(40 * 20);
    rgba.extend([0, 0, 255, 255].repeat(40 * 60));
    let mut boxed = scroll_box("box", 0, 0, (20, 10), (10, 30));
    boxed.set_scroll_top(5);
    boxed.add(Box::new(sixel_image(2, 4, 4, 4, rgba, (40, 80))?));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((10, 20)));

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((1, 3)), "starts at the box's first row");
    assert_eq!(
        raster(after),
        Some((40, 60)),
        "one cell row of pixels is cut"
    );
    assert!(contains_bytes(after, b";2;0;0;100"), "blue is declared");
    assert!(!contains_bytes(after, b";2;100;0;0"), "red is not declared");

    Ok(())
}

/// S3: a 4x4-cell image is 40x80 pixels at a cell pixel size of 10x20, over
/// the 64x64 Sixel limit, so it falls back to blocks and fills its cells.
#[test]
fn sixel_image_too_large_at_the_cell_pixel_size_falls_back_to_blocks()
-> Result<(), Box<dyn std::error::Error>> {
    let mut caps = sixel_capabilities();
    caps.sixel_max_geometry = Some((64, 64));
    let mut renderer = renderer_with(Box::new(sixel_image(
        2,
        3,
        4,
        4,
        [255, 255, 255, 255].repeat(40 * 80),
        (40, 80),
    )?));
    renderer.set_headless_capabilities(caps);
    renderer.set_headless_cell_pixel_size(Some((10, 20)));

    let buffer = renderer.render_frame_headless();
    let [top_left, bottom_right] =
        [(2, 3), (5, 6)].map(|(x, y)| buffer.get(x, y).and_then(|cell| cell.content.as_char()));
    let sideband = renderer.take_headless_sideband();

    assert!(
        !contains_bytes(sideband.after_cells(), b"\x1bP"),
        "no Sixel is sent"
    );
    assert_eq!(top_left, Some('█'), "the first cell is a block");
    assert_eq!(bottom_right, Some('█'), "the last cell is a block");

    Ok(())
}

/// G2: with no Sixel, the image is drawn as blocks at two pixels per cell
/// even when a cell pixel size of 10x20 is known, so it fills only its own
/// 4x2 cells.
#[test]
fn block_image_keeps_two_pixels_per_cell_with_a_cell_pixel_size()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(sixel_image(
        2,
        3,
        4,
        2,
        [255, 255, 255, 255].repeat(8 * 4),
        (8, 4),
    )?));
    renderer.set_headless_capabilities(Capabilities::default());
    renderer.set_headless_cell_pixel_size(Some((10, 20)));

    let buffer = renderer.render_frame_headless();
    let [first, last, beyond] = [(2, 3), (5, 4), (6, 3)]
        .map(|(x, y)| buffer.get(x, y).and_then(|cell| cell.content.as_char()));

    assert_eq!(first, Some('█'), "the first cell is a block");
    assert_eq!(last, Some('█'), "the last cell is a block");
    assert_eq!(beyond, None, "the cell right of the image is empty");

    Ok(())
}

#[derive(Clone, Default)]
struct CaptureWriter(Arc<Mutex<Vec<u8>>>);

impl CaptureWriter {
    fn take(&self) -> Vec<u8> {
        std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

impl Write for CaptureWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn minimal_png(width: u32, height: u32, tag: &[u8]) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes.extend_from_slice(tag);
    bytes
}

fn iterm2_capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.iterm2_images = true;
    caps
}

/// Z1: an unchanged Sixel frame sends nothing in `after_cells`, reserves its
/// screen region, and holds the cached image in `on_full_repaint`.
#[test]
fn unchanged_sixel_frame_sends_nothing_and_holds_the_image_for_a_repaint()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut image = sixel_image(2, 8, 4, 2, [0, 0, 0, 255].repeat(8 * 4), (8, 4))?;

    let mut first = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(1, &caps).within(0, -5, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(2, &caps).within(0, -5, viewport),
        &mut second,
    );

    // Negative control: frame 1 emitted Sixel in after_cells and nothing in on_full_repaint.
    assert!(contains_bytes(first.after_cells(), b"\x1bP"));
    assert_eq!(first.on_full_repaint(), b"");
    assert_eq!(first.reserved_regions(), [Rect::new(2, 3, 4, 2)]);

    assert!(!contains_bytes(second.after_cells(), b"\x1bP"));
    assert_eq!(second.after_cells(), b"");
    assert_eq!(cursor(second.on_full_repaint()), Some((4, 3)));
    assert_eq!(second.on_full_repaint(), first.after_cells());
    assert_eq!(second.reserved_regions(), [Rect::new(2, 3, 4, 2)]);
    assert_eq!(second.before_cells(), b"");

    Ok(())
}

/// Z2: replacing the source image re-sends Sixel in `after_cells` with the new
/// pixels and leaves `on_full_repaint` empty on the changed frame.
#[test]
fn sixel_image_with_a_new_source_is_sent_again() -> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut image = sixel_image(2, 8, 4, 2, [0, 0, 0, 255].repeat(8 * 4), (8, 4))?;

    let mut first = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(1, &caps).within(0, -5, viewport),
        &mut first,
    );

    let white = NativeImage::from_rgba([255, 255, 255, 255].repeat(8 * 4), 8, 4)?;
    image.set_source(Some(white.into()));

    let mut second = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(2, &caps).within(0, -5, viewport),
        &mut second,
    );

    assert_eq!(cursor(second.after_cells()), Some((4, 3)));
    assert!(contains_bytes(second.after_cells(), b";2;100;100;100"));
    assert_eq!(second.on_full_repaint(), b"");
    assert_eq!(second.reserved_regions(), [Rect::new(2, 3, 4, 2)]);

    // Negative control: frame 3 unchanged sends nothing in after_cells and caches white bytes.
    let mut third = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(3, &caps).within(0, -5, viewport),
        &mut third,
    );
    assert_eq!(third.after_cells(), b"");
    assert!(contains_bytes(third.on_full_repaint(), b";2;100;100;100"));

    Ok(())
}

/// G1 (scroll move): moving a Sixel image within the viewport erases its old
/// cells in `before_cells`, sends the moved image in `after_cells`, and
/// updates the reserved region.
#[test]
fn sixel_image_moved_within_the_viewport_is_erased_and_sent_again()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut image = sixel_image(2, 8, 4, 2, [0, 0, 0, 255].repeat(8 * 4), (8, 4))?;

    let mut first = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(1, &caps).within(0, -5, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    image.emit_sideband(
        SidebandPass::new(2, &caps).within(0, -6, viewport),
        &mut second,
    );

    assert_eq!(
        String::from_utf8_lossy(second.before_cells()),
        "\x1b[s\x1b[4;3H\x1b[0m\x1b[4X\x1b[5;3H\x1b[0m\x1b[4X\x1b[u"
    );
    assert_eq!(cursor(second.after_cells()), Some((3, 3)));
    assert_eq!(raster(second.after_cells()), Some((8, 4)));
    assert_eq!(second.on_full_repaint(), b"");
    assert_eq!(second.reserved_regions(), [Rect::new(2, 2, 4, 2)]);

    Ok(())
}

/// End-to-end `ImageRenderable` Sixel presentation through `Renderer`:
/// unchanged frames and unrelated diffs emit zero Sixel bytes, while
/// overlapping cell diffs and full repaints automatically restore the Sixel.
#[test]
fn image_sixel_survives_incremental_diff_overlapping_cell_and_full_repaint()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let mut img = sixel_image(2, 2, 4, 2, [0, 128, 255, 255].repeat(8 * 4), (8, 4))?;
    let writer = CaptureWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(12, 6, Box::new(writer.clone()))?;
    renderer.set_synchronized_output(Some(false));
    renderer.clear();

    // Frame 1: initial draw writes Sixel.
    let mut sb1 = FrameSideband::default();
    img.emit_sideband(SidebandPass::new(1, &caps), &mut sb1);
    renderer.present_with_sideband(sb1)?;
    let wire1 = writer.take();
    assert!(contains_bytes(&wire1, b"\x1bP"));

    // Frame 2: completely unchanged frame writes zero wire bytes.
    let mut sb2 = FrameSideband::default();
    img.emit_sideband(SidebandPass::new(2, &caps), &mut sb2);
    renderer.present_with_sideband(sb2)?;
    assert_eq!(writer.take(), b"");

    // Frame 3: unrelated cell edit at (0, 0) outside (2, 2, 4, 2) emits cell, zero Sixel.
    let mut sb3 = FrameSideband::default();
    img.emit_sideband(SidebandPass::new(3, &caps), &mut sb3);
    renderer.buffer().set(0, 0, Cell::new('A', Style::NONE));
    renderer.present_with_sideband(sb3)?;
    let wire3 = writer.take();
    assert!(contains_bytes(&wire3, b"A"));
    assert!(!contains_bytes(&wire3, b"\x1bP"));

    // Frame 4: overlapping cell edit at (3, 2) inside (2, 2, 4, 2) restores Sixel after cell.
    let mut sb4 = FrameSideband::default();
    img.emit_sideband(SidebandPass::new(4, &caps), &mut sb4);
    renderer.buffer().set(0, 0, Cell::new('A', Style::NONE));
    renderer.buffer().set(3, 2, Cell::new('B', Style::NONE));
    renderer.present_with_sideband(sb4)?;
    let wire4 = writer.take();
    assert!(contains_bytes(&wire4, b"B"));
    assert!(contains_bytes(&wire4, b"\x1bP"));

    // Frame 5: forced full repaint (`invalidate`) restores Sixel even with unchanged cells.
    let mut sb5 = FrameSideband::default();
    img.emit_sideband(SidebandPass::new(5, &caps), &mut sb5);
    renderer.invalidate();
    renderer.buffer().set(0, 0, Cell::new('A', Style::NONE));
    renderer.buffer().set(3, 2, Cell::new('B', Style::NONE));
    renderer.present_with_sideband(sb5)?;
    let wire5 = writer.take();
    assert!(contains_bytes(&wire5, b"\x1bP"));

    Ok(())
}

/// `SurfaceRenderable` iTerm2 reserved region lifecycle: survives unrelated
/// incremental frames (zero image bytes), sibling repaints over the region,
/// full repaints, moves, and resizes.
#[test]
fn surface_iterm2_reserves_region_and_survives_incremental_sibling_full_repaint_move_and_resize()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = iterm2_capabilities();
    let mut surface = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(minimal_png(16, 8, b"iterm-surf")))
            .with_image_id(ImageId::new(901)?)
            .with_placement(SurfacePlacement::Auto)
            .with_renderable(RenderableOptions {
                left: 2,
                top: 1,
                width: Some(4),
                height: Some(2),
                ..Default::default()
            }),
    );
    let writer = CaptureWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 8, Box::new(writer.clone()))?;
    renderer.set_synchronized_output(Some(false));
    renderer.clear();

    // Frame 1: initial emit places OSC 1337 in after_cells and reserves (2, 1, 4, 2).
    let mut sb1 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(1, &caps).with_render_size(Some((20, 8))),
        &mut sb1,
    );
    assert!(contains_bytes(sb1.after_cells(), b"]1337"));
    assert_eq!(sb1.on_full_repaint(), b"");
    assert_eq!(sb1.reserved_regions(), [Rect::new(2, 1, 4, 2)]);
    renderer.present_with_sideband(sb1)?;
    assert!(contains_bytes(&writer.take(), b"]1337"));

    // Frame 2: unrelated sibling change at (0, 0) sends zero OSC 1337 bytes.
    let mut sb2 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(2, &caps).with_render_size(Some((20, 8))),
        &mut sb2,
    );
    assert_eq!(sb2.after_cells(), b"");
    assert!(contains_bytes(sb2.on_full_repaint(), b"]1337"));
    assert_eq!(sb2.reserved_regions(), [Rect::new(2, 1, 4, 2)]);
    renderer.buffer().set(0, 0, Cell::new('S', Style::NONE));
    renderer.present_with_sideband(sb2)?;
    let wire2 = writer.take();
    assert!(contains_bytes(&wire2, b"S"));
    assert!(!contains_bytes(&wire2, b"]1337"));

    // Frame 3: sibling writes inside reserved region at (3, 1); renderer restores image.
    let mut sb3 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(3, &caps).with_render_size(Some((20, 8))),
        &mut sb3,
    );
    renderer.buffer().set(0, 0, Cell::new('S', Style::NONE));
    renderer.buffer().set(3, 1, Cell::new('O', Style::NONE));
    renderer.present_with_sideband(sb3)?;
    let wire3 = writer.take();
    assert!(contains_bytes(&wire3, b"O"));
    assert!(contains_bytes(&wire3, b"]1337"));

    // Frame 4: full repaint restores image automatically.
    let mut sb4 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(4, &caps).with_render_size(Some((20, 8))),
        &mut sb4,
    );
    renderer.invalidate();
    renderer.buffer().set(0, 0, Cell::new('S', Style::NONE));
    renderer.buffer().set(3, 1, Cell::new('O', Style::NONE));
    renderer.present_with_sideband(sb4)?;
    assert!(contains_bytes(&writer.take(), b"]1337"));

    // Frame 5: move surface to (5, 2) -> erases old rect, emits new image, updates region.
    surface.set_position(5, 2);
    let mut sb5 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(5, &caps).with_render_size(Some((20, 8))),
        &mut sb5,
    );
    assert!(contains_bytes(
        sb5.before_cells(),
        b"\x1b[2;3H\x1b[0m\x1b[4X"
    ));
    assert_eq!(cursor(sb5.after_cells()), Some((3, 6)));
    assert_eq!(sb5.reserved_regions(), [Rect::new(5, 2, 4, 2)]);
    renderer.present_with_sideband(sb5)?;
    assert!(contains_bytes(&writer.take(), b"]1337"));

    // Frame 6: resize render_size -> re-emits image at updated render size.
    renderer.resize(24, 10)?;
    let _ = writer.take();
    let mut sb6 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(6, &caps).with_render_size(Some((24, 10))),
        &mut sb6,
    );
    assert!(contains_bytes(sb6.after_cells(), b"]1337"));
    assert_eq!(sb6.reserved_regions(), [Rect::new(5, 2, 4, 2)]);
    renderer.present_with_sideband(sb6)?;
    assert!(contains_bytes(&writer.take(), b"]1337"));

    Ok(())
}

/// `SurfaceRenderable` Sixel reserved region lifecycle: survives unrelated
/// incremental frames (zero Sixel bytes), sibling repaints over the region,
/// full repaints, moves, and resizes.
#[test]
fn surface_sixel_reserves_region_and_survives_incremental_sibling_full_repaint_move_and_resize()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let mut surface = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Rgba {
            width: 8,
            height: 4,
            bytes: [40, 180, 90, 255].repeat(8 * 4),
        })
        .with_image_id(ImageId::new(902)?)
        .with_renderable(RenderableOptions {
            left: 2,
            top: 1,
            width: Some(4),
            height: Some(2),
            ..Default::default()
        }),
    );
    let writer = CaptureWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 8, Box::new(writer.clone()))?;
    renderer.set_synchronized_output(Some(false));
    renderer.clear();

    // Frame 1: initial emit places Sixel in after_cells and reserves (2, 1, 4, 2).
    let mut sb1 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(1, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 8))),
        &mut sb1,
    );
    assert!(contains_bytes(sb1.after_cells(), b"\x1bP"));
    assert_eq!(sb1.on_full_repaint(), b"");
    assert_eq!(sb1.reserved_regions(), [Rect::new(2, 1, 4, 2)]);
    renderer.present_with_sideband(sb1)?;
    assert!(contains_bytes(&writer.take(), b"\x1bP"));

    // Frame 2: unrelated sibling change at (0, 0) sends zero Sixel bytes.
    let mut sb2 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(2, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 8))),
        &mut sb2,
    );
    assert_eq!(sb2.after_cells(), b"");
    assert!(contains_bytes(sb2.on_full_repaint(), b"\x1bP"));
    assert_eq!(sb2.reserved_regions(), [Rect::new(2, 1, 4, 2)]);
    renderer.buffer().set(0, 0, Cell::new('T', Style::NONE));
    renderer.present_with_sideband(sb2)?;
    let wire2 = writer.take();
    assert!(contains_bytes(&wire2, b"T"));
    assert!(!contains_bytes(&wire2, b"\x1bP"));

    // Frame 3: sibling writes inside reserved region at (4, 2); renderer restores Sixel.
    let mut sb3 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(3, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 8))),
        &mut sb3,
    );
    renderer.buffer().set(0, 0, Cell::new('T', Style::NONE));
    renderer.buffer().set(4, 2, Cell::new('W', Style::NONE));
    renderer.present_with_sideband(sb3)?;
    let wire3 = writer.take();
    assert!(contains_bytes(&wire3, b"W"));
    assert!(contains_bytes(&wire3, b"\x1bP"));

    // Frame 4: full repaint restores Sixel automatically.
    let mut sb4 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(4, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 8))),
        &mut sb4,
    );
    renderer.invalidate();
    renderer.buffer().set(0, 0, Cell::new('T', Style::NONE));
    renderer.buffer().set(4, 2, Cell::new('W', Style::NONE));
    renderer.present_with_sideband(sb4)?;
    assert!(contains_bytes(&writer.take(), b"\x1bP"));

    // Frame 5: move surface to (6, 3) -> erases old rect, emits moved Sixel, updates region.
    surface.set_position(6, 3);
    let mut sb5 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(5, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 8))),
        &mut sb5,
    );
    assert!(contains_bytes(
        sb5.before_cells(),
        b"\x1b[2;3H\x1b[0m\x1b[4X"
    ));
    assert_eq!(cursor(sb5.after_cells()), Some((4, 7)));
    assert_eq!(sb5.reserved_regions(), [Rect::new(6, 3, 4, 2)]);
    renderer.present_with_sideband(sb5)?;
    assert!(contains_bytes(&writer.take(), b"\x1bP"));

    // Frame 6: resize render_size -> re-emits Sixel at updated render size.
    renderer.resize(24, 10)?;
    let _ = writer.take();
    let mut sb6 = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(6, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((24, 10))),
        &mut sb6,
    );
    assert!(contains_bytes(sb6.after_cells(), b"\x1bP"));
    assert_eq!(sb6.reserved_regions(), [Rect::new(6, 3, 4, 2)]);
    renderer.present_with_sideband(sb6)?;
    assert!(contains_bytes(&writer.take(), b"\x1bP"));

    Ok(())
}
