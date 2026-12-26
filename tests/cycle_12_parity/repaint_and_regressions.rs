use std::sync::{Arc, Mutex};

use cellblit::buffer::{
    BorderCharacters, BoxBorderGlyphs, BoxOptions, BoxStyle, OptimizedBuffer,
};
use cellblit::cell::{Cell, CellContent};
use cellblit::color::Rgba;
use cellblit::grapheme_pool::GraphemePool;
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, Renderable, RenderableOptions,
    ScrollAlign, ScrollBoxOptions, ScrollBoxRenderable, ScrollIntoViewOptions, ScrollbarVisibility,
    TextRenderable,
};
use cellblit::style::Style;

use crate::{DrivenText, TextOp, push_op, row_string};

#[test]
fn t4_draw_buffer_region_unblended_transparent_holes_and_space_border() {
    let red = Rgba::RED;
    let green_half = Rgba::new(0.0, 1.0, 0.0, 0.5);

    let mut dst = OptimizedBuffer::new(4, 1);
    for x in 0..4 {
        dst.set(x, 0, Cell::new('X', Style::fg(Rgba::WHITE).with_bg(red)));
    }

    let mut src = OptimizedBuffer::new(4, 1);
    src.set(0, 0, Cell::transparent());
    src.set(
        1,
        0,
        Cell {
            content: CellContent::Char('T'),
            fg: Rgba::WHITE,
            bg: green_half,
            ..Cell::default()
        },
    );
    src.set(
        2,
        0,
        Cell::new('A', Style::fg(Rgba::WHITE).with_bg(Rgba::BLUE)),
    );
    src.set(3, 0, Cell::transparent());

    // respect_alpha = false copies transparent and translucent cells verbatim,
    // leaving transparent holes where 'X' used to be.
    let mut unblended = dst.clone();
    unblended.draw_buffer_region(0, 0, &src, 0, 0, 4, 1, false);
    let c0 = unblended.get(0, 0).expect("c0");
    assert!(
        c0.is_empty() && c0.bg.a == 0.0 && c0.fg.a == 0.0,
        "unblended draw_buffer_region must copy transparent cell verbatim, got {c0:?}"
    );
    let c1 = unblended.get(1, 0).expect("c1");
    assert_eq!(c1.content, CellContent::Char('T'));
    assert!(
        (c1.bg.a - 0.5).abs() < 1e-5 && c1.bg.r == 0.0,
        "unblended draw_buffer_region must copy translucent alpha verbatim without blending red"
    );
    assert_eq!(
        unblended.get(2, 0).expect("c2").content,
        CellContent::Char('A')
    );

    // Same contract for draw_buffer_region_with_pool(..., false).
    let mut pool = GraphemePool::new();
    let mut unblended_pool = dst.clone();
    unblended_pool.draw_buffer_region_with_pool(&mut pool, 0, 0, &src, 0, 0, 4, 1, false);
    let p0 = unblended_pool.get(0, 0).expect("p0");
    assert!(p0.is_empty() && p0.bg.a == 0.0 && p0.fg.a == 0.0);

    // Negative control: respect_alpha = true preserves underlying 'X' under transparent cell
    // and alpha-blends the translucent green cell over red.
    let mut blended = dst.clone();
    blended.draw_buffer_region(0, 0, &src, 0, 0, 4, 1, true);
    assert_eq!(
        blended.get(0, 0).expect("b0").content,
        CellContent::Char('X')
    );
    assert!(blended.get(1, 0).expect("b1").bg.r > 0.2);

    // Transparent box border of space glyphs over an existing glyph keeps the glyph (#1810).
    let mut box_buf = OptimizedBuffer::new(6, 3);
    box_buf.draw_text(0, 0, "Q", Style::fg(Rgba::WHITE).with_bg(Rgba::BLUE));
    box_buf.draw_text(1, 0, "R", Style::fg(Rgba::WHITE).with_bg(Rgba::BLUE));
    let space_chars = BorderCharacters {
        top_left: " ".to_owned(),
        top_right: " ".to_owned(),
        bottom_left: " ".to_owned(),
        bottom_right: " ".to_owned(),
        horizontal: " ".to_owned(),
        vertical: " ".to_owned(),
        top_t: " ".to_owned(),
        bottom_t: " ".to_owned(),
        left_t: " ".to_owned(),
        right_t: " ".to_owned(),
        cross: " ".to_owned(),
    };
    let mut transparent_box = BoxRenderable::new(
        "space-border",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(6),
            height: Some(3),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            border_color: Some(Rgba::WHITE),
            background_color: None,
            ..Default::default()
        },
    );
    transparent_box
        .set_custom_border_glyphs(Some(BoxBorderGlyphs::from(&space_chars)))
        .expect("space border glyphs");
    transparent_box.render(&mut box_buf, 0.0);
    assert_eq!(
        box_buf.get(0, 0).expect("corner").content,
        CellContent::Char('Q'),
        "transparent space border corner must preserve underlying glyph"
    );
    assert_eq!(
        box_buf.get(1, 0).expect("edge").content,
        CellContent::Char('R'),
        "transparent space border edge must preserve underlying glyph"
    );

    // Negative control: normal non-space border overwrites 'Q'.
    let mut solid_buf = OptimizedBuffer::new(6, 3);
    solid_buf.draw_text(0, 0, "Q", Style::fg(Rgba::WHITE).with_bg(Rgba::BLUE));
    solid_buf.draw_box_with_options(
        0,
        0,
        6,
        3,
        BoxOptions::new(BoxStyle::single(Style::fg(Rgba::WHITE))),
    );
    assert_eq!(
        solid_buf.get(0, 0).expect("solid corner").content,
        CellContent::Char('┌')
    );
}

