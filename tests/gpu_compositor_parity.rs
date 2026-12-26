//! Behavioral tests with negative controls for Stage 2 GPU-terminal and
//! compositor parity:
//! - G1: `ScrollBoxRenderable` applies `RenderCommand` opacity stacks, scissor
//!   clips, and destroyed-node skipping (both culled and unculled).
//! - G2: Buffered per-node offscreen compositing (`set_buffered(true)`)
//!   isolates subtree opacity (single-pass blend) and caches offscreen frames
//!   until dirty/resized/moved.
//! - G3: Embedded `TerminalRenderable` answers modern GPU-terminal queries
//!   (`CSI 14/16/18 t`, `XTVERSION`, `DECRPM 2026/2027`) and tracks DEC modes
//!   2026 (synchronized output) and 2027 (Unicode grapheme clusters).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use cellblit::color::Rgba;
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, Renderable, RenderableOptions,
    ScrollBoxOptions, ScrollBoxRenderable, TextRenderable,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn g1_scroll_box_applies_render_command_opacity_and_skips_destroyed() -> TestResult {
    for viewport_culling in [true, false] {
        let mut cli = CliRenderer::new(20, 10);
        let mut scroll = ScrollBoxRenderable::new(
            "scroll",
            RenderableOptions::default().with_size(20, 10),
            ScrollBoxOptions {
                content_width: 20,
                content_height: 10,
                background_color: Some(Rgba::from_rgb_u8(200, 0, 0)),
                ..ScrollBoxOptions::default()
            },
        );
        scroll.set_viewport_culling(viewport_culling);

        // Translucent blue box over red scroll background -> must alpha-blend!
        let overlay = BoxRenderable::new(
            "overlay",
            RenderableOptions::default()
                .with_position(1, 1)
                .with_size(6, 3)
                .with_opacity(0.5),
            BoxWidgetOptions::default()
                .with_background_color(Rgba::from_rgb_u8(0, 0, 200))
                .with_should_fill(true)
                .with_border(false),
        );
        scroll.add(Box::new(overlay));

        // Destroyed text node still in child list -> must NOT render!
        let mut ghost = TextRenderable::new(
            "ghost",
            "GHOST",
            RenderableOptions::default()
                .with_position(1, 6)
                .with_size(5, 1),
        );
        ghost.destroy();
        scroll.add(Box::new(ghost));

        cli.root().add(Box::new(scroll));
        let buf = cli.render_frame_headless();
        let blended = buf.get(2, 2).ok_or("missing blended cell")?;
        let (r, g, b) = blended.bg.to_rgb_u8();
        assert!(
            r > 50 && b > 50,
            "ScrollBox child with opacity 0.5 must alpha-blend over red bg (culling={viewport_culling}, got rgb=({r}, {g}, {b}))"
        );

        let ghost_cell = buf.get(1, 6).ok_or("missing ghost cell")?;
        assert_ne!(
            ghost_cell.content.as_char(),
            Some('G'),
            "destroyed child inside ScrollBox must be skipped (culling={viewport_culling})"
        );

        // Negative control: opaque child (opacity 1.0) replaces red bg with pure blue.
        if let Some(sb) = cli.root().get_as_mut::<ScrollBoxRenderable>("scroll")
            && let Some(ov) = sb.get_as_mut::<BoxRenderable>("overlay")
        {
            ov.set_opacity(1.0);
        }
        let buf = cli.render_frame_headless();
        let opaque = buf.get(2, 2).ok_or("missing opaque cell")?;
        let (r, _g, b) = opaque.bg.to_rgb_u8();
        assert_eq!(
            (r, b),
            (0, 200),
            "opaque child (opacity 1.0) must paint pure blue (culling={viewport_culling})"
        );
    }
    Ok(())
}

