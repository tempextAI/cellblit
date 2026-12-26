//! Behaviour tests for `TabSelectRenderable` state and navigation
//!. Expected values are traced by hand from upstream
//! `TabSelect.ts` in `@opentui/core` 0.5.14: the constructor and dynamic
//! height (:60-72, :98-124), `moveLeft` and `moveRight` (:234-260),
//! `updateScrollOffset` (:278-289) and `setTabWidth` (:297-305).

use std::error::Error;
use std::sync::mpsc::{self, Receiver};

use cellblit::retained::{
    Renderable, RenderableOptions, TabSelectOption, TabSelectRenderable, TabSelectRenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// The tabs One, Two, Three and Four.
fn four_tabs() -> Vec<TabSelectOption> {
    ["One", "Two", "Three", "Four"]
        .into_iter()
        .map(|name| TabSelectOption::new(name, format!("about {name}")))
        .collect()
}

/// Options for a node 30 columns wide with tab width 10 (so 3 visible tabs)
/// and the four tabs.
fn base_options() -> TabSelectRenderableOptions {
    let renderable = RenderableOptions {
        width: Some(30),
        ..RenderableOptions::default()
    };
    TabSelectRenderableOptions::new()
        .with_renderable(renderable)
        .with_options(four_tabs())
        .with_tab_width(10)
}

/// A node built from `options`, with a channel that receives the index and
/// tab name of each selection change.
fn node_with(
    options: TabSelectRenderableOptions,
) -> (TabSelectRenderable, Receiver<(usize, Option<String>)>) {
    let (tx, rx) = mpsc::channel();
    let options = options.with_on_selection_changed(move |index, option| {
        let _ = tx.send((index, option.map(|tab| tab.name.clone())));
    });
    (TabSelectRenderable::new(options), rx)
}

/// One reported change as the test expects it.
fn change(index: usize, name: &str) -> (usize, Option<String>) {
    (index, Some(name.to_owned()))
}

#[test]
fn new_node_starts_at_first_tab_with_dynamic_height() -> TestResult {
    let (node, _rx) = node_with(base_options());
    assert_eq!(node.selected_index(), 0);
    assert_eq!(node.scroll_offset(), 0);
    assert_eq!(node.height(), Some(3));

    let (no_underline, _rx) = node_with(base_options().with_show_underline(false));
    assert_eq!(no_underline.height(), Some(2));

    let (bare, _rx) = node_with(
        base_options()
            .with_show_underline(false)
            .with_show_description(false),
    );
    assert_eq!(bare.height(), Some(1));

    let renderable = RenderableOptions {
        width: Some(30),
        height: Some(7),
        ..RenderableOptions::default()
    };
    let (ignored, _rx) = node_with(base_options().with_renderable(renderable));
    assert_eq!(ignored.height(), Some(3));
    Ok(())
}

#[test]
fn move_right_three_times_scrolls_and_reports_each_index() -> TestResult {
    let (mut node, rx) = node_with(base_options());
    node.move_right();
    node.move_right();
    node.move_right();
    assert_eq!(node.selected_index(), 3);
    // max(0, min(3 - floor(3 / 2), 4 - 3)) = 1.
    assert_eq!(node.scroll_offset(), 1);
    assert_eq!(rx.try_recv()?, change(1, "Two"));
    assert_eq!(rx.try_recv()?, change(2, "Three"));
    assert_eq!(rx.try_recv()?, change(3, "Four"));
    assert!(rx.try_recv().is_err(), "three moves report three changes");
    Ok(())
}

#[test]
fn move_right_at_last_tab_follows_wrap_rule() -> TestResult {
    let (mut node, rx) = node_with(base_options());
    node.move_right();
    node.move_right();
    node.move_right();
    let reached: Vec<_> = rx.try_iter().collect();
    assert_eq!(reached.last(), Some(&change(3, "Four")));

    // Wrap off: the move returns before the report (:253-254).
    node.move_right();
    assert_eq!(node.selected_index(), 3);
    assert_eq!(node.scroll_offset(), 1);
    assert!(rx.try_recv().is_err(), "a blocked move reports nothing");

    // Wrap on: back to the first tab with one report (:251-252).
    node.set_wrap_selection(true);
    assert!(node.wrap_selection());
    node.move_right();
    assert_eq!(node.selected_index(), 0);
    assert_eq!(node.scroll_offset(), 0);
    assert_eq!(rx.try_recv()?, change(0, "One"));
    assert!(rx.try_recv().is_err(), "one wrapped move reports once");
    Ok(())
}

#[test]
fn move_left_at_first_tab_without_wrap_reports_nothing() -> TestResult {
    let (mut node, rx) = node_with(base_options());
    node.move_left();
    assert_eq!(node.selected_index(), 0);
    assert_eq!(node.scroll_offset(), 0);
    assert!(rx.try_recv().is_err(), "a blocked move reports nothing");

    // The callback is wired: a real move each way reports.
    node.move_right();
    node.move_left();
    assert_eq!(node.selected_index(), 0);
    assert_eq!(rx.try_recv()?, change(1, "Two"));
    assert_eq!(rx.try_recv()?, change(0, "One"));
    Ok(())
}

#[test]
fn tab_width_sets_visible_tabs_and_scroll() -> TestResult {
    let (mut node, _rx) = node_with(base_options());
    assert_eq!(node.tab_width(), 10);
    assert_eq!(node.max_visible_tabs(), 3);
    node.move_right();
    node.move_right();
    node.move_right();
    assert_eq!(node.scroll_offset(), 1);

    // floor(30 / 15) = 2 visible; max(0, min(3 - 1, 4 - 2)) = 2.
    node.set_tab_width(15);
    assert_eq!(node.tab_width(), 15);
    assert_eq!(node.max_visible_tabs(), 2);
    assert_eq!(node.scroll_offset(), 2);

    // Tab width 0 at construction takes the default 20 (:108), so
    // max(1, floor(30 / 20)) = 1 visible.
    let (zero, _rx) = node_with(base_options().with_tab_width(0));
    assert_eq!(zero.tab_width(), 20);
    assert_eq!(zero.max_visible_tabs(), 1);
    Ok(())
}