// ---------------------------------------------------------------------------
// 5. GH #32 (#1810): Damaged-row band repaint (<= 16 bands, exact parity)
// ---------------------------------------------------------------------------

fn build_160x48_rows(lines: &[String]) -> (CliRenderer, Vec<Arc<Mutex<Vec<TextOp>>>>) {
    let mut renderer = CliRenderer::from_config_headless(CliRendererConfig {
        width: 160,
        height: 48,
        background_color: Rgba::BLACK,
        ..Default::default()
    });
    let mut row_ops = Vec::with_capacity(lines.len());
    for (row, text) in lines.iter().enumerate() {
        let ops: Arc<Mutex<Vec<TextOp>>> = Arc::new(Mutex::new(Vec::new()));
        renderer.root().add(Box::new(DrivenText {
            inner: TextRenderable::new(
                format!("line-{row:02}"),
                text.clone(),
                RenderableOptions {
                    left: 0,
                    top: row as i32,
                    width: Some(160),
                    height: Some(1),
                    fg: Some(Rgba::WHITE),
                    ..Default::default()
                },
            ),
            ops: Arc::clone(&ops),
        }));
        row_ops.push(ops);
    }
    (renderer, row_ops)
}

#[test]
fn t5_damaged_row_band_repaint_matches_full_repaint_and_caps_at_16_bands() {
    let mut lines: Vec<String> = (0..48).map(|r| format!("initial row {r:02}")).collect();
    let (mut renderer, row_ops) = build_160x48_rows(&lines);
    renderer.set_verify_frame_diff(true);

    // Frame 1: initial full repaint.
    renderer.render_frame_headless();
    assert!(!renderer.last_frame_band_repainted());

    // Frame 2: mutate only row 23 -> band repaint clears only row 23 (160 cells, not 7,680).
    lines[23] = "streamed chunk on row 23".to_owned();
    let next23 = lines[23].clone();
    push_op(
        &row_ops[23],
        Box::new(move |t| {
            t.set_content(next23);
        }),
    );
    let frame2 = renderer.render_frame_headless().clone();

    assert!(
        renderer.last_frame_band_repainted(),
        "single-row update must use damaged-row band repaint"
    );
    assert_eq!(renderer.last_frame_damaged_bands(), &[(23, 24)]);
    assert_eq!(renderer.last_frame_cells_cleared(), 160);

    let (mut reference, _) = build_160x48_rows(&lines);
    let ref_frame2 = reference.render_frame_headless().clone();
    assert_eq!(
        frame2.cells(),
        ref_frame2.cells(),
        "band repaint frame 2 must match full repaint cell-for-cell"
    );

    // Frame 3: dirty 20 non-adjacent even rows (0, 2, ..., 38) -> coalesced to <= 16 bands!
    for idx in (0..40).step_by(2) {
        lines[idx] = format!("updated even row {idx:02}");
        let next = lines[idx].clone();
        push_op(
            &row_ops[idx],
            Box::new(move |t| {
                t.set_content(next);
            }),
        );
    }
    let frame3 = renderer.render_frame_headless().clone();
    assert!(renderer.last_frame_band_repainted());
    assert!(
        renderer.last_frame_damaged_bands().len() <= 16,
        "damaged bands must coalesce to at most 16, got {}",
        renderer.last_frame_damaged_bands().len()
    );
    let (mut reference3, _) = build_160x48_rows(&lines);
    let ref_frame3 = reference3.render_frame_headless().clone();
    assert_eq!(
        frame3.cells(),
        ref_frame3.cells(),
        "coalesced 16-band repaint must match full repaint cell-for-cell"
    );

    // Frame 4: remove row 10 -> old row 10 is damaged and cleared cleanly!
    let h10 = renderer.root().children()[10].handle();
    assert!(renderer.root().remove_handle(h10));
    lines[10].clear();
    let frame4 = renderer.render_frame_headless().clone();
    assert!(renderer.last_frame_band_repainted());
    assert_eq!(row_string(&frame4, 10, 40).trim(), "");
}

