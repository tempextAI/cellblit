//! Behaviour tests for gathering a `TextNodeRenderable` tree into chunks
//! ( piece 4, with piece 2's tests 4 and 6). Expected values are
//! traced from upstream `TextNode.ts` (:225-237 `mergeStyles`, :239-270
//! `gatherWithInheritedStyle` with `markClean` at :267, :199-213 `remove`).

use std::error::Error;

use cellblit::Rgba;
use cellblit::retained::{TextNodeOptions, TextNodeRenderable};
use cellblit::style::TextAttributes;
use cellblit::text::{TextChunk, TextChunkLink};

type TestResult = Result<(), Box<dyn Error>>;

const fn red() -> Rgba {
    Rgba::from_rgb_u8(255, 0, 0)
}

const fn blue() -> Rgba {
    Rgba::from_rgb_u8(0, 0, 255)
}

fn node(options: TextNodeOptions) -> TextNodeRenderable {
    TextNodeRenderable::new(options)
}

fn link(url: &str) -> TextChunkLink {
    TextChunkLink {
        url: url.to_owned(),
    }
}

fn texts(chunks: &[TextChunk]) -> Vec<&str> {
    chunks.iter().map(|chunk| chunk.text.as_str()).collect()
}

#[test]
fn nested_attributes_are_added_together() -> TestResult {
    let mut child = node(TextNodeOptions::default().with_attributes(TextAttributes::ITALIC));
    child.add_text("x");
    let mut parent = node(TextNodeOptions::default().with_attributes(TextAttributes::BOLD));
    parent.add_node(child);

    let chunks = parent.to_chunks();
    assert_eq!(chunks.len(), 1);
    let chunk = chunks.first().ok_or("one chunk")?;
    assert_eq!(chunk.text, "x");
    assert_eq!(
        chunk.attributes,
        Some(TextAttributes::BOLD | TextAttributes::ITALIC)
    );
    assert_eq!(chunk.attributes.map(|bits| bits.bits()), Some(0x05));
    Ok(())
}

#[test]
fn child_fg_overrides_and_missing_fg_inherits() -> TestResult {
    let mut first = node(TextNodeOptions::default());
    first.add_text("a");
    let mut second = node(TextNodeOptions::default().with_fg(blue()));
    second.add_text("b");
    let mut parent = node(TextNodeOptions::default().with_fg(red()));
    parent.add_node(first);
    parent.add_node(second);

    let chunks = parent.to_chunks();
    assert_eq!(texts(&chunks), ["a", "b"]);
    let a = chunks.first().ok_or("chunk a")?;
    let b = chunks.get(1).ok_or("chunk b")?;
    assert_eq!(a.fg, Some(red()));
    assert_eq!(b.fg, Some(blue()));
    assert_eq!(a.bg, None);
    assert_eq!(b.bg, None);
    Ok(())
}

#[test]
fn child_with_no_bits_keeps_parent_bits() -> TestResult {
    let mut child = node(TextNodeOptions::default());
    child.add_text("y");
    let mut parent = node(TextNodeOptions::default().with_attributes(TextAttributes::BOLD));
    parent.add_node(child);

    let chunks = parent.to_chunks();
    assert_eq!(chunks.len(), 1);
    let chunk = chunks.first().ok_or("one chunk")?;
    assert_eq!(chunk.text, "y");
    assert_eq!(chunk.attributes, Some(TextAttributes::BOLD));

    // A string with no style anywhere still gets attribute bits, not None.
    let mut plain = node(TextNodeOptions::default());
    plain.add_text("p");
    let plain_chunks = plain.to_chunks();
    let plain_chunk = plain_chunks.first().ok_or("plain chunk")?;
    assert_eq!(plain_chunk.attributes, Some(TextAttributes::empty()));
    assert_eq!(plain_chunk.fg, None);
    Ok(())
}

