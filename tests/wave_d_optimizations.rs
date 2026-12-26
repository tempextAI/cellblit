//! Wave D behavioral verification: render caching for `ImageRenderable`,
//! `TerminalRenderable`, and `TextTableRenderable`, plus the promoted
//! `cellblit::input::InputPump` and `ProbeFilter` APIs.

use std::time::Instant;

use cellblit::input::{
    Event, InputPump, InputSource, KeyCode, KeyEvent, LONE_ESC_DELAY, ProbeFilter, TaggedEvent,
};
use cellblit::retained::{
    Renderable, TextTableOptions, TextTableRenderable, create_headless_renderer_with_config,
};
use cellblit::terminal::CapabilityQueryState;
use cellblit::{
    CliRendererConfig, OptimizedBuffer, Renderer, RendererOptions, Rgba, TextChunk,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn chunk(text: &str) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg: None,
        bg: None,
        attributes: None,
        link: None,
    }
}

#[test]
fn d1_text_table_caches_rendered_cells_and_invalidates_on_change() {
    let content = vec![
        vec![Some(vec![chunk("Service")]), Some(vec![chunk("Status")])],
        vec![Some(vec![chunk("renderer")]), Some(vec![chunk("healthy")])],
    ];
    let mut opts = TextTableOptions::default();
    opts.renderable.width = Some(28);
    opts.content = content;
    let mut table = TextTableRenderable::new(opts);

    let mut frame_a = OptimizedBuffer::new(40, 12);
    let mut frame_b = OptimizedBuffer::new(40, 12);
    table.render(&mut frame_a, 0.0);
    assert_eq!(table.cell_cache_stats().rebuilds, 1);
    assert_eq!(table.cell_cache_stats().hits, 0);

    table.render(&mut frame_b, 0.0);
    assert_eq!(table.cell_cache_stats().rebuilds, 1);
    assert_eq!(table.cell_cache_stats().hits, 1);
    assert_eq!(
        frame_a.cells(),
        frame_b.cells(),
        "cached draw must match first draw cell-for-cell"
    );

    // Negative control 1: content change invalidates cache and updates pixels.
    table.set_content(vec![
        vec![Some(vec![chunk("Service")]), Some(vec![chunk("Status")])],
        vec![Some(vec![chunk("renderer")]), Some(vec![chunk("degraded")])],
    ]);
    let mut frame_c = OptimizedBuffer::new(40, 12);
    table.render(&mut frame_c, 0.0);
    assert_eq!(table.cell_cache_stats().rebuilds, 2);
    assert_ne!(
        frame_a.cells(),
        frame_c.cells(),
        "content mutation must change rendered cells"
    );

    // Negative control 2: foreground color change invalidates cache.
    table.set_fg(Rgba::from_rgb_u8(250, 200, 90));
    let mut frame_d = OptimizedBuffer::new(40, 12);
    table.render(&mut frame_d, 0.0);
    assert_eq!(table.cell_cache_stats().rebuilds, 3);
    assert_ne!(frame_c.cells(), frame_d.cells());

    // Negative control 3: width change invalidates cache.
    table.set_width(Some(36));
    let mut frame_e = OptimizedBuffer::new(40, 12);
    table.render(&mut frame_e, 0.0);
    assert_eq!(table.cell_cache_stats().rebuilds, 4);
}

