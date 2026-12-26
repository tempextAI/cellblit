//! Behaviour tests for `SelectRenderable` navigation and scrolling
//!. Expected values are traced by hand from upstream
//! `Select.ts` in `@opentui/core` 0.5.14: navigation :269-315 and :526-534,
//! the options setter :254-259, the constructor index :116-117, and the
//! scroll rule :133-142 and :317-330.

use std::error::Error;
use std::sync::mpsc::{self, Receiver};

use cellblit::retained::{
    Renderable, RenderableOptions, SelectOption, SelectRenderable, SelectRenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// One reported event: the index and the entry name, if any.
type Report = (usize, Option<String>);

/// Entries named `A`, `B`, ... with descriptions `a`, `b`, ...
fn entries(count: u8) -> Vec<SelectOption> {
    (0..count)
        .map(|i| {
            let name = char::from(b'A' + i).to_string();
            let description = name.to_lowercase();
            SelectOption::new(name, description)
        })
        .collect()
}

/// A list with `count` entries, height `height`, first index `index` and
/// wrap `wrap`, with descriptions shown (two rows per entry). Returns the
/// node, the selection-change reports and the item reports.
fn list(
    count: u8,
    height: u32,
    index: usize,
    wrap: bool,
) -> (SelectRenderable, Receiver<Report>, Receiver<Report>) {
    let (change_tx, change_rx) = mpsc::channel();
    let (item_tx, item_rx) = mpsc::channel();
    let renderable = RenderableOptions {
        width: Some(20),
        height: Some(height),
        ..RenderableOptions::default()
    };
    let options = SelectRenderableOptions::new()
        .with_renderable(renderable)
        .with_options(entries(count))
        .with_selected_index(index)
        .with_wrap_selection(wrap)
        .with_on_selection_changed(move |index, option| {
            let _ = change_tx.send((index, option.map(|o| o.name.clone())));
        })
        .with_on_item_selected(move |index, option| {
            let _ = item_tx.send((index, Some(option.name.clone())));
        });
    (SelectRenderable::new(options), change_rx, item_rx)
}

fn report(index: usize, name: &str) -> Report {
    (index, Some(name.to_string()))
}

#[test]
fn move_down_reports_each_step_and_scrolls_to_keep_the_selection_centred() -> TestResult {
    let (mut select, changes, _items) = list(5, 6, 0, false);
    select.move_down(1);
    // 3 visible: offset max(0, min(1 - 1, 5 - 3)) = 0.
    assert_eq!(select.scroll_offset(), 0);
    select.move_down(1);
    select.move_down(1);
    assert_eq!(select.selected_index(), 3);
    // max(0, min(3 - 1, 5 - 3)) = 2.
    assert_eq!(select.scroll_offset(), 2);
    assert_eq!(changes.try_recv()?, report(1, "B"));
    assert_eq!(changes.try_recv()?, report(2, "C"));
    assert_eq!(changes.try_recv()?, report(3, "D"));
    assert!(changes.try_recv().is_err());
    Ok(())
}

#[test]
fn move_down_at_the_end_clamps_or_wraps_and_always_reports() -> TestResult {
    let (mut select, changes, _items) = list(5, 6, 4, false);
    assert_eq!(select.selected_index(), 4);
    select.move_down(1);
    assert_eq!(select.selected_index(), 4);
    assert_eq!(select.scroll_offset(), 2);
    assert_eq!(changes.try_recv()?, report(4, "E"));
    assert!(changes.try_recv().is_err());
    select.set_wrap_selection(true);
    assert!(select.wrap_selection());
    select.move_down(1);
    assert_eq!(select.selected_index(), 0);
    assert_eq!(select.scroll_offset(), 0);
    assert_eq!(changes.try_recv()?, report(0, "A"));
    Ok(())
}

#[test]
fn fast_steps_past_an_end_jump_to_the_far_end_or_clamp() -> TestResult {
    // 12 entries, height 24, two rows each: 12 visible, offset stays 0.
    let (mut clamp_down, changes, _items) = list(12, 24, 9, false);
    clamp_down.move_down(5);
    assert_eq!(clamp_down.selected_index(), 11);
    assert_eq!(changes.try_recv()?, report(11, "L"));
    let (mut wrap_down, _changes, _items) = list(12, 24, 9, true);
    wrap_down.move_down(5);
    assert_eq!(wrap_down.selected_index(), 0);
    let (mut clamp_up, _changes, _items) = list(12, 24, 2, false);
    clamp_up.move_up(5);
    assert_eq!(clamp_up.selected_index(), 0);
    let (mut wrap_up, changes, _items) = list(12, 24, 2, true);
    wrap_up.move_up(5);
    assert_eq!(wrap_up.selected_index(), 11);
    assert_eq!(changes.try_recv()?, report(11, "L"));
    assert_eq!(wrap_up.scroll_offset(), 0);
    Ok(())
}

#[test]
fn set_selected_index_reports_in_range_and_the_quiet_setter_clamps() -> TestResult {
    let (mut select, changes, _items) = list(5, 6, 2, false);
    select.set_selected_index(7);
    assert_eq!(select.selected_index(), 2);
    assert!(changes.try_recv().is_err());
    select.set_selected_index(2);
    assert_eq!(changes.try_recv()?, report(2, "C"));
    select.set_selected_index_quiet(9);
    assert_eq!(select.selected_index(), 4);
    // max(0, min(4 - 1, 5 - 3)) = 2.
    assert_eq!(select.scroll_offset(), 2);
    assert!(changes.try_recv().is_err());
    Ok(())
}

#[test]
fn select_current_reports_the_entry_and_nothing_on_an_empty_list() -> TestResult {
    let (mut select, changes, items) = list(5, 6, 1, false);
    select.select_current();
    assert_eq!(items.try_recv()?, report(1, "B"));
    assert!(items.try_recv().is_err());
    assert!(changes.try_recv().is_err());
    let (mut empty, _changes, items) = list(0, 6, 0, false);
    empty.select_current();
    assert!(items.try_recv().is_err());
    assert_eq!(empty.selected_option(), None);
    assert_eq!(empty.selected_index(), 0);
    Ok(())
}

#[test]
fn set_options_clamps_quietly_and_zero_height_shows_one_entry() -> TestResult {
    let (mut select, changes, _items) = list(5, 6, 4, false);
    select.set_options(entries(2));
    assert_eq!(select.selected_index(), 1);
    assert_eq!(select.options().len(), 2);
    assert_eq!(select.selected_option().map(|o| o.name.as_str()), Some("B"));
    // max(0, min(1 - 1, 2 - 3)) = 0.
    assert_eq!(select.scroll_offset(), 0);
    assert!(changes.try_recv().is_err());
    // Height 0: one visible entry, so the offset is the index:
    // max(0, min(3 - 0, 5 - 1)) = 3. Three visible would give 2.
    let (mut short, _changes, _items) = list(5, 0, 3, false);
    assert_eq!(short.scroll_offset(), 3);
    // A resize to 6 rows shows 3 entries again: max(0, min(3 - 1, 2)) = 2.
    short.set_height(Some(6));
    assert_eq!(short.scroll_offset(), 2);
    Ok(())
}