#[test]
fn links_are_inherited_and_overridden() -> TestResult {
    let mut child = node(TextNodeOptions::default().with_link(link("u2")));
    child.add_text("b");
    let mut parent = node(TextNodeOptions::default().with_link(link("u1")));
    parent.add_text("a");
    parent.add_node(child);

    let chunks = parent.to_chunks();
    assert_eq!(texts(&chunks), ["a", "b"]);
    let links: Vec<Option<&str>> = chunks
        .iter()
        .map(|chunk| chunk.link.as_ref().map(|link| link.url.as_str()))
        .collect();
    assert_eq!(links, [Some("u1"), Some("u2")]);
    assert_eq!(chunks.first().ok_or("chunk a")?.link, Some(link("u1")));
    Ok(())
}

#[test]
fn empty_node_gives_no_chunk_and_invisible_node_still_gives_chunks() -> TestResult {
    let mut parent = node(TextNodeOptions::default());
    parent.add_text("a");
    parent.add_node(node(TextNodeOptions::default()));
    parent.add_text("");

    let chunks = parent.to_chunks();
    assert_eq!(chunks.len(), 2);
    assert_eq!(texts(&chunks), ["a", ""]);
    assert!(!parent.is_dirty());

    let mut hidden = node(TextNodeOptions::default());
    hidden.add_text("z");
    hidden.set_visible(false);
    parent.add_node(hidden);
    assert!(parent.is_dirty());

    let chunks = parent.to_chunks();
    assert_eq!(chunks.len(), 3);
    assert_eq!(texts(&chunks), ["a", "", "z"]);
    Ok(())
}

#[test]
fn to_chunks_leaves_every_node_clean() -> TestResult {
    let mut grandchild = node(TextNodeOptions::default());
    grandchild.add_text("g");
    let grandchild_handle = grandchild.handle();
    let mut child = node(TextNodeOptions::default());
    child.add_node(grandchild);
    let child_handle = child.handle();
    let mut parent = node(TextNodeOptions::default());
    parent.add_text("p");
    parent.add_node(child);
    assert!(parent.is_dirty());

    let chunks = parent.to_chunks();
    assert_eq!(texts(&chunks), ["p", "g"]);
    assert!(!parent.is_dirty());
    let child_ref = parent.descendant(child_handle).ok_or("child")?;
    assert!(!child_ref.is_dirty());
    let grandchild_ref = parent.descendant(grandchild_handle).ok_or("grandchild")?;
    assert!(!grandchild_ref.is_dirty());
    Ok(())
}

#[test]
fn remove_of_unknown_handle_leaves_clean_parent_clean() -> TestResult {
    let mut parent = node(TextNodeOptions::default());
    parent.add_text("a");
    parent.add_node(node(TextNodeOptions::default().with_id("b")));
    let stranger = node(TextNodeOptions::default());

    parent.to_chunks();
    assert!(!parent.is_dirty());
    assert!(!parent.remove_handle(stranger.handle()));
    assert_eq!(parent.children_count(), 2);
    assert!(!parent.is_dirty());
    Ok(())
}

#[test]
fn style_change_through_descendant_mut_dirties_clean_parent() -> TestResult {
    let mut child = node(TextNodeOptions::default());
    child.add_text("c");
    let child_handle = child.handle();
    let mut parent = node(TextNodeOptions::default());
    parent.add_node(child);

    parent.to_chunks();
    assert!(!parent.is_dirty());
    parent
        .descendant_mut(child_handle)
        .ok_or("child")?
        .set_fg(Some(blue()));
    assert!(parent.is_dirty());

    let chunks = parent.to_chunks();
    assert_eq!(chunks.first().ok_or("chunk c")?.fg, Some(blue()));
    assert!(!parent.is_dirty());
    Ok(())
}

#[test]
fn detach_from_clean_parent_dirties_parent() -> TestResult {
    let mut child = node(TextNodeOptions::default());
    child.add_text("c");
    let child_handle = child.handle();
    let mut parent = node(TextNodeOptions::default());
    parent.add_text("a");
    parent.add_node(child);

    parent.to_chunks();
    assert!(!parent.is_dirty());
    let detached = parent.detach_handle(child_handle).ok_or("detached child")?;
    assert_eq!(detached.handle(), child_handle);
    assert_eq!(parent.children_count(), 1);
    assert!(parent.is_dirty());
    Ok(())
}
