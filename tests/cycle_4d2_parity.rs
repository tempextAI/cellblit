//! Behavioral parity tests for Cycle 4D-2 (#83, #86).

use std::error::Error;
#[cfg(feature = "image")]
use std::sync::{Arc, Mutex};

use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::retained::{
    CliRenderer, CodeOptions, CodeRenderable, InputOptions, LineNumberOptions,
    LineNumberRenderable, Renderable, RenderableOptions, TextOptions, TextRenderable,
    TextTableOptions, TextTableRenderable, TextareaOptions, TextareaRenderable,
};
#[cfg(feature = "markdown")]
use cellblit::retained::{MarkdownOptions, MarkdownRenderable};
use cellblit::style::Style;
use cellblit::terminal::Capabilities;
use cellblit::text::{
    EditBuffer, ExtmarkKind, StyledText, TextBuffer, TextBufferView, WidthMethodError, WrapMode,
};
use cellblit::unicode::WidthMethod;

type TestResult = Result<(), Box<dyn Error>>;

fn capabilities_with_width_method(method: WidthMethod) -> Capabilities {
    let mut caps = Capabilities::default();
    caps.width_method = method;
    caps
}

fn plain_chunks(text: &str) -> Vec<cellblit::text::TextChunk> {
    StyledText::from(text).chunks
}

