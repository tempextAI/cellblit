//! Behaviour tests for `TabSelectRenderable` keys and focus (
//! piece 6b). Expected values are traced by hand from upstream
//! `TabSelect.ts` in `@opentui/core` 0.5.14: the default bindings (:27-34),
//! `handleKeyPress` (:311-329), `moveLeft` (:234-246), `selectCurrent`
//! (:262-267), the focused color defaults (:105-106) and the background
//! choice (:141); and from upstream `Renderable.ts`: `focus` (:399-430),
//! `blur` (:445-464) and the `visible` setter (:346-366). Approved by the
//! operator on 2026-10-21.
//!
//! Every node is 30 columns wide with tab width 10 and the tabs One, Two,
//! Three and Four, drawn into a 30x3 buffer at (0, 0). Cell (25, 2) lies
//! right of the description `First`, so only the node fill colors it.

use std::error::Error;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use cellblit::buffer::OptimizedBuffer;
use cellblit::color::Rgba;
use cellblit::input::{KeyCode, KeyEvent};
use cellblit::retained::{
    Renderable, RenderableOptions, TabSelectOption, TabSelectRenderable, TabSelectRenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// A reported selection change: index and tab name.
type Change = (usize, Option<String>);

/// A chosen tab: index and tab name.
type Item = (usize, String);

/// Upstream focused background when neither the focused nor the plain
/// background option is set, `#1a1a1a` (:105).
const FOCUSED_DEFAULT_BG: Rgba = Rgba::from_rgb_hex(0x1a_1a_1a);

/// The tabs One, Two, Three and Four, with one-word descriptions.
fn four_tabs() -> Vec<TabSelectOption> {
    [
        ("One", "First"),
        ("Two", "Second"),
        ("Three", "Third"),
        ("Four", "Fourth"),
    ]
    .into_iter()
    .map(|(name, description)| TabSelectOption::new(name, description))
    .collect()
}

/// Options for a node at (0, 0), 30 columns wide, tab width 10, with the
/// four tabs.
fn base_options() -> TabSelectRenderableOptions {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(30),
        ..RenderableOptions::default()
    };
    TabSelectRenderableOptions::new()
        .with_renderable(renderable)
        .with_options(four_tabs())
        .with_tab_width(10)
}

/// A node built from `options`, with channels that receive each selection
/// change and each chosen tab.
fn node_with(
    options: TabSelectRenderableOptions,
) -> (TabSelectRenderable, Receiver<Change>, Receiver<Item>) {
    let (change_tx, change_rx) = mpsc::channel();
    let (item_tx, item_rx) = mpsc::channel();
    let options = options
        .with_on_selection_changed(move |index, option| {
            let _ = change_tx.send((index, option.map(|tab| tab.name.clone())));
        })
        .with_on_item_selected(move |index, option| {
            let _ = item_tx.send((index, option.name.clone()));
        });
    (TabSelectRenderable::new(options), change_rx, item_rx)
}

/// Draw `node` into a new 30x3 buffer and return the background of
/// (`x`, `y`).
fn drawn_bg(node: &TabSelectRenderable, x: u32, y: u32) -> Result<Rgba, String> {
    let mut buffer = OptimizedBuffer::new(30, 3);
    node.render(&mut buffer, 0.0);
    buffer
        .get(x, y)
        .map(|cell| cell.bg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

#[test]
fn bound_keys_move_and_choose_tabs() -> TestResult {
    let (mut node, changes, items) = node_with(base_options());

    // `]` runs move-right (:31), and the action returns true (:319-321).
    assert!(node.handle_key_press(&KeyEvent::char(']')));
    assert_eq!(node.selected_index(), 1);
    assert_eq!(changes.try_recv()?, (1, Some("Two".to_owned())));

    // `left` runs move-left (:28); the action returns true (:316-318).
    assert!(node.handle_key_press(&KeyEvent::key(KeyCode::Left)));
    assert_eq!(node.selected_index(), 0);
    assert_eq!(changes.try_recv()?, (0, Some("One".to_owned())));

    // Enter is named `return`, which runs select-current (:32, :322-324).
    assert!(node.handle_key_press(&KeyEvent::key(KeyCode::Enter)));
    assert_eq!(items.try_recv()?, (0, "One".to_owned()));
    assert_eq!(changes.try_recv(), Err(TryRecvError::Empty));

    // `up` has no tab-select binding, so the key is not taken (:328).
    assert!(!node.handle_key_press(&KeyEvent::key(KeyCode::Up)));
    assert_eq!(node.selected_index(), 0);
    assert_eq!(changes.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(items.try_recv(), Err(TryRecvError::Empty));
    Ok(())
}

#[test]
fn left_at_first_tab_without_wrap_is_taken_but_reports_nothing() -> TestResult {
    let (mut node, changes, items) = node_with(base_options());
    assert!(!node.wrap_selection());

    // moveLeft returns before the emit (:240); handleKeyPress still
    // returns true for the bound action (:316-318).
    assert!(node.handle_key_press(&KeyEvent::key(KeyCode::Left)));
    assert_eq!(node.selected_index(), 0);
    assert_eq!(node.scroll_offset(), 0);
    assert_eq!(changes.try_recv(), Err(TryRecvError::Empty));
    assert_eq!(items.try_recv(), Err(TryRecvError::Empty));
    Ok(())
}

#[test]
fn focus_draws_focused_background_with_upstream_fallback() -> TestResult {
    // A background option and no focused background: the focused
    // background falls back to the background option (:105).
    let background = Rgba::from_rgb_u8(10, 20, 30);
    let (mut with_background, _changes, _items) =
        node_with(base_options().with_background_color(background));
    assert!(!with_background.is_focused());
    with_background.focus();
    assert!(with_background.is_focused());
    let cell = drawn_bg(&with_background, 25, 2)?;
    assert_eq!(cell, background);
    assert_ne!(cell, FOCUSED_DEFAULT_BG);

    // No background option: the focused background is `#1a1a1a` (:105).
    let (mut plain, _changes, _items) = node_with(base_options());
    plain.focus();
    assert!(plain.is_focused());
    assert_eq!(drawn_bg(&plain, 25, 2)?, FOCUSED_DEFAULT_BG);
    Ok(())
}

#[test]
fn hiding_a_focused_node_blurs_it() -> TestResult {
    let (mut node, _changes, _items) = node_with(base_options());
    node.focus();
    assert!(node.is_focused());

    // The visible setter returns early when the value does not change
    // (Renderable.ts:347), so focus stays.
    node.set_visible(true);
    assert!(node.is_focused());

    // A change while focused blurs (Renderable.ts:362-364).
    node.set_visible(false);
    assert!(!node.is_focused());
    assert!(!node.visible());

    // Showing it again does not focus it, so it draws unfocused: the
    // transparent default background leaves the cell unfilled.
    node.set_visible(true);
    assert!(!node.is_focused());
    assert_ne!(drawn_bg(&node, 25, 2)?, FOCUSED_DEFAULT_BG);
    Ok(())
}
