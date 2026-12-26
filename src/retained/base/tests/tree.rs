use std::cell::RefCell;
use std::rc::Rc;

use super::super::{Renderable, RenderableOptions, RenderableState, RootRenderable};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::TextRenderable;

#[derive(Debug)]
struct HookRenderable {
    state: RenderableState,
    label: &'static str,
    removals: Rc<RefCell<Vec<&'static str>>>,
}

impl HookRenderable {
    fn new(
        id: impl Into<String>,
        label: &'static str,
        removals: Rc<RefCell<Vec<&'static str>>>,
    ) -> Self {
        Self {
            state: RenderableState {
                id: id.into(),
                ..Default::default()
            },
            label,
            removals,
        }
    }
}

impl Renderable for HookRenderable {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_remove(&mut self) {
        self.removals.borrow_mut().push(self.label);
    }

    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
}

fn mark_clean_recursive(renderable: &mut dyn Renderable) {
    renderable.mark_clean();
    for child in &mut renderable.state_mut().children {
        mark_clean_recursive(child.as_mut());
    }
}

#[test]
#[expect(
    deprecated,
    reason = "BaseRenderable remains a deprecated compatibility alias"
)]
fn base_renderable_alias_resolves_to_the_root_container() {
    let root: super::super::BaseRenderable = RootRenderable::new("root");
    assert_eq!(root.id(), "root");
}

#[test]
fn remove_removes_only_first_direct_id_match() {
    let mut root = RootRenderable::new("root");
    root.add(Box::new(TextRenderable::new(
        "duplicate",
        "first",
        RenderableOptions::default(),
    )));
    root.add(Box::new(TextRenderable::new(
        "duplicate",
        "second",
        RenderableOptions::default(),
    )));

    root.remove("duplicate");

    assert_eq!(root.children_count(), 1);
    assert_eq!(root.children()[0].id(), "duplicate");
}

#[test]
fn direct_get_renderable_uses_first_match_without_culling_duplicates() {
    let mut root = RootRenderable::new("root");
    root.add(Box::new(TextRenderable::new(
        "duplicate",
        "first",
        RenderableOptions::default(),
    )));
    root.add(Box::new(TextRenderable::new(
        "duplicate",
        "second",
        RenderableOptions::default(),
    )));

    assert_eq!(
        root.get_renderable("duplicate").map(Renderable::id),
        Some("duplicate")
    );
    assert_eq!(root.children_count(), 2);
}

#[test]
fn remove_handle_targets_exact_duplicate_id_child() {
    let mut root = RootRenderable::new("root");
    let first = TextRenderable::new("duplicate", "first", RenderableOptions::default());
    let first_handle = first.handle();
    let second = TextRenderable::new("duplicate", "second", RenderableOptions::default());
    let second_handle = second.handle();

    root.add(Box::new(first));
    root.add(Box::new(second));

    assert!(root.remove_handle(second_handle));
    assert_eq!(root.children_count(), 1);
    assert_eq!(root.children()[0].handle(), first_handle);
    assert_eq!(root.children()[0].id(), "duplicate");
}

#[test]
fn remove_handle_ignores_same_id_non_child() {
    let mut root = RootRenderable::new("root");
    root.add(Box::new(TextRenderable::new(
        "duplicate",
        "attached",
        RenderableOptions::default(),
    )));
    let unattached = TextRenderable::new("duplicate", "unattached", RenderableOptions::default());

    assert!(!root.remove_handle(unattached.handle()));
    assert_eq!(root.children_count(), 1);
    assert_eq!(root.children()[0].id(), "duplicate");
}

#[test]
fn add_with_handle_returns_direct_lookup_identity() {
    let mut root = RootRenderable::new("root");
    let handle = root.add_with_handle(Box::new(TextRenderable::new(
        "child",
        "content",
        RenderableOptions::default(),
    )));

    assert_eq!(
        root.get_renderable_by_handle(handle).map(Renderable::id),
        Some("child")
    );
    assert!(root.get_renderable_by_handle_mut(handle).is_some());
}

