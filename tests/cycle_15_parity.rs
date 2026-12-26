//! Upstream parity Cycle 15 (`anomalyco/opentui` PR `#2201`, commit `4cd002ef`):
//! `FragmentRenderable` (`Fragment`), a container with no box or geometry of its own.

use cellblit::Renderable;
use cellblit::color::Rgba;
use cellblit::retained::{
    BoxRenderable, BoxWidgetOptions, CliRenderer, CliRendererConfig, Fragment, FragmentRenderable,
    RenderCommand, RenderableOptions, RootRenderable, ScrollBoxOptions, ScrollBoxRenderable,
    ScrollIntoViewOptions, TextRenderable,
};

fn text_at(id: &str, content: &str, left: i32, top: i32) -> Box<TextRenderable> {
    Box::new(TextRenderable::new(
        id,
        content,
        RenderableOptions {
            left,
            top,
            width: Some(content.len() as u32),
            height: Some(1),
            ..RenderableOptions::default()
        },
    ))
}

fn headless_mouse(width: u32, height: u32) -> CliRenderer {
    CliRenderer::from_config_headless(CliRendererConfig {
        width,
        height,
        use_mouse: true,
        ..CliRendererConfig::default()
    })
}

/// `FragmentRenderable` (`Fragment`) groups siblings (including nested fragments)
/// with no box of its own: children render and hit-test as the parent's children,
/// `hit_test` never returns the fragment, `render_commands` emits no draw command
/// for the fragment itself, and detaching/re-attaching moves the whole run together.
#[test]
fn t1_fragment_renders_nested_siblings_and_moves_or_detaches_together() {
    let mut cli = headless_mouse(16, 4);

    let a = text_at("a", "A", 0, 0);
    let a_handle = a.handle();
    assert!(
        !a.is_fragment(),
        "negative control: TextRenderable is not a fragment"
    );

    let box_node = BoxRenderable::new(
        "b0",
        RenderableOptions::default(),
        BoxWidgetOptions::default(),
    );
    assert!(
        !box_node.is_fragment(),
        "negative control: BoxRenderable is not a fragment"
    );

    let b = text_at("b", "B", 1, 0);
    let b_handle = b.handle();
    let c = text_at("c", "C", 2, 0);
    let c_handle = c.handle();
    let x = text_at("x", "X", 3, 0);
    let x_handle = x.handle();
    let d = text_at("d", "D", 4, 0);
    let d_handle = d.handle();

    let inner: Fragment = FragmentRenderable::new("inner").with_child(x);
    let inner_handle = inner.handle();
    assert!(inner.is_fragment());
    assert_eq!(inner.hit_rect(16, 4), None);

    let outer = FragmentRenderable::new("outer")
        .with_child(b)
        .with_child(c)
        .with_child(Box::new(inner));
    let outer_handle = outer.handle();
    assert!(outer.is_fragment());

    cli.root().add(a);
    cli.root().add(Box::new(outer));
    cli.root().add(d);

    let frame = cli.render_frame_headless();
    let row0: String = (0..5)
        .map(|col| {
            frame
                .cell_text(col, 0, None)
                .unwrap_or(std::borrow::Cow::Borrowed(" "))
        })
        .collect();
    assert_eq!(row0, "ABCXD");

    // Hit tests resolve each visible child, never a fragment handle.
    assert_eq!(cli.hit_test(0, 0), Some(a_handle));
    assert_eq!(cli.hit_test(1, 0), Some(b_handle));
    assert_eq!(cli.hit_test(2, 0), Some(c_handle));
    assert_eq!(cli.hit_test(3, 0), Some(x_handle));
    assert_eq!(cli.hit_test(4, 0), Some(d_handle));
    assert_ne!(cli.hit_test(1, 0), Some(outer_handle));
    assert_ne!(cli.hit_test(3, 0), Some(inner_handle));

    // RenderCommand list emits no Render command for fragments themselves.
    let mut cmd_root = RootRenderable::new("cmd-root");
    let frag = FragmentRenderable::new("f-cmd")
        .with_child(text_at("k1", "K", 0, 0))
        .with_child(text_at("k2", "L", 1, 0));
    let frag_h = frag.handle();
    cmd_root.add(Box::new(frag));
    let cmds = cmd_root.render_commands();
    let rendered_handles: Vec<_> = cmds
        .iter()
        .filter_map(|cmd| match cmd {
            RenderCommand::Render { renderable } => Some(renderable.handle()),
            _ => None,
        })
        .collect();
    assert!(
        !rendered_handles.contains(&frag_h),
        "FragmentRenderable must not emit RenderCommand::Render for itself"
    );
    assert!(rendered_handles.len() >= 3); // root + k1 + k2

    // Detaching the fragment removes B, C, X together in one operation.
    let mut detached = cli
        .root()
        .detach_handle(outer_handle)
        .expect("outer fragment attached");
    let frame_detached = cli.render_frame_headless();
    assert_eq!(frame_detached.cell_text(0, 0, None).as_deref(), Some("A"));
    assert_eq!(frame_detached.cell_text(1, 0, None).as_deref(), Some(" "));
    assert_eq!(frame_detached.cell_text(2, 0, None).as_deref(), Some(" "));
    assert_eq!(frame_detached.cell_text(3, 0, None).as_deref(), Some(" "));
    assert_eq!(frame_detached.cell_text(4, 0, None).as_deref(), Some("D"));
    assert_eq!(cli.hit_test(1, 0), None);
    assert_eq!(cli.hit_test(3, 0), None);

    // Adding a child while detached and re-attaching brings all children back.
    detached.add(text_at("y", "Y", 5, 0));
    cli.root().add(detached);
    let frame_reattached = cli.render_frame_headless();
    let row0_after: String = (0..6)
        .map(|col| {
            frame_reattached
                .cell_text(col, 0, None)
                .unwrap_or(std::borrow::Cow::Borrowed(" "))
        })
        .collect();
    assert_eq!(row0_after, "ABCXDY");
}

