//! End-to-end behavioral tests and negative controls for the producer-side
//! native GPU-host frame export and bounded damage-rect coalescing contract.

use std::io;
use std::sync::{Arc, Mutex};

use cellblit::renderer::{
    BufferDiff, DEFAULT_MAX_DAMAGE_RECTS, DEFAULT_MAX_SYNC_HOLD, DamageRect, DirtyRegion,
    GpuExportOptions, GpuFrameFeatures, GpuSyncFrameState, Renderer, RendererOptions,
    coalesce_damage_rects,
};
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, Renderable, RenderableOptions,
    TextOptions, TextRenderable,
};
use cellblit::terminal::CursorStyle;
use cellblit::{Rgba, Style, TextAttributes};

#[derive(Clone, Default)]
struct SharedSink(Arc<Mutex<Vec<u8>>>);

impl SharedSink {
    fn byte_len(&self) -> usize {
        self.0.lock().map_or(0, |buf| buf.len())
    }
}

impl io::Write for SharedSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Ok(mut guard) = self.0.lock() {
            guard.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn test_renderer(width: u32, height: u32) -> (Renderer, SharedSink) {
    let sink = SharedSink::default();
    let opts = RendererOptions::default()
        .with_alt_screen(false)
        .with_hide_cursor(false)
        .with_mouse(false)
        .with_query_capabilities(false);
    let renderer = Renderer::new_with_writer(width, height, opts, Box::new(sink.clone()))
        .expect("custom-writer renderer should initialize");
    (renderer, sink)
}

#[test]
fn g1_damage_rect_coalescing_merges_vertical_strips_and_bounds_count() {
    // Six consecutive rows with identical column span collapse into one 2D rect.
    let strip: Vec<DirtyRegion> = (3..9).map(|y| DirtyRegion::new(10, y, 12, 1)).collect();
    let coalesced = coalesce_damage_rects(&strip, (80, 24), DEFAULT_MAX_DAMAGE_RECTS);
    assert_eq!(coalesced, vec![DamageRect::new(10, 3, 12, 6)]);

    // Device-pixel scaling matches integer cell metrics for wgpu scissor passes.
    assert_eq!(
        coalesced[0].to_pixel_rect(8, 16),
        DamageRect::new(80, 48, 96, 96)
    );

    // Negative control: out-of-viewport and zero-area regions produce zero damage.
    let invalid = [
        DirtyRegion::new(80, 0, 5, 1),
        DirtyRegion::new(0, 24, 5, 1),
        DirtyRegion::new(5, 5, 0, 3),
        DirtyRegion::new(5, 5, 3, 0),
    ];
    assert_eq!(
        coalesce_damage_rects(&invalid, (80, 24), DEFAULT_MAX_DAMAGE_RECTS),
        []
    );

    // Partial overflow is clipped strictly to the viewport.
    let overflow = [DirtyRegion::new(75, 22, 20, 10)];
    assert_eq!(
        coalesce_damage_rects(&overflow, (80, 24), DEFAULT_MAX_DAMAGE_RECTS),
        vec![DamageRect::new(75, 22, 5, 2)]
    );

    // 40 disjoint single-cell changes must coalesce to <= 16 rects while covering 100% of cells.
    let mut scattered = Vec::new();
    for idx in 0..40_u32 {
        let x = (idx * 2) % 78;
        let y = (idx / 2) % 24;
        scattered.push(DirtyRegion::new(x, y, 1, 1));
    }
    let bounded = coalesce_damage_rects(&scattered, (80, 24), DEFAULT_MAX_DAMAGE_RECTS);
    assert_ne!(bounded, []);
    assert!(bounded.len() <= DEFAULT_MAX_DAMAGE_RECTS);
    for rect in &bounded {
        assert!(!rect.is_empty());
        assert!(rect.right() <= 80);
        assert!(rect.bottom() <= 24);
    }
    for region in &scattered {
        assert!(
            bounded.iter().any(|r| r.contains_cell(region.x, region.y)),
            "cell ({}, {}) missing from coalesced damage {:?}",
            region.x,
            region.y,
            bounded
        );
    }

    // Above 64 visible spans, use one bounding rectangle without pairwise merges.
    let fragmented: Vec<_> = (0..65).map(|x| DirtyRegion::new(x * 2, 0, 1, 1)).collect();
    assert_eq!(
        coalesce_damage_rects(&fragmented[..64], (130, 1), 64).len(),
        64
    );
    assert_eq!(
        coalesce_damage_rects(&fragmented, (130, 1), DEFAULT_MAX_DAMAGE_RECTS),
        [DamageRect::new(0, 0, 129, 1)]
    );
    assert_eq!(coalesce_damage_rects(&fragmented, (130, 1), 0), []);

    // BufferDiff::coalesced_damage exposes the same bounded 2D coalescing directly.
    let mut old_buf = cellblit::OptimizedBuffer::new(20, 10);
    let mut new_buf = cellblit::OptimizedBuffer::new(20, 10);
    old_buf.clear(Rgba::BLACK);
    new_buf.clear(Rgba::BLACK);
    new_buf.fill_rect(4, 2, 5, 3, Rgba::BLUE);
    let diff = BufferDiff::compute(&old_buf, &new_buf).expect("diff should succeed");
    assert_eq!(
        diff.coalesced_damage((20, 10), DEFAULT_MAX_DAMAGE_RECTS),
        vec![DamageRect::new(4, 2, 5, 3)]
    );
}

#[test]
fn g2_renderer_export_frame_zero_ansi_incremental_damage_and_runs() {
    let (mut renderer, sink) = test_renderer(40, 12);
    let initial_bytes = sink.byte_len();

    let bg = Rgba::new(0.05, 0.08, 0.12, 1.0);
    let yellow = Rgba::from_rgb_u8(255, 220, 0);
    let cyan = Rgba::from_rgb_u8(0, 220, 255);
    renderer.set_background(bg);
    renderer.set_cursor(6, 2, true).expect("cursor update");
    renderer
        .set_cursor_style(CursorStyle::Bar, false)
        .expect("cursor style");
    let after_setup_bytes = sink.byte_len();
    let link_id = renderer.link_pool().alloc("https://tempext.com/docs");

    let draw_base = |r: &mut Renderer| {
        let (buf, pool) = r.buffer_with_pool();
        buf.clear_with_pool(pool, bg);
        let title_style = Style::fg(Rgba::new(0.95, 0.96, 0.98, 1.0))
            .with_bg(bg)
            .with_bold();
        buf.draw_text_with_pool(pool, 1, 1, "Header", title_style);

        let link_style = Style::builder()
            .fg(Rgba::new(0.3, 0.7, 1.0, 1.0))
            .bg(bg)
            .link(link_id)
            .underline()
            .build();
        buf.draw_text_with_pool(pool, 1, 2, "Docs", link_style);
        // Place a translucent cell directly (without opaque-bg pre-blending) so
        // GPU alpha preservation and GpuFrameFeatures::ALPHA are exercised.
        buf.set(
            10,
            2,
            cellblit::Cell::new(
                'T',
                Style::fg(Rgba::new(0.3, 0.7, 1.0, 0.85)).with_bg(Rgba::new(0.1, 0.2, 0.3, 0.5)),
            ),
        );

        let wide_style = Style::builder().fg(Rgba::WHITE).bg(bg).dim().build();
        buf.draw_text_with_pool(pool, 1, 3, "漢字A", wide_style);

        let inv_style = Style::builder()
            .fg(Rgba::RED)
            .bg(Rgba::GREEN)
            .inverse()
            .blink()
            .build();
        buf.draw_text_with_pool(pool, 1, 4, "INV", inv_style);

        let hidden_style = Style::builder().fg(yellow).bg(Rgba::BLUE).hidden().build();
        buf.draw_text_with_pool(pool, 1, 5, "SECRET", hidden_style);
    };

    // Frame 1: initial full export with rich features.
    draw_base(&mut renderer);
    let frame1 = renderer
        .export_frame(GpuExportOptions::damaged_only())
        .expect("frame 1 export");

    // Zero ANSI bytes written during export_frame().
    assert_eq!(sink.byte_len(), after_setup_bytes);
    assert_eq!(frame1.frame_seq, 1);
    assert!(frame1.full_redraw);
    assert_eq!(frame1.damage, vec![DamageRect::new(0, 0, 40, 12)]);
    assert!(frame1.cursor.visible);
    assert_eq!((frame1.cursor.x, frame1.cursor.y), (6, 2));
    assert_eq!(frame1.cursor.style, CursorStyle::Bar);
    assert!(frame1.features_used.contains(GpuFrameFeatures::ALPHA));
    assert!(frame1.features_used.contains(GpuFrameFeatures::HYPERLINKS));
    assert!(
        frame1
            .features_used
            .contains(GpuFrameFeatures::VISIBLE_CURSOR)
    );
    assert!(frame1.features_used.contains(GpuFrameFeatures::DIM));
    assert!(frame1.features_used.contains(GpuFrameFeatures::BLINK));
    assert!(
        frame1
            .features_used
            .contains(GpuFrameFeatures::WIDE_GRAPHEMES)
    );

    // Coalesced text runs resolve hyperlink URLs, wide advances, INVERSE swap, and omit HIDDEN text.
    let docs_run = frame1
        .text_runs
        .iter()
        .find(|run| run.y == 2 && run.x == 1)
        .expect("docs hyperlink run");
    assert_eq!(docs_run.text, "Docs");
    assert_eq!(docs_run.cell_width, 4);
    assert_eq!(docs_run.cell_advances, vec![1, 1, 1, 1]);
    assert_eq!(docs_run.link_id, Some(link_id));
    assert_eq!(
        docs_run.link_url.as_deref(),
        Some("https://tempext.com/docs")
    );
    assert_eq!(frame1.sync_frame.generation, 1);
    assert!(!frame1.sync_frame.sync_active);
    assert_eq!(DEFAULT_MAX_SYNC_HOLD, std::time::Duration::from_millis(250));
    let expired_sync = GpuSyncFrameState::new(true, 1, DEFAULT_MAX_SYNC_HOLD);
    assert!(expired_sync.is_default_hold_expired());
    let inactive_sync = GpuSyncFrameState::new(false, 2, std::time::Duration::from_secs(5));
    assert!(!inactive_sync.is_default_hold_expired());
    assert!(docs_run.attributes.contains(TextAttributes::UNDERLINE));

    let wide_run = frame1
        .text_runs
        .iter()
        .find(|run| run.y == 3 && run.x == 1)
        .expect("wide CJK run");
    assert_eq!(wide_run.text, "漢字A");
    assert_eq!(wide_run.cell_width, 5);
    assert_eq!(wide_run.cell_advances, vec![2, 2, 1]);

    let inv_run = frame1
        .text_runs
        .iter()
        .find(|run| run.y == 4 && run.x == 1)
        .expect("inverse run");
    assert_eq!(inv_run.fg, Rgba::GREEN);
    assert_eq!(inv_run.bg, Rgba::RED);

    // Negative control: HIDDEN cells must never leak glyph text into text_runs.
    assert!(
        !frame1
            .text_runs
            .iter()
            .any(|run| run.text.contains("SECRET")),
        "HIDDEN text leaked into GPU text_runs"
    );
    assert!(
        frame1
            .background_runs
            .iter()
            .any(|run| run.y == 5 && run.x == 1 && run.width >= 6 && run.color == Rgba::BLUE),
        "HIDDEN cell background run should still be emitted"
    );

    // Frame 2: identical content yields zero damage and zero emitted runs under DamagedOnly.
    draw_base(&mut renderer);
    let frame2 = renderer
        .export_frame(GpuExportOptions::damaged_only())
        .expect("frame 2 export");
    assert_eq!(sink.byte_len(), after_setup_bytes);
    assert_eq!(frame2.frame_seq, 2);
    assert!(!frame2.full_redraw);
    assert_eq!(frame2.damage, []);
    assert_eq!(frame2.background_runs, []);
    assert_eq!(frame2.text_runs, []);

    // Frame 3: mutate only a 4x2 box at (20, 6); DamagedOnly emits ONLY the damaged box.
    draw_base(&mut renderer);
    {
        let (buf, pool) = renderer.buffer_with_pool();
        let patch_style = Style::fg(Rgba::BLACK).with_bg(yellow);
        buf.draw_text_with_pool(pool, 20, 6, "LIVE", patch_style);
        buf.draw_text_with_pool(pool, 20, 7, "120F", patch_style);
    }
    let frame3 = renderer
        .export_frame(GpuExportOptions::damaged_only())
        .expect("frame 3 export");
    assert_eq!(sink.byte_len(), after_setup_bytes);
    assert_eq!(frame3.frame_seq, 3);
    assert!(!frame3.full_redraw);
    assert_eq!(frame3.damage, vec![DamageRect::new(20, 6, 4, 2)]);
    assert_eq!(frame3.text_runs.len(), 2);
    assert!(
        frame3
            .text_runs
            .iter()
            .all(|run| run.x == 20 && (run.y == 6 || run.y == 7))
    );
    assert!(
        !frame3
            .text_runs
            .iter()
            .any(|run| run.text.contains("Header")),
        "DamagedOnly must not re-emit untouched runs outside damage rects"
    );

    // Non-mutating full snapshot still reconstructs the entire front buffer.
    let full_snap = renderer.snapshot_front_frame(GpuExportOptions::full());
    assert_eq!(full_snap.frame_seq, 3);
    assert_eq!(full_snap.damage, vec![DamageRect::new(20, 6, 4, 2)]);
    assert!(full_snap.text_runs.iter().any(|run| run.text == "Header"));
    assert!(full_snap.text_runs.iter().any(|run| run.text == "LIVE"));

    // Regular ANSI present() also records last_frame_damage() for hybrid consumers.
    draw_base(&mut renderer);
    {
        let (buf, pool) = renderer.buffer_with_pool();
        let patch_style = Style::fg(Rgba::BLACK).with_bg(yellow);
        buf.draw_text_with_pool(pool, 20, 6, "LIVE", patch_style);
        buf.draw_text_with_pool(pool, 20, 7, "120F", patch_style);
        buf.draw_text_with_pool(pool, 2, 9, "ANSI", Style::fg(cyan).with_bg(bg));
    }
    renderer.present().expect("ANSI present should succeed");
    assert!(sink.byte_len() > initial_bytes);
    let painted = sink.0.lock().is_ok_and(|buf| {
        buf.windows(b"Header".len()).any(|part| part == b"Header")
            && buf.windows(b"LIVE".len()).any(|part| part == b"LIVE")
    });
    assert!(painted, "export never painted the terminal");
    assert_eq!(
        renderer.last_frame_damage(),
        &[DamageRect::new(0, 0, 40, 12)]
    );

    // Disabled policy still paints the label, but the presenter gets no URL.
    renderer.link_pool().policy_mut().set_enabled(false);
    draw_base(&mut renderer);
    let rejected = renderer.export_frame(GpuExportOptions::full());
    assert!(rejected.is_ok());
    if let Ok(frame) = rejected {
        assert!(frame.text_runs.iter().any(|run| run.text == "Docs"));
        assert!(frame.text_runs.iter().all(|run| run.link_url.is_none()));
        assert!(!frame.features_used.contains(GpuFrameFeatures::HYPERLINKS));
    }
}

#[test]
fn g3_retained_cli_renderer_render_frame_export_headless_and_primitive() {
    // Headless retained GPU export path.
    let mut cli = CliRenderer::new(40, 10);

    let mut card = BoxRenderable::new(
        "card",
        RenderableOptions {
            left: 1,
            top: 1,
            width: Some(20),
            height: Some(4),
            ..RenderableOptions::default()
        },
        BoxWidgetOptions {
            border: true,
            background_color: Some(Rgba::new(0.1, 0.2, 0.3, 0.75)),
            ..BoxWidgetOptions::default()
        },
    );
    card.set_buffered(true);
    card.set_opacity(0.8);
    cli.root().add(Box::new(card));

    let status = TextRenderable::with_options(
        "status",
        TextOptions {
            content: "IDLE".into(),
            fg: Some(Rgba::WHITE),
            renderable: RenderableOptions {
                left: 2,
                top: 7,
                width: Some(16),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );
    cli.root().add(Box::new(status));

    // Frame 1: initial full export.
    let f1 = cli
        .render_frame_export(GpuExportOptions::damaged_only())
        .expect("headless export frame 1");
    assert!(f1.full_redraw);
    assert_eq!(f1.damage, vec![DamageRect::new(0, 0, 40, 10)]);
    assert!(f1.text_runs.iter().any(|run| run.text.contains("IDLE")));

    // Frame 2: clean unchanged tree emits zero damage and zero runs.
    let f2 = cli
        .render_frame_export(GpuExportOptions::damaged_only())
        .expect("headless export frame 2");
    assert!(!f2.full_redraw);
    assert_eq!(f2.damage, []);
    assert_eq!(f2.background_runs, []);
    assert_eq!(f2.text_runs, []);

    // Frame 3: mutate only the status text on row 7 -> tight single-row damage.
    let status_node = cli
        .root()
        .get_as_mut::<TextRenderable>("status")
        .expect("status node should downcast");
    status_node.set_content("ACTIVE");

    let f3 = cli
        .render_frame_export(GpuExportOptions::damaged_only())
        .expect("headless export frame 3");
    assert!(!f3.full_redraw);
    assert_ne!(f3.damage, []);
    assert!(
        f3.damaged_cell_area() <= 16,
        "expected tight single-row damage, got {:?} (area {})",
        f3.damage,
        f3.damaged_cell_area()
    );
    assert!(f3.damage.iter().all(|rect| rect.y == 7 && rect.height == 1));
    assert!(f3.text_runs.iter().any(|run| run.text.contains("ACTIVE")));

    // Primitive-backed retained GPU export path with reuse_clean_frames enabled writes 0 ANSI bytes.
    let sink = SharedSink::default();
    let mut prim_cli = CliRenderer::with_terminal_unmanaged_writer(
        CliRendererConfig {
            width: 32,
            height: 8,
            ..CliRendererConfig::default()
        },
        Box::new(sink.clone()),
    )
    .expect("unmanaged primitive CliRenderer");
    prim_cli.set_reuse_clean_frames(true);
    let label = TextRenderable::with_options(
        "label",
        TextOptions {
            content: "GPU READY".into(),
            fg: Some(Rgba::GREEN),
            renderable: RenderableOptions {
                left: 1,
                top: 2,
                width: Some(12),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );
    prim_cli.root().add(Box::new(label));

    let p1 = prim_cli
        .render_frame_export(GpuExportOptions::damaged_only())
        .expect("primitive export 1");
    assert_eq!(sink.byte_len(), 0);
    assert!(
        p1.text_runs
            .iter()
            .any(|run| run.text.contains("GPU READY"))
    );

    let p2 = prim_cli
        .render_frame_export(GpuExportOptions::damaged_only())
        .expect("primitive export 2 (reused clean)");
    assert_eq!(sink.byte_len(), 0);
    assert_eq!(p2.damage, []);
    assert_eq!(p2.text_runs, []);

    let label_node = prim_cli
        .root()
        .get_as_mut::<TextRenderable>("label")
        .expect("label downcast");
    label_node.set_content("GPU 120FPS");

    let p3 = prim_cli
        .render_frame_export(GpuExportOptions::damaged_only())
        .expect("primitive export 3");
    assert_eq!(sink.byte_len(), 0);
    assert_ne!(p3.damage, []);
    assert!(p3.damage.iter().all(|rect| rect.y == 2 && rect.height == 1));
    assert!(p3.text_runs.iter().any(|run| run.text.contains("120FPS")));
}

#[cfg(feature = "terminal-embed")]
#[test]
fn g4_embedded_terminal_dec_2026_sync_frame_state_transitions() {
    use cellblit::retained::{TerminalOptions, TerminalRenderable};

    let mut term = TerminalRenderable::new("gpu-term", TerminalOptions::default())
        .expect("embedded terminal should initialize");
    let s0 = term.sync_frame_state();
    assert!(!s0.sync_active);
    assert_eq!(s0.generation, 0);
    assert_eq!(s0.hold_elapsed, std::time::Duration::ZERO);

    // Begin DEC 2026 synchronized update: active + generation 1.
    term.write(b"\x1b[?2026h");
    let s1 = term.sync_frame_state();
    assert!(s1.sync_active);
    assert_eq!(s1.generation, 1);

    // Idempotent duplicate enable must not churn generation.
    term.write(b"\x1b[?2026h");
    assert_eq!(term.sync_frame_state().generation, 1);

    // End DEC 2026 synchronized update: inactive + generation 2 + zero hold.
    term.write(b"\x1b[?2026l");
    let s2 = term.sync_frame_state();
    assert!(!s2.sync_active);
    assert_eq!(s2.generation, 2);
    assert_eq!(s2.hold_elapsed, std::time::Duration::ZERO);

    // ESC c full reset clears an open DEC 2026 hold and advances generation.
    term.write(b"\x1b[?2026h");
    assert!(term.sync_frame_state().sync_active);
    assert_eq!(term.sync_frame_state().generation, 3);
    term.write(b"\x1bc");
    let s4 = term.sync_frame_state();
    assert!(!s4.sync_active);
    assert_eq!(s4.generation, 4);
    assert_eq!(s4.hold_elapsed, std::time::Duration::ZERO);
}
