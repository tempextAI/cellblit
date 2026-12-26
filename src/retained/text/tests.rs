use super::*;
use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;
use crate::retained::base::{LifecyclePass, RenderableEvent};

#[test]
fn test_text_renderable_basic() {
    let mut buf = OptimizedBuffer::new(80, 24);
    let text = TextRenderable::new(
        "title",
        "Hello World",
        RenderableOptions {
            left: 10,
            top: 5,
            fg: Some(Rgba::from_rgb_u8(255, 255, 0)),
            bold: true,
            ..Default::default()
        },
    );
    text.render(&mut buf, 0.0);

    assert_eq!(
        buf.get(10, 5).map(|cell| cell.content),
        Some(CellContent::Char('H'))
    );
}

#[test]
fn test_text_renderable_content_update() {
    let mut text = TextRenderable::new("t1", "initial", RenderableOptions::default());
    assert!(!text.is_dirty());

    text.set_content("updated");
    assert!(text.is_dirty());
    assert_eq!(text.content(), "updated");
    text.mark_clean();
    assert!(!text.is_dirty());
}

#[test]
fn test_text_renderable_visibility() {
    let mut buf = OptimizedBuffer::new(80, 24);
    let mut text = TextRenderable::new("t1", "visible", RenderableOptions::default());

    text.set_visible(false);
    text.render_recursive(&mut buf, 0.0);
    assert_eq!(
        buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );

    text.set_visible(true);
    text.render_recursive(&mut buf, 0.0);
    assert_eq!(
        buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('v'))
    );
}

#[test]
fn automatic_height_counts_rows_past_an_at_most_width() {
    let mut text =
        TextRenderable::new("rows", "0123456789".repeat(4), RenderableOptions::default());
    text.set_wrap_mode(WrapMode::Char);
    text.set_width(Some(4));

    assert_eq!(text.measured_height(4), Some(10));
}

