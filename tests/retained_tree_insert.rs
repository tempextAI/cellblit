//! Tree insertion in the upstream form: `add_at` follows upstream
//! `add(obj, index)` and `insert_before_handle` follows upstream
//! `insertBefore(obj, anchor)`, including the cases upstream refuses.

use cellblit::retained::{Renderable, RenderableHandle, RootRenderable};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn node(id: &str) -> Box<dyn Renderable> {
    Box::new(RootRenderable::new(id))
}

/// A clean parent with one child per id, in order.
fn parent_with(ids: &[&str]) -> RootRenderable {
    let mut parent = RootRenderable::new("parent");
    for id in ids {
        parent.add(node(id));
    }
    parent.mark_clean();
    parent
}

fn child_ids(parent: &dyn Renderable) -> Vec<String> {
    parent
        .children()
        .iter()
        .map(|child| child.id().to_owned())
        .collect()
}

fn handle_of(parent: &dyn Renderable, id: &str) -> Result<RenderableHandle, String> {
    parent
        .get_renderable(id)
        .map(Renderable::handle)
        .ok_or_else(|| format!("no child {id}"))
}

fn position_of(parent: &dyn Renderable, handle: RenderableHandle) -> Option<usize> {
    parent
        .children()
        .iter()
        .position(|child| child.handle() == handle)
}

#[test]
fn add_at_in_range_index_inserts_there_and_adopts_the_child() -> TestResult {
    let mut parent = parent_with(&["a", "b", "c"]);

    let position = parent
        .add_at(node("x"), 1)
        .map_err(|child| format!("add_at refused {}", child.id()))?;

    assert_eq!(position, 1);
    assert_eq!(child_ids(&parent), ["a", "x", "b", "c"]);
    let inserted = parent.children().get(1).ok_or("no child at 1")?;
    assert_eq!(inserted.parent_handle(), Some(parent.handle()));
    assert!(parent.is_dirty());
    Ok(())
}

#[test]
fn add_at_past_the_end_appends_and_returns_the_last_position() -> TestResult {
    let mut parent = parent_with(&["a", "b"]);

    let position = parent
        .add_at(node("x"), 7)
        .map_err(|child| format!("add_at refused {}", child.id()))?;

    assert_eq!(position, 2);
    assert_eq!(child_ids(&parent), ["a", "b", "x"]);
    let appended = parent.children().last().ok_or("no children")?;
    assert_eq!(appended.parent_handle(), Some(parent.handle()));
    assert!(parent.is_dirty());
    Ok(())
}

#[test]
fn add_at_refuses_a_destroyed_child_and_hands_it_back() -> TestResult {
    let mut parent = parent_with(&["a", "b"]);
    let mut doomed = RootRenderable::new("doomed");
    doomed.destroy();
    let doomed_handle = doomed.handle();

    let Err(returned) = parent.add_at(Box::new(doomed), 0) else {
        return Err("add_at accepted a destroyed child".into());
    };

    assert_eq!(returned.handle(), doomed_handle);
    assert_eq!(returned.parent_handle(), None);
    assert_eq!(child_ids(&parent), ["a", "b"]);
    assert!(!parent.is_dirty());
    Ok(())
}

#[test]
fn insert_before_handle_inserts_at_the_anchor_and_shifts_it_right() -> TestResult {
    let mut parent = parent_with(&["a", "b", "c"]);
    let anchor = handle_of(&parent, "b")?;
    let anchor_before = position_of(&parent, anchor).ok_or("anchor missing")?;

    let position = parent
        .insert_before_handle(node("x"), anchor)
        .map_err(|child| format!("insert_before_handle refused {}", child.id()))?;

    assert_eq!(position, anchor_before);
    assert_eq!(position_of(&parent, anchor), Some(anchor_before + 1));
    assert_eq!(child_ids(&parent), ["a", "x", "b", "c"]);
    let inserted = parent.children().get(position).ok_or("no inserted child")?;
    assert_eq!(inserted.parent_handle(), Some(parent.handle()));
    assert!(parent.is_dirty());
    Ok(())
}

#[test]
fn insert_before_handle_refuses_an_anchor_that_is_not_a_direct_child() -> TestResult {
    let mut parent = parent_with(&["a", "b"]);
    let stranger = RootRenderable::new("stranger").handle();
    let child = node("x");
    let child_handle = child.handle();

    let Err(returned) = parent.insert_before_handle(child, stranger) else {
        return Err("insert_before_handle accepted a missing anchor".into());
    };

    assert_eq!(returned.handle(), child_handle);
    assert_eq!(returned.parent_handle(), None);
    assert_eq!(child_ids(&parent), ["a", "b"]);
    assert!(!parent.is_dirty());

    // A grandchild is in the tree but is not a direct child.
    parent
        .get_renderable_mut("a")
        .ok_or("no child a")?
        .add(node("grandchild"));
    parent.mark_clean();
    let grandchild = parent
        .find_descendant("grandchild")
        .map(Renderable::handle)
        .ok_or("no grandchild")?;

    let Err(returned) = parent.insert_before_handle(returned, grandchild) else {
        return Err("insert_before_handle accepted a grandchild anchor".into());
    };

    assert_eq!(returned.handle(), child_handle);
    assert_eq!(child_ids(&parent), ["a", "b"]);
    assert!(!parent.is_dirty());
    Ok(())
}

#[test]
fn insertion_refuses_a_destroyed_anchor_and_a_child_that_is_its_own_anchor() -> TestResult {
    let mut parent = parent_with(&["a", "b"]);
    let anchor = handle_of(&parent, "b")?;
    parent
        .get_renderable_by_handle_mut(anchor)
        .ok_or("no anchor")?
        .destroy();
    parent.mark_clean();

    let child = node("x");
    let child_handle = child.handle();
    let Err(returned) = parent.insert_before_handle(child, anchor) else {
        return Err("insert_before_handle accepted a destroyed anchor".into());
    };
    assert_eq!(returned.handle(), child_handle);
    assert_eq!(child_ids(&parent), ["a", "b"]);
    assert!(!parent.is_dirty());

    // `add_at` with the destroyed anchor's index is refused the same way.
    let Err(returned) = parent.add_at(returned, 1) else {
        return Err("add_at accepted a destroyed anchor".into());
    };
    assert_eq!(returned.handle(), child_handle);
    assert_eq!(child_ids(&parent), ["a", "b"]);
    assert!(!parent.is_dirty());

    // A child that is not in the tree, with its own handle as the anchor.
    let own = node("own");
    let own_handle = own.handle();
    let Err(returned) = parent.insert_before_handle(own, own_handle) else {
        return Err("insert_before_handle accepted a child as its own anchor".into());
    };
    assert_eq!(returned.handle(), own_handle);
    assert_eq!(returned.parent_handle(), None);
    assert_eq!(child_ids(&parent), ["a", "b"]);
    assert!(!parent.is_dirty());
    Ok(())
}
