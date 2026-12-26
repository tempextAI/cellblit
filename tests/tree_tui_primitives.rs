//! Behavioral end-to-end tests for the 8 reusable primitives filed from `gc-cargo-tree-tui`:
//! - `45if5e`: optional `anstyle::Style` conversion
//! - `jq0m6u`: immediate-mode multi-span `draw_line` and wrapped scrollable `draw_paragraph`
//! - `kn60ei`: immediate-mode vertical scrollbar primitive
//! - `2sg2yr`: multi-band `Constraint` rect splitter
//! - `y8neex`: centered modal `PopupRenderable` with background clear and top-border tabs
//! - `79z90h`: filterable multi-select checkbox `SelectorRenderable`
//! - `tv416k`: virtualized collapsible `TreeViewRenderable` with branch guides and breadcrumbs
//! - `14onym`: interactive `TerminalLoop` and `InteractiveInputPump` lone-`Esc` flush

use cellblit::Event;
use cellblit::buffer::{
    OptimizedBuffer, ParagraphOptions, SplitConstraint, SplitDirection, TextLine, TextSpan,
    VerticalScrollbarState, VerticalScrollbarStyle, draw_line, draw_paragraph,
    draw_vertical_scrollbar, split_rect,
};
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::renderer::{Rect, Renderer, RendererOptions};
use cellblit::retained::{
    PopupOptions, PopupRenderable, SelectorOption, SelectorOptions, SelectorRenderable,
    TreeGuideCharset, TreeNode, TreeViewOptions, TreeViewRenderable,
};
use cellblit::style::Style;
#[cfg(feature = "anstyle")]
use cellblit::style::TextAttributes;
use cellblit::terminal::{InteractiveInputPump, TerminalLoop};

fn cell_char(buffer: &OptimizedBuffer, x: u32, y: u32) -> Option<char> {
    match buffer.get(x, y).map(|c| c.content) {
        Some(CellContent::Char(ch)) => Some(ch),
        _ => None,
    }
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    let mut out = String::new();
    for x in 0..buffer.width() {
        out.push(cell_char(buffer, x, y).unwrap_or(' '));
    }
    out
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::empty())
}

#[cfg(feature = "anstyle")]
#[test]
fn anstyle_conversion_preserves_colors_and_effects() {
    let src = anstyle::Style::new()
        .fg_color(Some(anstyle::Color::Rgb(anstyle::RgbColor(
            0x12, 0x34, 0x56,
        ))))
        .bg_color(Some(anstyle::Color::Ansi256(anstyle::Ansi256Color(196))))
        .bold()
        .italic()
        .underline();
    let converted: Style = src.into();
    assert_eq!(converted.fg, Some(Rgba::from_rgb_u8(0x12, 0x34, 0x56)));
    assert!(converted.bg.is_some(), "ANSI-256 bg must convert to Some");
    assert!(converted.attributes.contains(TextAttributes::BOLD));
    assert!(converted.attributes.contains(TextAttributes::ITALIC));
    assert!(converted.attributes.contains(TextAttributes::UNDERLINE));

    // Negative control: empty anstyle::Style converts to empty Style without attributes.
    let empty: Style = anstyle::Style::new().into();
    assert_eq!(empty.fg, None);
    assert_eq!(empty.bg, None);
    assert!(empty.attributes.is_empty());
}

