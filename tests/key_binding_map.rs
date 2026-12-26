//! Behaviour of the key alias table, binding merge and lookup, and the default
//! textarea bindings ( pieces 3 and 4). Expected values are
//! literals copied from upstream `src/lib/keybinding.internal.ts` and
//! `src/renderables/Textarea.ts` of `anomalyco/opentui`.

use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::retained::key_binding_map::{
    KeyAliasMap, build_key_bindings_map, default_key_aliases, default_textarea_key_bindings,
    key_binding_action, key_binding_to_string, matches_key_binding, merge_key_aliases,
    merge_key_bindings,
};
use cellblit::retained::{KeyBinding, TextareaAction};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn action(name: &str) -> Result<TextareaAction, Box<dyn std::error::Error>> {
    Ok(TextareaAction::from_name(name).ok_or("unknown action name")?)
}

/// The action name the default textarea bindings give `event`, or `None`.
fn default_action(event: &KeyEvent) -> Option<&'static str> {
    let map = build_key_bindings_map(&default_textarea_key_bindings(), None);
    key_binding_action(&map, event).map(TextareaAction::as_str)
}

#[test]
fn default_key_aliases_hold_upstream_entries() -> TestResult {
    let aliases = default_key_aliases();
    assert_eq!(aliases.len(), 30);
    assert_eq!(aliases.get("enter").ok_or("no enter alias")?, "return");
    assert_eq!(aliases.get("esc").ok_or("no esc alias")?, "escape");
    assert_eq!(aliases.get("kpenter").ok_or("no kpenter alias")?, "enter");
    assert_eq!(aliases.get("kp5").ok_or("no kp5 alias")?, "5");
    assert_eq!(
        aliases.get("kpdelete").ok_or("no kpdelete alias")?,
        "delete"
    );
    assert_eq!(aliases.get("return"), None);
    Ok(())
}

#[test]
fn merge_key_aliases_lets_custom_entries_win() -> TestResult {
    let mut custom = KeyAliasMap::new();
    custom.insert("esc".to_owned(), "cancel".to_owned());
    custom.insert("ret".to_owned(), "return".to_owned());
    let merged = merge_key_aliases(&default_key_aliases(), &custom);
    assert_eq!(merged.len(), 31);
    assert_eq!(merged.get("esc").ok_or("no esc alias")?, "cancel");
    assert_eq!(merged.get("ret").ok_or("no ret alias")?, "return");
    assert_eq!(merged.get("enter").ok_or("no enter alias")?, "return");
    Ok(())
}

#[test]
fn merge_key_bindings_replaces_in_place_and_appends_new() -> TestResult {
    let defaults = vec![
        KeyBinding::new("left", action("move-left")?),
        KeyBinding::new("a", action("line-home")?).with_ctrl(true),
        KeyBinding::new("right", action("move-right")?),
    ];
    let custom = vec![
        KeyBinding::new("x", action("undo")?).with_super(true),
        KeyBinding::new("a", action("select-all")?).with_ctrl(true),
    ];
    let merged = merge_key_bindings(&defaults, &custom);
    let keys: Vec<String> = merged.iter().map(KeyBinding::key).collect();
    assert_eq!(
        keys,
        ["left:0:0:0:0", "a:1:0:0:0", "right:0:0:0:0", "x:0:0:0:1"]
    );
    let second = merged.get(1).ok_or("no second binding")?;
    assert_eq!(second.action().as_str(), "select-all");
    let last = merged.get(3).ok_or("no fourth binding")?;
    assert_eq!(last.action().as_str(), "undo");
    Ok(())
}

#[test]
fn built_map_adds_one_way_alias_entries() -> TestResult {
    let bindings = vec![
        KeyBinding::new("kpenter", action("submit")?),
        KeyBinding::new("esc", action("undo")?).with_ctrl(true),
    ];
    let map = build_key_bindings_map(&bindings, Some(&default_key_aliases()));
    assert_eq!(map.len(), 4);
    assert!(!map.is_empty());
    assert_eq!(
        map.get("kpenter:0:0:0:0").map(TextareaAction::as_str),
        Some("submit")
    );
    assert_eq!(
        map.get("enter:0:0:0:0").map(TextareaAction::as_str),
        Some("submit")
    );
    assert_eq!(
        map.get("escape:1:0:0:0").map(TextareaAction::as_str),
        Some("undo")
    );

    let return_only = vec![KeyBinding::new("return", action("newline")?)];
    let map = build_key_bindings_map(&return_only, Some(&default_key_aliases()));
    assert_eq!(map.len(), 1);
    assert_eq!(map.get("enter:0:0:0:0"), None);
    assert_eq!(
        map.get("return:0:0:0:0").map(TextareaAction::as_str),
        Some("newline")
    );
    Ok(())
}

#[test]
fn built_map_without_aliases_holds_only_identities() -> TestResult {
    let bindings = vec![KeyBinding::new("kpenter", action("submit")?)];
    let map = build_key_bindings_map(&bindings, None);
    assert_eq!(map.len(), 1);
    assert_eq!(map.get("enter:0:0:0:0"), None);
    assert_eq!(
        map.get("kpenter:0:0:0:0").map(TextareaAction::as_str),
        Some("submit")
    );
    Ok(())
}

