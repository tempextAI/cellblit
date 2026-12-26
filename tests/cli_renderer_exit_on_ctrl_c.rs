//! Exit on Ctrl+C in the retained renderer (`CliRendererConfig::exit_on_ctrl_c`).
//!
//! Each test drives a headless `CliRenderer` through `feed_input`; no terminal
//! is involved. Upstream: a Ctrl+C key press destroys the renderer after the
//! key listeners have run.

use std::cell::RefCell;
use std::rc::Rc;

use cellblit::input::{KeyCode, KeyEvent};
use cellblit::retained::{CliRenderer, CliRendererConfig, KeyInput};

/// A headless renderer and the log of every key its listener saw.
fn renderer_with_log(exit_on_ctrl_c: Option<bool>) -> (CliRenderer, Rc<RefCell<Vec<KeyEvent>>>) {
    let mut config = CliRendererConfig {
        width: 10,
        height: 2,
        ..CliRendererConfig::default()
    };
    if let Some(value) = exit_on_ctrl_c {
        config.exit_on_ctrl_c = value;
    }
    let mut renderer = CliRenderer::from_config_headless(config);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = Rc::clone(&seen);
    renderer.on_key_input(move |event| {
        if let KeyInput::Key(key) = event.input() {
            log.borrow_mut().push(*key);
        }
    });
    (renderer, seen)
}

/// Upstream row: a Ctrl+C byte schedules the exit handler, which destroys.
#[test]
fn ctrl_c_byte_destroys_the_renderer_by_default() {
    let (mut renderer, _seen) = renderer_with_log(None);
    renderer.feed_input(b"\x03");
    assert!(renderer.is_destroyed());
}

/// Upstream row: the Kitty form of Ctrl+C exits the same way.
#[test]
fn kitty_ctrl_c_destroys_the_renderer_by_default() {
    let (mut renderer, _seen) = renderer_with_log(None);
    renderer.feed_input(b"\x1b[99;5u");
    assert!(renderer.is_destroyed());
}

/// Upstream row: listeners run first, then the exit handler.
#[test]
fn listeners_see_ctrl_c_before_the_renderer_is_destroyed() {
    let (mut renderer, seen) = renderer_with_log(None);
    renderer.feed_input(b"a\x03");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].code, KeyCode::Char('a'));
    assert!(seen[1].is_ctrl_c());
    assert!(renderer.is_destroyed());
}

/// Guard: with the field off, Ctrl+C reaches listeners and nothing is destroyed.
#[test]
fn exit_on_ctrl_c_false_keeps_the_renderer() {
    let (mut renderer, seen) = renderer_with_log(Some(false));
    renderer.feed_input(b"\x03");
    let seen = seen.borrow();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].is_ctrl_c());
    assert!(!renderer.is_destroyed());
}

/// Guard: only a press or repeat exits; a release does not.
#[test]
fn ctrl_c_release_does_not_destroy() {
    let (mut renderer, _seen) = renderer_with_log(None);
    renderer.feed_input(b"\x1b[99;5:3u");
    assert!(!renderer.is_destroyed());
}

/// Guard: other Ctrl keys (Ctrl+D) do not exit.
#[test]
fn other_ctrl_keys_do_not_destroy() {
    let (mut renderer, _seen) = renderer_with_log(None);
    renderer.feed_input(b"\x04");
    assert!(!renderer.is_destroyed());
}