#[cfg(feature = "image")]
#[test]
fn d1_image_renderable_caches_blocks_and_sixel_frames() -> TestResult {
    use cellblit::NativeImage;
    use cellblit::renderer::FrameSideband;
    use cellblit::retained::{
        ImageCrop, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions,
        ImageRenderableSource, RenderableOptions, SidebandPass,
    };
    use cellblit::terminal::Capabilities;

    let make_rgba = |r: u8, g: u8, b: u8| -> Result<NativeImage, Box<dyn std::error::Error>> {
        let mut rgba = Vec::with_capacity(16 * 16 * 4);
        for y in 0..16u8 {
            for x in 0..16u8 {
                rgba.extend_from_slice(&[r.saturating_add(x * 4), g.saturating_add(y * 4), b, 255]);
            }
        }
        Ok(NativeImage::from_rgba(rgba, 16, 16)?)
    };

    // Blocks cache: second render at same geometry hits cache with identical cells.
    let mut img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left: 2,
            top: 1,
            width: Some(8),
            height: Some(4),
            ..RenderableOptions::default()
        },
        source: Some(ImageRenderableSource::Image(make_rgba(30, 80, 180)?)),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Blocks,
        ..ImageRenderableOptions::default()
    });

    let mut buf_a = OptimizedBuffer::new(20, 10);
    let mut buf_b = OptimizedBuffer::new(20, 10);
    img.render(&mut buf_a, 0.0);
    assert_eq!(img.cache_stats().blocks_misses, 1);
    assert_eq!(img.cache_stats().blocks_hits, 0);

    img.render(&mut buf_b, 0.0);
    assert_eq!(img.cache_stats().blocks_misses, 1);
    assert_eq!(img.cache_stats().blocks_hits, 1);
    assert_eq!(buf_a.cells(), buf_b.cells());

    // Negative control: crop change invalidates Blocks cache and changes output.
    img.set_crop(Some(ImageCrop {
        left: 8,
        top: 8,
        width: 8,
        height: 8,
    }))?;
    let mut buf_c = OptimizedBuffer::new(20, 10);
    img.render(&mut buf_c, 0.0);
    assert_eq!(img.cache_stats().blocks_misses, 2);
    assert_ne!(buf_a.cells(), buf_c.cells());

    // Sixel cache: second emit_sideband at same placement/clip hits cache with identical bytes.
    let mut sixel_img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left: 1,
            top: 1,
            width: Some(6),
            height: Some(3),
            ..RenderableOptions::default()
        },
        source: Some(ImageRenderableSource::Image(make_rgba(20, 140, 60)?)),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Sixel,
        has_pixel_resolution: true,
        ..ImageRenderableOptions::default()
    });
    let mut caps = Capabilities::default();
    caps.sixel = true;
    caps.sixel_color_registers = Some(64);

    let mut pass = SidebandPass::new(1, &caps);
    pass.cell_pixel_size = Some((8, 16));
    let mut out_a = FrameSideband::default();
    sixel_img.emit_sideband(pass, &mut out_a);
    assert!(!out_a.is_empty());
    assert_eq!(sixel_img.cache_stats().sixel_misses, 1);
    assert_eq!(sixel_img.cache_stats().sixel_hits, 0);

    let mut pass_b = SidebandPass::new(2, &caps);
    pass_b.cell_pixel_size = Some((8, 16));
    let mut out_b = FrameSideband::default();
    sixel_img.emit_sideband(pass_b, &mut out_b);
    assert_eq!(sixel_img.cache_stats().sixel_misses, 1);
    assert_eq!(sixel_img.cache_stats().sixel_hits, 1);
    assert_eq!(out_b.before_cells(), b"");
    assert_eq!(
        out_b.after_cells(),
        b"",
        "unchanged Sixel frame sends nothing on an incremental diff"
    );
    assert_eq!(
        out_b.on_full_repaint(),
        out_a.after_cells(),
        "unchanged Sixel frame holds the cached payload for full repaints"
    );
    assert_eq!(out_b.reserved_regions(), out_a.reserved_regions());

    // Negative control: source change invalidates Sixel cache and changes wire bytes.
    sixel_img.set_source(Some(ImageRenderableSource::Image(make_rgba(190, 40, 20)?)));
    let mut pass_c = SidebandPass::new(3, &caps);
    pass_c.cell_pixel_size = Some((8, 16));
    let mut out_c = FrameSideband::default();
    sixel_img.emit_sideband(pass_c, &mut out_c);
    assert_eq!(sixel_img.cache_stats().sixel_misses, 2);
    assert_ne!(out_a, out_c);
    Ok(())
}

