//! Behavioral end-to-end tests for Cycle 6 upstream `anomalyco/opentui` parity:
//! - GH #52 / upstream PR #1888: user `ImageCrop` on `ImageRenderable`
//! - GH #40 / upstream PR #1783: frame diff vs full-repaint verification mode
//! - GH #34 / upstream PR #1807: late DA1 and OSC 11 terminal replies after probe deadline
//! - GH #58 / upstream PR #1918: `on_resize` notification before the first frame

use std::cell::{Cell, RefCell};
use std::io::{self, Write};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use cellblit::buffer::OptimizedBuffer;
use cellblit::renderer::{Rect, Renderer, RendererOptions};
use cellblit::retained::{
    Renderable, RenderableEvent, RenderableState, create_headless_renderer,
};
use cellblit::style::Style;
use cellblit::terminal::{Capabilities, ColorScheme, Terminal};

#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn take_bytes(&self) -> Vec<u8> {
        let mut guard = self.0.lock().expect("writer lock");
        std::mem::take(&mut *guard)
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().expect("writer lock").extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// ============================================================================
// GH #52 — Upstream PR #1888: ImageRenderable user crop (`ImageCrop`)
// ============================================================================

#[cfg(feature = "image")]
#[test]
fn image_renderable_crop_fits_region_across_protocols_and_rejects_invalid_crop() {
    use cellblit::image::NativeImage;
    use cellblit::renderer::FrameSideband;
    use cellblit::retained::surface::SurfacePlacement;
    use cellblit::retained::{
        ImageCrop, ImageFit, ImageProtocol, ImageRenderable, ImageRenderableError,
        ImageRenderableOptions, ImageRenderableSource, RenderableOptions, SidebandPass,
    };

    // 8x8 RGBA image divided into 4 distinct solid 4x4 quadrants:
    // top-left: red, top-right: green, bottom-left: blue, bottom-right: yellow.
    let mut rgba = vec![0_u8; 8 * 8 * 4];
    for y in 0..8_usize {
        for x in 0..8_usize {
            let color = match (x >= 4, y >= 4) {
                (false, false) => [255, 0, 0, 255], // red
                (true, false) => [0, 255, 0, 255],  // green
                (false, true) => [0, 0, 255, 255],  // blue
                (true, true) => [255, 255, 0, 255], // yellow
            };
            let idx = (y * 8 + x) * 4;
            rgba[idx..idx + 4].copy_from_slice(&color);
        }
    }
    let image = NativeImage::from_rgba(rgba, 8, 8).expect("valid 8x8 RGBA");

    let errors: Rc<RefCell<Vec<ImageRenderableError>>> = Rc::new(RefCell::new(Vec::new()));
    let errors_cb = Rc::clone(&errors);

    let mut renderable = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            left: 0,
            top: 0,
            width: Some(4),
            height: Some(2),
            ..Default::default()
        },
        source: Some(ImageRenderableSource::Image(image)),
        fit: ImageFit::Fit,
        protocol: ImageProtocol::Blocks,
        cell_aspect_ratio: Some(2.0),
        on_error: Some(Box::new(move |err| {
            errors_cb.borrow_mut().push(err.clone());
        })),
        ..Default::default()
    });
    assert_eq!(renderable.crop(), None);

    // 1. Blocks protocol: crop top-right GREEN quadrant (4, 0, 4, 4).
    let green_crop = ImageCrop {
        left: 4,
        top: 0,
        width: 4,
        height: 4,
    };
    renderable
        .set_crop(Some(green_crop))
        .expect("valid crop succeeds");
    assert_eq!(renderable.crop(), Some(green_crop));
    assert!(errors.borrow().is_empty());

    let caps_blocks = Capabilities::default();
    let mut sideband = FrameSideband::default();
    renderable.emit_sideband(SidebandPass::new(1, &caps_blocks), &mut sideband);
    let mut buf = OptimizedBuffer::new(4, 2);
    renderable.render(&mut buf, 0.0);

    // Every painted cell inside the fitted 4x2 box must carry pure green (no red/blue/yellow leak).
    let mut saw_green = false;
    for y in 0..2 {
        for x in 0..4 {
            let cell = buf.get(x, y).expect("cell");
            let visible = match cell.content {
                cellblit::cell::CellContent::Char('█') => cell.fg,
                cellblit::cell::CellContent::Char(' ')
                | cellblit::cell::CellContent::Empty => cell.bg,
                _ => {
                    assert!(
                        cell.fg.g > 0.8 && cell.fg.r < 0.15 && cell.fg.b < 0.15,
                        "cropped block fg at ({x},{y}) leaked non-green color: {:?}",
                        cell.fg
                    );
                    cell.bg
                }
            };
            assert!(
                visible.g > 0.8 && visible.r < 0.15 && visible.b < 0.15,
                "cropped block at ({x},{y}) leaked non-green color: {visible:?} (content={:?}, fg={:?}, bg={:?})",
                cell.content,
                cell.fg,
                cell.bg
            );
            saw_green = true;
        }
    }
    assert!(saw_green, "expected green cells from cropped quadrant");

    // 2. Fit applies to the CROPPED region, not the whole source:
    // Whole 8x8 image has aspect 1:1 -> fitted inside (8, 4) with cell_aspect=2.0 is (8, 4).
    // Cropping to a 2x8 vertical strip (aspect 1:4) must fit to a narrow width (< 8),
    // whereas uncropped fits to width 8.
    let uncropped_fit = ImageRenderable::get_fitted_size_for(ImageFit::Fit, 8, 4, 2.0, 8, 8);
    assert_eq!(uncropped_fit, (8, 4));
    let tall_crop = ImageCrop {
        left: 0,
        top: 0,
        width: 2,
        height: 8,
    };
    renderable
        .set_crop(Some(tall_crop))
        .expect("valid tall crop");
    let cropped_fit = renderable.get_fitted_size(8, 4, 2.0);
    assert_eq!(
        cropped_fit,
        (2, 4),
        "ImageFit::Fit must apply to cropped 2x8 region, not full 8x8 source"
    );

    // 3. Negative controls: invalid crops report onError, return Err(InvalidCrop),
    // and KEEP the previous valid crop intact.
    let out_of_bounds = ImageCrop {
        left: 6,
        top: 0,
        width: 4,
        height: 4,
    };
    let err = renderable
        .set_crop(Some(out_of_bounds))
        .expect_err("out-of-bounds crop must fail");
    assert!(matches!(err, ImageRenderableError::InvalidCrop(_)));
    assert_eq!(
        renderable.crop(),
        Some(tall_crop),
        "previous valid crop must be preserved after out-of-bounds error"
    );
    assert_eq!(errors.borrow().len(), 1);
    assert!(matches!(
        renderable.load_error(),
        Some(ImageRenderableError::InvalidCrop(_))
    ));

    let zero_width_nonzero_origin = ImageCrop {
        left: 1,
        top: 0,
        width: 0,
        height: 4,
    };
    let err2 = renderable
        .set_crop(Some(zero_width_nonzero_origin))
        .expect_err("zero-width non-all-zero crop must fail");
    assert!(matches!(err2, ImageRenderableError::InvalidCrop(_)));
    assert_eq!(renderable.crop(), Some(tall_crop));
    assert_eq!(errors.borrow().len(), 2);

    // 4. Kitty direct placement emits source rect x/y/w/h matching the crop,
    // reuses the upload across crop changes, and still deletes the placement if
    // hidden after a crop change before the next visible frame.
    renderable
        .set_crop(Some(green_crop))
        .expect("restore green crop");
    renderable.set_protocol(ImageProtocol::Kitty);
    renderable.set_kitty_placement(SurfacePlacement::KittyDirect);
    let mut kitty_caps = Capabilities::default();
    kitty_caps.kitty_graphics = true;
    let mut sb_kitty = FrameSideband::default();
    renderable.emit_sideband(SidebandPass::new(2, &kitty_caps), &mut sb_kitty);
    let wire = String::from_utf8_lossy(sb_kitty.after_cells());
    assert!(
        wire.contains("x=4")
            && wire.contains("y=0")
            && wire.contains("w=4")
            && wire.contains("h=4"),
        "Kitty direct placement must carry cropped source rect (4,0,4,4), got: {wire:?}"
    );

    let blue_crop = ImageCrop {
        left: 0,
        top: 4,
        width: 4,
        height: 4,
    };
    renderable.set_crop(Some(blue_crop)).expect("blue crop");
    let mut sb_kitty2 = FrameSideband::default();
    renderable.emit_sideband(SidebandPass::new(3, &kitty_caps), &mut sb_kitty2);
    let wire2 = String::from_utf8_lossy(sb_kitty2.after_cells());
    assert!(
        !wire2.contains("a=t"),
        "Kitty direct crop change must reuse held PNG without re-transferring: {wire2:?}"
    );
    assert!(
        wire2.contains("a=p")
            && wire2.contains("x=0")
            && wire2.contains("y=4")
            && wire2.contains("w=4")
            && wire2.contains("h=4"),
        "Kitty direct placement must update source rect to (0,4,4,4), got: {wire2:?}"
    );

    // Hide after another crop change BEFORE a visible frame: delete_placement must still fire.
    renderable
        .set_crop(Some(green_crop))
        .expect("crop before hide");
    renderable.set_visible(false);
    let mut sb_hide = FrameSideband::default();
    renderable.emit_sideband(SidebandPass::new(4, &kitty_caps), &mut sb_hide);
    let hide_wire = String::from_utf8_lossy(sb_hide.before_cells())
        + String::from_utf8_lossy(sb_hide.after_cells());
    assert!(
        hide_wire.contains("a=d"),
        "hiding after set_crop must still emit Kitty delete_placement, got: {hide_wire:?}"
    );
    renderable.set_visible(true);

    // 5. Kitty virtual with crop uploads cropped pixels and replaces when crop changes at same rect.
    renderable.set_kitty_placement(SurfacePlacement::KittyVirtual);
    let mut sb_virt1 = FrameSideband::default();
    renderable.emit_sideband(SidebandPass::new(5, &kitty_caps), &mut sb_virt1);
    assert!(
        !sb_virt1.is_empty(),
        "Kitty virtual should emit cropped upload"
    );
    renderable
        .set_crop(Some(blue_crop))
        .expect("virtual recrop");
    let mut sb_virt2 = FrameSideband::default();
    renderable.emit_sideband(SidebandPass::new(6, &kitty_caps), &mut sb_virt2);
    let virt2_wire = String::from_utf8_lossy(sb_virt2.before_cells())
        + String::from_utf8_lossy(sb_virt2.after_cells());
    assert!(
        virt2_wire.contains("a=d")
            && virt2_wire.contains("a=t,f=32,s=4,v=4")
            && virt2_wire.contains("a=p,U=1"),
        "Kitty virtual crop change at same rect must delete old upload and transmit 4x4 cropped virtual image, got: {virt2_wire:?}"
    );

    // 6. Sixel with crop emits a valid Sixel DCS payload.
    renderable.set_protocol(ImageProtocol::Sixel);
    let mut sixel_caps = Capabilities::default();
    sixel_caps.sixel = true;
    let mut sb_sixel = FrameSideband::default();
    renderable.emit_sideband(
        SidebandPass::new(7, &sixel_caps).with_cell_pixel_size(Some((8, 16))),
        &mut sb_sixel,
    );
    let sixel_bytes = sb_sixel.after_cells();
    assert!(
        sixel_bytes.windows(2).any(|w| w == b"\x1bP"),
        "Sixel with crop must emit DCS Sixel sequence"
    );

    // 7. ImageFit::Cover and Fill with crop stay inside the cropped region (no left-half red/blue leak).
    let right_half_crop = ImageCrop {
        left: 4,
        top: 0,
        width: 4,
        height: 8,
    };
    renderable.set_protocol(ImageProtocol::Blocks);
    renderable
        .set_crop(Some(right_half_crop))
        .expect("right-half crop");
    for fit in [ImageFit::Cover, ImageFit::Fill] {
        renderable.set_fit(fit);
        let mut sb = FrameSideband::default();
        renderable.emit_sideband(SidebandPass::new(8, &caps_blocks), &mut sb);
        let mut out = OptimizedBuffer::new(4, 2);
        renderable.render(&mut out, 0.0);
        for y in 0..2 {
            for x in 0..4 {
                let cell = out.get(x, y).expect("cell");
                // Right half has only green (0,255,0) and yellow (255,255,0): blue must stay near 0 and green high.
                let visible = match cell.content {
                    cellblit::cell::CellContent::Char('█') => cell.fg,
                    cellblit::cell::CellContent::Char(' ')
                    | cellblit::cell::CellContent::Empty => cell.bg,
                    _ => cell.fg,
                };
                assert!(
                    visible.g > 0.8 && visible.b < 0.15,
                    "{fit:?} with right-half crop leaked outside colors at ({x},{y}): {visible:?}"
                );
            }
        }
    }

    // 8. All-zero crop clears the crop back to the whole source.
    renderable.set_fit(ImageFit::Fit);
    renderable
        .set_crop(Some(ImageCrop {
            left: 0,
            top: 0,
            width: 0,
            height: 0,
        }))
        .expect("all-zero crop clears to full source");
    assert_eq!(renderable.crop(), None);
    assert_eq!(renderable.get_fitted_size(8, 4, 2.0), (8, 4));

    // 9. Overflowing crop rejected before set_source; valid pre-source crop that
    // exceeds a later smaller source falls back cleanly to the full source.
    let mut pre_source = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            width: Some(4),
            height: Some(2),
            ..Default::default()
        },
        protocol: ImageProtocol::Blocks,
        cell_aspect_ratio: Some(2.0),
        ..Default::default()
    });
    assert!(matches!(
        pre_source.set_crop(Some(ImageCrop {
            left: u32::MAX,
            top: 0,
            width: 1,
            height: 1,
        })),
        Err(ImageRenderableError::InvalidCrop(_))
    ));
    pre_source
        .set_crop(Some(ImageCrop {
            left: 4,
            top: 4,
            width: 4,
            height: 4,
        }))
        .expect("pre-source crop accepted before image dimensions are known");
    let tiny = NativeImage::from_rgba([255, 0, 0, 255].repeat(4), 2, 2).expect("2x2 image");
    pre_source.set_source(Some(ImageRenderableSource::Image(tiny)));
    assert_eq!(pre_source.get_fitted_size(4, 2, 2.0), (4, 2));
    let mut tiny_buf = OptimizedBuffer::new(4, 2);
    pre_source.render(&mut tiny_buf, 0.0);
}