#[test]
fn rich_text_draw_line_and_wrapped_scrollable_paragraph() {
    let mut buf = OptimizedBuffer::new(16, 4);
    let line = TextLine::new(vec![
        TextSpan::new(
            "alpha ",
            Style::fg(Rgba::from_rgb_hex(0x7AA2F7)).with_bold(),
        ),
        TextSpan::new("beta gamma", Style::fg(Rgba::from_rgb_hex(0x9ECE6A))),
    ]);
    assert_eq!(line.display_width(), 16);

    // Horizontal scroll clips leading columns cleanly.
    let drawn = draw_line(&mut buf, 0, 0, 10, 6, &line);
    assert_eq!(drawn, 10);
    assert_eq!(row_text(&buf, 0).trim_end(), "beta gamma");
    assert_eq!(
        buf.get(0, 0).map(|c| c.fg),
        Some(Rgba::from_rgb_hex(0x9ECE6A))
    );

    // Wrapped scrollable paragraph wraps multi-span text and reports total visual lines.
    let mut pbuf = OptimizedBuffer::new(10, 2);
    let para_lines = vec![TextLine::new(vec![
        TextSpan::new("hello ", Style::fg(Rgba::WHITE)),
        TextSpan::new("world ", Style::fg(Rgba::GREEN)),
        TextSpan::new("again", Style::fg(Rgba::from_rgb_hex(0xE0AF68))),
    ])];
    let total_rows = draw_paragraph(
        &mut pbuf,
        Rect::new(0, 0, 10, 2),
        &para_lines,
        &ParagraphOptions {
            wrap: true,
            scroll_y: 1,
            scroll_x: 0,
            base_style: Style::NONE,
        },
    );
    assert!(
        total_rows >= 2,
        "17-col text in 10-col rect must wrap to >=2 rows, got {total_rows}"
    );
    assert!(
        row_text(&pbuf, 0).contains("again") || row_text(&pbuf, 0).contains("world"),
        "scrolled wrapped paragraph must show later wrapped line: {:?}",
        row_text(&pbuf, 0)
    );

    // Negative control: zero width draws 0 columns and produces 0 visual rows.
    assert_eq!(draw_line(&mut buf, 0, 1, 0, 0, &line), 0);
    assert_eq!(
        draw_paragraph(
            &mut pbuf,
            Rect::new(0, 0, 0, 2),
            &para_lines,
            &ParagraphOptions::default()
        ),
        0
    );
}

#[test]
fn immediate_vertical_scrollbar_renders_arrows_track_and_thumb() {
    let mut buf = OptimizedBuffer::new(4, 8);
    let style = VerticalScrollbarStyle::default();

    // Negative control: content fits viewport -> returns false and draws nothing.
    assert!(!draw_vertical_scrollbar(
        &mut buf,
        3,
        0,
        8,
        VerticalScrollbarState::new(6, 8, 0),
        &style,
    ));
    assert_eq!(cell_char(&buf, 3, 0), None);

    // Scrollable content draws arrows, track, and thumb.
    assert!(draw_vertical_scrollbar(
        &mut buf,
        3,
        0,
        8,
        VerticalScrollbarState::new(40, 8, 16),
        &style,
    ));
    assert_eq!(cell_char(&buf, 3, 0), Some('▴'));
    assert_eq!(cell_char(&buf, 3, 7), Some('▾'));
    let middle: Vec<char> = (1..7).filter_map(|y| cell_char(&buf, 3, y)).collect();
    assert!(
        middle.contains(&'▐'),
        "scrollbar must draw thumb glyph: {middle:?}"
    );
    assert!(
        middle.contains(&'┆'),
        "scrollbar must draw track glyph: {middle:?}"
    );
}

#[test]
fn multi_band_constraint_splitter_distributes_space_deterministically() {
    let area = Rect::new(2, 1, 80, 24);
    let vbands = split_rect(
        area,
        SplitDirection::Vertical,
        &[
            SplitConstraint::Length(2),
            SplitConstraint::Min(4),
            SplitConstraint::Length(1),
        ],
    );
    assert_eq!(vbands.len(), 3);
    assert_eq!(vbands[0], Rect::new(2, 1, 80, 2));
    assert_eq!(vbands[1], Rect::new(2, 3, 80, 21));
    assert_eq!(vbands[2], Rect::new(2, 24, 80, 1));

    let hbands = split_rect(
        Rect::new(0, 0, 100, 10),
        SplitDirection::Horizontal,
        &[
            SplitConstraint::Percentage(25),
            SplitConstraint::Fill(1),
            SplitConstraint::Fill(2),
        ],
    );
    assert_eq!(hbands[0].width, 25);
    assert_eq!(hbands[1].width + hbands[2].width, 75);
    assert!(hbands[2].width > hbands[1].width);

    // Negative controls: empty constraints -> empty output; zero area -> zero-sized rects.
    assert_eq!(
        split_rect(area, SplitDirection::Vertical, &[]),
        Vec::<Rect>::new()
    );
    let zero = split_rect(
        Rect::new(0, 0, 0, 0),
        SplitDirection::Horizontal,
        &[SplitConstraint::Length(10), SplitConstraint::Fill(1)],
    );
    assert_eq!(zero.len(), 2);
    assert_eq!(zero[0].width, 0);
    assert_eq!(zero[1].width, 0);
}

