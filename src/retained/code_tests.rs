use super::*;
use crate::cell::CellContent;

fn code(content: &str, filetype: Option<&str>) -> CodeRenderable {
    CodeRenderable::from_content("code", content, filetype, RenderableOptions::default())
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn measuring_counts_the_lines() {
    assert_eq!(code("a\nb\nc", None).measure(80), 3);
}

#[test]
fn measuring_does_not_depend_on_the_width() {
    let long = "let x = 1; // a comment long enough to run past a narrow box";
    let block = code(long, Some("rust"));
    assert_eq!(block.measure(200), block.measure(10));
}

#[test]
fn an_empty_block_measures_zero_rows() {
    assert_eq!(code("", None).measure(80), 0);
}

#[test]
fn an_unknown_language_has_no_tokenizer() {
    assert!(!code("...", Some("brainfuck")).has_tokenizer());
}

#[test]
fn no_language_has_no_tokenizer() {
    assert!(!code("plain", None).has_tokenizer());
}

#[test]
fn a_known_language_colors_a_keyword_differently_from_plain_text() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(40, 4);
    let highlighted = code("fn main() {}", Some("rust"));
    highlighted.render(&mut buffer, 0.0);
    let keyword_cell = buffer
        .get(highlighted.view().gutter_width(), 0)
        .ok_or("expected highlighted keyword cell")?;
    let keyword = keyword_cell.fg;

    let mut plain_buffer = OptimizedBuffer::new(40, 4);
    let plain = code("fn main() {}", None);
    plain.render(&mut plain_buffer, 0.0);
    let plain_cell = plain_buffer
        .get(plain.view().gutter_width(), 0)
        .ok_or("expected plain keyword cell")?;
    let plain_fg = plain_cell.fg;

    assert_eq!(keyword_cell.content, CellContent::Char('f'));
    assert_eq!(plain_cell.content, CellContent::Char('f'));
    assert_ne!(keyword, plain_fg);
    Ok(())
}

#[test]
fn an_unknown_language_leaves_the_content_plain() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(40, 4);
    let unknown = code("fn main() {}", Some("brainfuck"));
    unknown.render(&mut buffer, 0.0);
    let unknown_cell = buffer
        .get(unknown.view().gutter_width(), 0)
        .ok_or("expected unknown-language cell")?;
    let unknown_fg = unknown_cell.fg;

    let mut plain_buffer = OptimizedBuffer::new(40, 4);
    let plain = code("fn main() {}", None);
    plain.render(&mut plain_buffer, 0.0);
    let plain_cell = plain_buffer
        .get(plain.view().gutter_width(), 0)
        .ok_or("expected plain cell")?;
    let plain_fg = plain_cell.fg;

    assert!(!unknown.has_tokenizer());
    assert_eq!(unknown_cell.content, CellContent::Char('f'));
    assert_eq!(unknown_fg, plain_fg);
    assert_eq!(row_text(&buffer, 0), " 1 fn main() {}");
    assert_eq!(row_text(&buffer, 0), row_text(&plain_buffer, 0));
    Ok(())
}

#[test]
fn rendering_paints_the_source_inside_the_box() {
    let mut buffer = OptimizedBuffer::new(40, 6);
    let block = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "hello".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                left: 2,
                top: 1,
                width: Some(20),
                height: Some(3),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    block.render(&mut buffer, 0.0);

    let row = row_text(&buffer, 1);
    assert!(row.contains("hello"), "{row:?}");
    assert_eq!(row_text(&buffer, 0), "", "the box starts at row 1");
}

#[test]
fn an_explicit_height_clips_the_source() {
    let mut buffer = OptimizedBuffer::new(40, 12);
    let block = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "one\ntwo\nthree\nfour\nfive".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    block.render(&mut buffer, 0.0);

    assert!(row_text(&buffer, 0).contains("one"));
    assert!(row_text(&buffer, 1).contains("two"));
    assert!(!row_text(&buffer, 2).contains("three"));
}

#[test]
fn the_viewport_follows_the_box_between_frames() {
    let mut buffer = OptimizedBuffer::new(40, 12);
    let mut block = code("one\ntwo\nthree", None);
    block.render(&mut buffer, 0.0);
    assert_eq!(block.view().viewport().height, 12);

    block.state.height = Some(2);
    block.render(&mut buffer, 0.0);
    assert_eq!(block.view().viewport().height, 2);
}