#[test]
fn default_bindings_answer_plain_and_ctrl_keys() -> TestResult {
    let left = KeyEvent::key(KeyCode::Left);
    assert_eq!(default_action(&left), Some("move-left"));
    let shift_left = KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT);
    assert_eq!(default_action(&shift_left), Some("select-left"));
    let ctrl_a = KeyEvent::with_ctrl(KeyCode::Char('a'));
    assert_eq!(default_action(&ctrl_a), Some("line-home"));
    let enter = KeyEvent::key(KeyCode::Enter);
    assert_eq!(default_action(&enter), Some("newline"));
    let unbound = KeyEvent::new(KeyCode::F(5), KeyModifiers::CTRL);
    assert_eq!(default_action(&unbound), None);
    assert_eq!(action("newline")?.as_str(), "newline");
    Ok(())
}

#[test]
fn alt_sets_meta_for_lookup() -> TestResult {
    let alt_f = KeyEvent::with_alt(KeyCode::Char('f'));
    assert_eq!(default_action(&alt_f), Some("word-forward"));
    let alt_b = KeyEvent::with_alt(KeyCode::Char('b'));
    assert_eq!(default_action(&alt_b), Some("word-backward"));
    let alt_left = KeyEvent::new(KeyCode::Left, KeyModifiers::ALT);
    assert_eq!(default_action(&alt_left), Some("word-backward"));
    let alt_enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT);
    assert_eq!(default_action(&alt_enter), Some("submit"));
    Ok(())
}

#[test]
fn meta_and_super_keys_reach_their_bindings() -> TestResult {
    let meta_f = KeyEvent::new(KeyCode::Char('f'), KeyModifiers::META);
    assert_eq!(default_action(&meta_f), Some("word-forward"));
    let super_z = KeyEvent::new(KeyCode::Char('z'), KeyModifiers::SUPER);
    assert_eq!(default_action(&super_z), Some("undo"));
    let super_shift_z = KeyEvent::new(
        KeyCode::Char('z'),
        KeyModifiers::SUPER | KeyModifiers::SHIFT,
    );
    assert_eq!(default_action(&super_shift_z), Some("redo"));
    let super_upper_z = KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::SUPER);
    assert_eq!(default_action(&super_upper_z), Some("redo"));
    Ok(())
}

#[test]
fn matches_key_binding_compares_identity() -> TestResult {
    let ctrl_shift_y = KeyBinding::new("y", action("redo")?)
        .with_ctrl(true)
        .with_shift(true);
    let upper_y = KeyEvent::new(KeyCode::Char('Y'), KeyModifiers::CTRL);
    assert!(matches_key_binding(&upper_y, &ctrl_shift_y));
    let lower_y = KeyEvent::with_ctrl(KeyCode::Char('y'));
    assert!(!matches_key_binding(&lower_y, &ctrl_shift_y));
    let meta_d = KeyBinding::new("d", action("delete-word-forward")?).with_meta(true);
    assert!(matches_key_binding(
        &KeyEvent::with_alt(KeyCode::Char('d')),
        &meta_d
    ));
    assert!(!matches_key_binding(&KeyEvent::char('d'), &meta_d));
    Ok(())
}

#[test]
fn key_binding_to_string_orders_modifiers() -> TestResult {
    let ctrl_shift_y = KeyBinding::new("y", action("redo")?)
        .with_ctrl(true)
        .with_shift(true);
    assert_eq!(key_binding_to_string(&ctrl_shift_y), "ctrl+shift+y");
    let escape = KeyBinding::new("escape", action("undo")?);
    assert_eq!(key_binding_to_string(&escape), "escape");
    let super_s = KeyBinding::new("s", action("select-all")?).with_super(true);
    assert_eq!(key_binding_to_string(&super_s), "super+s");
    let all = KeyBinding::new("x", action("undo")?)
        .with_super(true)
        .with_meta(true)
        .with_shift(true)
        .with_ctrl(true);
    assert_eq!(key_binding_to_string(&all), "ctrl+shift+meta+super+x");
    Ok(())
}

#[test]
fn default_textarea_bindings_match_upstream_list() -> TestResult {
    let bindings = default_textarea_key_bindings();
    assert_eq!(bindings.len(), 65);
    let first = bindings.first().ok_or("no first binding")?;
    assert_eq!(first.key(), "left:0:0:0:0");
    assert_eq!(first.action().as_str(), "move-left");
    let last = bindings.last().ok_or("no last binding")?;
    assert_eq!(last.key(), "a:0:0:0:1");
    assert_eq!(last.action().as_str(), "select-all");
    let fortieth = bindings.get(39).ok_or("no fortieth binding")?;
    assert_eq!(fortieth.key(), "kpenter:0:0:1:0");
    assert_eq!(fortieth.action().as_str(), "submit");
    Ok(())
}
