//! Behaviour tests for `TextNodeRenderable` options, identity and style
//!. Expected values are traced from upstream
//! `Renderable.ts` (:139-150 default id and clean start) and `TextNode.ts`
//! (:44-51 constructor, :312-356 setters that always request a render).

use std::error::Error;

use cellblit::retained::{TextNodeChild, TextNodeOptions, TextNodeRenderable};
use cellblit::style::TextAttributes;
use cellblit::{Rgba, StyledText, TextChunk};

type TestResult = Result<(), Box<dyn Error>>;

const fn red() -> Rgba {
    Rgba::from_rgb_u8(255, 0, 0)
}

#[test]
fn default_id_is_renderable_handle_and_explicit_id_is_kept() -> TestResult {
    let node = TextNodeRenderable::new(TextNodeOptions::default());
    assert_ne!(node.handle().as_u64(), 0, "a node gets a real handle");
    assert_eq!(node.id(), format!("renderable-{}", node.handle()));

    let named = TextNodeRenderable::new(TextNodeOptions::default().with_id("n1"));
    assert_eq!(named.id(), "n1");
    assert_ne!(named.handle(), node.handle());
    Ok(())
}

#[test]
fn two_default_nodes_have_different_handles_and_ids() -> TestResult {
    let first = TextNodeRenderable::new(TextNodeOptions::default());
    let second = TextNodeRenderable::new(TextNodeOptions::default());
    assert_ne!(first.handle(), second.handle());
    assert_ne!(first.id(), second.id());
    assert_eq!(first.id(), format!("renderable-{}", first.handle()));
    assert_eq!(second.id(), format!("renderable-{}", second.handle()));
    Ok(())
}

#[test]
fn new_node_is_clean_with_no_style() -> TestResult {
    let node = TextNodeRenderable::new(TextNodeOptions::default());
    assert!(!node.is_dirty(), "a new node starts clean (R:142)");
    assert_eq!(node.fg(), None);
    assert_eq!(node.bg(), None);
    assert_eq!(node.attributes(), TextAttributes::empty());
    assert_eq!(node.link(), None);
    assert_eq!(node.parent_handle(), None);
    Ok(())
}

#[test]
fn set_fg_stores_the_color_and_marks_dirty_also_for_none() -> TestResult {
    let mut node = TextNodeRenderable::new(TextNodeOptions::default());
    assert!(!node.is_dirty());
    node.set_fg(Some(red()));
    assert_eq!(node.fg(), Some(red()));
    assert!(node.is_dirty(), "set_fg marks the node dirty");

    let mut fresh = TextNodeRenderable::new(TextNodeOptions::default());
    assert!(!fresh.is_dirty());
    fresh.set_fg(None);
    assert_eq!(fresh.fg(), None);
    assert!(
        fresh.is_dirty(),
        "set_fg(None) also marks dirty (N:317-320)"
    );
    Ok(())
}

#[test]
fn set_attributes_twice_marks_dirty_and_keeps_bold() -> TestResult {
    let mut node = TextNodeRenderable::new(TextNodeOptions::default());
    assert!(!node.is_dirty());
    node.set_attributes(TextAttributes::BOLD);
    assert!(node.is_dirty(), "dirty after the first call");
    node.set_attributes(TextAttributes::BOLD);
    assert!(node.is_dirty(), "still dirty after the same value again");
    assert_eq!(node.attributes(), TextAttributes::BOLD);
    assert_eq!(node.attributes().bits(), 0x01);
    Ok(())
}

//  piece 2: children mutation. Expected values are traced from
// upstream `TextNode.ts` (:83-102 add, :136 node index clamp, :196-213
// remove, :296-310 queries). Rust returns the real insert position for a
// string too (survey open point 5).

/// The string children of `node`, in order.
fn texts(node: &TextNodeRenderable) -> Vec<&str> {
    node.children()
        .iter()
        .filter_map(|child| match child {
            TextNodeChild::Text(text) => Some(text.as_str()),
            TextNodeChild::Node(_) => None,
        })
        .collect()
}

#[test]
fn add_text_and_add_node_append_and_set_the_parent() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let child = TextNodeRenderable::new(TextNodeOptions::default().with_id("b"));
    assert_eq!(parent.add_text("a"), 0, "the first string goes at 0");
    assert_eq!(parent.add_node(child), 1, "the node goes after the string");
    assert_eq!(parent.children_count(), 2, "strings count (N:300-302)");
    assert_eq!(parent.node_children().len(), 1, "nodes only (N:296-298)");
    assert_eq!(parent.get_renderable_index("b"), Some(1));
    let b = parent.get_renderable("b").ok_or("b is a direct child")?;
    assert_eq!(b.parent_handle(), Some(parent.handle()));
    Ok(())
}