#[test]
fn add_sets_child_parent_handle() {
    let mut root = RootRenderable::new("root");
    let root_handle = root.handle();
    let child_handle = root.add_with_handle(Box::new(TextRenderable::new(
        "child",
        "content",
        RenderableOptions::default(),
    )));

    assert_eq!(
        root.get_renderable_by_handle(child_handle)
            .and_then(Renderable::parent_handle),
        Some(root_handle)
    );
}

#[test]
fn detach_handle_clears_child_parent_handle() -> Result<(), &'static str> {
    let mut root = RootRenderable::new("root");
    let child_handle = root.add_with_handle(Box::new(TextRenderable::new(
        "child",
        "content",
        RenderableOptions::default(),
    )));

    let detached = root
        .detach_handle(child_handle)
        .ok_or("child handle should detach")?;

    assert_eq!(root.children_count(), 0);
    assert_eq!(detached.handle(), child_handle);
    assert_eq!(detached.id(), "child");
    assert_eq!(detached.parent_handle(), None);
    assert!(root.is_dirty());
    assert!(root.detach_handle(child_handle).is_none());
    Ok(())
}

#[test]
fn remove_id_calls_on_remove_once() {
    let removals = Rc::new(RefCell::new(Vec::new()));
    let mut root = RootRenderable::new("root");
    root.add(Box::new(HookRenderable::new(
        "child",
        "child",
        Rc::clone(&removals),
    )));

    root.remove("child");

    assert_eq!(&*removals.borrow(), &["child"]);
    assert_eq!(root.children_count(), 0);
}

#[test]
fn remove_handle_calls_on_remove_once() {
    let removals = Rc::new(RefCell::new(Vec::new()));
    let mut root = RootRenderable::new("root");
    let child = HookRenderable::new("child", "child", Rc::clone(&removals));
    let handle = child.handle();
    root.add(Box::new(child));

    assert!(root.remove_handle(handle));

    assert_eq!(&*removals.borrow(), &["child"]);
    assert_eq!(root.children_count(), 0);
}

#[test]
fn detach_handle_calls_on_remove_once_and_returns_child() -> Result<(), &'static str> {
    let removals = Rc::new(RefCell::new(Vec::new()));
    let mut root = RootRenderable::new("root");
    let child = HookRenderable::new("child", "child", Rc::clone(&removals));
    let handle = child.handle();
    root.add(Box::new(child));

    let detached = root
        .detach_handle(handle)
        .ok_or("child should detach by handle")?;

    assert_eq!(&*removals.borrow(), &["child"]);
    assert_eq!(detached.handle(), handle);
    assert_eq!(detached.id(), "child");
    assert_eq!(detached.parent_handle(), None);
    assert_eq!(root.children_count(), 0);
    Ok(())
}

#[test]
fn destroy_recursive_calls_on_remove_for_descendants_before_direct_children() {
    let removals = Rc::new(RefCell::new(Vec::new()));
    let mut root = RootRenderable::new("root");
    let mut parent = HookRenderable::new("parent", "parent", Rc::clone(&removals));
    parent.add(Box::new(HookRenderable::new(
        "child",
        "child",
        Rc::clone(&removals),
    )));
    root.add(Box::new(parent));

    root.destroy_recursive();

    assert_eq!(&*removals.borrow(), &["child", "parent"]);
    assert_eq!(root.children_count(), 0);
}

/// Upstream #1147 / PR #1173: a mark made while the node was detached went
/// nowhere because it was forwarded up a parent chain that was momentarily
/// broken. `is_subtree_dirty` looks downward, so the mark stays with the
/// node and is visible again the moment the subtree is re-attached.
#[test]
fn a_mark_made_while_detached_is_visible_again_after_reattachment() -> Result<(), &'static str> {
    let mut root = RootRenderable::new("root");
    let mut container = RootRenderable::new("container");
    container.add(Box::new(TextRenderable::new(
        "leaf",
        "L",
        RenderableOptions::default(),
    )));
    let container_handle = container.handle();
    root.add(Box::new(container));
    mark_clean_recursive(&mut root);
    assert!(!root.is_subtree_dirty());

    // Detached mid-update, as a list re-key leaves a node.
    let mut detached = root
        .detach_handle(container_handle)
        .ok_or("the container is a direct child")?;
    mark_clean_recursive(&mut root);
    detached.mark_clean();
    let leaf = detached
        .find_descendant_mut("leaf")
        .ok_or("the leaf is still in the detached subtree")?;
    leaf.set_position(4, 2);
    assert_eq!((leaf.left(), leaf.top()), (4, 2));

    assert!(
        detached.is_subtree_dirty(),
        "the mark must stay with the detached subtree"
    );
    assert!(!root.is_subtree_dirty(), "the tree it left is unchanged");

    root.add(detached);

    assert!(
        root.is_subtree_dirty(),
        "re-attaching must bring the pending mark back into the tree"
    );
    assert_eq!(
        root.find_descendant_mut("leaf")
            .map(|node| (node.left(), node.top())),
        Some((4, 2))
    );
    assert_eq!(root.children_count(), 1);
    Ok(())
}