#[test]
fn modal_popup_clears_background_and_draws_top_border_tabs() {
    let mut buf = OptimizedBuffer::new(40, 12);
    for y in 0..12 {
        buf.draw_text(
            0,
            y,
            "XXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXXX",
            Style::fg(Rgba::RED),
        );
    }

    let mut popup = PopupRenderable::new(
        PopupOptions::new("Metadata", 28, 8)
            .with_tabs(vec!["Package".to_owned(), "Usage".to_owned()])
            .with_active_tab(0),
    );
    let inner = popup.render_in(&mut buf, Rect::new(0, 0, 40, 12));
    assert_eq!(inner.width, 26);
    assert_eq!(inner.height, 6);

    // Occluded interior cells must be cleared (no leaking 'X').
    let interior_row = row_text(&buf, inner.y);
    let inside: String = interior_row
        .chars()
        .skip(inner.x as usize)
        .take(inner.width as usize)
        .collect();
    assert!(
        !inside.contains('X'),
        "popup must clear occluded cells underneath: {inside:?}"
    );

    // Top border shows title and tabs.
    let top_row = row_text(&buf, inner.y.saturating_sub(1));
    assert!(top_row.contains("Metadata"), "missing title: {top_row:?}");
    assert!(top_row.contains("Package"), "missing tab 0: {top_row:?}");
    assert!(top_row.contains("Usage"), "missing tab 1: {top_row:?}");

    assert!(popup.next_tab());
    assert_eq!(popup.active_tab(), 1);
    assert!(
        !popup.set_active_tab(99),
        "negative control: out-of-bounds tab"
    );
}