/// Geometry, visibility, and opacity setters on a `FragmentRenderable` do
/// nothing (children keep rendering and taking hits), and
/// `ScrollBoxRenderable::scroll_*_into_view` ignores a fragment itself while
/// still scrolling to descendants inside a fragment.
#[test]
fn t2_fragment_ignores_box_setters_and_scroll_into_view_on_self() {
    let mut cli = headless_mouse(20, 6);

    let child = text_at("inside", "HI", 2, 1);
    let child_handle = child.handle();
    let mut frag = FragmentRenderable::new("frag").with_child(child);

    // Box/visibility/opacity setters are no-ops on a fragment.
    frag.set_visible(false);
    frag.set_position(10, 10);
    frag.set_width(Some(0));
    frag.set_height(Some(0));
    frag.set_opacity(0.0);
    assert!(frag.visible());
    assert_eq!(frag.left(), 0);
    assert_eq!(frag.top(), 0);
    assert_eq!(frag.width(), None);
    assert_eq!(frag.height(), None);
    assert_eq!(frag.hit_rect(20, 6), None);

    cli.root().add(Box::new(frag));
    let frame = cli.render_frame_headless();
    assert_eq!(frame.cell_text(2, 1, None).as_deref(), Some("H"));
    assert_eq!(frame.cell_text(3, 1, None).as_deref(), Some("I"));
    assert_eq!(cli.hit_test(2, 1), Some(child_handle));

    // ScrollBox scroll_into_view: no-op on fragment itself, works on child inside fragment.
    let mut scroll = ScrollBoxRenderable::new(
        "sb",
        RenderableOptions {
            left: 0,
            top: 0,
            width: Some(12),
            height: Some(4),
            ..RenderableOptions::default()
        },
        ScrollBoxOptions {
            content_width: 12,
            content_height: 20,
            ..ScrollBoxOptions::default()
        },
    );
    let deep_child = text_at("deep", "TARGET", 0, 14);
    let deep_handle = deep_child.handle();
    let nested = FragmentRenderable::new("nested-frag").with_child(deep_child);
    let outer_frag = FragmentRenderable::new("sb-frag").with_child(Box::new(nested));
    let outer_frag_handle = outer_frag.handle();
    scroll.add(Box::new(outer_frag));

    // Negative control: scrolling the fragment itself into view does nothing.
    scroll.scroll_handle_into_view(outer_frag_handle, ScrollIntoViewOptions::default());
    assert_eq!(
        scroll.scroll_top(),
        0,
        "scroll_handle_into_view must do nothing on a FragmentRenderable"
    );
    scroll.scroll_id_into_view("sb-frag", ScrollIntoViewOptions::default());
    assert_eq!(
        scroll.scroll_top(),
        0,
        "scroll_id_into_view must do nothing on a FragmentRenderable"
    );

    // Positive check: scrolling the child inside the nested fragment works.
    scroll.scroll_handle_into_view(deep_handle, ScrollIntoViewOptions::default());
    assert!(
        scroll.scroll_top() >= 11,
        "scroll_handle_into_view must scroll to a descendant inside nested fragments (got {})",
        scroll.scroll_top()
    );
}

/// Empty fragments take no space, and band repaint accurately repaints
/// dirty children inside a `FragmentRenderable`.
#[test]
fn t3_fragment_empty_and_band_repaint_updates_dirty_child() {
    let mut cli = CliRenderer::new(16, 6);
    cli.set_background_color(Rgba::BLACK);
    cli.set_band_repaint(true);

    // Empty fragment takes no space and paints nothing.
    cli.root().add(Box::new(FragmentRenderable::empty()));

    let top = text_at("top", "TOP", 0, 0);
    let bottom = text_at("bot", "OLD", 0, 4);
    let frag = FragmentRenderable::new("rows")
        .with_child(top)
        .with_child(bottom);
    cli.root().add(Box::new(frag));

    let f1 = cli.render_frame_headless();
    assert_eq!(f1.cell_text(0, 0, None).as_deref(), Some("T"));
    assert_eq!(f1.cell_text(0, 4, None).as_deref(), Some("O"));

    // Mutate only the bottom child inside the fragment.
    let frag_mut = cli
        .root()
        .get_renderable_mut("rows")
        .expect("rows fragment");
    frag_mut.remove("bot");
    frag_mut.add(text_at("bot", "NEW", 0, 4));

    let f2 = cli.render_frame_headless();
    assert_eq!(f2.cell_text(0, 0, None).as_deref(), Some("T"));
    assert_eq!(f2.cell_text(0, 4, None).as_deref(), Some("N"));
    assert_eq!(f2.cell_text(1, 4, None).as_deref(), Some("E"));
    assert_eq!(f2.cell_text(2, 4, None).as_deref(), Some("W"));
}
