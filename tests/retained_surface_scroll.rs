//! Kitty direct placements, Sixel images and iTerm2 images of
//! `SurfaceRenderable` inside scroll boxes. A placement goes where the box
//! copies the surface's cells, `box + child - scroll`, and is cut to the
//! box's viewport, the same rule the box uses for cells and hits. A Sixel
//! image follows the same rule, also in the split footer, and is cut in whole
//! cells; an iTerm2 image shows only while it is wholly inside the viewport
//!.

use cellblit::renderer::{FrameSideband, Rect};
use cellblit::retained::{
    CliRenderer, PixelSource, Renderable, RenderableOptions, ScrollBoxOptions, ScrollBoxRenderable,
    SidebandPass, SurfaceOptions, SurfacePlacement, SurfaceRenderable, create_headless_renderer,
};
use cellblit::terminal::Capabilities;
use cellblit::terminal::graphics::ImageId;

/// A 24-byte PNG start whose `IHDR` chunk states `width` by `height`
/// pixels: the signature, the chunk length and tag, and the two sizes.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    bytes.extend_from_slice(&width.to_be_bytes());
    bytes.extend_from_slice(&height.to_be_bytes());
    bytes
}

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

fn iterm2_capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.iterm2_images = true;
    caps
}

/// A surface of the `rgba` source, `pixels` in size, filling its `width` by
/// `height` cells.
fn rgba_surface(
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    pixels: (u32, u32),
) -> SurfaceRenderable {
    let source = PixelSource::Rgba {
        width: pixels.0,
        height: pixels.1,
        bytes: rgba,
    };
    SurfaceRenderable::new(
        SurfaceOptions::new(source).with_renderable(RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            ..Default::default()
        }),
    )
}

/// A direct-placed surface with image id 7.
fn surface(
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    png: Vec<u8>,
) -> Result<SurfaceRenderable, Box<dyn std::error::Error>> {
    let options = SurfaceOptions::new(PixelSource::Png(png))
        .with_renderable(RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            ..Default::default()
        })
        .with_image_id(ImageId::new(7)?)
        .with_placement(SurfacePlacement::KittyDirect);
    Ok(SurfaceRenderable::new(options))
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

/// T1: the consumer's report. A surface in a box scrolled by five rows is
/// placed five rows higher, with the whole source.
#[test]
fn direct_placement_in_a_box_scrolled_by_five_moves_up_five_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let mut at_top = scroll_box("box", 0, 0, (20, 10), (10, 30));
    at_top.add(Box::new(surface(2, 8, 4, 2, png(40, 20))?));
    let mut at_top = renderer_with(Box::new(at_top));

    let mut scrolled = scroll_box("box", 0, 0, (20, 10), (10, 30));
    scrolled.set_scroll_top(5);
    scrolled.add(Box::new(surface(2, 8, 4, 2, png(40, 20))?));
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

/// T2: rows 1 and 2 of the screen are above the viewport top (row 3), so
/// the top two cell rows and the matching 20 source pixels are cut.
#[test]
fn direct_placement_above_the_viewport_is_cut_at_its_top() -> Result<(), Box<dyn std::error::Error>>
{
    let mut boxed = scroll_box("box", 0, 3, (20, 6), (10, 30));
    boxed.set_scroll_top(10);
    boxed.add(Box::new(surface(2, 8, 4, 4, png(40, 40))?));
    let mut renderer = renderer_with(Box::new(boxed));

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((4, 3)), "placed at the viewport top");
    assert_eq!(
        ["y", "h"].map(|key| field(after, key)),
        [Some(20), Some(20)],
        "the top 20 source pixels are cut"
    );
    assert_eq!(
        ["c", "r"].map(|key| field(after, key)),
        [Some(4), Some(2)],
        "two cell rows stay"
    );

    Ok(())
}