fn populate_scene(renderer: &mut CliRenderer, sample: &str, caret_color: Rgba) {
    let mut textarea = TextareaRenderable::new(
        "ta",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(6),
            height: Some(4),
            ..RenderableOptions::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: sample.to_owned(),
                cursor_color: Some(caret_color),
                ..InputOptions::default()
            },
            wrap_mode: WrapMode::Char,
            line_numbers: false,
        },
    );
    textarea.focus();
    textarea.set_cursor_offset(3);
    textarea.set_selection(1, 3);
    let _ta_handle = renderer.root().add(Box::new(textarea));

    let text = TextRenderable::with_options(
        "txt",
        TextOptions {
            content: StyledText::from(sample),
            wrap_mode: WrapMode::Char,
            renderable: RenderableOptions {
                left: 0,
                top: 5,
                width: Some(6),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );
    let _txt_handle = renderer.root().add(Box::new(text));

    let mut table_opts = TextTableOptions::default();
    table_opts.renderable = RenderableOptions {
        id: Some("tbl".to_owned()),
        left: 0,
        top: 9,
        ..RenderableOptions::default()
    };
    table_opts.content = vec![vec![Some(plain_chunks(sample)), Some(plain_chunks("ok"))]];
    table_opts.wrap_mode = WrapMode::None;
    let table = TextTableRenderable::new(table_opts);
    let _tbl_handle = renderer.root().add(Box::new(table));

    #[cfg(feature = "markdown")]
    let md = MarkdownRenderable::new(
        "md",
        MarkdownOptions {
            content: format!("| Col |\n| --- |\n| {sample} |\n"),
            renderable: RenderableOptions {
                left: 0,
                top: 14,
                width: Some(20),
                ..RenderableOptions::default()
            },
            ..MarkdownOptions::default()
        },
    );
    #[cfg(feature = "markdown")]
    let _md_handle = renderer.root().add(Box::new(md));
}

/// #83: When the session width method changes after startup, shown `Text`,
/// `Textarea`, `TextTable`, and `Markdown` nodes re-measure to match a freshly
/// built tree while keeping cursor offset and selection on their text.
#[test]
fn session_width_method_change_remeasures_shown_text_and_tables() -> TestResult {
    // U+2192 (RIGHTWARDS ARROW) is 1 cell wide under WcWidth and 2 cells wide
    // under Unicode (East Asian ambiguous width).
    let sample = "\u{2192}\u{2192}\u{2192}\u{2192}";
    let caret_color = Rgba::from_rgb_u8(255, 0, 255);

    let mut buffer = TextBuffer::new();
    buffer.set_width_method(WidthMethod::WcWidth);
    buffer.set_text(sample);
    let rev_before = buffer.revision();
    buffer.set_width_method(WidthMethod::Unicode);
    assert!(
        buffer.revision() > rev_before,
        "TextBuffer::set_width_method must bump revision when the method changes"
    );

    let mut renderer = CliRenderer::new(40, 20);
    renderer.set_headless_capabilities(capabilities_with_width_method(WidthMethod::WcWidth));
    populate_scene(&mut renderer, sample, caret_color);

    // Frame 1 under WcWidth (4 arrows = 4 cells -> 1 wrapped row at width 6).
    assert_eq!(renderer.render_frame_headless().width(), 40);

    // Deliver late width-method change (WcWidth -> Unicode: 4 arrows = 8 cells).
    renderer.set_headless_capabilities(capabilities_with_width_method(WidthMethod::Unicode));
    let rendered_unicode: Vec<_> = {
        let buf = renderer.render_frame_headless();
        (0..20)
            .flat_map(|row| (0..40).map(move |col| (col, row)))
            .map(|(col, row)| buf.get(col, row).map(|c| (c.content, c.bg)))
            .collect()
    };

    // Build a fresh reference renderer created directly under WidthMethod::Unicode.
    let mut fresh = CliRenderer::new(40, 20);
    fresh.set_headless_capabilities(capabilities_with_width_method(WidthMethod::Unicode));
    populate_scene(&mut fresh, sample, caret_color);
    let fresh_unicode: Vec<_> = {
        let buf = fresh.render_frame_headless();
        (0..20)
            .flat_map(|row| (0..40).map(move |col| (col, row)))
            .map(|(col, row)| buf.get(col, row).map(|c| (c.content, c.bg)))
            .collect()
    };

    // Verify Textarea wrapped height and selection match fresh tree.
    let ta_ref = renderer
        .root()
        .find_descendant("ta")
        .ok_or("missing textarea")?;
    let fresh_ta_ref = fresh
        .root()
        .find_descendant("ta")
        .ok_or("missing fresh textarea")?;
    assert_eq!(
        ta_ref.measured_height(6),
        Some(2),
        "4 arrows at width 6 under Unicode must wrap to 2 rows"
    );
    assert_eq!(ta_ref.measured_height(6), fresh_ta_ref.measured_height(6));
    assert_eq!(
        ta_ref.selection_text().as_deref(),
        Some("\u{2192}\u{2192}"),
        "selection must stay on the same characters after width re-measure"
    );

    // Verify TextRenderable wrapped height matches fresh tree.
    let txt_ref = renderer
        .root()
        .find_descendant("txt")
        .ok_or("missing text")?;
    let fresh_txt_ref = fresh
        .root()
        .find_descendant("txt")
        .ok_or("missing fresh text")?;
    assert_eq!(
        txt_ref.measured_height(6),
        Some(2),
        "4 arrows at width 6 under Unicode must wrap to 2 rows"
    );
    assert_eq!(txt_ref.measured_height(6), fresh_txt_ref.measured_height(6));

    // Verify TextTableRenderable column layout matches fresh tree.
    let tbl_ref = renderer
        .root()
        .find_descendant("tbl")
        .ok_or("missing table")?;
    let fresh_tbl_ref = fresh
        .root()
        .find_descendant("tbl")
        .ok_or("missing fresh table")?;
    assert_eq!(
        tbl_ref.hit_rect(40, 20),
        fresh_tbl_ref.hit_rect(40, 20),
        "table bounding box must expand to match fresh Unicode table"
    );

    // Verify the entire rendered frame (Textarea caret/text, Text, TextTable,
    // and Markdown table) matches the freshly built Unicode scene cell-by-cell.
    for row in 0..20_usize {
        for col in 0..40_usize {
            let idx = row * 40 + col;
            assert_eq!(
                rendered_unicode[idx], fresh_unicode[idx],
                "cell ({col}, {row}) after late width change must match fresh Unicode scene"
            );
        }
    }

    // Negative control: verify the Unicode scene actually differs from a WcWidth scene.
    let mut wc = CliRenderer::new(40, 20);
    wc.set_headless_capabilities(capabilities_with_width_method(WidthMethod::WcWidth));
    populate_scene(&mut wc, sample, caret_color);
    let wc_cells: Vec<_> = {
        let buf = wc.render_frame_headless();
        (0..20)
            .flat_map(|row| (0..40).map(move |col| (col, row)))
            .map(|(col, row)| buf.get(col, row).map(|c| c.content))
            .collect()
    };
    let diff_count = rendered_unicode
        .iter()
        .zip(wc_cells.iter())
        .filter(|(a, b)| a.map(|(c, _)| c) != **b)
        .count();
    assert!(
        diff_count > 0,
        "Unicode scene must differ measurably from WcWidth scene"
    );

    // Verify try_set_width_method guards (#2149), EditBuffer preservation (#2148),
    // and TextBufferView::set_selection_colors (#2149).
    let mut guarded = TextBuffer::with_text(sample);
    guarded.set_follow_session_width(true);
    assert!(guarded.follows_session_width());
    assert_eq!(
        guarded.try_set_width_method(WidthMethod::Unicode),
        Err(WidthMethodError::FollowsSessionWidth)
    );
    guarded.set_follow_session_width(false);
    assert_eq!(
        guarded.try_set_width_method(WidthMethod::NoZwj),
        Err(WidthMethodError::NoZwjUnsupported)
    );
    assert_eq!(guarded.try_set_width_method(WidthMethod::Unicode), Ok(()));
    assert_eq!(guarded.width_method(), WidthMethod::Unicode);

    let mut view = TextBufferView::new(&guarded);
    let old_bg = Rgba::from_rgb_u8(10, 20, 30);
    let new_fg = Rgba::from_rgb_u8(250, 240, 230);
    let new_bg = Rgba::from_rgb_u8(40, 80, 120);
    view.set_selection(1, 3, Style::NONE.with_bg(old_bg));
    view.set_selection_colors(Some(new_fg), Some(new_bg));
    assert_eq!(view.selection(), Some((1, 3)));
    let sel_style = view
        .selection_style()
        .ok_or("selection must remain active")?;
    assert_eq!(sel_style.fg, Some(new_fg));
    assert_eq!(sel_style.bg, Some(new_bg));

    let mut edit = EditBuffer::with_text(sample);
    edit.set_follow_session_width(true);
    assert!(edit.follows_session_width());
    let _mark_id = edit
        .buffer_mut()
        .add_extmark(0, 2, "note", ExtmarkKind::Note, Style::NONE, 1);
    edit.commit();
    edit.move_to_line_end();
    edit.insert("!");
    edit.commit();
    edit.set_cursor_by_offset(3);
    edit.set_width_method(WidthMethod::Unicode);
    assert_eq!(edit.cursor().offset, 3);
    assert_eq!(edit.buffer().extmarks().count(), 1);
    assert!(edit.undo(), "undo history must survive width-method switch");
    assert_eq!(edit.text(), sample);
    assert_ne!(CellContent::Empty, CellContent::Char('x'));

    // Verify CodeRenderable inside LineNumberRenderable and legacy unwrapped
    // TextRenderable::new both re-measure and redraw on session width change.
    let mut code = CodeRenderable::new(
        "code",
        CodeOptions {
            content: sample.to_owned(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(6),
                height: Some(3),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    code.set_wrap_mode(WrapMode::Char);
    let mut numbered = LineNumberRenderable::with_target("ln", code, LineNumberOptions::default());
    numbered.set_width(Some(10));
    numbered.set_height(Some(3));
    let legacy = TextRenderable::new(
        "legacy",
        format!("{sample}Z"),
        RenderableOptions {
            left: 0,
            top: 4,
            ..RenderableOptions::default()
        },
    );
    let mut code_renderer = CliRenderer::new(20, 8);
    code_renderer.set_headless_capabilities(capabilities_with_width_method(WidthMethod::WcWidth));
    let _ln_handle = code_renderer.root().add(Box::new(numbered));
    let _leg_handle = code_renderer.root().add(Box::new(legacy));
    let (wc_z_col, wc_code_row1_has_arrow) = {
        let buf = code_renderer.render_frame_headless();
        let z = (0..20).find(|&col| buf.get(col, 4).and_then(|c| c.content.as_char()) == Some('Z'));
        let r1 = (3..10).any(|col| {
            buf.get(col, 1)
                .is_some_and(|c| c.content.is_grapheme() || c.content.as_char() == Some('\u{2192}'))
        });
        (z, r1)
    };
    assert_eq!(
        wc_z_col,
        Some(4),
        "4 arrows + Z under WcWidth puts Z at col 4"
    );
    assert!(
        !wc_code_row1_has_arrow,
        "4 arrows at width 7 under WcWidth must fit on row 0 inside LineNumberRenderable"
    );

    code_renderer.set_headless_capabilities(capabilities_with_width_method(WidthMethod::Unicode));
    let (uni_z_col, uni_code_row1_has_arrow) = {
        let buf = code_renderer.render_frame_headless();
        let z = (0..20).find(|&col| buf.get(col, 4).and_then(|c| c.content.as_char()) == Some('Z'));
        let r1 = (3..10).any(|col| {
            buf.get(col, 1)
                .is_some_and(|c| c.content.is_grapheme() || c.content.as_char() == Some('\u{2192}'))
        });
        (z, r1)
    };
    assert_eq!(
        uni_z_col,
        Some(8),
        "4 arrows + Z under Unicode puts Z at col 8 on legacy TextRenderable"
    );
    assert!(
        uni_code_row1_has_arrow,
        "LineNumberRenderable must propagate Unicode width method so CodeRenderable wraps onto row 1"
    );
    let ln_ref = code_renderer
        .root()
        .find_descendant("ln")
        .ok_or("missing line-number wrapper")?;
    assert!(ln_ref.visible());
    // Direct check on standalone CodeRenderable: 4 arrows at width 6 wraps to 2 rows under Unicode.
    let mut direct_code = CodeRenderable::new(
        "code-direct",
        CodeOptions {
            content: sample.to_owned(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(6),
                height: Some(3),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    direct_code.set_wrap_mode(WrapMode::Char);
    direct_code.on_width_method_changed(WidthMethod::WcWidth);
    assert_eq!(direct_code.measured_height(6), Some(1));
    direct_code.on_width_method_changed(WidthMethod::Unicode);
    assert_eq!(direct_code.measured_height(6), Some(2));
    Ok(())
}

/// #86: An image whose unscaled Kitty PNG upload exceeds the frame output
/// budget is sent once as a proportionally scaled copy that fits, later moves
/// or scrolls emit only a small placement command with no re-upload, and
/// direct Kitty rendering clears stale half-block cells underneath the image.
#[cfg(feature = "image")]
#[test]
fn large_kitty_image_scales_to_fit_budget_reuses_upload_and_clears_half_blocks() -> TestResult {
    use cellblit::image::NativeImage;
    use cellblit::retained::{
        ImageFit, ImageProtocol, ImageRenderable, ImageRenderableOptions, SurfacePlacement,
    };

    // Build a deterministic 64x64 incompressible pseudo-random RGBA raster so
    // its unscaled PNG is ~16 KiB (far above our 3_000-byte test budget).
    let width = 64_u32;
    let height = 64_u32;
    let mut state: u32 = 0x1234_5678;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for _ in 0..(width * height) {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let r = (state >> 24) as u8;
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let g = (state >> 24) as u8;
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let b = (state >> 24) as u8;
        rgba.extend_from_slice(&[r, g, b, 255]);
    }
    let native = NativeImage::from_rgba(rgba, width, height)?;

    let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let errors_cb = Arc::clone(&errors);
    let mut image = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            id: Some("hero-img".to_owned()),
            left: 2,
            top: 1,
            width: Some(12),
            height: Some(6),
            ..RenderableOptions::default()
        },
        source: Some(native.into()),
        fit: ImageFit::Fill,
        protocol: ImageProtocol::Kitty,
        max_png_bytes: 3_000,
        on_error: Some(Box::new(move |err| {
            errors_cb
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(err.to_string());
        })),
        ..ImageRenderableOptions::default()
    });
    image.set_kitty_placement(SurfacePlacement::KittyDirect);

    // Put half-block cells behind the image in the same frame so we verify
    // direct Kitty render clears them (upstream #2130).
    let half_blocks = "\u{2584}".repeat(12);
    let backdrop = TextRenderable::with_options(
        "backdrop",
        TextOptions {
            content: StyledText::from(vec![half_blocks; 6].join("\n")),
            wrap_mode: WrapMode::None,
            renderable: RenderableOptions {
                left: 2,
                top: 1,
                width: Some(12),
                height: Some(6),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );

    let mut renderer = CliRenderer::new(30, 15);
    let mut caps = Capabilities::default();
    caps.kitty_graphics = true;
    renderer.set_headless_capabilities(caps);
    let _bg_handle = renderer.root().add(Box::new(backdrop));
    let _img_handle = renderer.root().add(Box::new(image));

    // Frame 1: transmit scaled copy once + place directly + clear half-blocks.
    let frame1_cells: Vec<_> = {
        let buf = renderer.render_frame_headless();
        (1..7)
            .flat_map(|row| {
                (2..14).map(move |col| (col, row, buf.get(col, row).map(|c| c.content)))
            })
            .collect()
    };
    let frame1_sb = renderer.take_headless_sideband();
    let frame1_before = String::from_utf8_lossy(frame1_sb.before_cells());
    let frame1_after = String::from_utf8_lossy(frame1_sb.after_cells());
    assert!(
        frame1_before.contains("a=t") || frame1_before.contains("f=100"),
        "frame 1 before_cells must emit a Kitty PNG transmit, got {frame1_before:?}"
    );
    assert!(
        frame1_after.contains("a=p"),
        "frame 1 after_cells must emit a Kitty placement, got {frame1_after:?}"
    );
    assert!(
        !frame1_after.contains("w=64,h=64"),
        "placement source rect must target the downscaled upload, got {frame1_after:?}"
    );
    assert!(
        frame1_sb.byte_len() <= 5_000,
        "scaled Kitty frame must stay within budget, got {} bytes",
        frame1_sb.byte_len()
    );
    assert_eq!(
        *errors
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
        Vec::<String>::new(),
        "oversized Kitty image must scale cleanly without errors"
    );

    // Direct Kitty render must clear the backdrop's half-block cells inside its rect.
    for (col, row, content) in frame1_cells {
        assert_eq!(
            content,
            Some(CellContent::Empty),
            "direct Kitty render must clear half-block cell at ({col}, {row})"
        );
    }

    // Frame 2: move the image by 1 row -> reuse uploaded copy with a tiny a=p only.
    let img_mut = renderer
        .root()
        .find_descendant_mut("hero-img")
        .ok_or("missing mutable image")?;
    img_mut.set_position(2, 2);
    let uncovered_cell = renderer
        .render_frame_headless()
        .get(4, 1)
        .map(|c| c.content);
    let frame2_sb = renderer.take_headless_sideband();
    let frame2_before = String::from_utf8_lossy(frame2_sb.before_cells());
    let frame2_after = String::from_utf8_lossy(frame2_sb.after_cells());
    assert!(
        frame2_before.is_empty(),
        "frame 2 move must NOT re-upload the image in before_cells, got {frame2_before:?}"
    );
    assert!(
        frame2_after.contains("a=p"),
        "frame 2 move must emit a new Kitty placement, got {frame2_after:?}"
    );
    assert!(
        !frame2_after.contains("a=t") && !frame2_after.contains("f=100"),
        "frame 2 move must NOT re-upload the image, got {frame2_after:?}"
    );
    assert!(
        frame2_sb.byte_len() < 256,
        "placement-only frame must be tiny, got {} bytes",
        frame2_sb.byte_len()
    );
    // Negative control: moving down revealed row 1 of the backdrop again.
    assert_eq!(
        uncovered_cell,
        Some(CellContent::Char('\u{2584}')),
        "row uncovered by moving the image down must still show the backdrop"
    );

    // Also verify max_kitty_frame_bytes getter/setter and virtual Kitty downscaling.
    let mut virtual_img = ImageRenderable::new(ImageRenderableOptions {
        renderable: RenderableOptions {
            id: Some("virt-img".to_owned()),
            left: 0,
            top: 0,
            width: Some(10),
            height: Some(5),
            ..RenderableOptions::default()
        },
        source: Some(
            NativeImage::from_rgba(
                vec![0_u8; 64 * 64 * 4]
                    .into_iter()
                    .enumerate()
                    .map(|(i, _)| (i.wrapping_mul(37).wrapping_add(i >> 3) & 0xFF) as u8)
                    .collect(),
                64,
                64,
            )?
            .into(),
        ),
        fit: ImageFit::Fit,
        protocol: ImageProtocol::Kitty,
        ..ImageRenderableOptions::default()
    });
    virtual_img.set_kitty_placement(SurfacePlacement::KittyVirtual);
    virtual_img.set_max_kitty_frame_bytes(3_500);
    assert_eq!(virtual_img.max_kitty_frame_bytes(), 3_500);
    let mut virt_renderer = CliRenderer::new(20, 10);
    let mut virt_caps = Capabilities::default();
    virt_caps.kitty_graphics = true;
    virt_caps.kitty_unicode_placeholders = true;
    virt_renderer.set_headless_capabilities(virt_caps);
    let _virt_handle = virt_renderer.root().add(Box::new(virtual_img));
    assert_eq!(virt_renderer.render_frame_headless().width(), 20);
    let virt_sb = virt_renderer.take_headless_sideband();
    assert!(
        !virt_sb.is_empty() && virt_sb.byte_len() <= 3_500,
        "virtual Kitty upload must scale within max_kitty_frame_bytes, got {} bytes",
        virt_sb.byte_len()
    );
    Ok(())
}