#[test]
fn g2_buffered_node_isolates_subtree_opacity_and_caches_offscreen() -> TestResult {
    let mut cli = CliRenderer::new(24, 12);
    cli.set_background_color(Rgba::from_rgb_u8(200, 200, 200));

    let draw_count = Arc::new(AtomicUsize::new(0));
    let draw_count_hook = Arc::clone(&draw_count);

    let mut panel = BoxRenderable::new(
        "panel",
        RenderableOptions::default()
            .with_position(2, 1)
            .with_size(12, 6)
            .with_opacity(0.5),
        BoxWidgetOptions::default()
            .with_background_color(Rgba::from_rgb_u8(0, 200, 0))
            .with_should_fill(true)
            .with_border(false),
    );
    panel.set_buffered(true);
    assert!(panel.is_buffered());

    let mut inner = BoxRenderable::new(
        "inner",
        RenderableOptions::default()
            .with_position(4, 2)
            .with_size(6, 3),
        BoxWidgetOptions::default()
            .with_background_color(Rgba::from_rgb_u8(0, 0, 200))
            .with_should_fill(true)
            .with_border(false),
    );
    inner.state_mut().on_render_before(move |_, _| {
        draw_count_hook.fetch_add(1, Ordering::Relaxed);
    });
    panel.add(Box::new(inner));
    cli.root().add(Box::new(panel));

    // Frame 1: isolated offscreen render + single-pass 0.5 blend onto (200,200,200).
    // Because inner (0,0,200) replaces panel (0,200,0) inside the offscreen buffer
    // BEFORE applying 0.5 opacity, green channel at (5,3) must be ~100 (0*0.5 + 200*0.5),
    // NOT ~150 (which unbuffered double-blending of green+blue over white produces).
    let buf1 = cli.render_frame_headless();
    let cell = buf1.get(5, 3).ok_or("missing buffered inner cell")?;
    let (r, g, b) = cell.bg.to_rgb_u8();
    assert!(
        (95..=105).contains(&r) && (95..=105).contains(&g) && (195..=205).contains(&b),
        "buffered subtree must isolate opacity into single-pass blend (expected ~(100,100,200), got ({r},{g},{b}))"
    );
    assert_eq!(
        draw_count.load(Ordering::Relaxed),
        1,
        "buffered subtree must draw once on initial frame"
    );

    // Frame 2: dirty an unrelated sibling on the same vertical row band so
    // band repainting traverses `panel`, while `panel` stays clean and reuses
    // its cached offscreen buffer without redrawing `inner`.
    cli.root().add(Box::new(TextRenderable::new(
        "sibling",
        "ok",
        RenderableOptions::default()
            .with_position(18, 2)
            .with_size(2, 1),
    )));
    let buf2 = cli.render_frame_headless();
    assert_eq!(
        buf2.get(5, 3).map(|c| c.bg.to_rgb_u8()),
        Some((r, g, b)),
        "cached offscreen blit must preserve identical pixels"
    );
    assert_eq!(
        draw_count.load(Ordering::Relaxed),
        1,
        "clean buffered subtree must reuse cached offscreen buffer without redrawing child"
    );

    // Negative control 1: mutating a descendant invalidates the buffered cache.
    if let Some(p) = cli.root().get_as_mut::<BoxRenderable>("panel")
        && let Some(c) = p.get_as_mut::<BoxRenderable>("inner")
    {
        c.set_background_color(Some(Rgba::from_rgb_u8(200, 0, 0)));
    }
    let buf3 = cli.render_frame_headless();
    let updated = buf3.get(5, 3).ok_or("missing updated cell")?;
    let (ur, ug, ub) = updated.bg.to_rgb_u8();
    assert_eq!(
        draw_count.load(Ordering::Relaxed),
        2,
        "dirty descendant must trigger buffered offscreen re-render"
    );
    assert!(
        (195..=205).contains(&ur) && (95..=105).contains(&ug) && (95..=105).contains(&ub),
        "updated buffered subtree must show red-blended pixels (got ({ur},{ug},{ub}))"
    );

    // Negative control 2: disabling buffered mode reverts to direct unbuffered drawing:
    // green panel (0,200,0) at 0.5 over white (200,200,200) -> (100,200,100), then
    // red child (200,0,0) at 0.5 over (100,200,100) -> (150,100,50) instead of
    // isolated buffered (200,100,100).
    if let Some(p) = cli.root().get_as_mut::<BoxRenderable>("panel") {
        p.set_buffered(false);
        assert!(!p.is_buffered());
    }
    let buf4 = cli.render_frame_headless();
    let unbuf = buf4.get(5, 3).ok_or("missing unbuffered cell")?;
    let (dr, dg, db) = unbuf.bg.to_rgb_u8();
    assert!(
        (145..=155).contains(&dr) && (45..=55).contains(&db),
        "disabling buffered mode must revert to direct layered opacity blending (expected r~150,b~50, got ({dr},{dg},{db}))"
    );
    assert_eq!(draw_count.load(Ordering::Relaxed), 3);

    Ok(())
}