#[test]
fn text_renderable_nested_text_nodes_aggregate_and_render_cells()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::retained::TextBufferRenderable;
    use crate::retained::text_node::{TextNodeOptions, TextNodeRenderable};

    let red = Rgba::from_rgb_u8(255, 0, 0);
    let green = Rgba::from_rgb_u8(0, 255, 0);
    let blue = Rgba::from_rgb_u8(0, 0, 255);
    let navy = Rgba::from_rgb_u8(10, 20, 40);
    let black = Rgba::from_rgb_u8(0, 0, 0);

    let mut text = TextRenderable::with_options(
        "banner",
        TextOptions {
            fg: Some(red),
            bg: Some(navy),
            attributes: TextAttributes::BOLD,
            ..TextOptions::default()
        },
    );
    assert_eq!(text.root_text_node().id(), "banner-root");
    assert_eq!(text.root_text_node().fg(), Some(red));
    assert_eq!(text.root_text_node().bg(), Some(navy));
    assert_eq!(text.root_text_node().attributes(), TextAttributes::BOLD);
    assert!(
        !text.root_text_node().is_dirty(),
        "new root text node must start clean"
    );
    assert!(
        !text.has_manual_styled_text(),
        "empty TextOptions must start in node-ready mode"
    );

    let mut inner = TextNodeRenderable::new(
        TextNodeOptions::default()
            .with_id("inner")
            .with_attributes(TextAttributes::UNDERLINE),
    );
    inner.add_text("!");
    let mut em = TextNodeRenderable::new(
        TextNodeOptions::default()
            .with_id("em")
            .with_fg(green)
            .with_attributes(TextAttributes::ITALIC),
    );
    em.add_node(inner);

    text.add_text_node(TextNodeChild::Text("Hi ".to_owned()));
    text.add_text_node(TextNodeChild::Node(Box::new(em)));

    let mut mid = TextNodeRenderable::new(TextNodeOptions::default().with_id("mid"));
    mid.add_text("mid");
    assert!(
        text.insert_text_node_before(TextNodeChild::Node(Box::new(mid)), "em"),
        "insert_text_node_before must insert before an existing anchor ID"
    );
    assert_eq!(text.get_text_children().len(), 3);

    // Direct render before lifecycle pass must aggregate dirty text nodes.
    let mut direct_buf = OptimizedBuffer::new(20, 2);
    text.render(&mut direct_buf, 0.0);
    for (idx, expected) in "Hi mid!".chars().enumerate() {
        let cell = direct_buf.get(idx as u32, 0).ok_or("missing direct cell")?;
        assert_eq!(cell.content, CellContent::Char(expected));
    }
    let h_cell = direct_buf.get(0, 0).ok_or("missing H cell")?;
    assert_eq!(h_cell.fg, red);
    assert_eq!(h_cell.bg, navy);
    assert!(
        h_cell.attributes.contains(TextAttributes::BOLD),
        "plain text child must inherit base BOLD attribute"
    );
    let bang_cell = direct_buf.get(6, 0).ok_or("missing ! cell")?;
    assert_eq!(bang_cell.fg, green);
    assert_eq!(bang_cell.bg, navy);
    assert!(
        bang_cell
            .attributes
            .contains(TextAttributes::BOLD | TextAttributes::ITALIC | TextAttributes::UNDERLINE),
        "nested child must accumulate BOLD, ITALIC, and UNDERLINE"
    );

    // Lifecycle pass aggregates into content/text_buffer and marks root clean.
    text.on_lifecycle_pass(LifecyclePass {
        frame_id: 1,
        delta_time: 0.0,
    });
    assert_eq!(text.content(), "Hi mid!");
    assert!(
        !text.root_text_node().is_dirty(),
        "on_lifecycle_pass must mark root text node clean"
    );

    // Base style setters sync into root_text_node and update inherited cells.
    text.set_fg(blue);
    TextBufferRenderable::set_bg(&mut text, black);
    TextBufferRenderable::set_attributes(&mut text, TextAttributes::UNDERLINE);
    assert_eq!(text.root_text_node().fg(), Some(blue));
    assert_eq!(text.root_text_node().bg(), Some(black));
    assert_eq!(
        text.root_text_node().attributes(),
        TextAttributes::UNDERLINE
    );
    text.sync_text_nodes();
    let mut styled_buf = OptimizedBuffer::new(20, 2);
    text.render(&mut styled_buf, 0.0);
    let updated_h = styled_buf.get(0, 0).ok_or("missing updated H cell")?;
    assert_eq!(updated_h.fg, blue);
    assert_eq!(updated_h.bg, black);
    assert!(
        updated_h.attributes.contains(TextAttributes::UNDERLINE),
        "updated base attributes must flow into inherited cells"
    );
    let updated_bang = styled_buf.get(6, 0).ok_or("missing updated ! cell")?;
    assert_eq!(updated_bang.fg, green);
    assert_eq!(updated_bang.bg, black);
    assert!(
        updated_bang
            .attributes
            .contains(TextAttributes::ITALIC | TextAttributes::UNDERLINE),
        "explicit child attributes must merge with updated base attributes"
    );

    // Remove and clear update rendered output.
    assert!(
        text.remove_text_node("mid"),
        "remove_text_node must return true for an existing ID"
    );
    assert_eq!(text.get_text_children().len(), 2);
    text.sync_text_nodes();
    assert_eq!(text.content(), "Hi !");
    let mut removed_buf = OptimizedBuffer::new(20, 2);
    text.render(&mut removed_buf, 0.0);
    for (idx, expected) in "Hi !".chars().enumerate() {
        let cell = removed_buf
            .get(idx as u32, 0)
            .ok_or("missing removed cell")?;
        assert_eq!(cell.content, CellContent::Char(expected));
    }

    text.clear_text_nodes();
    assert!(
        text.get_text_children().is_empty(),
        "clear_text_nodes must remove all children"
    );
    assert_eq!(text.content(), "");
    let mut cleared_buf = OptimizedBuffer::new(20, 2);
    text.render(&mut cleared_buf, 0.0);
    assert_eq!(
        cleared_buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Empty)
    );
    Ok(())
}