/// T3: the viewport ends at row 6, so rows 6 and 7 of the surface and the
/// matching 20 source pixels are cut.
#[test]
fn direct_placement_below_the_viewport_is_cut_at_its_bottom()
-> Result<(), Box<dyn std::error::Error>> {
    let mut boxed = scroll_box("box", 0, 0, (20, 6), (10, 30));
    boxed.add(Box::new(surface(2, 4, 4, 4, png(40, 40))?));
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

/// T4: the outer box at (1, 1) scrolled left 3 and up 2 puts the inner box
/// at screen (2, 4); its scroll of 1 puts the surface at screen (4, 6).
#[test]
fn nested_boxes_add_their_offsets_and_scroll_left() -> Result<(), Box<dyn std::error::Error>> {
    let mut inner = scroll_box("inner", 4, 5, (12, 6), (10, 20));
    inner.set_scroll_top(1);
    inner.add(Box::new(surface(2, 3, 4, 2, png(40, 20))?));
    let mut outer = scroll_box("outer", 1, 1, (18, 10), (40, 30));
    outer.set_scroll_left(3);
    outer.set_scroll_top(2);
    outer.add(Box::new(inner));
    let mut renderer = renderer_with(Box::new(outer));

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((7, 5)), "screen (4, 6)");
    assert_eq!(
        ["c", "r"].map(|key| field(after, key)),
        [Some(4), Some(2)],
        "nothing is cut"
    );
    assert_eq!(
        ["x", "y", "w", "h"].map(|key| field(after, key)),
        [Some(0), Some(0), Some(40), Some(20)],
        "the whole source is placed"
    );

    Ok(())
}

/// T5: scrolled wholly out of the clip, the placement is deleted and the
/// image kept; scrolled back, it is placed again with no new transfer.
#[test]
fn scrolled_wholly_out_deletes_the_placement_and_back_places_without_a_transfer()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = kitty_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut surface = surface(2, 8, 4, 2, png(40, 20))?;

    let mut first = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(1, &caps).within(0, 0, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(2, &caps).within(0, -20, viewport),
        &mut second,
    );
    let mut third = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(3, &caps).within(0, -5, viewport),
        &mut third,
    );

    assert!(
        contains_bytes(second.before_cells(), b"\x1b_Gq=2,a=d,d=i,i=7,p=1\x1b\\"),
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

/// G1: a surface outside any scroll box keeps its own screen cells and the
/// whole source.
#[test]
fn direct_placement_outside_a_scroll_box_keeps_its_screen_cells()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(surface(2, 3, 4, 2, png(40, 20))?));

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

/// G2: a second frame with the same scroll sends nothing.
#[test]
fn an_unchanged_scrolled_frame_sends_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let mut boxed = scroll_box("box", 0, 0, (20, 10), (10, 30));
    boxed.set_scroll_top(5);
    boxed.add(Box::new(surface(2, 8, 4, 2, png(40, 20))?));
    let mut renderer = renderer_with(Box::new(boxed));

    let first = frame_sideband(&mut renderer);
    let second = frame_sideband(&mut renderer);

    assert!(
        contains_bytes(first.after_cells(), b"a=p"),
        "frame 1 places the surface"
    );
    assert!(
        second.before_cells().is_empty(),
        "frame 2 sends no transfer or delete"
    );
    assert!(
        second.after_cells().is_empty(),
        "frame 2 sends no placement"
    );

    Ok(())
}

/// S1: a Sixel surface in a box scrolled by five rows is drawn five rows
/// higher, whole, and erases nothing on its first frame.
#[test]
fn sixel_surface_in_a_box_scrolled_by_five_moves_up_five_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let mut boxed = scroll_box("box", 0, 0, (20, 10), (10, 30));
    boxed.set_scroll_top(5);
    boxed.add(Box::new(rgba_surface(
        2,
        8,
        4,
        2,
        [0, 0, 0, 255].repeat(8 * 4),
        (8, 4),
    )));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((2, 2)));

    let sideband = frame_sideband(&mut renderer);

    assert_eq!(cursor(sideband.after_cells()), Some((4, 3)), "scroll 5");
    assert_eq!(raster(sideband.after_cells()), Some((8, 4)), "whole raster");
    assert!(
        sideband.before_cells().is_empty(),
        "no erase on the first frame"
    );

    Ok(())
}

