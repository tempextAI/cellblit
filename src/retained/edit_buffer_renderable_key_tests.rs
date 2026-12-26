//! Behaviour tests for [`EditBufferRenderable::handle_key_press`] and the
//! stored key bindings, after `handleKeyPress`, the `keyBindings` and
//! `keyAliasMap` setters in `src/renderables/Textarea.ts`, and the submit
//! bindings in `src/renderables/Input.ts` of `anomalyco/opentui`.

use std::cell::Cell;
use std::error::Error;
use std::rc::Rc;

use super::*;
use crate::input::{KeyCode, KeyEvent, KeyModifiers};
use crate::retained::{
    InputOptions, KeyAliasMap, KeyBinding, RenderableOptions, TextareaAction, TextareaOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

fn sized(width: u32, height: u32) -> RenderableOptions {
    RenderableOptions {
        width: Some(width),
        height: Some(height),
        ..Default::default()
    }
}

fn textarea(text: &str) -> TextareaRenderable {
    TextareaRenderable::new(
        "area",
        sized(30, 4),
        TextareaOptions {
            common: InputOptions {
                value: text.into(),
                ..Default::default()
            },
            ..Default::default()
        },
    )
}

fn field(value: &str) -> InputRenderable {
    InputRenderable::new(
        "field",
        sized(30, 1),
        InputOptions {
            value: value.into(),
            ..Default::default()
        },
    )
}

/// A submit callback that adds one to the returned counter for each call.
fn counting_submit(editor: &mut dyn EditBufferRenderable) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0u32));
    let sink = Rc::clone(&count);
    editor.set_on_submit(Some(Box::new(move |_event: &SubmitEvent| {
        sink.set(sink.get() + 1);
    })));
    count
}

#[test]
fn left_moves_the_cursor_and_returns_true() -> TestResult {
    let mut area = textarea("hello");
    area.set_cursor_offset(3);
    let handled = area.handle_key_press(&KeyEvent::key(KeyCode::Left));
    assert!(handled);
    assert_eq!(area.cursor_offset(), 2);
    assert_eq!(area.plain_text(), "hello");
    Ok(())
}

#[test]
fn shift_right_selects_one_character() -> TestResult {
    let mut area = textarea("hello");
    area.set_cursor_offset(1);
    let handled = area.handle_key_press(&KeyEvent::new(KeyCode::Right, KeyModifiers::SHIFT));
    assert!(handled);
    assert_eq!(area.selected_text().as_deref(), Some("e"));
    assert_eq!(area.cursor_offset(), 2);
    Ok(())
}

#[test]
fn ctrl_a_goes_to_the_logical_line_start() -> TestResult {
    let mut area = textarea("ab\ncdef");
    area.set_cursor_offset(6);
    let handled = area.handle_key_press(&KeyEvent::with_ctrl(KeyCode::Char('a')));
    assert!(handled);
    assert_eq!(area.cursor_offset(), 3);
    assert_eq!(area.plain_text(), "ab\ncdef");
    Ok(())
}