#[test]
fn line_numbers_can_be_turned_off() {
    let mut block = code("one", None);
    assert!(block.show_line_numbers());
    assert_eq!(block.view().gutter_width(), 3);
    let mut with_numbers = OptimizedBuffer::new(20, 2);
    block.render(&mut with_numbers, 0.0);
    assert_eq!(row_text(&with_numbers, 0), " 1 one");

    block.mark_clean();
    block.set_show_line_numbers(false);
    assert!(!block.show_line_numbers());
    assert!(block.is_dirty());
    assert_eq!(block.view().gutter_width(), 0);
    let mut without_numbers = OptimizedBuffer::new(20, 2);
    block.render(&mut without_numbers, 0.0);
    assert_eq!(row_text(&without_numbers, 0), "one");
    assert_ne!(row_text(&with_numbers, 0), row_text(&without_numbers, 0));
}

#[test]
fn setting_the_same_content_does_not_dirty_the_renderable() {
    let mut block = code("same", None);
    block.mark_clean();
    block.set_content("same");
    assert!(!block.is_dirty());
}

#[test]
fn setting_new_content_dirties_the_renderable_and_relines_it() {
    let mut block = code("one", None);
    block.mark_clean();
    block.set_content("one\ntwo");
    assert!(block.is_dirty());
    assert_eq!(block.line_count(), 2);
}

#[test]
fn appending_grows_the_source() {
    let mut block = code("fn main() {", Some("rust"));
    block.append_content("\n}\n");
    assert_eq!(block.content(), "fn main() {\n}\n");
    assert_eq!(block.line_count(), 2);
}

#[test]
fn appending_nothing_does_not_dirty_the_renderable() {
    let mut block = code("one", None);
    block.mark_clean();
    block.append_content("");
    assert!(!block.is_dirty());
}

#[test]
fn a_late_block_comment_restyles_the_text_before_it() -> Result<(), &'static str> {
    // Re-tokenizing the whole buffer on append is what makes this work: the
    // opener arrives after the line it swallows.
    let mut buffer = OptimizedBuffer::new(40, 6);
    let mut block = code("let a = 1;", Some("rust"));
    block.set_show_line_numbers(false);
    block.render(&mut buffer, 0.0);
    let before_cell = buffer.get(0, 0).ok_or("expected initial token cell")?;
    let before = before_cell.fg;

    block.set_content("/*\nlet a = 1;");
    let mut after_buffer = OptimizedBuffer::new(40, 6);
    block.render(&mut after_buffer, 0.0);
    let after_cell = after_buffer
        .get(0, 1)
        .ok_or("expected commented token cell")?;
    let after = after_cell.fg;

    assert_eq!(before_cell.content, CellContent::Char('l'));
    assert_eq!(after_cell.content, CellContent::Char('l'));
    assert_ne!(before, after);
    Ok(())
}

#[test]
fn changing_the_language_retokenizes() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(40, 4);
    let mut block = code("fn main() {}", Some("rust"));
    block.set_show_line_numbers(false);
    block.render(&mut buffer, 0.0);
    let as_rust = buffer.get(0, 0).ok_or("expected rust keyword cell")?.fg;

    block.set_filetype(None);
    let mut plain_buffer = OptimizedBuffer::new(40, 4);
    block.render(&mut plain_buffer, 0.0);
    let plain_fg = plain_buffer.get(0, 0).ok_or("expected plain cell")?.fg;
    assert_eq!(block.filetype(), None);
    assert!(!block.has_tokenizer());
    assert_ne!(plain_fg, as_rust);
    Ok(())
}

#[test]
fn setting_the_same_language_does_not_dirty_the_renderable() {
    let mut block = code("fn main() {}", Some("rust"));
    block.mark_clean();
    block.set_filetype(Some("rust"));
    assert!(!block.is_dirty());
}

#[test]
fn clearing_empties_the_source() {
    let mut block = code("one\ntwo", None);
    block.clear_content();
    assert_eq!(block.content(), "");
    assert_eq!(block.line_count(), 0);
}