/// S2: the top cell row of the surface, its red pixel rows, is above the
/// viewport, so the image starts at the box's first row with only blue.
#[test]
fn sixel_surface_cut_by_the_top_of_the_viewport_keeps_its_lower_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let mut rgba = [255, 0, 0, 255].repeat(8 * 2);
    rgba.extend([0, 0, 255, 255].repeat(8 * 6));
    let mut boxed = scroll_box("box", 0, 0, (20, 10), (10, 30));
    boxed.set_scroll_top(5);
    boxed.add(Box::new(rgba_surface(2, 4, 4, 4, rgba, (8, 8))));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((2, 2)));

    let sideband = frame_sideband(&mut renderer);
    let after = sideband.after_cells();

    assert_eq!(cursor(after), Some((1, 3)), "starts at the box's first row");
    assert_eq!(raster(after), Some((8, 6)), "one cell row of pixels is cut");
    assert!(contains_bytes(after, b";2;0;0;100"), "blue is declared");
    assert!(!contains_bytes(after, b";2;100;0;0"), "red is not declared");

    Ok(())
}

/// S3: the viewport ends at row 6, so the surface's last two cell rows and
/// their pixel rows are cut.
#[test]
fn sixel_surface_below_the_viewport_is_cut_at_its_bottom() -> Result<(), Box<dyn std::error::Error>>
{
    let mut boxed = scroll_box("box", 0, 0, (20, 6), (10, 30));
    boxed.add(Box::new(rgba_surface(
        2,
        4,
        4,
        4,
        [0, 0, 0, 255].repeat(8 * 8),
        (8, 8),
    )));
    let mut renderer = renderer_with(Box::new(boxed));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((2, 2)));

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

/// S4: a surface taller than the viewport shows its top four cell rows, red
/// and blue; scrolled by one row it shows other rows, so it is sent again
/// at the same cells, with only blue and no erase.
#[test]
fn sixel_surface_taller_than_the_viewport_is_sent_again_when_the_scroll_shows_other_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 4));
    let mut rgba = [255, 0, 0, 255].repeat(8 * 2);
    rgba.extend([0, 0, 255, 255].repeat(8 * 14));
    let mut surface = rgba_surface(2, 0, 4, 8, rgba, (8, 16));

    let mut first = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(1, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 12)))
            .within(0, 0, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(2, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 12)))
            .within(0, -1, viewport),
        &mut second,
    );

    assert_eq!(
        cursor(first.after_cells()),
        Some((1, 3)),
        "frame 1 draws at row 1"
    );
    assert_eq!(
        raster(first.after_cells()),
        Some((8, 8)),
        "frame 1 keeps four cell rows"
    );
    assert!(
        contains_bytes(first.after_cells(), b";2;100;0;0"),
        "frame 1 declares red"
    );
    assert_eq!(
        cursor(second.after_cells()),
        Some((1, 3)),
        "frame 2 draws at row 1 again"
    );
    assert_eq!(
        raster(second.after_cells()),
        Some((8, 8)),
        "frame 2 keeps four cell rows"
    );
    assert!(
        !contains_bytes(second.after_cells(), b";2;100;0;0"),
        "frame 2 does not declare red"
    );
    assert!(second.before_cells().is_empty(), "frame 2 erases nothing");

    Ok(())
}

/// S5: a Sixel surface at the root that runs one row past the screen's last
/// row is cut to that row.
#[test]
fn sixel_surface_past_the_bottom_of_the_screen_is_cut_to_the_last_row()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(rgba_surface(
        2,
        11,
        4,
        2,
        [0, 0, 0, 255].repeat(8 * 4),
        (8, 4),
    )));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((2, 2)));

    let sideband = frame_sideband(&mut renderer);

    assert_eq!(
        cursor(sideband.after_cells()),
        Some((12, 3)),
        "drawn at the last row"
    );
    assert_eq!(
        raster(sideband.after_cells()),
        Some((8, 2)),
        "one cell row of pixels stays"
    );
    assert!(sideband.before_cells().is_empty(), "no erase");

    Ok(())
}

/// F1: in the split footer the surface goes on the footer's rows; on an
/// empty clip it draws nothing and erases the cells it filled.
#[test]
fn sixel_surface_in_the_split_footer_goes_on_the_footer_rows_and_is_erased_on_an_empty_clip()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = sixel_capabilities();
    let mut surface = rgba_surface(2, 1, 4, 2, [0, 0, 0, 255].repeat(8 * 4), (8, 4));

    let mut first = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(1, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 5)))
            .within(0, 19, Some(Rect::new(0, 19, 20, 5))),
        &mut first,
    );
    let mut second = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(2, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 5)))
            .within(0, 0, Some(Rect::new(0, 0, 0, 0))),
        &mut second,
    );

    assert_eq!(
        cursor(first.after_cells()),
        Some((21, 3)),
        "frame 1 draws at footer row 1"
    );
    assert_eq!(
        raster(first.after_cells()),
        Some((8, 4)),
        "frame 1 draws the whole raster"
    );
    assert_eq!(
        String::from_utf8_lossy(second.before_cells()),
        "\x1b[s\x1b[21;3H\x1b[0m\x1b[4X\x1b[22;3H\x1b[0m\x1b[4X\x1b[u",
        "frame 2 erases rows 21 and 22"
    );
    assert!(
        !contains_bytes(second.after_cells(), b"\x1bP"),
        "frame 2 draws nothing"
    );

    Ok(())
}

