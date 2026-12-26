//! Behaviour of the select and tab-select actions and default key bindings
//!. Expected values are traced by hand from upstream
//! `anomalyco/opentui` (core) `src/renderables/Select.ts` lines 24-37 and
//! `src/renderables/TabSelect.ts` lines 23-34, with the event flag rules of
//! `src/retained/key_binding_map.rs`. Each map is built with
//! `default_key_aliases()`, as upstream builds it with `defaultKeyAliases`.

use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::retained::{
    SelectAction, TabSelectAction, action_key_binding_lookup, build_action_key_bindings_map,
    default_key_aliases, default_select_key_bindings, default_tab_select_key_bindings,
};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

#[test]
fn select_defaults_answer_arrows_vim_keys_and_return() -> TestResult {
    let aliases = default_key_aliases();
    let map = build_action_key_bindings_map(&default_select_key_bindings(), Some(&aliases));
    let none = KeyModifiers::empty();
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Up, none)),
        Some(SelectAction::MoveUp)
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Char('j'), none)),
        Some(SelectAction::MoveDown)
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Up, KeyModifiers::SHIFT)),
        Some(SelectAction::MoveUpFast)
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Down, KeyModifiers::SHIFT)),
        Some(SelectAction::MoveDownFast)
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Enter, none)),
        Some(SelectAction::SelectCurrent)
    );
    Ok(())
}

#[test]
fn select_defaults_skip_shifted_k_and_ctrl_up_and_keep_upstream_order() -> TestResult {
    let bindings = default_select_key_bindings();
    let aliases = default_key_aliases();
    let map = build_action_key_bindings_map(&bindings, Some(&aliases));
    // `Char('K')` is named `k` with the shift flag (k:0:1:0:0); no default
    // binds it. Ctrl+Up is up:1:0:0:0; no default binds it either.
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Char('K'), KeyModifiers::empty())),
        None
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Up, KeyModifiers::CTRL)),
        None
    );
    assert_eq!(bindings.len(), 9);
    let listed: Vec<(String, SelectAction)> = bindings
        .iter()
        .map(|binding| (binding.key(), binding.action()))
        .collect();
    let expected: Vec<(String, SelectAction)> = [
        ("up:0:0:0:0", SelectAction::MoveUp),
        ("k:0:0:0:0", SelectAction::MoveUp),
        ("down:0:0:0:0", SelectAction::MoveDown),
        ("j:0:0:0:0", SelectAction::MoveDown),
        ("up:0:1:0:0", SelectAction::MoveUpFast),
        ("down:0:1:0:0", SelectAction::MoveDownFast),
        ("return:0:0:0:0", SelectAction::SelectCurrent),
        ("kpenter:0:0:0:0", SelectAction::SelectCurrent),
        ("linefeed:0:0:0:0", SelectAction::SelectCurrent),
    ]
    .iter()
    .map(|(identity, action)| ((*identity).to_owned(), *action))
    .collect();
    assert_eq!(listed, expected);
    let fast_up = bindings.get(4).ok_or("no fifth binding")?;
    assert!(fast_up.shift());
    Ok(())
}

#[test]
fn tab_select_defaults_answer_brackets_and_not_up() -> TestResult {
    let bindings = default_tab_select_key_bindings();
    let aliases = default_key_aliases();
    let map = build_action_key_bindings_map(&bindings, Some(&aliases));
    let none = KeyModifiers::empty();
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Char('['), none)),
        Some(TabSelectAction::MoveLeft)
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Char(']'), none)),
        Some(TabSelectAction::MoveRight)
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Up, none)),
        None
    );
    assert_eq!(
        action_key_binding_lookup(&map, &key(KeyCode::Enter, none)),
        Some(TabSelectAction::SelectCurrent)
    );
    assert_eq!(bindings.len(), 7);
    let listed: Vec<(String, TabSelectAction)> = bindings
        .iter()
        .map(|binding| (binding.key(), binding.action()))
        .collect();
    let expected: Vec<(String, TabSelectAction)> = [
        ("left:0:0:0:0", TabSelectAction::MoveLeft),
        ("[:0:0:0:0", TabSelectAction::MoveLeft),
        ("right:0:0:0:0", TabSelectAction::MoveRight),
        ("]:0:0:0:0", TabSelectAction::MoveRight),
        ("return:0:0:0:0", TabSelectAction::SelectCurrent),
        ("kpenter:0:0:0:0", TabSelectAction::SelectCurrent),
        ("linefeed:0:0:0:0", TabSelectAction::SelectCurrent),
    ]
    .iter()
    .map(|(identity, action)| ((*identity).to_owned(), *action))
    .collect();
    assert_eq!(listed, expected);
    Ok(())
}

#[test]
fn action_names_follow_upstream_strings_exactly() -> TestResult {
    assert_eq!(SelectAction::MoveDownFast.as_str(), "move-down-fast");
    assert_eq!(
        TabSelectAction::from_name("move-left"),
        Some(TabSelectAction::MoveLeft)
    );
    assert_eq!(TabSelectAction::from_name("Move-Left"), None);
    assert_eq!(
        SelectAction::from_name("select-current"),
        Some(SelectAction::SelectCurrent)
    );
    assert_eq!(TabSelectAction::MoveRight.to_string(), "move-right");
    let name = SelectAction::MoveUpFast.as_str();
    assert_eq!(
        SelectAction::from_name(name),
        Some(SelectAction::MoveUpFast)
    );
    Ok(())
}