#[test]
fn scrolling_moves_the_visible_range() {
    let mut buffer = OptimizedBuffer::new(40, 3);
    let mut block = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "one\ntwo\nthree\nfour\nfive".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    block.render(&mut buffer, 0.0);

    block.scroll_by(2);
    assert_eq!(block.scroll_offset(), 2);
    let mut scrolled = OptimizedBuffer::new(40, 3);
    block.render(&mut scrolled, 0.0);
    assert!(row_text(&scrolled, 0).contains("three"));
}

#[test]
fn scrolling_saturates_at_the_end() {
    let mut buffer = OptimizedBuffer::new(40, 4);
    let mut block = code("one\ntwo\nthree", None);
    block.state.height = Some(2);
    block.render(&mut buffer, 0.0);

    block.scroll_by(999);
    assert_eq!(block.scroll_offset(), block.view().max_scroll_offset());
}

#[test]
fn highlighting_is_never_in_flight() {
    assert!(!code("fn main() {}", Some("rust")).is_highlighting());
}

#[test]
fn conceal_and_draw_unstyled_text_do_not_change_token_drawing() {
    let mut block = code("fn main() {}", Some("rust"));
    block.set_conceal(false);
    block.set_draw_unstyled_text(false);
    assert!(!block.conceal());
    assert!(!block.draw_unstyled_text());

    // Neither changes what is drawn here: highlighting is synchronous,
    // and the tokenizer output has no concealing highlight.
    let mut buffer = OptimizedBuffer::new(40, 4);
    block.render(&mut buffer, 0.0);
    assert!(row_text(&buffer, 0).contains("fn main"));
}

#[test]
fn a_zero_sized_box_paints_nothing() {
    let mut buffer = OptimizedBuffer::new(40, 4);
    let mut block = code("hello", None);
    block.state.width = Some(0);
    block.render(&mut buffer, 0.0);
    assert_eq!(
        buffer.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );
}

#[test]
fn a_hidden_renderable_paints_nothing() {
    let mut buffer = OptimizedBuffer::new(40, 4);
    let mut block = code("hidden", None);
    block.set_visible(false);
    block.render_recursive(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), "");
}

#[test]
fn the_first_line_number_can_start_an_excerpt_mid_file() {
    let mut default_buffer = OptimizedBuffer::new(40, 4);
    let mut block = code("one\ntwo", None);
    assert_eq!(block.view().first_line_number(), 1);
    assert_eq!(block.view().gutter_width(), 3);
    block.render(&mut default_buffer, 0.0);
    assert_eq!(row_text(&default_buffer, 0), " 1 one");

    block.set_first_line_number(120);
    assert_eq!(block.view().first_line_number(), 120);
    assert_eq!(block.view().displayed_line_number(0), Some(120));
    assert_eq!(block.view().displayed_line_number(1), Some(121));
    assert_eq!(block.view().gutter_width(), 5);

    let mut buffer = OptimizedBuffer::new(40, 4);
    block.render(&mut buffer, 0.0);
    assert_eq!(row_text(&buffer, 0), " 120 one");
    assert_eq!(row_text(&buffer, 1), " 121 two");
    assert_ne!(row_text(&default_buffer, 0), row_text(&buffer, 0));
}