// ---------------------------------------------------------------------------
// 6. GH #32 (#1812): Equal z_index tiebreak by attachment order on restore
// ---------------------------------------------------------------------------

#[test]
fn t6_equal_z_index_attachment_order_tiebreak_on_restore() {
    let mut renderer = CliRenderer::new(10, 2);
    let a = TextRenderable::new(
        "a",
        "AAAA",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(4),
            height: Some(1),
            z_index: 0,
            fg: Some(Rgba::RED),
            ..Default::default()
        },
    );
    let b = TextRenderable::new(
        "b",
        "BBBB",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(4),
            height: Some(1),
            z_index: 0,
            fg: Some(Rgba::GREEN),
            ..Default::default()
        },
    );
    let handle_a = a.handle();
    let handle_b = b.handle();
    renderer.root().add(Box::new(a));
    renderer.root().add(Box::new(b));

    // Frame 1: equal z_index=0 -> B (attached second) paints over A.
    let f1 = renderer.render_frame_headless();
    assert_eq!(row_string(f1, 0, 4), "BBBB");
    assert_eq!(renderer.hit_test(0, 0), Some(handle_b));

    // Frame 2: raise A to z_index=5 -> A paints over B.
    renderer
        .root()
        .get_renderable_by_handle_mut(handle_a)
        .expect("a")
        .set_z_index(5);
    let f2 = renderer.render_frame_headless();
    assert_eq!(row_string(f2, 0, 4), "AAAA");
    assert_eq!(renderer.hit_test(0, 0), Some(handle_a));

    // Frame 3: restore A back to z_index=0 -> attachment order restored, B paints over A!
    renderer
        .root()
        .get_renderable_by_handle_mut(handle_a)
        .expect("a")
        .set_z_index(0);
    let f3 = renderer.render_frame_headless();
    assert_eq!(row_string(f3, 0, 4), "BBBB");
    assert_eq!(renderer.hit_test(0, 0), Some(handle_b));
}

// ---------------------------------------------------------------------------
// 7. Cycle 12 verifier regression tests (Findings #1-#17)
// ---------------------------------------------------------------------------

#[derive(Clone, Default)]
struct CaptureSink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for CaptureSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn t7_verifier_edge_case_regressions() {
    // A. Terminal-backed CliRenderer band repaint with pooled multi-codepoint graphemes,
    // verify_frame_diff(true), reuse_clean_frames(true), set_band_repaint(false), and
    // interleaved headless render_frame_headless() target switching.
    let sink = CaptureSink::default();
    let mut cli = CliRenderer::with_terminal_split_footer_and_writer(
        CliRendererConfig {
            width: 30,
            height: 8,
            use_kitty_keyboard: None,
            use_mouse: false,
            ..CliRendererConfig::default()
        },
        4,
        Box::new(sink),
    )
    .expect("terminal-backed CliRenderer");
    let _ = cli.filter_input(b"\x1b[1;1R");
    cli.set_reuse_clean_frames(true);
    cli.set_verify_frame_diff(true);
    assert!(cli.band_repaint_enabled());