#[cfg(feature = "terminal-embed")]
#[test]
fn d1_terminal_renderable_scissor_clamp_and_ascii_fast_path_match_unclipped() -> TestResult {
    use cellblit::buffer::ClipRect;
    use cellblit::cell::CellContent;
    use cellblit::retained::{RenderableOptions, TerminalOptions, TerminalRenderable};
    const ASCII_ROW_FG: Rgba = Rgba::from_rgb_u8(90, 200, 250);

    let mut term = TerminalRenderable::new(
        "term",
        TerminalOptions {
            cols: Some(20),
            rows: Some(6),
            renderable: RenderableOptions {
                left: 2,
                top: 1,
                ..RenderableOptions::default()
            },
            ..TerminalOptions::default()
        },
    )?;

    // Mix plain ASCII, SGR color/bold, and wide CJK glyphs.
    term.write(b"Header 0123456789\r\n");
    term.write(b"\x1b[1;38;2;90;200;250mASCII fast path\x1b[0m\r\n");
    term.write("Wide \u{6F22}\u{5B57} ok\r\n".as_bytes());
    term.write(b"\x1b[7mInverse row\x1b[0m\r\n");

    let mut full = OptimizedBuffer::new(30, 10);
    term.render(&mut full, 0.0);

    let clip = ClipRect::new(5, 2, 10, 3);
    let mut clipped = OptimizedBuffer::new(30, 10);
    clipped.push_scissor(clip);
    assert_eq!(clipped.current_scissor(), clip);
    term.render(&mut clipped, 0.0);
    clipped.pop_scissor();

    // Concrete behavioral cell pins inside and outside the scissor region.
    let inside_ascii = clipped.get(5, 2).ok_or("inside ASCII cell at (5, 2)")?;
    assert_eq!(inside_ascii.content, CellContent::Char('I'));
    assert_eq!(inside_ascii.fg, ASCII_ROW_FG);
    let inside_wide = clipped.get(7, 3).ok_or("inside CJK cell at (7, 3)")?;
    assert_eq!(inside_wide.content, CellContent::Char('\u{6F22}'));
    let full_header = full.get(2, 1).ok_or("unclipped header cell at (2, 1)")?;
    let clipped_header = clipped.get(2, 1).ok_or("clipped header cell at (2, 1)")?;
    assert_eq!(full_header.content, CellContent::Char('H'));
    assert_eq!(clipped_header.content, CellContent::Empty);
    assert_ne!(clipped_header, full_header);

    for y in 0..10u32 {
        for x in 0..30u32 {
            let inside = clip.contains(x as i32, y as i32);
            if inside {
                assert_eq!(
                    clipped.get(x, y),
                    full.get(x, y),
                    "mismatch inside scissor at ({x}, {y})"
                );
            } else {
                // Negative control: cells outside scissor must remain default empty.
                assert_eq!(
                    clipped.get(x, y),
                    OptimizedBuffer::new(1, 1).get(0, 0),
                    "unexpected draw outside scissor at ({x}, {y})"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn d2_promoted_input_pump_filters_probes_and_releases_lone_escape() -> TestResult {
    let mut renderer =
        Renderer::new_with_writer(20, 6, RendererOptions::default(), Box::new(Vec::new()))?;
    let mut pump = InputPump::new();

    // DA1 reply between keystrokes is stripped by Renderer's ProbeFilter impl.
    let events = pump.ingest_filtered(b"a\x1b[?62;4c\x1b[Ab", &mut renderer);
    let keys: Vec<KeyCode> = events
        .iter()
        .filter_map(|t| match &t.event {
            Event::Key(k) => Some(k.code),
            _ => None,
        })
        .collect();
    assert_eq!(
        keys,
        vec![KeyCode::Char('a'), KeyCode::Up, KeyCode::Char('b')]
    );
    assert!(events.iter().all(|t| t.source == InputSource::Real));

    // Lone ESC is held by ProbeFilter, flushed on idle, then emitted after LONE_ESC_DELAY.
    let mut cli = create_headless_renderer_with_config(CliRendererConfig::default());
    let initial = pump.ingest_filtered(b"\x1b", &mut cli);
    assert_eq!(initial.len(), 0);

    let flushed = pump.flush_pending(&mut cli);
    assert_eq!(flushed.len(), 0);

    let t0 = Instant::now();
    assert_eq!(pump.release_lone_escape_at(t0, false).len(), 0);
    let emitted = pump.release_lone_escape_at(t0 + LONE_ESC_DELAY, false);
    assert_eq!(emitted.len(), 1);
    assert!(matches!(
        emitted[0],
        TaggedEvent {
            event: Event::Key(KeyEvent {
                code: KeyCode::Esc,
                ..
            }),
            source: InputSource::Real,
        }
    ));

    // CapabilityQueryState also implements ProbeFilter directly.
    let mut query_state = CapabilityQueryState::new();
    let passthrough = query_state.filter_input(b"x\x1b[?62;4cy");
    assert_eq!(passthrough, b"xy");

    // Synthetic injection keeps InputSource::Synthetic.
    pump.inject_synthetic(Event::Key(KeyEvent::char('z')));
    let drained = pump.drain_synthetic();
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].source, InputSource::Synthetic);
    Ok(())
}