/// GH #67: detaching children from the back or front, bulk `clear_children`,
/// and no-op vs styled-to-plain `TextRenderable::set_content`.
#[test]
fn child_detach_ends_clear_children_and_noop_text_writes() {
    use std::sync::{Arc, Mutex};

    use crate::text::{StyledText, TextChunk};

    #[derive(Debug)]
    struct IndexedHook {
        state: RenderableState,
        idx: usize,
        removals: Arc<Mutex<Vec<usize>>>,
    }

    impl IndexedHook {
        fn new(idx: usize, removals: Arc<Mutex<Vec<usize>>>) -> Self {
            Self {
                state: RenderableState {
                    id: format!("c{idx}"),
                    ..Default::default()
                },
                idx,
                removals,
            }
        }
    }

    impl Renderable for IndexedHook {
        fn state(&self) -> &RenderableState {
            &self.state
        }

        fn state_mut(&mut self) -> &mut RenderableState {
            &mut self.state
        }

        fn on_remove(&mut self) {
            if let Ok(mut log) = self.removals.lock() {
                log.push(self.idx);
            }
        }

        fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
    }

    // 1. Reverse detach of many children by handle removes every child cleanly
    //    and invokes `on_remove` once per child in reverse order.
    let removals = Arc::new(Mutex::new(Vec::new()));
    let mut root = RootRenderable::new("root-detach");
    let mut handles = Vec::with_capacity(500);
    for i in 0..500usize {
        let child = IndexedHook::new(i, Arc::clone(&removals));
        handles.push(child.handle());
        root.add(Box::new(child));
    }
    for handle in handles.iter().rev().copied() {
        assert!(root.remove_handle(handle));
    }
    assert_eq!(root.children_count(), 0);
    let detach_log = removals.lock().map_or_default(|g| g.clone());
    assert_eq!(detach_log.len(), 500);
    assert_eq!(detach_log.first().copied(), Some(499));
    assert_eq!(detach_log.last().copied(), Some(0));

    // 2. Bulk `clear_children` detaches all children in one pass, calls
    //    `on_remove` in insertion order, marks dirty when non-empty, and keeps
    //    a clean empty parent clean.
    let clear_removals = Arc::new(Mutex::new(Vec::new()));
    let mut bulk = RootRenderable::new("root-clear");
    bulk.mark_clean();
    assert_eq!(bulk.clear_children(), 0);
    assert!(!bulk.is_dirty(), "clearing empty parent must not dirty it");
    for i in 0..16usize {
        bulk.add(Box::new(IndexedHook::new(i, Arc::clone(&clear_removals))));
    }
    bulk.mark_clean();
    let cleared = bulk.clear_children();
    assert_eq!(cleared, 16);
    assert_eq!(bulk.children_count(), 0);
    assert!(bulk.is_dirty(), "clearing non-empty parent must mark dirty");
    let clear_log = clear_removals.lock().map_or_default(|g| g.clone());
    assert_eq!(clear_log.len(), 16);
    assert_eq!(clear_log.first().copied(), Some(0));
    assert_eq!(clear_log.last().copied(), Some(15));

    // 3. Equal plain text write on TextRenderable is a no-op (stays clean),
    //    including CRLF; styled-to-plain with identical text MUST still replace
    //    and mark dirty (negative control).
    let mut text = TextRenderable::new("t", "line1\r\nline2", RenderableOptions::default());
    text.mark_clean();
    text.set_content("line1\r\nline2");
    assert!(
        !text.is_dirty(),
        "equal plain CRLF write must not dirty TextRenderable"
    );

    text.set_styled_content(StyledText::new(vec![TextChunk {
        text: "line1\r\nline2".to_string(),
        fg: Some(Rgba::RED),
        bg: None,
        attributes: None,
        link: None,
    }]));
    text.mark_clean();
    text.set_content("line1\r\nline2");
    assert!(
        text.is_dirty(),
        "negative control: styled-to-plain with equal text must still replace and dirty"
    );
}