// ============================================================================
// GH #40 — Upstream PR #1783: Diff-vs-full-repaint verification mode
// ============================================================================

#[derive(Debug)]
struct StealthMutateWidget {
    state: RenderableState,
    glyph: Rc<Cell<char>>,
}

impl Renderable for StealthMutateWidget {
    fn state(&self) -> &RenderableState {
        &self.state
    }
    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }
    fn hit_rect(&self, _w: u32, _h: u32) -> Option<Rect> {
        Some(Rect::new(0, 0, 4, 1))
    }
    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let ch = self.glyph.get();
        let text = format!("{ch}{ch}{ch}{ch}");
        buffer.draw_text(0, 0, &text, Style::NONE);
    }
}

#[test]
fn renderer_and_cli_renderer_verify_frame_diff_matches_full_repaint() {
    // 1. Primitive Renderer with verify_frame_diff enabled: full frame, partial diff,
    // wide-glyph replacement, row edit (ICH/DCH), alt-screen scroll shift, and
    // unchanged frame must all verify cleanly and match vt100 output.
    let writer = SharedWriter::default();
    let mut renderer = Renderer::new_with_writer(
        24,
        8,
        RendererOptions {
            use_alt_screen: true,
            hide_cursor: false,
            enable_mouse: false,
            query_capabilities: false,
        },
        Box::new(writer.clone()),
    )
    .expect("renderer");
    assert!(!renderer.verify_frame_diff(), "off by default");
    renderer.set_verify_frame_diff(true);
    assert!(renderer.verify_frame_diff());
    renderer.capabilities_mut().supports_line_edit = true;

    // Frame 1 (full repaint with unique rows + wide glyphs)
    renderer
        .buffer()
        .draw_text(0, 0, "中文 row zero abcdef", Style::NONE);
    for row in 1..8_u32 {
        renderer
            .buffer()
            .draw_text(0, row, &format!("scroll line #{row} payload"), Style::NONE);
    }
    renderer.present().expect("frame 1 verifies");

    // Frame 2 (wide-glyph replacement at identical columns + row insertion shift)
    renderer
        .buffer()
        .draw_text(0, 0, "日本 row zero Xabcdef", Style::NONE);
    for row in 1..8_u32 {
        renderer
            .buffer()
            .draw_text(0, row, &format!("scroll line #{row} payload"), Style::NONE);
    }
    renderer
        .present()
        .expect("frame 2 wide-glyph replacement + row edit verifies");

    // Frame 3 (scroll rows 1..7 up by 1 row to exercise scroll::detect + scroll_region)
    renderer
        .buffer()
        .draw_text(0, 0, "日本 row zero Xabcdef", Style::NONE);
    for row in 1..7_u32 {
        renderer.buffer().draw_text(
            0,
            row,
            &format!("scroll line #{} payload", row + 1),
            Style::NONE,
        );
    }
    renderer
        .buffer()
        .draw_text(0, 7, "scroll line #8 payload", Style::NONE);
    renderer.present().expect("frame 3 scroll shift verifies");

    // Frame 4 (unchanged frame)
    renderer
        .buffer()
        .draw_text(0, 0, "日本 row zero Xabcdef", Style::NONE);
    for row in 1..7_u32 {
        renderer.buffer().draw_text(
            0,
            row,
            &format!("scroll line #{} payload", row + 1),
            Style::NONE,
        );
    }
    renderer
        .buffer()
        .draw_text(0, 7, "scroll line #8 payload", Style::NONE);
    renderer.present().expect("frame 4 unchanged verifies");

    // Verify real emitted ANSI stream through vt100 matches final frame content.
    let bytes = writer.take_bytes();
    let mut vt = vt100::Parser::new(
        std::num::NonZeroU16::new(8).unwrap_or(std::num::NonZeroU16::MIN),
        std::num::NonZeroU16::new(24).unwrap_or(std::num::NonZeroU16::MIN),
        0,
    );
    vt.process(&bytes);
    assert_eq!(
        vt.screen().contents().lines().next().map(str::trim_end),
        Some("日本 row zero Xabcdef")
    );
    assert_eq!(
        vt.screen().contents().lines().nth(7).map(str::trim_end),
        Some("scroll line #8 payload")
    );

    // 2. Retained CliRenderer skipped-frame verification + negative control:
    // Mutating output without marking dirty must be caught when verify_frame_diff is on.
    let glyph = Rc::new(Cell::new('A'));
    let mut cli = create_headless_renderer(8, 2);
    cli.set_reuse_clean_frames(true);
    cli.set_verify_frame_diff(true);
    assert!(cli.verify_frame_diff());

    let state = RenderableState {
        id: "stealth".to_string(),
        width: Some(4),
        height: Some(1),
        ..Default::default()
    };
    cli.root().add(Box::new(StealthMutateWidget {
        state,
        glyph: Rc::clone(&glyph),
    }));

    // Frame 1 draws 'AAAA' -> succeeds.
    cli.render_frame().expect("initial frame succeeds");
    // Frame 2 is genuinely unchanged (skipped) -> succeeds.
    cli.render_frame().expect("clean unchanged frame verifies");

    // Negative control: stealth mutation without mark_dirty() makes skipped frame stale!
    glyph.set('B');
    let err = cli
        .render_frame()
        .expect_err("verify_frame_diff must catch stale skipped frame mismatch");
    let msg = err.to_string();
    assert!(
        msg.contains("(0, 0)"),
        "mismatch error should cite first differing cell (0, 0), got: {msg}"
    );

    // Turning verify_frame_diff off skips without error (proving the check caught it).
    cli.set_verify_frame_diff(false);
    cli.render_frame()
        .expect("with verify_frame_diff off, clean reuse skips without error");

    // Re-enabling verify_frame_diff and properly marking dirty succeeds.
    cli.set_verify_frame_diff(true);
    cli.root().mark_dirty();
    cli.render_frame()
        .expect("dirty frame repaints and verifies cleanly");
}

