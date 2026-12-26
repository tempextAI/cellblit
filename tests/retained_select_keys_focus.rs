//! Behaviour tests for `SelectRenderable` keys and focus (
//! piece 4). Every expected value is traced by hand from upstream
//! `Select.ts` (`@opentui/core` 0.5.14): the default bindings (:28-37),
//! `handleKeyPress` (:338-362), the focus colors (:174, :201), and the base
//! `visible` setter and `focus` (`Renderable.ts:346-366`, :399-430).
//! Approved by the operator on 2026-10-21.
//!
//! Setup: a 20x6 node at (0, 0), entries A to E with descriptions a to e.
//! With descriptions each entry takes 2 rows, so entry B starts on row 2.
//! Glyph positions assume the default width method, one cell for each glyph
//! (lead ruling 12).

use std::error::Error;
use std::sync::mpsc::{self, Receiver};

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::color::Rgba;
use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::retained::{
    Renderable, RenderableOptions, SelectAction, SelectKeyBinding, SelectOption, SelectRenderable,
    SelectRenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// The background the buffer holds before the node draws.
const PRIOR: Rgba = Rgba::from_rgb_u8(9, 9, 9);
/// Upstream `focusedBackgroundColor` default, `#1a1a1a`.
const FOCUSED_BG: Rgba = Rgba::from_rgb_u8(26, 26, 26);
/// Upstream `focusedTextColor` default, `#FFFFFF`.
const FOCUSED_TEXT: Rgba = Rgba::from_rgb_u8(255, 255, 255);
/// Upstream `selectedBackgroundColor` default, `#334455`.
const SELECTED_BG: Rgba = Rgba::from_rgb_u8(51, 68, 85);
/// An unfocused name color unlike the focused default, so the switch shows.
const UNFOCUSED_TEXT: Rgba = Rgba::from_rgb_u8(10, 200, 10);

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::empty())
}

fn entries(names: &[&str]) -> Vec<SelectOption> {
    names
        .iter()
        .map(|name| SelectOption::new(*name, name.to_lowercase()))
        .collect()
}

/// Options for a 20x6 list at (0, 0) with entries A to E.
fn options(index: usize) -> SelectRenderableOptions {
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(20),
        height: Some(6),
        ..RenderableOptions::default()
    };
    SelectRenderableOptions::new()
        .with_renderable(renderable)
        .with_options(entries(&["A", "B", "C", "D", "E"]))
        .with_selected_index(index)
}

/// A list built from `options` whose selection changes go to the receiver.
fn with_changes(
    options: SelectRenderableOptions,
) -> (SelectRenderable, Receiver<(usize, Option<String>)>) {
    let (tx, rx) = mpsc::channel();
    let node = SelectRenderable::new(options.with_on_selection_changed(move |index, option| {
        let _ = tx.send((index, option.map(|o| o.name.clone())));
    }));
    (node, rx)
}

/// A list built from `options` whose chosen entries go to the receiver.
fn with_items(options: SelectRenderableOptions) -> (SelectRenderable, Receiver<(usize, String)>) {
    let (tx, rx) = mpsc::channel();
    let node = SelectRenderable::new(options.with_on_item_selected(move |index, option| {
        let _ = tx.send((index, option.name.clone()));
    }));
    (node, rx)
}

/// Draw `node` into a 20x6 buffer cleared to `PRIOR`.
fn draw(node: &SelectRenderable) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(20, 6);
    buffer.clear(PRIOR);
    node.render(&mut buffer, 0.0);
    buffer
}

fn glyph(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<CellContent, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.content)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn fg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.fg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

fn bg(buffer: &OptimizedBuffer, x: u32, y: u32) -> Result<Rgba, String> {
    buffer
        .get(x, y)
        .map(|cell| cell.bg)
        .ok_or_else(|| format!("cell ({x}, {y}) out of range"))
}

/// `down` runs `moveDown(1)` and returns `true` (:344-346), which reports
/// `(1, B)` (:298). `x` has no binding, so the call returns `false` and
/// nothing moves or reports (:361).
#[test]
fn bound_key_moves_and_reports_unbound_key_is_refused() -> TestResult {
    let (mut node, rx) = with_changes(options(0));
    assert!(node.handle_key_press(&key(KeyCode::Down)));
    assert_eq!(node.selected_index(), 1);
    assert_eq!(rx.try_recv()?, (1, Some("B".to_owned())));
    assert!(!node.handle_key_press(&key(KeyCode::Char('x'))));
    assert_eq!(node.selected_index(), 1);
    assert!(rx.try_recv().is_err(), "an unbound key reports nothing");
    Ok(())
}

