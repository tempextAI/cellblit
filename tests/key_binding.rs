//! Behaviour of the textarea action names and key binding identity
//!. Expected values are literals copied from upstream
//! `Textarea.ts` (`TextareaAction`) and `keybinding.internal.ts`
//! (`getKeyBindingKey`).

use cellblit::retained::{KeyBinding, TextareaAction};

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// Upstream `TextareaAction` names, in upstream order.
const UPSTREAM_NAMES: [&str; 36] = [
    "move-left",
    "move-right",
    "move-up",
    "move-down",
    "select-left",
    "select-right",
    "select-up",
    "select-down",
    "line-home",
    "line-end",
    "select-line-home",
    "select-line-end",
    "visual-line-home",
    "visual-line-end",
    "select-visual-line-home",
    "select-visual-line-end",
    "buffer-home",
    "buffer-end",
    "select-buffer-home",
    "select-buffer-end",
    "delete-line",
    "delete-to-line-end",
    "delete-to-line-start",
    "backspace",
    "delete",
    "newline",
    "undo",
    "redo",
    "word-forward",
    "word-backward",
    "select-word-forward",
    "select-word-backward",
    "delete-word-forward",
    "delete-word-backward",
    "select-all",
    "submit",
];

#[test]
fn every_upstream_action_name_round_trips() -> TestResult {
    let mut seen = Vec::with_capacity(UPSTREAM_NAMES.len());
    for name in UPSTREAM_NAMES {
        let action = TextareaAction::from_name(name)
            .ok_or_else(|| format!("from_name({name:?}) returned None"))?;
        assert_eq!(action.as_str(), name, "as_str for {name:?}");
        assert_eq!(action.to_string(), name, "Display for {name:?}");
        assert!(
            !seen.contains(&action),
            "{name:?} maps to a duplicate variant"
        );
        seen.push(action);
    }
    assert_eq!(seen.len(), 36);
    Ok(())
}

#[test]
fn named_actions_map_to_expected_variants() -> TestResult {
    let submit = TextareaAction::from_name("submit").ok_or("submit missing")?;
    assert_eq!(submit, TextareaAction::Submit);
    let line = TextareaAction::from_name("select-visual-line-end").ok_or("missing")?;
    assert_eq!(line, TextareaAction::SelectVisualLineEnd);
    let back = TextareaAction::from_name("delete-word-backward").ok_or("missing")?;
    assert_eq!(back, TextareaAction::DeleteWordBackward);
    Ok(())
}

#[test]
fn unknown_and_wrong_case_names_are_rejected() -> TestResult {
    assert_eq!(TextareaAction::from_name("move-sideways"), None);
    assert_eq!(TextareaAction::from_name("Move-Left"), None);
    assert_eq!(TextareaAction::from_name("SUBMIT"), None);
    assert_eq!(TextareaAction::from_name("move_left"), None);
    assert_eq!(TextareaAction::from_name(""), None);
    let known = TextareaAction::from_name("delete").ok_or("delete missing")?;
    assert_eq!(known, TextareaAction::Delete);
    Ok(())
}

#[test]
fn key_identity_has_upstream_shape() -> TestResult {
    let action = TextareaAction::from_name("line-home").ok_or("line-home missing")?;
    let none = KeyBinding::new("left", TextareaAction::MoveLeft);
    assert_eq!(none.key(), "left:0:0:0:0");
    let ctrl = KeyBinding::new("a", action).with_ctrl(true);
    assert_eq!(ctrl.key(), "a:1:0:0:0");
    let shift = KeyBinding::new("home", TextareaAction::SelectBufferHome).with_shift(true);
    assert_eq!(shift.key(), "home:0:1:0:0");
    let meta = KeyBinding::new("return", TextareaAction::Submit).with_meta(true);
    assert_eq!(meta.key(), "return:0:0:1:0");
    let sup = KeyBinding::new("z", TextareaAction::Undo).with_super(true);
    assert_eq!(sup.key(), "z:0:0:0:1");
    let all = KeyBinding::new("e", TextareaAction::SelectVisualLineEnd)
        .with_ctrl(true)
        .with_shift(true)
        .with_meta(true)
        .with_super(true);
    assert_eq!(all.key(), "e:1:1:1:1");
    let cleared = KeyBinding::new("d", TextareaAction::DeleteLine)
        .with_ctrl(true)
        .with_shift(true)
        .with_ctrl(false);
    assert_eq!(cleared.key(), "d:0:1:0:0");
    Ok(())
}

#[test]
fn builders_keep_name_and_action() -> TestResult {
    let action = TextareaAction::from_name("delete-line").ok_or("delete-line missing")?;
    let binding = KeyBinding::new("d", action)
        .with_ctrl(true)
        .with_shift(true)
        .with_meta(true)
        .with_super(true);
    assert_eq!(binding.name(), "d");
    assert_eq!(binding.action(), TextareaAction::DeleteLine);
    assert!(binding.ctrl());
    assert!(binding.shift());
    assert!(binding.meta());
    assert!(binding.super_key());

    let plain = KeyBinding::new(String::from("kpenter"), TextareaAction::Newline);
    assert_eq!(plain.name(), "kpenter");
    assert_eq!(plain.action(), TextareaAction::Newline);
    assert!(!plain.ctrl());
    assert!(!plain.shift());
    assert!(!plain.meta());
    assert!(!plain.super_key());
    Ok(())
}