// ============================================================================
// GH #34 — Upstream PR #1807: Late DA1 and OSC 11 replies after startup window
// ============================================================================

#[test]
fn terminal_applies_late_da1_and_osc11_replies_once_after_probe_deadline() {
    let mut term = Terminal::new(Vec::<u8>::new());
    // Reset to deterministic default capabilities so host environment variables
    // (such as TMUX or preconfigured Sixel) cannot affect this test.
    *term.capabilities_mut() = Capabilities::default();
    let _ = term.take_capabilities_changed();
    assert!(!term.capabilities().sixel);

    // Late DA1 reply reporting Sixel (param 4) applies to capabilities once.
    let passthrough = term.feed_capability_input(b"\x1b[?62;4c");
    assert_eq!(passthrough, [] as [u8; 0]);
    assert!(term.capabilities().sixel);
    assert!(term.take_capabilities_changed());

    // Duplicate identical DA1 reply does NOT report a second change.
    let _ = term.feed_capability_input(b"\x1b[?62;4c");
    assert!(!term.take_capabilities_changed());

    // Late OSC 11 light background reply updates color_scheme and reports once.
    let passthrough = term.feed_capability_input(b"\x1b]11;rgb:ffff/ffff/ffff\x07");
    assert_eq!(passthrough, [] as [u8; 0]);
    assert_eq!(term.color_scheme(), ColorScheme::Light);
    assert_eq!(term.capabilities().color_scheme, ColorScheme::Light);
    assert!(term.take_capabilities_changed());

    // Duplicate identical OSC 11 reply reports no change.
    let _ = term.feed_capability_input(b"\x1b]11;rgb:ffff/ffff/ffff\x07");
    assert!(!term.take_capabilities_changed());

    // Negative control: a new dark OSC 11 reply flips theme and reports change once.
    let _ = term.feed_capability_input(b"\x1b]11;rgb:0000/0000/0000\x07");
    assert_eq!(term.color_scheme(), ColorScheme::Dark);
    assert!(term.take_capabilities_changed());
}