/// `shift+down` runs `moveDown(fastScrollStep)` (:350-352). With 12 entries
/// and the default step 5, index 0 goes to 5; with step 2 it goes to 2, and
/// `shift+up` from 2 goes back to 0 (:347-349).
#[test]
fn shifted_arrows_move_by_the_fast_step() -> TestResult {
    let names = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L"];
    let (mut node, rx) = with_changes(SelectRenderableOptions::new().with_options(entries(&names)));
    let shift_down = KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT);
    assert!(node.handle_key_press(&shift_down));
    assert_eq!(node.selected_index(), 5);
    assert_eq!(rx.try_recv()?, (5, Some("F".to_owned())));
    node.set_selected_index_quiet(0);
    node.set_fast_scroll_step(2);
    assert!(node.handle_key_press(&shift_down));
    assert_eq!(node.selected_index(), 2);
    let shift_up = KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT);
    assert!(node.handle_key_press(&shift_up));
    assert_eq!(node.selected_index(), 0);
    Ok(())
}

/// `return` runs `selectCurrent()` and returns `true` (:353-355), which
/// reports the current index and entry (:301-306). On an empty list the
/// key still returns `true` and nothing is reported.
#[test]
fn enter_chooses_the_current_entry_and_is_taken_on_an_empty_list() -> TestResult {
    let (mut node, rx) = with_items(options(2));
    assert!(node.handle_key_press(&key(KeyCode::Enter)));
    assert_eq!(rx.try_recv()?, (2, "C".to_owned()));
    assert_eq!(node.selected_index(), 2);
    let (mut empty, empty_rx) = with_items(SelectRenderableOptions::new());
    assert!(empty.handle_key_press(&key(KeyCode::Enter)));
    assert!(
        empty_rx.try_recv().is_err(),
        "an empty list reports nothing"
    );
    assert_eq!(empty.selected_index(), 0);
    Ok(())
}

/// Unfocused, the transparent background leaves (5, 2) at the prior
/// background and `B` takes the text color. Focused, the node fills with
/// `focusedBackgroundColor` (:174) and `B` takes `focusedTextColor`
/// (:201-202); the selected row keeps its own fill (:195-197). A blur
/// returns to the unfocused colors.
#[test]
fn focus_switches_background_and_name_colors() -> TestResult {
    let mut node = SelectRenderable::new(options(0).with_text_color(UNFOCUSED_TEXT));
    let unfocused = draw(&node);
    assert_eq!(bg(&unfocused, 5, 2)?, PRIOR);
    assert_eq!(fg(&unfocused, 3, 2)?, UNFOCUSED_TEXT);
    node.focus();
    assert!(node.is_focused());
    let focused = draw(&node);
    assert_eq!(bg(&focused, 5, 2)?, FOCUSED_BG);
    assert_eq!(glyph(&focused, 3, 2)?, CellContent::Char('B'));
    assert_eq!(fg(&focused, 3, 2)?, FOCUSED_TEXT);
    assert_eq!(bg(&focused, 5, 0)?, SELECTED_BG);
    node.blur();
    assert!(!node.is_focused());
    assert_eq!(bg(&draw(&node), 5, 2)?, PRIOR);
    Ok(())
}

/// The base `visible` setter blurs on a change while focused
/// (`Renderable.ts:362-364`) and returns early when the value is the same
/// (:346). Keys do not check focus (:338-362), so an unfocused node still
/// moves.
#[test]
fn hiding_blurs_and_keys_work_without_focus() -> TestResult {
    let mut node = SelectRenderable::new(options(0));
    node.focus();
    assert!(node.is_focused());
    node.set_visible(true);
    assert!(node.is_focused(), "no change keeps focus");
    node.set_visible(false);
    assert!(!node.is_focused());
    assert!(!node.visible());
    assert!(node.handle_key_press(&key(KeyCode::Down)));
    assert_eq!(node.selected_index(), 1);
    Ok(())
}

/// A custom `x` binding merges over the defaults (:155-157): `x` chooses the
/// current entry, and the default `up` and `j` bindings still move.
#[test]
fn custom_binding_from_options_adds_to_the_defaults() -> TestResult {
    let bindings = vec![SelectKeyBinding::new("x", SelectAction::SelectCurrent)];
    let (mut node, rx) = with_items(options(2).with_key_bindings(bindings));
    assert!(node.handle_key_press(&key(KeyCode::Char('x'))));
    assert_eq!(rx.try_recv()?, (2, "C".to_owned()));
    assert!(node.handle_key_press(&key(KeyCode::Up)));
    assert_eq!(node.selected_index(), 1);
    assert!(node.handle_key_press(&key(KeyCode::Char('j'))));
    assert_eq!(node.selected_index(), 2);
    assert!(rx.try_recv().is_err(), "moves do not choose an entry");
    Ok(())
}
