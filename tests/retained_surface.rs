//! `SurfaceRenderable` behavior: the sideband walk, placeholder drawing, and
//! the `CliRenderer` seam that carries protocol-neutral output around a
//! frame's cell ANSI.

use cellblit::GraphemePool;
use cellblit::ansi::AnsiWriter;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::{Cell, CellContent};
use cellblit::color::Rgba;
use cellblit::renderer::FrameSideband;
use cellblit::retained::{
    PixelSource, Renderable, RenderableOptions, SidebandPass, SurfaceError, SurfaceOptions,
    SurfaceRenderable, TextRenderable, create_headless_renderer,
};
use cellblit::terminal::Capabilities;
use cellblit::terminal::graphics::{ImageId, Transport, kitty_virtual};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfixture";
const OTHER_PNG: &[u8] = b"\x89PNG\r\n\x1a\nother";

fn surface_options(id: ImageId, left: i32, top: i32, width: u32, height: u32) -> SurfaceOptions {
    SurfaceOptions::new(PixelSource::Png(PNG.to_vec()))
        .with_renderable(RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            ..Default::default()
        })
        .with_image_id(id)
}

fn rgba_options(id: ImageId, width: u32, height: u32, bytes: Vec<u8>) -> SurfaceOptions {
    SurfaceOptions::new(PixelSource::Rgba {
        width,
        height,
        bytes,
    })
    .with_renderable(RenderableOptions {
        left: 0,
        top: 0,
        width: Some(width),
        height: Some(height),
        ..Default::default()
    })
    .with_image_id(id)
}

fn kitty_capabilities() -> Capabilities {
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    caps
}

/// Render `cell` through the ANSI writer and return the emitted bytes as a
/// string. Multi-codepoint content is resolved through the crate's default
/// grapheme pool, which `GraphemePool::new` reaches for any global id.
fn cell_text(cell: &Cell) -> String {
    let pool = GraphemePool::new();
    let mut writer = AnsiWriter::new(Vec::new());
    writer.write_cell_with_pool_and_link(cell, &pool, None);
    String::from_utf8_lossy(writer.buffer()).into_owned()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    find_bytes(haystack, needle).is_some()
}

fn assert_buffer_region_empty(
    buffer: &OptimizedBuffer,
    x0: u32,
    y0: u32,
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    for y in y0..y0 + height {
        for x in x0..x0 + width {
            let cell = buffer.get(x, y).ok_or("cell in range")?;
            assert!(
                matches!(cell.content, CellContent::Empty),
                "cell ({x}, {y}) must stay untouched"
            );
        }
    }
    Ok(())
}

#[test]
fn surface_draws_exactly_its_rect_and_leaves_the_rest_untouched()
-> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(1)?;
    let mut renderer = create_headless_renderer(20, 10);
    renderer.set_headless_capabilities(kitty_capabilities());
    let surface = SurfaceRenderable::new(surface_options(id, 2, 1, 4, 2));
    renderer.root().add(Box::new(surface));

    let buffer = renderer.render_frame_headless();

    let mut painted = 0;
    for y in 0..buffer.height() {
        for x in 0..buffer.width() {
            let cell = buffer.get(x, y).ok_or("cell in range")?;
            let in_rect = (2..6).contains(&x) && (1..3).contains(&y);
            if in_rect {
                let row = u16::try_from(y - 1)?;
                let col = u16::try_from(x - 2)?;
                let expected = kitty_virtual::placeholder_cell(id, row, col)?;
                assert!(
                    cell_text(cell).contains(&expected.text()),
                    "cell ({x}, {y}) must hold the ({row}, {col}) placeholder cluster"
                );
                assert_eq!(
                    cell.fg,
                    Rgba::from_rgb_u8(expected.fg_rgb[0], expected.fg_rgb[1], expected.fg_rgb[2]),
                    "cell ({x}, {y}) foreground must carry the image id"
                );
                painted += 1;
            } else {
                assert!(
                    matches!(cell.content, CellContent::Empty),
                    "cell ({x}, {y}) is outside the surface's rect and must stay untouched"
                );
            }
        }
    }
    assert_eq!(painted, 8, "a 4x2 surface paints exactly 8 cells");

    Ok(())
}