#[test]
fn g2_buffered_bounds_clip_child_cells_and_hits() -> TestResult {
    let mut cli = CliRenderer::new(10, 3);
    let mut panel = BoxRenderable::new(
        "panel",
        RenderableOptions::default()
            .with_position(2, 1)
            .with_size(3, 1),
        BoxWidgetOptions::default().with_border(false),
    );
    panel.set_buffered(true);
    let child = TextRenderable::new(
        "text",
        "ABCD",
        RenderableOptions::default()
            .with_position(3, 1)
            .with_size(4, 1),
    );
    let handle = child.handle();
    panel.add(Box::new(child));
    cli.root().add(Box::new(panel));

    let frame = cli.render_frame_headless();
    assert_eq!(frame.get(4, 1).and_then(|c| c.content.as_char()), Some('B'));
    assert_ne!(frame.get(5, 1).and_then(|c| c.content.as_char()), Some('C'));
    assert_eq!(cli.hit_test(4, 1), Some(handle));
    assert_eq!(cli.hit_test(5, 1), None, "a clipped cell cannot take a hit");

    cli.root()
        .get_renderable_mut("panel")
        .ok_or("missing panel")?
        .set_buffered(false);
    let frame = cli.render_frame_headless();
    assert_eq!(frame.get(5, 1).and_then(|c| c.content.as_char()), Some('C'));
    assert_eq!(cli.hit_test(5, 1), Some(handle));
    Ok(())
}

#[test]
fn g2_nested_cache_invalidation_redraws_with_clean_frame_reuse() -> TestResult {
    for terminal in [false, true] {
        let mut cli = if terminal {
            CliRenderer::with_terminal_config_and_writer(
                CliRendererConfig {
                    width: 10,
                    height: 3,
                    use_kitty_keyboard: None,
                    use_mouse: false,
                    testing: true,
                    ..CliRendererConfig::default()
                },
                Box::new(std::io::sink()),
            )?
        } else {
            CliRenderer::new(10, 3)
        };
        cli.set_reuse_clean_frames(true);

        let draw_count = Arc::new(AtomicUsize::new(0));
        let draw_count_hook = Arc::clone(&draw_count);
        let mut inner =
            TextRenderable::new("inner", "X", RenderableOptions::default().with_size(1, 1));
        inner.set_buffered(true);
        inner.on_render_before(move |_, _| {
            draw_count_hook.fetch_add(1, Ordering::Relaxed);
        });
        let mut outer = BoxRenderable::new(
            "outer",
            RenderableOptions::default().with_size(3, 2),
            BoxWidgetOptions::default().with_border(false),
        );
        outer.set_buffered(true);
        outer.add(Box::new(inner));
        cli.root().add(Box::new(outer));
        let render = |cli: &mut CliRenderer| -> TestResult {
            if terminal {
                cli.render_frame()?;
            } else {
                cli.render_frame_headless();
            }
            Ok(())
        };

        render(&mut cli)?;
        render(&mut cli)?;
        assert_eq!(draw_count.load(Ordering::Relaxed), 1);
        assert!(!cli.needs_redraw());
        cli.root()
            .find_descendant_as::<TextRenderable>("inner")
            .ok_or("missing inner layer")?
            .invalidate_buffered_cache();
        render(&mut cli)?;
        assert_eq!(
            draw_count.load(Ordering::Relaxed),
            2,
            "invalidating inner layer must recompose both caches (terminal={terminal})"
        );
        assert!(!cli.needs_redraw());
        render(&mut cli)?;
        assert_eq!(draw_count.load(Ordering::Relaxed), 2);
    }
    Ok(())
}