/// I1: an iTerm2 surface partly scrolled out of the clip erases its cells
/// and sends nothing; wholly inside again, it is placed with no erase.
#[test]
fn iterm2_surface_in_a_box_is_erased_while_partly_out_and_placed_again_when_wholly_in()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = iterm2_capabilities();
    let viewport = Some(Rect::new(0, 0, 20, 10));
    let mut surface = surface(2, 8, 4, 2, png(40, 20))?;

    let mut first = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(1, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 12)))
            .within(0, 0, viewport),
        &mut first,
    );
    let mut second = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(2, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 12)))
            .within(0, 1, viewport),
        &mut second,
    );
    let mut third = FrameSideband::default();
    surface.emit_sideband(
        SidebandPass::new(3, &caps)
            .with_cell_pixel_size(Some((2, 2)))
            .with_render_size(Some((20, 12)))
            .within(0, -8, viewport),
        &mut third,
    );

    assert_eq!(
        cursor(first.after_cells()),
        Some((9, 3)),
        "frame 1 places at row 9"
    );
    assert!(
        contains_bytes(first.after_cells(), b"width=4;height=2"),
        "frame 1 fills 4x2 cells"
    );
    assert_eq!(
        String::from_utf8_lossy(second.before_cells()),
        "\x1b[s\x1b[9;3H\x1b[0m\x1b[4X\x1b[10;3H\x1b[0m\x1b[4X\x1b[u",
        "frame 2 erases rows 9 and 10"
    );
    assert!(
        !contains_bytes(second.after_cells(), b"]1337"),
        "frame 2 places nothing"
    );
    assert_eq!(
        cursor(third.after_cells()),
        Some((1, 3)),
        "frame 3 places at row 1"
    );
    assert!(
        contains_bytes(third.after_cells(), b"width=4;height=2"),
        "frame 3 fills 4x2 cells"
    );
    assert!(third.before_cells().is_empty(), "frame 3 erases nothing");

    Ok(())
}

/// G1: a Sixel surface outside any scroll box keeps its own screen cells and
/// its whole raster, and an unchanged second frame sends nothing.
#[test]
fn sixel_surface_outside_a_scroll_box_keeps_its_screen_cells_and_sends_once()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(rgba_surface(
        2,
        3,
        4,
        2,
        [0, 0, 0, 255].repeat(8 * 4),
        (8, 4),
    )));
    renderer.set_headless_capabilities(sixel_capabilities());
    renderer.set_headless_cell_pixel_size(Some((2, 2)));

    let first = frame_sideband(&mut renderer);
    let second = frame_sideband(&mut renderer);

    assert_eq!(
        cursor(first.after_cells()),
        Some((4, 3)),
        "frame 1 draws at its own cells"
    );
    assert_eq!(
        raster(first.after_cells()),
        Some((8, 4)),
        "frame 1 draws the whole raster"
    );
    assert!(second.after_cells().is_empty(), "frame 2 sends nothing");

    Ok(())
}

/// G2: an iTerm2 surface at the root that runs past the screen's last row
/// sends nothing and erases nothing.
#[test]
fn iterm2_surface_past_the_bottom_of_the_screen_sends_nothing()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(Box::new(surface(2, 11, 4, 2, png(40, 20))?));
    renderer.set_headless_capabilities(iterm2_capabilities());
    renderer.set_headless_cell_pixel_size(Some((2, 2)));

    let sideband = frame_sideband(&mut renderer);

    assert!(sideband.after_cells().is_empty(), "nothing is placed");
    assert!(sideband.before_cells().is_empty(), "nothing is erased");

    Ok(())
}