#[test]
fn transmitted_surface_stays_silent_the_next_frame_but_keeps_drawing()
-> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(2)?;
    let mut renderer = create_headless_renderer(20, 10);
    renderer.set_headless_capabilities(kitty_capabilities());
    let surface = SurfaceRenderable::new(surface_options(id, 0, 0, 2, 1));
    renderer.root().add(Box::new(surface));

    let expected = kitty_virtual::placeholder_cell(id, 0, 0)?;

    let first_buffer = renderer.render_frame_headless();
    let first_cell = first_buffer.get(0, 0).ok_or("cell in range")?;
    assert!(cell_text(first_cell).contains(&expected.text()));

    let first_sideband = renderer.take_headless_sideband();
    assert!(!first_sideband.is_empty(), "frame 1 transmits the image");
    assert!(contains_bytes(
        first_sideband.before_cells(),
        format!("i={}", id.get()).as_bytes()
    ));
    assert!(contains_bytes(first_sideband.before_cells(), b"U=1"));

    let second_buffer = renderer.render_frame_headless();
    let second_cell = second_buffer.get(0, 0).ok_or("cell in range")?;
    assert!(cell_text(second_cell).contains(&expected.text()));

    let second_sideband = renderer.take_headless_sideband();
    assert!(
        second_sideband.is_empty(),
        "an already-transmitted image emits nothing on the next frame"
    );

    Ok(())
}

#[test]
fn set_source_deletes_the_old_image_before_the_new_transfer()
-> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(3)?;
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(id, 0, 0, 2, 2));

    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
    assert!(!first.is_empty());
    assert_eq!(surface.last_error(), None);

    surface.set_source(PixelSource::Png(OTHER_PNG.to_vec()));
    assert_eq!(
        surface.image_id(),
        id,
        "a caller-supplied id is kept across set_source"
    );

    let mut second = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &caps), &mut second);
    assert!(!second.is_empty());

    let before = second.before_cells();
    let delete_at = find_bytes(before, b"a=d").ok_or("delete command present")?;
    let transfer_at = find_bytes(before, b"a=t").ok_or("transfer command present")?;
    assert!(
        delete_at < transfer_at,
        "the old image's delete must precede the new source's transfer"
    );

    Ok(())
}

#[test]
fn kitty_off_draws_and_emits_nothing() -> Result<(), Box<dyn std::error::Error>> {
    let caps = Capabilities::default();
    assert!(!caps.kitty_graphics);

    let mut surface = SurfaceRenderable::new(surface_options(ImageId::new(4)?, 0, 0, 3, 3));
    let mut out = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut out);
    assert!(out.is_empty());
    assert_eq!(surface.last_error(), None);

    let mut buffer = OptimizedBuffer::new(10, 10);
    surface.render(&mut buffer, 0.0);
    assert_buffer_region_empty(&buffer, 0, 0, 3, 3)?;

    Ok(())
}

#[test]
fn oversized_placement_is_refused_without_calling_the_encoder()
-> Result<(), Box<dyn std::error::Error>> {
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(ImageId::new(5)?, 0, 0, 300, 1));

    let mut out = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut out);
    assert!(out.is_empty());
    assert!(matches!(
        surface.last_error(),
        Some(SurfaceError::PlacementTooLarge {
            width: 300,
            height: 1
        })
    ));

    Ok(())
}

#[test]
fn resize_deletes_and_re_transfers_under_the_same_id() -> Result<(), Box<dyn std::error::Error>> {
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(ImageId::new(6)?, 0, 0, 4, 2));

    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
    assert!(!first.is_empty());

    surface.state.width = Some(6);

    let mut second = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &caps), &mut second);
    assert!(!second.is_empty(), "a resize re-transmits the image");

    let before = second.before_cells();
    let delete_at = find_bytes(before, b"a=d").ok_or("delete command present")?;
    let transfer_at = find_bytes(before, b"a=t").ok_or("transfer command present")?;
    assert!(
        delete_at < transfer_at,
        "the stale placement's delete must precede the resized re-transfer"
    );

    Ok(())
}

#[test]
fn a_tree_without_a_surface_produces_an_empty_headless_sideband()
-> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = create_headless_renderer(10, 5);
    renderer.set_headless_capabilities(kitty_capabilities());
    let text = TextRenderable::new("only-text", "hello", RenderableOptions::default());
    renderer.root().add(Box::new(text));

    let _ = renderer.render_frame_headless();
    let sideband = renderer.take_headless_sideband();
    assert!(sideband.is_empty());

    Ok(())
}

#[test]
fn allocated_ids_are_distinct_and_nonzero() {
    let first = SurfaceRenderable::new(SurfaceOptions::new(PixelSource::Png(PNG.to_vec())));
    let second = SurfaceRenderable::new(SurfaceOptions::new(PixelSource::Png(PNG.to_vec())));

    assert_ne!(
        first.image_id(),
        second.image_id(),
        "two surfaces that both allocate an id must not collide"
    );
    assert_ne!(first.image_id().get(), 0);
    assert_ne!(second.image_id().get(), 0);
}