#[cfg(feature = "terminal-embed")]
mod terminal_gpu_queries {
    use super::*;
    use std::sync::Mutex;

    use cellblit::retained::{TerminalDataSource, TerminalOptions, TerminalRenderable};

    #[test]
    fn g3_embedded_terminal_answers_modern_gpu_queries() -> TestResult {
        let replies: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&replies);
        let mut term = TerminalRenderable::new(
            "term",
            TerminalOptions {
                cols: Some(80),
                rows: Some(24),
                on_data: Some(Box::new(move |bytes, source| {
                    if source == TerminalDataSource::Response {
                        sink.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .extend_from_slice(bytes);
                    }
                })),
                ..TerminalOptions::default()
            },
        )?;
        term.set_cell_pixel_size(10, 20);
        assert_eq!(term.cell_pixel_size(), (10, 20));
        assert!(!term.sync_output_active());
        assert!(!term.grapheme_cluster_mode());

        // Geometry queries: CSI 14 t (pixels), CSI 16 t (cell px), CSI 18 t (cells), XTVERSION, DECRPM 2026 & 2027.
        term.write(b"\x1b[14t\x1b[16t\x1b[18t\x1b[>0q\x1b[?2026$p\x1b[?2027$p");
        let out = {
            let mut guard = replies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            String::from_utf8_lossy(&std::mem::take(&mut *guard)).into_owned()
        };
        assert!(
            out.contains("\x1b[4;480;800t"),
            "missing CSI 14 t reply in {out:?}"
        );
        assert!(
            out.contains("\x1b[6;20;10t"),
            "missing CSI 16 t reply in {out:?}"
        );
        assert!(
            out.contains("\x1b[8;24;80t"),
            "missing CSI 18 t reply in {out:?}"
        );
        assert!(
            out.contains("\x1bP>|cellblit "),
            "missing XTVERSION reply in {out:?}"
        );
        assert!(
            out.contains("\x1b[?2026;2$y"),
            "DECRPM 2026 must report reset (2) initially: {out:?}"
        );
        assert!(
            out.contains("\x1b[?2027;2$y"),
            "DECRPM 2027 must report reset (2) initially: {out:?}"
        );

        // Enable DEC 2026 (sync output) and DEC 2027 (grapheme clusters) -> DECRPM reports set (1).
        term.write(b"\x1b[?2026h\x1b[?2027h\x1b[?2026$p\x1b[?2027$p");
        assert!(term.sync_output_active());
        assert!(term.grapheme_cluster_mode());
        let out_on = {
            let mut guard = replies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            String::from_utf8_lossy(&std::mem::take(&mut *guard)).into_owned()
        };
        assert!(
            out_on.contains("\x1b[?2026;1$y"),
            "expected 2026 set: {out_on:?}"
        );
        assert!(
            out_on.contains("\x1b[?2027;1$y"),
            "expected 2027 set: {out_on:?}"
        );

        // Negative control: ESC c full reset clears both modes back to reset (2).
        term.write(b"\x1bc\x1b[?2026$p\x1b[?2027$p");
        assert!(!term.sync_output_active());
        assert!(!term.grapheme_cluster_mode());
        let out_reset = {
            let mut guard = replies
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            String::from_utf8_lossy(&std::mem::take(&mut *guard)).into_owned()
        };
        assert!(out_reset.contains("\x1b[?2026;2$y"));
        assert!(out_reset.contains("\x1b[?2027;2$y"));

        Ok(())
    }
}