#[test]
fn alt_enter_submits_and_enter_inserts_a_line_break() -> TestResult {
    let mut area = textarea("ab");
    let count = counting_submit(&mut area);
    area.set_cursor_offset(2);
    let submitted = area.handle_key_press(&KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    assert!(submitted);
    assert_eq!(count.get(), 1);
    assert_eq!(area.plain_text(), "ab");
    let broke = area.handle_key_press(&KeyEvent::key(KeyCode::Enter));
    assert!(broke);
    assert_eq!(area.plain_text(), "ab\n");
    assert_eq!(count.get(), 1);
    Ok(())
}

#[test]
fn printable_char_and_space_are_inserted() -> TestResult {
    let mut area = textarea("ab");
    area.set_cursor_offset(2);
    let typed = area.handle_key_press(&KeyEvent::char('x'));
    assert!(typed);
    let spaced = area.handle_key_press(&KeyEvent::char(' '));
    assert!(spaced);
    assert_eq!(area.plain_text(), "abx ");
    assert_eq!(area.cursor_offset(), 4);
    Ok(())
}

#[test]
fn unbound_ctrl_q_returns_false_and_changes_nothing() -> TestResult {
    let mut area = textarea("abc");
    area.set_cursor_offset(1);
    let handled = area.handle_key_press(&KeyEvent::with_ctrl(KeyCode::Char('q')));
    assert!(!handled);
    assert_eq!(area.plain_text(), "abc");
    assert_eq!(area.cursor_offset(), 1);
    assert_eq!(area.selected_text(), None);
    Ok(())
}

#[test]
fn suspend_skips_bindings_but_keeps_printable_input() -> TestResult {
    let mut area = textarea("abc");
    area.set_cursor_offset(2);
    area.set_traits(EditorTraits::new().with_suspend(true));
    let moved = area.handle_key_press(&KeyEvent::key(KeyCode::Left));
    assert!(!moved);
    assert_eq!(area.cursor_offset(), 2);
    let typed = area.handle_key_press(&KeyEvent::char('x'));
    assert!(typed);
    assert_eq!(area.plain_text(), "abxc");
    Ok(())
}

#[test]
fn input_enter_submits_without_a_line_break() -> TestResult {
    let mut input = field("ab");
    input.set_cursor_offset(2);
    let handled = input.handle_key_press(&KeyEvent::key(KeyCode::Enter));
    assert!(handled);
    assert_eq!(input.plain_text(), "ab");
    assert_eq!(input.cursor_offset(), 2);
    let typed = input.handle_key_press(&KeyEvent::char('z'));
    assert!(typed);
    assert_eq!(input.plain_text(), "abz");
    Ok(())
}

#[test]
fn custom_binding_overrides_a_default_and_keeps_the_rest() -> TestResult {
    let mut area = textarea("ab\ncdef");
    let custom = vec![KeyBinding::new("a", TextareaAction::BufferEnd).with_ctrl(true)];
    area.set_key_bindings(custom.clone());
    assert_eq!(area.key_bindings(), custom.as_slice());
    area.set_cursor_offset(1);
    let jumped = area.handle_key_press(&KeyEvent::with_ctrl(KeyCode::Char('a')));
    assert!(jumped);
    assert_eq!(area.cursor_offset(), 7);
    let moved = area.handle_key_press(&KeyEvent::key(KeyCode::Left));
    assert!(moved);
    assert_eq!(area.cursor_offset(), 6);
    Ok(())
}

#[test]
fn custom_alias_lets_a_key_reach_a_binding() -> TestResult {
    let mut area = textarea("abcd");
    area.set_cursor_offset(3);
    let jump = KeyBinding::new("jump", TextareaAction::BufferHome);
    area.set_key_bindings(vec![jump]);
    let before = area.handle_key_press(&KeyEvent::key(KeyCode::F(5)));
    assert!(!before);
    assert_eq!(area.cursor_offset(), 3);
    let aliases: KeyAliasMap = std::iter::once(("jump".to_owned(), "f5".to_owned())).collect();
    area.set_key_alias_map(aliases.clone());
    assert_eq!(area.key_alias_map(), &aliases);
    let after = area.handle_key_press(&KeyEvent::key(KeyCode::F(5)));
    assert!(after);
    assert_eq!(area.cursor_offset(), 0);
    Ok(())
}

#[test]
fn input_keeps_enter_submit_after_custom_bindings() -> TestResult {
    let mut input = field("abc");
    input.set_cursor_offset(3);
    let custom = vec![KeyBinding::new("a", TextareaAction::BufferHome).with_ctrl(true)];
    input.set_key_bindings(custom.clone());
    assert_eq!(input.key_bindings(), custom.as_slice());
    let home = input.handle_key_press(&KeyEvent::with_ctrl(KeyCode::Char('a')));
    assert!(home);
    assert_eq!(input.cursor_offset(), 0);
    let submitted = input.handle_key_press(&KeyEvent::key(KeyCode::Enter));
    assert!(submitted);
    assert_eq!(input.plain_text(), "abc");
    Ok(())
}

#[test]
fn capture_restricts_capturable_key_groups_and_honors_suspend() -> TestResult {
    let mut input = field("hello");
    input.set_cursor_offset(3);

    // Capture only Submit: Enter submits, while Navigate/Escape/Tab are left to the outer keymap.
    input.set_traits(EditorTraits::new().with_capture([EditorCapture::Submit]));
    assert!(
        input.handle_key_press(&KeyEvent::key(KeyCode::Enter)),
        "captured Submit group must run submit"
    );
    assert!(
        !input.handle_key_press(&KeyEvent::key(KeyCode::Left)),
        "uncaptured Navigate group must return false"
    );
    assert_eq!(input.cursor_offset(), 3);
    assert!(
        !input.handle_key_press(&KeyEvent::key(KeyCode::Esc)),
        "uncaptured Escape group must return false"
    );
    assert!(
        !input.handle_key_press(&KeyEvent::key(KeyCode::Tab)),
        "uncaptured Tab group must return false"
    );
    // Non-capturable editing keys (Backspace, printable text) still work when not suspended.
    assert!(
        input.handle_key_press(&KeyEvent::key(KeyCode::Backspace)),
        "ordinary edit keys remain active outside capture groups"
    );
    assert_eq!(input.plain_text(), "helo");

    // Capturing Escape and Tab consumes them; suspending overrides capture.
    input.set_traits(EditorTraits::new().with_capture([EditorCapture::Escape, EditorCapture::Tab]));
    assert!(
        input.handle_key_press(&KeyEvent::key(KeyCode::Esc)),
        "captured Escape must return true"
    );
    assert!(
        input.handle_key_press(&KeyEvent::key(KeyCode::Tab)),
        "captured Tab must return true"
    );
    assert!(
        !input.handle_key_press(&KeyEvent::key(KeyCode::Enter)),
        "uncaptured Submit must return false"
    );

    // Negative control: suspend=true blocks captured Escape and edit bindings like Backspace,
    // while keeping printable text insertion.
    let suspended_traits = EditorTraits::new()
        .with_capture([EditorCapture::Escape, EditorCapture::Submit])
        .with_suspend(true);
    assert!(suspended_traits.is_suspended());
    input.set_traits(suspended_traits);
    assert!(
        !input.handle_key_press(&KeyEvent::key(KeyCode::Esc)),
        "suspend must block captured Escape"
    );
    assert!(
        !input.handle_key_press(&KeyEvent::key(KeyCode::Backspace)),
        "suspend must block Backspace edit binding"
    );
    assert_eq!(input.plain_text(), "helo");
    assert!(
        input.handle_key_press(&KeyEvent::char('!')),
        "suspend still allows printable text insertion"
    );
    assert_eq!(input.plain_text(), "he!lo");

    // Empty capture list Some([]) rejects all four capturable groups.
    let mut area = textarea("abcd");
    area.set_cursor_offset(2);
    area.set_traits(EditorTraits::new().with_capture([]));
    assert!(!area.handle_key_press(&KeyEvent::key(KeyCode::Left)));
    assert!(!area.handle_key_press(&KeyEvent::key(KeyCode::Esc)));
    assert!(!area.handle_key_press(&KeyEvent::key(KeyCode::Tab)));
    assert!(!area.handle_key_press(&KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
    assert_eq!(area.cursor_offset(), 2);
    Ok(())
}