#[test]
fn set_source_changes_id_only_when_allocated() -> Result<(), Box<dyn std::error::Error>> {
    let mut allocated = SurfaceRenderable::new(SurfaceOptions::new(PixelSource::Png(PNG.to_vec())));
    let original_id = allocated.image_id();
    allocated.set_source(PixelSource::Png(OTHER_PNG.to_vec()));
    assert_ne!(
        allocated.image_id(),
        original_id,
        "an allocated id changes on set_source"
    );

    let caller_id = ImageId::new(101)?;
    let mut with_caller_id = SurfaceRenderable::new(
        SurfaceOptions::new(PixelSource::Png(PNG.to_vec())).with_image_id(caller_id),
    );
    with_caller_id.set_source(PixelSource::Png(OTHER_PNG.to_vec()));
    assert_eq!(
        with_caller_id.image_id(),
        caller_id,
        "a caller-supplied id is kept across set_source"
    );

    Ok(())
}

#[test]
fn destroy_while_attached_deletes_once_and_stays_silent() -> Result<(), Box<dyn std::error::Error>>
{
    let id = ImageId::new(10)?;
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(id, 0, 0, 2, 2));

    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
    assert!(!first.is_empty(), "frame 1 transmits");

    surface.destroy();

    let mut second = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &caps), &mut second);
    assert!(
        contains_bytes(second.before_cells(), b"a=d"),
        "destroy schedules a delete for the next walk"
    );
    assert!(
        !contains_bytes(second.before_cells(), b"a=t"),
        "a destroyed surface must never re-transmit"
    );

    let mut buffer = OptimizedBuffer::new(10, 10);
    surface.render(&mut buffer, 0.0);
    assert_buffer_region_empty(&buffer, 0, 0, 2, 2)?;

    let mut third = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(3, &caps), &mut third);
    assert!(
        third.is_empty(),
        "a destroyed surface stays silent on every later frame too"
    );

    Ok(())
}

#[test]
fn detach_then_reattach_deletes_then_retransfers() -> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(11)?;
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(id, 0, 0, 2, 2));

    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
    assert!(!first.is_empty());

    // A parent's `remove`/`detach_child_at` calls `on_remove` on the way out;
    // the renderable stops being walked until something re-adds it.
    surface.on_remove();

    let mut second = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &caps), &mut second);
    assert!(
        !second.is_empty(),
        "re-attaching a detached surface re-transmits its image"
    );

    let before = second.before_cells();
    let delete_at = find_bytes(before, b"a=d").ok_or("delete command present")?;
    let transfer_at = find_bytes(before, b"a=t").ok_or("transfer command present")?;
    assert!(
        delete_at < transfer_at,
        "the stale image's delete must precede the re-transfer"
    );

    Ok(())
}

#[test]
fn kitty_turning_off_after_transmit_stops_drawing() -> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(12)?;
    let on_caps = kitty_capabilities();
    let off_caps = Capabilities::default();
    let mut surface = SurfaceRenderable::new(surface_options(id, 0, 0, 2, 2));

    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &on_caps), &mut first);
    assert!(!first.is_empty());

    let mut second = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &off_caps), &mut second);
    assert!(second.is_empty(), "kitty off emits nothing");

    let mut buffer = OptimizedBuffer::new(10, 10);
    surface.render(&mut buffer, 0.0);
    assert_buffer_region_empty(&buffer, 0, 0, 2, 2)?;

    Ok(())
}

#[test]
fn zero_size_rect_is_a_silent_no_op() -> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(13)?;
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(id, 0, 0, 0, 0));

    let mut out = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut out);
    assert!(out.is_empty());
    assert_eq!(surface.last_error(), None);

    let mut buffer = OptimizedBuffer::new(10, 10);
    surface.render(&mut buffer, 0.0);
    assert_buffer_region_empty(&buffer, 0, 0, 10, 10)?;

    Ok(())
}

#[test]
fn headless_sideband_accumulates_until_taken() -> Result<(), Box<dyn std::error::Error>> {
    let first_id = ImageId::new(14)?;
    let second_id = ImageId::new(15)?;
    let mut renderer = create_headless_renderer(20, 10);
    renderer.set_headless_capabilities(kitty_capabilities());

    let first_surface = SurfaceRenderable::new(surface_options(first_id, 0, 0, 2, 1));
    renderer.root().add(Box::new(first_surface));
    let _ = renderer.render_frame_headless();

    let second_surface = SurfaceRenderable::new(surface_options(second_id, 5, 0, 2, 1));
    renderer.root().add(Box::new(second_surface));
    let _ = renderer.render_frame_headless();

    let sideband = renderer.take_headless_sideband();
    assert!(
        contains_bytes(
            sideband.before_cells(),
            format!("i={}", first_id.get()).as_bytes()
        ),
        "frame 1's transfer must still be present after frame 2, since nothing took it"
    );
    assert!(
        contains_bytes(
            sideband.before_cells(),
            format!("i={}", second_id.get()).as_bytes()
        ),
        "frame 2's transfer must also be present"
    );

    let next = renderer.take_headless_sideband();
    assert!(next.is_empty(), "taking drains the accumulator");

    Ok(())
}