#[test]
fn text_renderable_manual_precedence_and_unknown_id_negative_controls()
-> Result<(), Box<dyn std::error::Error>> {
    use std::rc::Rc;

    use crate::retained::text_node::{TextNodeOptions, TextNodeRenderable};

    let green = Rgba::from_rgb_u8(0, 255, 0);

    // Initial non-empty content starts in manual mode.
    let mut text = TextRenderable::new("manual", "keep", RenderableOptions::default());
    assert!(
        text.has_manual_styled_text(),
        "non-empty initial content must enable manual mode"
    );
    let mut initial_buf = OptimizedBuffer::new(16, 1);
    text.render(&mut initial_buf, 0.0);
    assert_eq!(
        initial_buf.get(0, 0).map(|cell| cell.content),
        Some(CellContent::Char('k'))
    );

    // add_text_node switches to node-driven aggregation.
    let mut child = TextNodeRenderable::new(TextNodeOptions::default().with_id("n1"));
    child.add_text("node");
    text.add_text_node(TextNodeChild::Node(Box::new(child)));
    assert!(
        !text.has_manual_styled_text(),
        "add_text_node must switch to node-driven aggregation"
    );
    text.sync_text_nodes();
    assert_eq!(text.content(), "node");
    assert!(
        !text.root_text_node().is_dirty(),
        "root text node must be clean after sync_text_nodes"
    );

    // Negative control: unknown anchor/remove IDs return false and mutate nothing.
    assert!(
        !text.insert_text_node_before(TextNodeChild::Text("x".to_owned()), "missing"),
        "insert_text_node_before with unknown ID must return false"
    );
    assert!(
        !text.remove_text_node("missing"),
        "remove_text_node with unknown ID must return false"
    );
    assert_eq!(text.get_text_children().len(), 1);
    assert!(
        !text.root_text_node().is_dirty(),
        "failed insert/remove must not dirty a clean root text node"
    );

    // Negative control: manual set_content takes precedence over stale/dirty nodes.
    text.set_content("manual-override");
    assert!(
        text.has_manual_styled_text(),
        "set_content must enable manual styled text precedence"
    );
    text.root_text_node_mut()
        .add(TextNodeChild::Text("stale".to_owned()));
    assert!(
        text.root_text_node().is_dirty(),
        "root_text_node_mut add must dirty the root node"
    );
    text.on_lifecycle_pass(LifecyclePass {
        frame_id: 2,
        delta_time: 0.0,
    });
    assert_eq!(text.content(), "manual-override");
    let mut manual_buf = OptimizedBuffer::new(20, 1);
    text.render(&mut manual_buf, 0.0);
    for (idx, expected) in "manual-override".chars().enumerate() {
        let cell = manual_buf.get(idx as u32, 0).ok_or("missing manual cell")?;
        assert_eq!(cell.content, CellContent::Char(expected));
    }

    // Negative control: set_styled_content also takes precedence over stale nodes.
    text.set_styled_content(StyledText::new(vec![TextChunk {
        text: "styled".to_owned(),
        fg: Some(green),
        bg: None,
        attributes: Some(TextAttributes::BOLD),
        link: None,
    }]));
    assert!(
        text.has_manual_styled_text(),
        "set_styled_content must keep manual precedence"
    );
    text.sync_text_nodes();
    assert_eq!(text.content(), "styled");
    let mut styled_buf = OptimizedBuffer::new(20, 1);
    text.render(&mut styled_buf, 0.0);
    let first = styled_buf.get(0, 0).ok_or("missing styled cell")?;
    assert_eq!(first.content, CellContent::Char('s'));
    assert_eq!(first.fg, green);
    assert!(
        first.attributes.contains(TextAttributes::BOLD),
        "manual styled chunk must preserve BOLD"
    );

    // destroy clears root_text_node and emits one Destroyed event.
    let destroyed_count = Rc::new(Cell::new(0_u32));
    let counter = Rc::clone(&destroyed_count);
    text.on(
        RenderableEvent::Destroyed,
        Box::new(move || counter.set(counter.get().saturating_add(1))),
    );
    text.destroy();
    text.destroy();
    assert!(
        text.is_destroyed(),
        "destroy must mark renderable destroyed"
    );
    assert!(
        text.get_text_children().is_empty(),
        "destroy must clear root text node children"
    );
    assert_eq!(destroyed_count.get(), 1);
    Ok(())
}

