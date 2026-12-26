//! Behaviour of the generic action key bindings: merge,
//! the lookup table with key aliases, and event lookup. Expected values are
//! traced by hand from upstream `src/lib/keybinding.internal.ts` of
//! `anomalyco/opentui` (`mergeKeyBindings`, `buildKeyBindingsMap`,
//! `getKeyBindingAction`) and the event flag rules of
//! `src/retained/key_binding_map.rs`. The action type is local to this file.

use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::retained::{
    ActionKeyBinding, action_key_binding_lookup, build_action_key_bindings_map,
    default_key_aliases, merge_action_key_bindings,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// A small action set that stands for a control's actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TestAction {
    X,
    Y,
    Z,
}

#[test]
fn merge_replaces_in_place_and_appends_new_identity() -> TestResult {
    let defaults = vec![
        ActionKeyBinding::new("up", TestAction::X),
        ActionKeyBinding::new("k", TestAction::X),
    ];
    let custom = vec![
        ActionKeyBinding::new("up", TestAction::Y),
        ActionKeyBinding::new("down", TestAction::Z),
    ];
    let merged = merge_action_key_bindings(&defaults, &custom);
    assert_eq!(merged.len(), 3);
    let first = merged.first().ok_or("no first binding")?;
    assert_eq!(first.name(), "up");
    assert_eq!(first.action(), TestAction::Y);
    let second = merged.get(1).ok_or("no second binding")?;
    assert_eq!(second.name(), "k");
    assert_eq!(second.action(), TestAction::X);
    let third = merged.get(2).ok_or("no third binding")?;
    assert_eq!(third.key(), "down:0:0:0:0");
    assert_eq!(third.action(), TestAction::Z);
    Ok(())
}

#[test]
fn alias_entry_overwrites_plain_entry_of_the_aliased_name() -> TestResult {
    // Plain pass: return:0:0:0:0 -> X, enter:0:0:0:0 -> Y. Alias pass: the
    // default alias table maps `enter` to `return`, so return:0:0:0:0 -> Y.
    // `return` has no alias, so no other entry is added.
    let bindings = vec![
        ActionKeyBinding::new("return", TestAction::X),
        ActionKeyBinding::new("enter", TestAction::Y),
    ];
    let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::empty());
    let map = build_action_key_bindings_map(&bindings, Some(&default_key_aliases()));
    assert_eq!(action_key_binding_lookup(&map, &enter), Some(TestAction::Y));
    assert_eq!(map.len(), 2);
    assert_eq!(map.get("return:0:0:0:0"), Some(TestAction::Y));
    assert_eq!(map.get("enter:0:0:0:0"), Some(TestAction::Y));

    let plain = build_action_key_bindings_map(&bindings, None);
    assert_eq!(
        action_key_binding_lookup(&plain, &enter),
        Some(TestAction::X)
    );
    assert!(!plain.is_empty());
    Ok(())
}

#[test]
fn shift_binding_answers_only_shift() -> TestResult {
    let bindings = vec![ActionKeyBinding::new("up", TestAction::Z).with_shift(true)];
    let map = build_action_key_bindings_map(&bindings, Some(&default_key_aliases()));
    let shift_up = KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT);
    assert_eq!(
        action_key_binding_lookup(&map, &shift_up),
        Some(TestAction::Z)
    );
    let up = KeyEvent::new(KeyCode::Up, KeyModifiers::empty());
    assert_eq!(action_key_binding_lookup(&map, &up), None);
    let ctrl_up = KeyEvent::new(KeyCode::Up, KeyModifiers::CTRL);
    assert_eq!(action_key_binding_lookup(&map, &ctrl_up), None);
    Ok(())
}

#[test]
fn lowercase_binding_does_not_answer_uppercase_char() -> TestResult {
    let bindings = vec![ActionKeyBinding::new("k", TestAction::X)];
    let map = build_action_key_bindings_map(&bindings, Some(&default_key_aliases()));
    let lower = KeyEvent::new(KeyCode::Char('k'), KeyModifiers::empty());
    assert_eq!(action_key_binding_lookup(&map, &lower), Some(TestAction::X));
    // `K` is named `k` with the shift flag, so its identity is k:0:1:0:0.
    let upper = KeyEvent::new(KeyCode::Char('K'), KeyModifiers::empty());
    assert_eq!(action_key_binding_lookup(&map, &upper), None);
    let shift_lower = KeyEvent::new(KeyCode::Char('k'), KeyModifiers::SHIFT);
    assert_eq!(action_key_binding_lookup(&map, &shift_lower), None);
    Ok(())
}