#[test]
fn set_conceal_immediately_refreshes_rendered_chunks() {
    let mut block = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "**bold** x".into(),
            filetype: Some("rust".into()),
            show_line_numbers: false,
            ..CodeOptions::default()
        },
    );
    block.set_on_highlight(Some(Box::new(|_highlights, _context| {
        Some(vec![
            SimpleHighlight::new(0, 2, "conceal"),
            SimpleHighlight::new(6, 8, "conceal"),
        ])
    })));
    let mut concealed_buf = OptimizedBuffer::new(20, 2);
    block.render(&mut concealed_buf, 0.0);
    assert_eq!(
        row_text(&concealed_buf, 0),
        "bold x",
        "conceal enabled by default must hide the markers"
    );

    // Negative control: setting the same conceal value is a no-op and does not dirty.
    block.mark_clean();
    block.set_conceal(true);
    assert!(
        !block.is_dirty(),
        "setting conceal to its current value must not dirty the renderable"
    );

    // Disabling conceal takes effect immediately without editing content or callbacks.
    block.set_conceal(false);
    assert!(!block.conceal(), "conceal getter must reflect false");
    assert!(
        block.is_dirty(),
        "changing conceal must mark the renderable dirty"
    );
    let mut revealed_buf = OptimizedBuffer::new(20, 2);
    block.render(&mut revealed_buf, 0.0);
    assert_eq!(
        row_text(&revealed_buf, 0),
        "**bold** x",
        "disabling conceal must reveal markers on the next render"
    );

    // Re-enabling conceal also takes effect immediately.
    block.mark_clean();
    block.set_conceal(true);
    assert!(block.conceal(), "conceal getter must reflect true");
    assert!(
        block.is_dirty(),
        "re-enabling conceal must mark the renderable dirty"
    );
    let mut reconcealed_buf = OptimizedBuffer::new(20, 2);
    block.render(&mut reconcealed_buf, 0.0);
    assert_eq!(
        row_text(&reconcealed_buf, 0),
        "bold x",
        "re-enabling conceal must hide markers again on the next render"
    );
}