#[test]
fn add_text_at_inserts_and_returns_the_clamped_position() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    assert_eq!(parent.add_text("a"), 0);
    assert_eq!(parent.add_text("b"), 1);
    assert_eq!(parent.add_text_at("x", 0), 0);
    assert_eq!(texts(&parent), vec!["x", "a", "b"]);
    assert_eq!(parent.add_text_at("y", 10), 3, "past the end appends");
    assert_eq!(texts(&parent), vec!["x", "a", "b", "y"]);
    Ok(())
}

#[test]
fn add_node_at_past_the_end_returns_the_children_count() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let first = TextNodeRenderable::new(TextNodeOptions::default().with_id("first"));
    let late = TextNodeRenderable::new(TextNodeOptions::default().with_id("n"));
    assert_eq!(parent.add_text("a"), 0);
    assert_eq!(parent.add_node(first), 1);
    assert_eq!(parent.add_node_at(late, 5), 2, "clamped (N:136)");
    assert_eq!(parent.children_count(), 3);
    assert_eq!(parent.get_renderable_index("n"), Some(2));
    let n = parent.get_renderable("n").ok_or("n is a direct child")?;
    assert_eq!(n.parent_handle(), Some(parent.handle()));
    Ok(())
}

#[test]
fn detach_handle_returns_the_node_with_no_parent() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let child = TextNodeRenderable::new(TextNodeOptions::default().with_id("b"));
    let child_handle = child.handle();
    assert_eq!(parent.add_text("a"), 0);
    assert_eq!(parent.add_node(child), 1);
    let detached = parent
        .detach_handle(child_handle)
        .ok_or("b is detached from the parent")?;
    assert_eq!(detached.handle(), child_handle);
    assert_eq!(detached.id(), "b");
    assert_eq!(detached.parent_handle(), None, "parent cleared (N:212)");
    assert_eq!(parent.children_count(), 1);
    assert_eq!(parent.get_renderable_index("b"), None);
    assert!(parent.is_dirty(), "the parent is dirty (N:213)");
    Ok(())
}

//  piece 3: insert, replace, styled text, constructors. Expected
// values are traced from upstream `TextNode.ts` (:21-32 and :104-118 styled
// text to nodes, :138-160 replace, :162-194 insertBefore, :272-284
// fromString and fromNodes). Rust refuses `replace` at or past the end
// (survey open point 6) and returns the real insert position (open point 5).

/// A chunk with only text, colors and attributes set.
fn chunk(text: &str, fg: Option<Rgba>, attributes: Option<TextAttributes>) -> TextChunk {
    TextChunk {
        text: text.to_owned(),
        fg,
        bg: None,
        attributes,
        link: None,
    }
}

#[test]
fn add_styled_text_turns_each_chunk_into_a_styled_node() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let styled = StyledText::new(vec![
        chunk("a", Some(red()), None),
        chunk("b", None, Some(TextAttributes::BOLD)),
    ]);
    assert_eq!(parent.add_styled_text(styled), 0, "old length (N:113)");
    let nodes = parent.node_children();
    assert_eq!(nodes.len(), 2, "one node per chunk (N:21-32)");
    let first = nodes.first().ok_or("first chunk node")?;
    let second = nodes.get(1).ok_or("second chunk node")?;
    assert_eq!(first.fg(), Some(red()));
    assert_eq!(first.attributes(), TextAttributes::empty(), "None gives 0");
    assert_eq!(second.fg(), None);
    assert_eq!(second.attributes(), TextAttributes::BOLD);
    assert_eq!(first.children_count(), 1);
    assert_eq!(second.children_count(), 1);
    assert_eq!(texts(first), vec!["a"]);
    assert_eq!(texts(second), vec!["b"]);
    assert_eq!(first.parent_handle(), Some(parent.handle()));
    assert!(parent.is_dirty());
    Ok(())
}

#[test]
fn insert_before_handle_puts_a_child_before_the_anchor() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let anchor = TextNodeRenderable::new(TextNodeOptions::default().with_id("b"));
    let anchor_handle = anchor.handle();
    assert_eq!(parent.add_text("a"), 0);
    assert_eq!(parent.add_node(anchor), 1);
    let placed = parent.insert_before_handle(TextNodeChild::Text("x".to_owned()), anchor_handle);
    assert!(matches!(placed, Ok(1)), "before the anchor: {placed:?}");
    assert_eq!(texts(&parent), vec!["a", "x"]);
    assert_eq!(parent.get_renderable_index("b"), Some(2));
    assert_eq!(parent.children_count(), 3);

    let node = TextNodeRenderable::new(TextNodeOptions::default().with_id("c"));
    let placed = parent.insert_before_handle(TextNodeChild::Node(Box::new(node)), anchor_handle);
    assert!(
        matches!(placed, Ok(2)),
        "node before the anchor: {placed:?}"
    );
    assert_eq!(parent.get_renderable_index("c"), Some(2));
    assert_eq!(parent.get_renderable_index("b"), Some(3));
    let c = parent.get_renderable("c").ok_or("c is a direct child")?;
    assert_eq!(c.parent_handle(), Some(parent.handle()));
    Ok(())
}