#[test]
fn tmux_passthrough_wraps_the_transfer() -> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(16)?;
    let caps = kitty_capabilities();
    let options = SurfaceOptions::new(PixelSource::Png(PNG.to_vec()))
        .with_renderable(RenderableOptions {
            width: Some(2),
            height: Some(2),
            ..Default::default()
        })
        .with_image_id(id)
        .with_transport(Transport::TmuxPassthrough);
    let mut surface = SurfaceRenderable::new(options);

    let mut out = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut out);
    assert!(!out.is_empty());
    assert!(
        contains_bytes(out.before_cells(), b"\x1bPtmux;"),
        "TmuxPassthrough must wrap the transfer in a tmux DCS passthrough"
    );

    Ok(())
}

#[test]
fn retained_image_survives_removal_and_the_caller_deletes_it()
-> Result<(), Box<dyn std::error::Error>> {
    // A transcript commits the placeholder cells into scrollback and drops
    // the node; the committed cells must keep drawing, so removal emits no
    // delete. The caller later evicts and deletes the id itself.
    let id = ImageId::new(13)?;
    let caps = kitty_capabilities();
    let options = surface_options(id, 0, 0, 2, 2).with_retain_image_on_remove(true);
    let mut surface = SurfaceRenderable::new(options);

    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
    assert!(
        contains_bytes(first.before_cells(), b"a=t"),
        "first frame transfers"
    );

    let mut buffer = OptimizedBuffer::new(4, 4);
    surface.render(&mut buffer, 0.0);
    let committed: Vec<Cell> = (0..2)
        .flat_map(|y| (0..2).map(move |x| (x, y)))
        .filter_map(|(x, y)| buffer.get(x, y).copied())
        .collect();
    assert_eq!(committed.len(), 4);
    let expected_fg = kitty_virtual::placeholder_cell(id, 0, 0)?.fg_rgb;
    assert!(
        committed.iter().all(|cell| {
            let [r, g, b] = expected_fg;
            cell.fg == Rgba::from_rgb_u8(r, g, b)
        }),
        "committed placeholder cells carry the image id in their colour"
    );

    surface.on_remove();
    let mut after_remove = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &caps), &mut after_remove);
    assert!(
        !contains_bytes(after_remove.before_cells(), b"a=d"),
        "a retained image is not deleted on removal"
    );

    let eviction = SurfaceRenderable::delete_sideband(id, Transport::Direct)?;
    assert!(
        contains_bytes(eviction.before_cells(), b"a=d")
            || contains_bytes(eviction.after_cells(), b"a=d")
    );
    assert!(
        contains_bytes(eviction.before_cells(), b"i=13")
            || contains_bytes(eviction.after_cells(), b"i=13")
    );
    Ok(())
}

#[test]
fn default_surface_still_deletes_on_removal() -> Result<(), Box<dyn std::error::Error>> {
    // Guard for the guard: without the retain option the old behaviour holds.
    let id = ImageId::new(14)?;
    let caps = kitty_capabilities();
    let mut surface = SurfaceRenderable::new(surface_options(id, 0, 0, 2, 2));
    let mut first = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut first);
    surface.on_remove();
    let mut after = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(2, &caps), &mut after);
    assert!(
        contains_bytes(after.before_cells(), b"a=d"),
        "default removal deletes"
    );
    Ok(())
}

#[test]
fn an_rgba_surface_transmits_a_raw_f32_image() -> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(20)?;
    let caps = kitty_capabilities();
    // A 2x2 RGBA image is 16 bytes.
    let mut surface = SurfaceRenderable::new(rgba_options(id, 2, 2, vec![0u8; 16]));
    let mut frame = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut frame);
    let before = frame.before_cells();
    assert!(
        contains_bytes(before, b"f=32"),
        "raw RGBA transmits as kitty f=32"
    );
    assert!(contains_bytes(before, b"a=t"), "a transfer is emitted");
    assert!(contains_bytes(before, b"i=20"), "under the image id");
    assert!(
        surface.last_error().is_none(),
        "a well-formed RGBA image does not error"
    );
    Ok(())
}

#[test]
fn an_rgba_length_mismatch_is_a_typed_error() -> Result<(), Box<dyn std::error::Error>> {
    let id = ImageId::new(21)?;
    let caps = kitty_capabilities();
    // 2x2 needs 16 bytes; give 10.
    let mut surface = SurfaceRenderable::new(rgba_options(id, 2, 2, vec![0u8; 10]));
    let mut frame = FrameSideband::default();
    surface.emit_sideband(SidebandPass::new(1, &caps), &mut frame);
    assert!(frame.is_empty(), "a mismatched RGBA image emits no bytes");
    assert!(surface.last_error().is_some(), "and records a typed error");
    Ok(())
}