#[test]
fn state_from_options_clamps_opacity_and_maps_nan_to_one() {
    let below = RootRenderable::with_options(RenderableOptions {
        opacity: -0.75,
        ..RenderableOptions::default()
    });
    assert_eq!(
        below.state().opacity.to_bits(),
        0.0_f32.to_bits(),
        "negative opacity must clamp to 0.0"
    );

    let above = RootRenderable::with_options(RenderableOptions {
        opacity: 2.5,
        ..RenderableOptions::default()
    });
    assert_eq!(
        above.state().opacity.to_bits(),
        1.0_f32.to_bits(),
        "opacity above 1.0 must clamp to 1.0"
    );

    let nan_node = RootRenderable::with_options(RenderableOptions {
        opacity: f32::NAN,
        ..RenderableOptions::default()
    });
    assert_eq!(
        nan_node.state().opacity.to_bits(),
        1.0_f32.to_bits(),
        "NaN opacity must default to 1.0"
    );

    let neg_inf = RootRenderable::with_options(RenderableOptions {
        opacity: f32::NEG_INFINITY,
        ..RenderableOptions::default()
    });
    assert_eq!(
        neg_inf.state().opacity.to_bits(),
        0.0_f32.to_bits(),
        "negative infinity opacity must clamp to 0.0"
    );

    let pos_inf = RootRenderable::with_options(RenderableOptions {
        opacity: f32::INFINITY,
        ..RenderableOptions::default()
    });
    assert_eq!(
        pos_inf.state().opacity.to_bits(),
        1.0_f32.to_bits(),
        "positive infinity opacity must clamp to 1.0"
    );

    // Negative control: an in-range opacity must be preserved unchanged.
    let mid = RootRenderable::with_options(RenderableOptions {
        opacity: 0.35,
        ..RenderableOptions::default()
    });
    assert_eq!(
        mid.state().opacity.to_bits(),
        0.35_f32.to_bits(),
        "negative control: in-range opacity must not be altered"
    );
}

#[test]
fn freshly_constructed_renderables_start_clean_until_mutated() {
    let mut root = RootRenderable::new("fresh-root");
    assert!(
        !root.is_dirty(),
        "RootRenderable::new must start clean to match upstream"
    );
    assert!(
        !root.is_subtree_dirty(),
        "fresh empty root subtree must start clean"
    );

    let from_opts = RootRenderable::with_options(RenderableOptions::default());
    assert!(
        !from_opts.is_dirty(),
        "RootRenderable::with_options must start clean"
    );

    let default_state = RenderableState::default();
    assert!(
        !default_state.dirty,
        "RenderableState::default must start clean"
    );

    let mut text = TextRenderable::new("fresh-text", "hello", RenderableOptions::default());
    assert!(
        !text.is_dirty(),
        "fresh built-in TextRenderable must start clean"
    );

    // Negative control: mutating a clean node marks it dirty.
    text.set_position(2, 1);
    assert!(
        text.is_dirty(),
        "negative control: mutating position must mark a clean node dirty"
    );
    root.add(Box::new(text));
    assert!(
        root.is_dirty(),
        "negative control: adding a child must mark the parent dirty"
    );
    assert!(
        root.is_subtree_dirty(),
        "negative control: dirty tree must report subtree dirty"
    );
}

