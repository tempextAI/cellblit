//! A line-number renderable hands selection, mouse, editor and dirty calls
//! on to its target.
//!
//! The target is a field of the node, not a tree child, so the retained
//! renderer reaches it only through the node. Each test drives the node the
//! way an application does, through `CliRenderer` where the call needs the
//! renderer, and reads what the target then shows or reports.

use cellblit::retained::{
    CliRenderer, EditorKind, InputOptions, LifecyclePass, LineNumberOptions, LineNumberRenderable,
    Renderable, RenderableOptions, TextRenderable, TextareaOptions, TextareaRenderable,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind};

const PASS: LifecyclePass = LifecyclePass {
    frame_id: 1,
    delta_time: 0.0,
};

/// A node 20 cells wide and `height` rows high at the top left, around a
/// text target. Two to nine lines give a 3-cell gutter.
fn text_node(content: &str, height: u32) -> LineNumberRenderable<TextRenderable> {
    let target = TextRenderable::new("text", content, RenderableOptions::default());
    let mut node = LineNumberRenderable::with_target("ln", target, LineNumberOptions::default());
    node.state_mut().width = Some(20);
    node.state_mut().height = Some(height);
    node.on_lifecycle_pass(PASS);
    node
}

/// A headless renderer holding `node`, drawn once so hit testing knows it.
fn renderer_with(node: LineNumberRenderable<TextRenderable>) -> CliRenderer {
    let mut renderer = CliRenderer::new(30, 6);
    renderer.root().add(Box::new(node));
    renderer.render_frame_headless();
    renderer
}

/// Press the left button at `from`, drag to `to`, and release there.
fn drag(renderer: &mut CliRenderer, from: (u32, u32), to: (u32, u32)) {
    renderer.dispatch_mouse(&MouseEvent::press(from.0, from.1, MouseButton::Left));
    renderer.dispatch_mouse(&MouseEvent::new(
        to.0,
        to.1,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    renderer.dispatch_mouse(&MouseEvent::release(to.0, to.1, MouseButton::Left));
}

/// The text of row `y` between columns `from` and `to`, trailing blanks cut.
fn row_text(renderer: &mut CliRenderer, y: u32, from: u32, to: u32) -> String {
    let buffer = renderer.render_frame_headless();
    (from..to)
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(cellblit::cell::CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn a_drag_over_the_text_selects_the_target_text_under_it() -> Result<(), Box<dyn std::error::Error>>
{
    let mut renderer = renderer_with(text_node("alpha beta\ngamma", 2));
    // The text starts after the 3-cell gutter: "alpha" covers columns 3 to 7,
    // and the cell under the release is part of the selection.
    drag(&mut renderer, (3, 0), (7, 0));

    let selected = renderer.selected_text().ok_or("the drag selects text")?;
    assert_eq!(
        selected, "alpha",
        "the selection is the text drawn under it"
    );
    let node = renderer
        .root()
        .find_descendant_mut("ln")
        .ok_or("the node is in the tree")?;
    assert!(
        node.selectable(),
        "the node is selectable through its target"
    );
    assert!(
        node.has_selection(),
        "the node reports the target selection"
    );
    assert_eq!(node.selection_text().as_deref(), Some("alpha"));

    node.clear_selection();
    assert!(!node.has_selection(), "clear_selection clears the target");
    assert_eq!(node.selection_text(), None);
    Ok(())
}

#[test]
fn a_press_inside_the_gutter_starts_no_selection() -> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = renderer_with(text_node("alpha beta\ngamma", 2));
    drag(&mut renderer, (1, 0), (8, 0));

    assert_eq!(renderer.selected_text(), None, "the gutter is not text");
    let node = renderer
        .root()
        .find_descendant_mut("ln")
        .ok_or("the node is in the tree")?;
    assert!(!node.has_selection());

    // The same drag from the first text cell does select.
    drag(&mut renderer, (3, 1), (8, 1));
    let selected = renderer.selected_text().ok_or("a text press selects")?;
    assert_eq!(selected, "gamma");
    Ok(())
}

#[test]
fn the_node_is_dirty_while_only_its_target_is_and_mark_clean_cleans_both()
-> Result<(), Box<dyn std::error::Error>> {
    let mut node = text_node("alpha\nbeta", 2);
    node.mark_clean();
    assert!(!node.is_dirty(), "mark_clean cleans the node");
    let target = node.target().ok_or("the node keeps its target")?;
    assert!(!target.is_dirty(), "mark_clean cleans the target too");

    node.target_mut()
        .ok_or("the node keeps its target")?
        .mark_dirty();
    assert!(!node.state.dirty, "the node's own flag stays clear");
    assert!(node.is_dirty(), "a dirty target makes the node dirty");
    assert!(node.is_subtree_dirty(), "and its subtree dirty");

    node.mark_clean();
    assert!(!node.is_dirty());
    assert!(!node.is_subtree_dirty());
    Ok(())
}

#[test]
fn a_wheel_over_the_node_scrolls_the_target() -> Result<(), Box<dyn std::error::Error>> {
    let lines = (1..=8)
        .map(|line| format!("l{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut renderer = renderer_with(text_node(&lines, 3));
    assert_eq!(row_text(&mut renderer, 0, 3, 20), "l1");

    renderer.dispatch_mouse(&MouseEvent::scroll_down(5, 1));
    assert_eq!(
        row_text(&mut renderer, 0, 3, 20),
        "l2",
        "one wheel step scrolls the target one line"
    );
    assert_eq!(row_text(&mut renderer, 2, 3, 20), "l4");

    renderer.dispatch_mouse(&MouseEvent::scroll_up(5, 1));
    let top = row_text(&mut renderer, 0, 3, 20);
    let first = top.get(..2).ok_or("row 0 holds a line")?;
    assert_eq!(first, "l1", "the wheel scrolls back up");
    Ok(())
}

#[test]
fn a_node_around_a_textarea_is_a_textarea_editor() -> Result<(), Box<dyn std::error::Error>> {
    let textarea = TextareaRenderable::new(
        "area",
        RenderableOptions::default(),
        TextareaOptions {
            common: InputOptions {
                value: "one\ntwo".to_owned(),
                ..InputOptions::default()
            },
            ..TextareaOptions::default()
        },
    );
    assert_eq!(textarea.editor_kind(), Some(EditorKind::Textarea));
    let mut node = LineNumberRenderable::with_target("ln", textarea, LineNumberOptions::default());

    let kind = node.editor_kind().ok_or("the node reports an editor")?;
    assert_eq!(kind, EditorKind::Textarea);
    node.clear_target().ok_or("the node had a target")?;
    assert_eq!(node.editor_kind(), None, "no target, no editor");
    assert!(node.target().is_none());
    Ok(())
}