#[test]
fn default_background_is_transparent_and_explicit_bg_fills_code_area() -> Result<(), &'static str> {
    let backdrop = Rgba::from_rgb_u8(12, 34, 56);
    let explicit_bg = Rgba::from_rgb_u8(60, 70, 80);

    // Negative control: default CodeOptions leaves bg None and preserves the buffer backdrop.
    let mut block = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "hello".into(),
            renderable: RenderableOptions {
                width: Some(12),
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    assert_eq!(TextBufferRenderable::bg(&block), None);
    let mut transparent_buf = OptimizedBuffer::new(12, 2);
    transparent_buf.clear(backdrop);
    block.render(&mut transparent_buf, 0.0);
    let content_x = block.view().gutter_width();
    assert_eq!(
        transparent_buf
            .get(content_x, 0)
            .ok_or("missing text cell")?
            .bg,
        backdrop,
        "default transparent background must preserve underlying cell background"
    );
    assert_eq!(
        transparent_buf.get(11, 1).ok_or("missing empty cell")?.bg,
        backdrop,
        "default transparent background must preserve trailing empty cells"
    );
    assert_eq!(
        transparent_buf.get(0, 0).ok_or("missing gutter cell")?.bg,
        block.view().theme().gutter(),
        "gutter keeps its theme background"
    );

    // Explicit CodeOptions.bg fills the code area while keeping the gutter intact.
    let opt_in = CodeRenderable::new(
        "code-bg",
        CodeOptions {
            content: "hello".into(),
            bg: Some(explicit_bg),
            renderable: RenderableOptions {
                width: Some(12),
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    assert_eq!(TextBufferRenderable::bg(&opt_in), Some(explicit_bg));
    let mut opaque_buf = OptimizedBuffer::new(12, 2);
    opaque_buf.clear(backdrop);
    opt_in.render(&mut opaque_buf, 0.0);
    assert_eq!(
        opaque_buf.get(content_x, 0).ok_or("missing text cell")?.bg,
        explicit_bg,
        "CodeOptions.bg must fill code text cells"
    );
    assert_eq!(
        opaque_buf.get(11, 1).ok_or("missing empty cell")?.bg,
        explicit_bg,
        "CodeOptions.bg must fill trailing code area cells"
    );
    assert_eq!(
        opaque_buf.get(0, 0).ok_or("missing gutter cell")?.bg,
        opt_in.view().theme().gutter(),
        "gutter keeps its theme background when code bg is set"
    );

    // Opting into Theme::background() and resetting back to transparent.
    let theme_bg = block.view().theme().background();
    TextBufferRenderable::set_bg(&mut block, theme_bg);
    let mut theme_buf = OptimizedBuffer::new(12, 2);
    theme_buf.clear(backdrop);
    block.render(&mut theme_buf, 0.0);
    assert_eq!(
        theme_buf
            .get(content_x, 0)
            .ok_or("missing theme bg cell")?
            .bg,
        theme_bg
    );

    TextBufferRenderable::reset_bg(&mut block);
    let mut reset_buf = OptimizedBuffer::new(12, 2);
    reset_buf.clear(backdrop);
    block.render(&mut reset_buf, 0.0);
    assert_eq!(
        reset_buf
            .get(content_x, 0)
            .ok_or("missing reset bg cell")?
            .bg,
        backdrop,
        "reset_bg must restore transparent default"
    );
    Ok(())
}

#[test]
fn code_options_wires_all_text_buffer_and_code_fields() -> Result<(), &'static str> {
    // Negative control: defaults preserve existing CodeRenderable behavior.
    let defaults = CodeRenderable::new("default", CodeOptions::default());
    assert_eq!(defaults.wrap_mode(), WrapMode::None);
    assert!(!defaults.selectable());
    assert_eq!(TextBufferRenderable::fg(&defaults), None);
    assert_eq!(TextBufferRenderable::bg(&defaults), None);
    assert_eq!(
        TextBufferRenderable::attributes(&defaults),
        TextAttributes::empty()
    );
    assert_eq!(TextBufferRenderable::selection_bg(&defaults), None);
    assert_eq!(TextBufferRenderable::selection_fg(&defaults), None);
    assert_eq!(TextBufferRenderable::text_align(&defaults), Align::Start);
    assert_eq!(TextBufferRenderable::tab_indicator(&defaults), None);
    assert_eq!(TextBufferRenderable::tab_indicator_color(&defaults), None);
    assert!(!TextBufferRenderable::truncate(&defaults));
    assert_eq!(defaults.base_highlight(), None);
    assert_eq!(defaults.initial_styled_text(), None);

    let fg = Rgba::from_rgb_u8(10, 200, 30);
    let bg = Rgba::from_rgb_u8(20, 30, 40);
    let sel_bg = Rgba::from_rgb_u8(80, 90, 100);
    let sel_fg = Rgba::from_rgb_u8(240, 240, 240);
    let tab_color = Rgba::from_rgb_u8(255, 80, 80);
    let preview = StyledText::from("preview");

    let configured = CodeRenderable::new(
        "configured",
        CodeOptions {
            content: "a\tbcdefghij".into(),
            filetype: None,
            show_line_numbers: false,
            conceal: false,
            draw_unstyled_text: false,
            streaming: true,
            base_highlight: Some("comment".into()),
            initial_styled_text: Some(preview.clone()),
            fg: Some(fg),
            bg: Some(bg),
            attributes: TextAttributes::BOLD,
            selection_bg: Some(sel_bg),
            selection_fg: Some(sel_fg),
            selectable: true,
            wrap_mode: WrapMode::None,
            text_align: Align::Start,
            tab_indicator: Some('→'),
            tab_indicator_color: Some(tab_color),
            truncate: true,
            renderable: RenderableOptions {
                width: Some(6),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );

    assert!(!configured.conceal());
    assert!(!configured.draw_unstyled_text());
    assert!(configured.is_streaming());
    assert_eq!(configured.base_highlight(), Some("comment"));
    assert_eq!(configured.initial_styled_text(), Some(&preview));
    assert_eq!(TextBufferRenderable::fg(&configured), Some(fg));
    assert_eq!(TextBufferRenderable::bg(&configured), Some(bg));
    assert_eq!(
        TextBufferRenderable::attributes(&configured),
        TextAttributes::BOLD
    );
    assert_eq!(
        TextBufferRenderable::selection_bg(&configured),
        Some(sel_bg)
    );
    assert_eq!(
        TextBufferRenderable::selection_fg(&configured),
        Some(sel_fg)
    );
    assert!(configured.selectable());
    assert_eq!(TextBufferRenderable::tab_indicator(&configured), Some('→'));
    assert_eq!(
        TextBufferRenderable::tab_indicator_color(&configured),
        Some(tab_color)
    );
    assert!(TextBufferRenderable::truncate(&configured));

    let mut buffer = OptimizedBuffer::new(6, 1);
    configured.render(&mut buffer, 0.0);
    let first_cell = buffer.get(0, 0).ok_or("missing first cell")?;
    assert_eq!(first_cell.content, CellContent::Char('a'));
    assert_eq!(first_cell.fg, fg);
    assert_eq!(first_cell.bg, bg);
    assert!(
        first_cell.attributes.contains(TextAttributes::BOLD),
        "CodeOptions.attributes must apply to rendered cells"
    );
    let tab_cell = buffer.get(1, 0).ok_or("missing tab cell")?;
    assert_eq!(tab_cell.content, CellContent::Char('→'));
    assert_eq!(tab_cell.fg, tab_color);
    assert_eq!(tab_cell.bg, bg);
    assert_eq!(
        buffer.get(5, 0).ok_or("missing truncated cell")?.content,
        CellContent::Char('…'),
        "CodeOptions.truncate must draw an ellipsis at the right edge"
    );

    // Base highlight configured via CodeOptions styles unhighlighted text immediately.
    let base_hl = CodeRenderable::new(
        "base-hl",
        CodeOptions {
            content: "plain".into(),
            filetype: Some("rust".into()),
            show_line_numbers: false,
            base_highlight: Some("keyword".into()),
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    let plain_rust = CodeRenderable::new(
        "plain-rust",
        CodeOptions {
            content: "plain".into(),
            filetype: Some("rust".into()),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    let mut base_buf = OptimizedBuffer::new(10, 1);
    let mut plain_buf = OptimizedBuffer::new(10, 1);
    base_hl.render(&mut base_buf, 0.0);
    plain_rust.render(&mut plain_buf, 0.0);
    assert_ne!(
        base_buf.get(0, 0).ok_or("missing base_hl cell")?.fg,
        plain_buf.get(0, 0).ok_or("missing plain_rust cell")?.fg,
        "CodeOptions.base_highlight must recolor unhighlighted code"
    );

    // Wrap mode configured via CodeOptions affects measure immediately.
    let wrapped = CodeRenderable::new(
        "wrapped",
        CodeOptions {
            content: "abcdefghij".into(),
            show_line_numbers: false,
            wrap_mode: WrapMode::Char,
            ..CodeOptions::default()
        },
    );
    assert_eq!(wrapped.wrap_mode(), WrapMode::Char);
    assert_eq!(wrapped.measure(5), 2);
    Ok(())
}

#[test]
fn code_text_align_draws_start_center_and_end() -> Result<(), &'static str> {
    let mut block = CodeRenderable::new(
        "aligned",
        CodeOptions {
            content: "abcd".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );

    // Negative control: default alignment is Start, drawing at column 0.
    assert_eq!(TextBufferRenderable::text_align(&block), Align::Start);
    let mut start_buf = OptimizedBuffer::new(10, 2);
    block.render(&mut start_buf, 0.0);
    assert_eq!(
        start_buf.get(0, 0).ok_or("missing start cell")?.content,
        CellContent::Char('a')
    );
    assert_eq!(
        start_buf.get(3, 0).ok_or("missing end cell")?.content,
        CellContent::Char('d')
    );

    // Center: 6 free columns -> 3 leading blanks, 'a' at 3, 'd' at 6.
    TextBufferRenderable::set_text_align(&mut block, Align::Center);
    let mut center_buf = OptimizedBuffer::new(10, 2);
    block.render(&mut center_buf, 0.0);
    for x in 0..3 {
        assert_eq!(
            center_buf.get(x, 0).ok_or("missing blank cell")?.content,
            CellContent::Empty,
            "centered cell {x} must be blank"
        );
    }
    assert_eq!(
        center_buf.get(3, 0).ok_or("missing center a")?.content,
        CellContent::Char('a')
    );
    assert_eq!(
        center_buf.get(6, 0).ok_or("missing center d")?.content,
        CellContent::Char('d')
    );

    // End: 'a' at 6, 'd' at 9.
    TextBufferRenderable::set_text_align(&mut block, Align::End);
    let mut end_buf = OptimizedBuffer::new(10, 2);
    block.render(&mut end_buf, 0.0);
    assert_eq!(
        end_buf.get(6, 0).ok_or("missing end a")?.content,
        CellContent::Char('a')
    );
    assert_eq!(
        end_buf.get(9, 0).ok_or("missing end d")?.content,
        CellContent::Char('d')
    );

    // Multi-line alignment centers each line independently via CodeOptions.text_align.
    let multi = CodeRenderable::new(
        "multi",
        CodeOptions {
            content: "ab\nabcd".into(),
            show_line_numbers: false,
            text_align: Align::Center,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(2),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    let mut multi_buf = OptimizedBuffer::new(10, 2);
    multi.render(&mut multi_buf, 0.0);
    assert_eq!(
        multi_buf.get(4, 0).ok_or("missing row 0 a")?.content,
        CellContent::Char('a')
    );
    assert_eq!(
        multi_buf.get(3, 1).ok_or("missing row 1 a")?.content,
        CellContent::Char('a')
    );
    Ok(())
}

#[test]
fn code_mouse_wheel_scrolls_vertically_and_horizontally() {
    use crate::retained::mouse::ScrollInfo;
    use crate::terminal::{Capabilities, MouseButton};

    let mut ctx = RenderContext::new(10, 3, 10, 3, 1, Capabilities::default(), false);
    let wheel_event = |direction: ScrollDirection, delta: u32| {
        RenderableMouseEvent::new(RenderableMouseEventType::Scroll, MouseButton::None, 0, 0)
            .with_scroll(ScrollInfo { direction, delta })
    };

    // Vertical wheel scrolling and clamping.
    let mut vertical = CodeRenderable::new(
        "vert",
        CodeOptions {
            content: "l0\nl1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(3),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    let mut buf = OptimizedBuffer::new(10, 3);
    vertical.render(&mut buf, 0.0);

    // Negative control: a non-scroll click event leaves offsets at zero.
    let mut click =
        RenderableMouseEvent::new(RenderableMouseEventType::Down, MouseButton::Left, 0, 0);
    vertical.on_mouse_default(&mut click, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_y(&vertical), 0);
    assert_eq!(TextBufferRenderable::scroll_x(&vertical), 0);

    let mut down2 = wheel_event(ScrollDirection::Down, 2);
    vertical.on_mouse_default(&mut down2, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_y(&vertical), 2);

    let mut down100 = wheel_event(ScrollDirection::Down, 100);
    vertical.on_mouse_default(&mut down100, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_y(&vertical), 7);
    assert_eq!(
        TextBufferRenderable::scroll_y(&vertical),
        TextBufferRenderable::max_scroll_y(&vertical)
    );

    let mut up100 = wheel_event(ScrollDirection::Up, 100);
    vertical.on_mouse_default(&mut up100, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_y(&vertical), 0);

    // Horizontal wheel scrolling on unwrapped non-truncated code.
    let mut wide = CodeRenderable::new(
        "wide",
        CodeOptions {
            content: "abcdefghijklmnop".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    let mut wide_buf = OptimizedBuffer::new(10, 1);
    wide.render(&mut wide_buf, 0.0);

    let mut right4 = wheel_event(ScrollDirection::Right, 4);
    wide.on_mouse_default(&mut right4, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_x(&wide), 4);

    let mut right100 = wheel_event(ScrollDirection::Right, 100);
    wide.on_mouse_default(&mut right100, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_x(&wide), 6);

    let mut left2 = wheel_event(ScrollDirection::Left, 2);
    wide.on_mouse_default(&mut left2, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_x(&wide), 4);

    // Negative control: horizontal wheel does not scroll while wrapped.
    let mut wrapped = CodeRenderable::new(
        "wrapped",
        CodeOptions {
            content: "abcdefghijklmnop".into(),
            show_line_numbers: false,
            wrap_mode: WrapMode::Word,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    wrapped.render(&mut wide_buf, 0.0);
    let mut right_wrapped = wheel_event(ScrollDirection::Right, 4);
    wrapped.on_mouse_default(&mut right_wrapped, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_x(&wrapped), 0);

    // Negative control: horizontal wheel does not scroll while truncate is enabled.
    let mut truncated = CodeRenderable::new(
        "truncated",
        CodeOptions {
            content: "abcdefghijklmnop".into(),
            show_line_numbers: false,
            truncate: true,
            renderable: RenderableOptions {
                width: Some(10),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );
    truncated.render(&mut wide_buf, 0.0);
    let mut right_truncated = wheel_event(ScrollDirection::Right, 4);
    truncated.on_mouse_default(&mut right_truncated, &mut ctx);
    assert_eq!(TextBufferRenderable::scroll_x(&truncated), 0);
}