#[test]
fn selector_filters_toggles_exclusive_and_handles_empty_filter() {
    let mut sel = SelectorRenderable::new(SelectorOptions::new(
        "Edges",
        vec![
            SelectorOption::new("all", "All edges").with_exclusive(true),
            SelectorOption::new("normal", "Normal").with_selected(true),
            SelectorOption::new("dev", "Dev"),
            SelectorOption::new("build", "Build"),
        ],
    ));

    // Toggle exclusive option clears other selections; toggling non-exclusive clears exclusive.
    assert!(sel.toggle_current());
    assert_eq!(sel.selected_ids(), vec!["all"]);
    assert!(sel.handle_key_press(&key(KeyCode::Down)));
    assert!(sel.handle_key_press(&key(KeyCode::Char(' '))));
    assert_eq!(sel.selected_ids(), vec!["normal"]);

    // Live filter narrows options; unmatched query shows empty message without panicking.
    assert!(sel.handle_key_press(&key(KeyCode::Char('d'))));
    assert!(sel.handle_key_press(&key(KeyCode::Char('e'))));
    assert_eq!(sel.filter(), "de");
    assert_eq!(sel.filtered_indices(), vec![2]);

    sel.set_filter("zzzzz");
    assert_eq!(sel.filtered_indices(), Vec::<usize>::new());
    assert!(
        !sel.toggle_current(),
        "negative control: empty filter toggle returns false"
    );
    let mut buf = OptimizedBuffer::new(30, 6);
    sel.render_at(&mut buf, Rect::new(0, 0, 30, 6));
    let screen: String = (0..6)
        .map(|y| row_text(&buf, y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        screen.contains("No matching"),
        "empty filter must show no-match indicator: {screen:?}"
    );
}

#[test]
fn tree_view_renders_guides_collapses_and_elides_breadcrumbs() {
    let mut root = TreeNode::new("root", "my-workspace-root", None);
    root.children = vec![1, 2];
    let mut child_a = TreeNode::new("a", "alpha-service", Some(0));
    child_a.children = vec![3];
    let child_b = TreeNode::new("b", "beta-client", Some(0));
    let leaf = TreeNode::new("leaf", "deep-leaf-crate", Some(1));

    let mut tree = TreeViewRenderable::new(
        TreeViewOptions::new(vec![root, child_a, child_b, leaf], vec![0])
            .with_charset(TreeGuideCharset::Utf8)
            .with_show_breadcrumb(true),
    );
    assert_eq!(tree.visible_rows().len(), 4);

    // Move down to `alpha-service` and collapse it -> hides `deep-leaf-crate`.
    assert!(tree.handle_key_press(&key(KeyCode::Down)));
    assert_eq!(tree.selected_node(), Some(1));
    assert!(tree.collapse_selected());
    assert!(tree.is_collapsed(1));
    assert_eq!(tree.visible_rows().len(), 3);

    // Expand again and move to `deep-leaf-crate` to verify width-elided breadcrumb.
    assert!(tree.expand_selected());
    assert_eq!(tree.visible_rows().len(), 4);
    assert!(tree.handle_key_press(&key(KeyCode::Down)));
    assert_eq!(tree.selected_node(), Some(3));
    let wide_bc = tree.breadcrumb_path(80);
    assert_eq!(
        wide_bc,
        "my-workspace-root > alpha-service > deep-leaf-crate"
    );
    let narrow_bc = tree.breadcrumb_path(24);
    assert!(
        narrow_bc.starts_with('…') && narrow_bc.contains("deep-leaf-crate"),
        "narrow breadcrumb must elide leading segments: {narrow_bc:?}"
    );

    let mut buf = OptimizedBuffer::new(40, 6);
    tree.render_at(&mut buf, Rect::new(0, 0, 40, 6));
    let screen: String = (0..6)
        .map(|y| row_text(&buf, y))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        screen.contains("├──") || screen.contains("└──"),
        "UTF-8 tree must draw box branch connectors: {screen:?}"
    );

    // Negative control: toggling a leaf returns false.
    assert!(!tree.toggle_selected());
}

#[test]
fn interactive_terminal_loop_flushes_lone_esc_and_syncs_size_and_cursor() {
    let mut pump = InteractiveInputPump::new();
    // Lone ESC byte is held until timeout flush, then delivered as KeyCode::Esc.
    let first = pump.feed_chunk(b"\x1b");
    assert!(
        first.is_empty(),
        "lone ESC must wait for follow-up or timeout"
    );
    assert!(pump.has_pending_escape());
    let flushed = pump.flush_timeout();
    assert_eq!(flushed.len(), 1);
    assert!(matches!(
        flushed[0],
        Event::Key(KeyEvent {
            code: KeyCode::Esc,
            ..
        })
    ));
    assert!(!pump.has_pending_escape());

    // Negative control: flushing when idle emits no spurious events.
    assert_eq!(pump.flush_timeout(), Vec::<Event>::new());

    // Headless TerminalLoop syncs resize and presents cursor state cleanly.
    let sink: Vec<u8> = Vec::new();
    let renderer = Renderer::new_with_writer(
        40,
        12,
        RendererOptions {
            use_alt_screen: false,
            enable_mouse: false,
            hide_cursor: true,
            ..RendererOptions::default()
        },
        Box::new(sink),
    );
    assert!(renderer.is_ok(), "custom-writer Renderer must construct");
    if let Ok(r) = renderer {
        let mut session = TerminalLoop::with_renderer(r);
        assert_eq!(session.sync_size(40, 12).ok(), Some(false));
        assert_eq!(session.sync_size(60, 20).ok(), Some(true));
        assert_eq!(session.sync_size(0, 0).ok(), Some(false));
        assert!(session.present_with_cursor(Some((4, 2))).is_ok());
        assert!(session.present_with_cursor(None).is_ok());
        assert!(session.finish().is_ok());
    }
}