#[test]
fn text_options_wires_all_text_buffer_options_fields() -> Result<(), Box<dyn std::error::Error>> {
    use crate::retained::{TextBufferOptions, TextBufferRenderable};

    // Guard: default TextOptions matches TextBufferOptions::default().
    let default_text = TextRenderable::with_options("default", TextOptions::default());
    assert_eq!(
        default_text.text_buffer_options(),
        TextBufferOptions::default()
    );
    assert!(
        !default_text.truncate(),
        "negative control: truncate defaults to false"
    );
    assert_eq!(
        default_text.tab_indicator(),
        None,
        "negative control: tab_indicator defaults to None"
    );
    assert_eq!(default_text.tab_indicator_color(), None);
    assert_eq!(default_text.selection_bg(), None);
    assert_eq!(default_text.selection_fg(), None);

    // Positive controls: all newly added TextOptions fields wire into getters and rendering.
    let tab_color = Rgba::from_rgb_u8(220, 60, 40);
    let sel_bg = Rgba::from_rgb_u8(30, 60, 120);
    let sel_fg = Rgba::from_rgb_u8(250, 250, 250);
    let configured = TextRenderable::with_options(
        "configured",
        TextOptions {
            content: StyledText::from("a\tbcdefghij"),
            wrap_mode: WrapMode::None,
            selection_bg: Some(sel_bg),
            selection_fg: Some(sel_fg),
            tab_indicator: Some('→'),
            tab_indicator_color: Some(tab_color),
            truncate: true,
            renderable: RenderableOptions {
                width: Some(8),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );
    assert!(configured.truncate());
    assert_eq!(configured.tab_indicator(), Some('→'));
    assert_eq!(configured.tab_indicator_color(), Some(tab_color));
    assert_eq!(configured.selection_bg(), Some(sel_bg));
    assert_eq!(configured.selection_fg(), Some(sel_fg));

    let mut buf = OptimizedBuffer::new(8, 1);
    configured.render(&mut buf, 0.0);
    let tab_cell = buf.get(1, 0).ok_or("missing tab cell")?;
    assert_eq!(tab_cell.content, CellContent::Char('→'));
    assert_eq!(tab_cell.fg, tab_color);
    let truncated_cell = buf.get(7, 0).ok_or("missing ellipsis cell")?;
    assert_eq!(
        truncated_cell.content,
        CellContent::Char('…'),
        "TextOptions.truncate must draw an ellipsis at the right edge"
    );

    // Negative control: with truncate false and no tab_indicator, neither draws.
    let plain = TextRenderable::with_options(
        "plain",
        TextOptions {
            content: StyledText::from("a\tbcdefghij"),
            wrap_mode: WrapMode::None,
            truncate: false,
            tab_indicator: None,
            renderable: RenderableOptions {
                width: Some(8),
                height: Some(1),
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    );
    let mut plain_buf = OptimizedBuffer::new(8, 1);
    plain.render(&mut plain_buf, 0.0);
    assert_ne!(
        plain_buf.get(1, 0).ok_or("missing plain tab cell")?.content,
        CellContent::Char('→')
    );
    assert_ne!(
        plain_buf
            .get(7, 0)
            .ok_or("missing plain edge cell")?
            .content,
        CellContent::Char('…')
    );
    Ok(())
}