// ============================================================================
// GH #58 — Upstream PR #1918: Resize before first frame delivers on_resize once
// ============================================================================

type ResizeLog = Rc<RefCell<Vec<(Option<u32>, Option<u32>)>>>;

#[derive(Debug)]
struct ResizeProbeWidget {
    state: RenderableState,
    resizes: ResizeLog,
}

impl Renderable for ResizeProbeWidget {
    fn state(&self) -> &RenderableState {
        &self.state
    }
    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }
    fn on_resize(&mut self, width: Option<u32>, height: Option<u32>) {
        self.resizes.borrow_mut().push((width, height));
    }
    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
}

#[test]
fn renderable_fires_on_resize_once_before_first_frame() {
    let resizes: ResizeLog = Rc::new(RefCell::new(Vec::new()));
    let event_count = Rc::new(Cell::new(0_usize));
    let events_cb = Rc::clone(&event_count);

    let state = RenderableState {
        id: "resize-probe".to_string(),
        width: Some(10),
        height: Some(4),
        ..Default::default()
    };
    let mut widget = ResizeProbeWidget {
        state,
        resizes: Rc::clone(&resizes),
    };
    let _ = widget.on(
        RenderableEvent::Resized,
        Box::new(move || events_cb.set(events_cb.get() + 1)),
    );

    // Resize before any frame is rendered.
    widget.set_width(Some(24));
    assert_eq!(*resizes.borrow(), vec![(Some(24), Some(4))]);
    assert_eq!(event_count.get(), 1);

    // Setting the same width again does not fire a spurious resize.
    widget.set_width(Some(24));
    assert_eq!(resizes.borrow().len(), 1);
    assert_eq!(event_count.get(), 1);

    // Mount and render first frame; resize notice was not lost or duplicated.
    let mut renderer = create_headless_renderer(30, 10);
    renderer.root().add(Box::new(widget));
    let _ = renderer.render_frame_headless();
    assert_eq!(*resizes.borrow(), vec![(Some(24), Some(4))]);
}