#[test]
fn renderable_typed_downcast_and_core_option_builders_work_with_negative_controls() {
    use crate::prelude::*;

    let mut root = RootRenderable::new("root");
    let mut panel = BoxRenderable::new(
        "panel",
        RenderableOptions::default()
            .with_position(1, 2)
            .with_size(30, 8)
            .with_z_index(2)
            .with_fg(Rgba::WHITE)
            .with_bg(Rgba::BLACK)
            .with_bold(true)
            .with_opacity(0.9),
        BoxWidgetOptions::default()
            .with_title("Status")
            .with_border_color(Rgba::BLUE)
            .with_background_color(Rgba::BLACK)
            .with_should_fill(true),
    );
    let label = TextRenderable::new(
        "count",
        "Count: 0",
        RenderableOptions::default().with_position(2, 3),
    );
    let label_handle = label.handle();
    panel.add(Box::new(label));
    root.add(Box::new(panel));

    // Mutate nested TextRenderable in place via find_descendant_as_mut.
    let found = root.find_descendant_as_mut::<TextRenderable>("count");
    assert!(found.is_some());
    if let Some(text) = found {
        text.set_content("Count: 42");
    }
    assert_eq!(
        root.find_descendant_as::<TextRenderable>("count")
            .map(TextRenderable::content),
        Some("Count: 42")
    );

    // Direct child lookup through typed downcast onto BoxRenderable and dyn Renderable.
    let panel_opt = root.get_as_mut::<BoxRenderable>("panel");
    assert!(panel_opt.is_some());
    if let Some(panel_box) = panel_opt {
        assert_eq!(
            panel_box
                .get_by_handle_as::<TextRenderable>(label_handle)
                .map(TextRenderable::content),
            Some("Count: 42")
        );
        if let Some(text) = panel_box.get_as_mut::<TextRenderable>("count") {
            text.set_content("Count: 43");
        }
        assert_eq!(
            panel_box
                .get_as::<TextRenderable>("count")
                .map(TextRenderable::content),
            Some("Count: 43")
        );
    }
    assert_eq!(
        root.get_renderable("panel")
            .and_then(|node| node.downcast_ref::<BoxRenderable>())
            .and_then(|panel_box| panel_box.get_as::<TextRenderable>("count"))
            .map(TextRenderable::content),
        Some("Count: 43")
    );

    // Negative control 1: downcasting to the wrong concrete type returns None.
    assert!(root.find_descendant_as::<BoxRenderable>("count").is_none());
    assert!(root.get_as::<TextRenderable>("panel").is_none());

    // Negative control 2: custom Renderable that does not override `as_any` returns None.
    let hook = HookRenderable::new("custom-no-any", "custom", Rc::new(RefCell::new(Vec::new())));
    root.add(Box::new(hook));
    assert!(root.get_as::<HookRenderable>("custom-no-any").is_none());
    assert!(root.get_as_mut::<HookRenderable>("custom-no-any").is_none());

    // Core option builders & MarkdownRenderableOptions alias.
    let r_opts = RendererOptions::default()
        .with_alt_screen(false)
        .with_hide_cursor(false)
        .with_mouse(false)
        .with_query_capabilities(false);
    assert!(!r_opts.use_alt_screen);
    assert!(!r_opts.hide_cursor);
    assert!(!r_opts.enable_mouse);
    assert!(!r_opts.query_capabilities);

    let cli_cfg = CliRendererConfig::default()
        .with_size(100, 30)
        .with_background_color(Rgba::BLACK)
        .with_screen_mode(ScreenMode::MainScreen)
        .with_mouse(false)
        .with_exit_on_ctrl_c(false)
        .with_kitty_keyboard(None)
        .with_testing(true);
    assert_eq!((cli_cfg.width, cli_cfg.height), (100, 30));
    assert_eq!(cli_cfg.screen_mode, ScreenMode::MainScreen);
    assert!(!cli_cfg.use_mouse);
    assert!(!cli_cfg.exit_on_ctrl_c);
    assert!(cli_cfg.use_kitty_keyboard.is_none());
    assert!(cli_cfg.testing);

    #[cfg(feature = "markdown")]
    {
        let md = MarkdownRenderable::new(
            "md",
            MarkdownRenderableOptions {
                content: "# Hi".to_owned(),
                ..MarkdownRenderableOptions::default()
            },
        );
        assert_eq!(md.content(), "# Hi");
    }
}