    let row0_ops: Arc<Mutex<Vec<TextOp>>> = Arc::new(Mutex::new(Vec::new()));
    let row2_ops: Arc<Mutex<Vec<TextOp>>> = Arc::new(Mutex::new(Vec::new()));
    cli.root().add(Box::new(DrivenText {
        inner: TextRenderable::new(
            "emoji-keep",
            "family 👨‍👩‍👧‍👦 keep",
            RenderableOptions {
                left: 0,
                top: 0,
                width: Some(28),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        ),
        ops: Arc::clone(&row0_ops),
    }));
    cli.root().add(Box::new(DrivenText {
        inner: TextRenderable::new(
            "emoji-edit",
            "edit-0 e\u{0301}",
            RenderableOptions {
                left: 0,
                top: 2,
                width: Some(28),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        ),
        ops: Arc::clone(&row2_ops),
    }));

    // Frame 1: initial full repaint.
    cli.render_frame().expect("frame 1");
    assert!(!cli.last_frame_band_repainted());

    // Frame 2 & 3: consecutive single-row band repaints keep undamaged pooled graphemes valid!
    for step in 1..=2 {
        let next = format!("edit-{step} 👩‍💻");
        push_op(
            &row2_ops,
            Box::new(move |t| {
                t.set_content(next);
            }),
        );
        cli.render_frame().expect("band repaint frame");
        assert!(cli.last_frame_band_repainted());
        assert_eq!(cli.last_frame_damaged_bands(), &[(2, 3)]);
    }

    // Frame 4: clean skipped frame resets band repaint stats.
    cli.render_frame().expect("clean reused frame");
    assert!(!cli.last_frame_band_repainted());
    assert_eq!(cli.last_frame_damaged_bands(), &[]);
    assert_eq!(cli.last_frame_cells_cleared(), 0);

    // Frame 5: set_band_repaint(false) disables band repaint cleanly.
    cli.set_band_repaint(false);
    assert!(!cli.band_repaint_enabled());
    push_op(
        &row2_ops,
        Box::new(|t| {
            t.set_content("full-repaint");
        }),
    );
    cli.render_frame().expect("disabled band repaint frame");
    assert!(!cli.last_frame_band_repainted());

    // Interleaved headless call after terminal frame must not reuse bands across targets.
    cli.set_band_repaint(true);
    push_op(
        &row2_ops,
        Box::new(|t| {
            t.set_content("headless-switch");
        }),
    );
    let _ = cli.render_frame_headless();
    assert!(
        !cli.last_frame_band_repainted(),
        "switching from terminal front buffer to headless back buffer must force full repaint"
    );

    // B. Multiline legacy TextRenderable (height: Some(1) with newline) uses paint_bounds()
    // so mutating/removing clears row top + 1 cleanly; root.set_visible(false) clears cleanly.
    let mut ml = CliRenderer::from_config_headless(CliRendererConfig {
        width: 20,
        height: 6,
        background_color: Rgba::BLACK,
        ..Default::default()
    });
    ml.set_verify_frame_diff(true);
    let ml_ops: Arc<Mutex<Vec<TextOp>>> = Arc::new(Mutex::new(Vec::new()));
    let ml_node = DrivenText {
        inner: TextRenderable::new(
            "multiline",
            "top-line\nsecond-line",
            RenderableOptions {
                left: 0,
                top: 1,
                width: Some(20),
                height: Some(1),
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        ),
        ops: Arc::clone(&ml_ops),
    };
    let ml_handle = ml_node.handle();
    ml.root().add(Box::new(ml_node));
    let f_ml1 = ml.render_frame_headless().clone();
    assert_eq!(row_string(&f_ml1, 1, 20).trim_end(), "top-line");
    assert_eq!(row_string(&f_ml1, 2, 20).trim_end(), "second-line");

    push_op(
        &ml_ops,
        Box::new(|t| {
            t.set_content("single-line-only");
        }),
    );
    let f_ml2 = ml.render_frame_headless().clone();
    assert!(ml.last_frame_band_repainted());
    assert_eq!(row_string(&f_ml2, 1, 20).trim_end(), "single-line-only");
    assert_eq!(
        row_string(&f_ml2, 2, 20).trim_end(),
        "",
        "mutating multiline text to single line must clear old row top + 1"
    );

    // root.set_visible(false) must clear visible cells instead of leaking old frame.
    ml.root().set_visible(false);
    let f_hidden = ml.render_frame_headless().clone();
    assert_eq!(row_string(&f_hidden, 1, 20).trim_end(), "");
    ml.root().set_visible(true);
    assert!(ml.root().remove_handle(ml_handle));
    let _ = ml.render_frame_headless();

    // C. Manual scroll cancels anchor; active anchor suppresses sticky_scroll even when
    // anchored child's top did not change; ScrollAlign::Nearest with element_size == inner_viewport;
    // scroll_to(0, scroll_height()) with padding stays pinned; scroll_row_into_view respects padding_top.
    let mut sb = ScrollBoxRenderable::new(
        "anchor-sticky",
        RenderableOptions {
            width: Some(12),
            height: Some(5),
            ..Default::default()
        },
        ScrollBoxOptions {
            content_width: 12,
            content_height: 10,
            sticky_scroll: true,
            vertical_scrollbar: ScrollbarVisibility::Never,
            horizontal_scrollbar: ScrollbarVisibility::Never,
            ..Default::default()
        },
    );
    let mut h3 = None;
    for i in 0..10_i32 {
        let t = TextRenderable::new(
            format!("item-{i}"),
            format!("item-{i}"),
            RenderableOptions {
                top: i,
                width: Some(12),
                height: Some(1),
                ..Default::default()
            },
        );
        if i == 3 {
            h3 = Some(t.handle());
        }
        sb.add(Box::new(t));
    }
    let h3 = h3.expect("h3");
    sb.scroll_to_bottom(); // scroll_top = 5, sticky at bottom
    sb.anchor(h3);
    // Append content at bottom without moving item-3: anchor must suppress sticky_scroll!
    sb.set_content_size(12, 20);
    assert_eq!(
        sb.scroll_top(),
        5,
        "active anchor must suppress sticky_scroll when appending below"
    );
    // Manual scroll cancels the active anchor.
    sb.scroll_by(0, 1);
    assert_eq!(
        sb.anchor_handle(),
        None,
        "manual scroll_by must release active anchor"
    );
    sb.anchor(h3);
    sb.set_scroll_top(2);
    assert_eq!(
        sb.anchor_handle(),
        None,
        "manual set_scroll_top must release active anchor"
    );

    // ScrollAlign::Nearest when viewport_h=5, inset=2 -> inner_viewport=1 == element_size=1.
    sb.set_content_size(12, 30);
    sb.set_scroll_top(0);
    sb.scroll_child_into_view_with(
        0,
        20,
        10,
        1,
        ScrollIntoViewOptions {
            align: ScrollAlign::Nearest,
            inset: 2,
        },
    );
    assert_eq!(
        sb.scroll_top(),
        18,
        "Nearest with inset=2 on 1-row child in 5-row viewport must bring row 20 into row 2"
    );

    // scroll_to(0, scroll_height()) with padding stays pinned on growth; scroll_row_into_view
    // accounts for padding_top.
    sb.set_viewport_padding(2, 3);
    sb.set_content_size(12, 10);
    sb.scroll_to(0, sb.scroll_height());
    assert_eq!(sb.scroll_top(), 10); // effective = 10 + 2 + 3 = 15, max = 10
    sb.set_content_size(12, 14);
    assert_eq!(
        sb.scroll_top(),
        14,
        "scroll_to(0, scroll_height()) with padding must stay pinned to end on growth"
    );
    sb.set_scroll_top(0);
    // Row 4 with padding_top=2 sits at padded y=6; viewport_h=5 -> needs scroll_top=2.
    sb.scroll_row_into_view(4);
    assert_eq!(sb.scroll_top(), 2);

    // D. Translucent space border preserves underlying glyph 'Q' while blending background.
    let mut blend_buf = OptimizedBuffer::new(6, 3);
    blend_buf.draw_text(0, 0, "Q", Style::fg(Rgba::WHITE).with_bg(Rgba::BLUE));
    let space_chars = BorderCharacters {
        top_left: " ".to_owned(),
        top_right: " ".to_owned(),
        bottom_left: " ".to_owned(),
        bottom_right: " ".to_owned(),
        horizontal: " ".to_owned(),
        vertical: " ".to_owned(),
        top_t: " ".to_owned(),
        bottom_t: " ".to_owned(),
        left_t: " ".to_owned(),
        right_t: " ".to_owned(),
        cross: " ".to_owned(),
    };
    let mut translucent_box = BoxRenderable::new(
        "translucent-space-border",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(6),
            height: Some(3),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            border_color: Some(Rgba::WHITE),
            background_color: Some(Rgba::new(0.0, 1.0, 0.0, 0.5)),
            ..Default::default()
        },
    );
    translucent_box
        .set_custom_border_glyphs(Some(BoxBorderGlyphs::from(&space_chars)))
        .expect("space border glyphs");
    translucent_box.render(&mut blend_buf, 0.0);
    let corner = blend_buf.get(0, 0).expect("corner");
    assert_eq!(
        corner.content,
        CellContent::Char('Q'),
        "translucent space border must keep underlying glyph 'Q'"
    );
    assert!(
        corner.bg.g > 0.3 && corner.bg.b > 0.3,
        "translucent space border must blend green onto blue, got {:?}",
        corner.bg
    );
}