#[test]
fn insert_before_handle_refuses_an_anchor_that_is_not_a_direct_child() -> TestResult {
    let mut empty = TextNodeRenderable::new(TextNodeOptions::default());
    let stranger = TextNodeRenderable::new(TextNodeOptions::default());
    match empty.insert_before_handle(TextNodeChild::Text("x".to_owned()), stranger.handle()) {
        Err(TextNodeChild::Text(text)) => assert_eq!(text, "x", "the child comes back"),
        other => return Err(format!("expected the string back, got {other:?}").into()),
    }
    assert_eq!(empty.children_count(), 0, "no change (N:170-173)");
    assert!(!empty.is_dirty(), "a refusal does not mark the node dirty");

    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let mut middle = TextNodeRenderable::new(TextNodeOptions::default().with_id("b"));
    let grandchild = TextNodeRenderable::new(TextNodeOptions::default().with_id("c"));
    let grandchild_handle = grandchild.handle();
    assert_eq!(middle.add_node(grandchild), 0);
    assert_eq!(parent.add_text("a"), 0);
    assert_eq!(parent.add_node(middle), 1);
    let nested =
        parent.insert_before_handle(TextNodeChild::Text("y".to_owned()), grandchild_handle);
    assert!(
        matches!(nested, Err(TextNodeChild::Text(_))),
        "a nested node is not an anchor: {nested:?}"
    );
    let own = parent.insert_before_handle(TextNodeChild::Text("z".to_owned()), parent.handle());
    assert!(
        matches!(own, Err(TextNodeChild::Text(_))),
        "a node is not its own anchor: {own:?}"
    );
    assert_eq!(parent.children_count(), 2);
    assert_eq!(texts(&parent), vec!["a"]);
    Ok(())
}

#[test]
fn replace_swaps_a_child_in_range_and_refuses_past_the_end() -> TestResult {
    let mut parent = TextNodeRenderable::new(TextNodeOptions::default());
    let child = TextNodeRenderable::new(TextNodeOptions::default().with_id("b"));
    assert_eq!(parent.add_text("a"), 0);
    assert_eq!(parent.add_node(child), 1);
    match parent.replace(TextNodeChild::Text("z".to_owned()), 0) {
        Ok(TextNodeChild::Text(old)) => assert_eq!(old, "a", "the old string comes back"),
        other => return Err(format!("expected the old string, got {other:?}").into()),
    }
    assert_eq!(texts(&parent), vec!["z"]);
    assert_eq!(parent.get_renderable_index("b"), Some(1));

    match parent.replace(TextNodeChild::Text("z".to_owned()), 2) {
        Err(TextNodeChild::Text(text)) => assert_eq!(text, "z", "past the end is refused"),
        other => return Err(format!("expected a refusal, got {other:?}").into()),
    }
    assert_eq!(parent.children_count(), 2);

    let node = TextNodeRenderable::new(TextNodeOptions::default().with_id("c"));
    match parent.replace(TextNodeChild::Node(Box::new(node)), 1) {
        Ok(TextNodeChild::Node(old)) => {
            assert_eq!(old.id(), "b");
            assert_eq!(old.parent_handle(), None, "old parent cleared (N:140-143)");
        }
        other => return Err(format!("expected the old node, got {other:?}").into()),
    }
    let c = parent.get_renderable("c").ok_or("c replaced b")?;
    assert_eq!(c.parent_handle(), Some(parent.handle()));
    assert_eq!(parent.get_renderable_index("c"), Some(1));
    assert!(parent.is_dirty());
    Ok(())
}

#[test]
fn from_string_and_from_nodes_build_a_dirty_styled_node() -> TestResult {
    let node = TextNodeRenderable::from_string("hi", TextNodeOptions::default().with_fg(red()));
    assert_eq!(node.children_count(), 1);
    assert_eq!(texts(&node), vec!["hi"]);
    assert_eq!(node.fg(), Some(red()));
    assert!(node.is_dirty(), "fromString calls add (N:272-276)");

    let a = TextNodeRenderable::new(TextNodeOptions::default().with_id("a"));
    let b = TextNodeRenderable::new(TextNodeOptions::default().with_id("b"));
    let parent =
        TextNodeRenderable::from_nodes(vec![a, b], TextNodeOptions::default().with_id("p"));
    assert_eq!(parent.id(), "p");
    assert_eq!(parent.get_renderable_index("a"), Some(0));
    assert_eq!(parent.get_renderable_index("b"), Some(1));
    let b = parent.get_renderable("b").ok_or("b is a direct child")?;
    assert_eq!(b.parent_handle(), Some(parent.handle()));
    assert!(parent.is_dirty(), "fromNodes calls add (N:278-284)");
    Ok(())
}
