//! Behaviour tests for `ScrollBarRenderable::handle_key_press` (
//! piece 5). Expected values are traced from upstream `ScrollBar.ts`
//! `handleKeyPress` (:267-304) and `scrollBy` (:246-258): a standard bar
//! has `viewport_size = 20` and `scroll_size = 100`, so its range is 0..=80.
#![allow(
    clippy::float_cmp,
    reason = "positions are whole numbers; exact comparison is the upstream rule"
)]

use std::error::Error;
use std::sync::mpsc::{self, Receiver};

use cellblit::input::{KeyCode, KeyEvent, KeyModifiers};
use cellblit::retained::{
    RenderableOptions, ScrollBarOptions, ScrollBarRenderable, SliderOrientation,
};

type TestResult = Result<(), Box<dyn Error>>;

/// A standard bar running `orientation` (vertical: width 1, height 10;
/// horizontal: width 10, height 1) at (0, 0), no arrows, with
/// `scroll_size = 100` set before `viewport_size = 20`, moved to `position`.
/// The channel receives each value the change callback reports. Fails when
/// the move to `position` does not report exactly that value once.
fn bar_at(
    orientation: SliderOrientation,
    position: f64,
) -> Result<(ScrollBarRenderable, Receiver<f64>), Box<dyn Error>> {
    let (tx, rx) = mpsc::channel();
    let (width, height) = match orientation {
        SliderOrientation::Vertical => (1, 10),
        SliderOrientation::Horizontal => (10, 1),
    };
    let renderable = RenderableOptions {
        left: 0,
        top: 0,
        width: Some(width),
        height: Some(height),
        ..RenderableOptions::default()
    };
    let options = ScrollBarOptions::new(orientation)
        .with_renderable(renderable)
        .with_on_change(move |value| {
            let _ = tx.send(value);
        });
    let mut bar = ScrollBarRenderable::new(options);
    bar.set_scroll_size(100.0);
    bar.set_viewport_size(20.0);
    bar.set_scroll_position(position);
    if bar.scroll_position() != position {
        return Err(format!("bar set to {position} is at {}", bar.scroll_position()).into());
    }
    let reported: Vec<f64> = rx.try_iter().collect();
    let expected: Vec<f64> = if position == 0.0 {
        Vec::new()
    } else {
        vec![position]
    };
    if reported != expected {
        return Err(format!("bar set to {position} reported {reported:?}").into());
    }
    Ok((bar, rx))
}

/// Press `key` on a fresh bar at 40 and return whether it was handled, the
/// new position, and the values the callback reported.
fn press_at_40(
    orientation: SliderOrientation,
    key: KeyEvent,
) -> Result<(bool, f64, Vec<f64>), Box<dyn Error>> {
    let (mut bar, rx) = bar_at(orientation, 40.0)?;
    let handled = bar.handle_key_press(&key);
    Ok((handled, bar.scroll_position(), rx.try_iter().collect()))
}

#[test]
fn down_and_j_scroll_down_and_up_and_k_scroll_up_by_a_fifth_of_the_view() -> TestResult {
    // 40 + 20 * (1 / 5) = 44; 40 - 20 * (1 / 5) = 36.
    for key in [KeyEvent::key(KeyCode::Down), KeyEvent::char('j')] {
        let (handled, position, reported) = press_at_40(SliderOrientation::Vertical, key)?;
        assert!(handled, "{key:?} not handled");
        assert_eq!(position, 44.0, "{key:?}");
        assert_eq!(reported, vec![44.0], "{key:?}");
    }
    for key in [KeyEvent::key(KeyCode::Up), KeyEvent::char('k')] {
        let (handled, position, reported) = press_at_40(SliderOrientation::Vertical, key)?;
        assert!(handled, "{key:?} not handled");
        assert_eq!(position, 36.0, "{key:?}");
        assert_eq!(reported, vec![36.0], "{key:?}");
    }
    // Modifiers are ignored: upstream reads only the key name.
    let ctrl_j = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CTRL);
    let (handled, position, _) = press_at_40(SliderOrientation::Vertical, ctrl_j)?;
    assert!(handled);
    assert_eq!(position, 44.0);
    Ok(())
}

#[test]
fn page_down_and_page_up_scroll_by_half_the_view() -> TestResult {
    // 40 + 20 * (1 / 2) = 50; 40 - 20 * (1 / 2) = 30.
    let (handled, position, reported) = press_at_40(
        SliderOrientation::Vertical,
        KeyEvent::key(KeyCode::PageDown),
    )?;
    assert!(handled);
    assert_eq!(position, 50.0);
    assert_eq!(reported, vec![50.0]);
    let (handled, position, reported) =
        press_at_40(SliderOrientation::Vertical, KeyEvent::key(KeyCode::PageUp))?;
    assert!(handled);
    assert_eq!(position, 30.0);
    assert_eq!(reported, vec![30.0]);
    Ok(())
}

#[test]
fn end_and_home_scroll_by_the_whole_content_and_clamp() -> TestResult {
    // 40 + 100 clamps to 100 - 20 = 80; 40 - 100 clamps to 0.
    let (handled, position, reported) =
        press_at_40(SliderOrientation::Vertical, KeyEvent::key(KeyCode::End))?;
    assert!(handled);
    assert_eq!(position, 80.0);
    assert_eq!(reported, vec![80.0]);
    let (handled, position, reported) =
        press_at_40(SliderOrientation::Vertical, KeyEvent::key(KeyCode::Home))?;
    assert!(handled);
    assert_eq!(position, 0.0);
    assert_eq!(reported, vec![0.0]);
    Ok(())
}

#[test]
fn horizontal_keys_on_a_vertical_bar_are_not_handled() -> TestResult {
    for key in [
        KeyEvent::key(KeyCode::Left),
        KeyEvent::char('h'),
        KeyEvent::key(KeyCode::Right),
        KeyEvent::char('l'),
        // Upper-case letters are not matched (lead ruling 4).
        KeyEvent::char('J'),
        KeyEvent::char('K'),
    ] {
        let (handled, position, reported) = press_at_40(SliderOrientation::Vertical, key)?;
        assert!(!handled, "{key:?} handled");
        assert_eq!(position, 40.0, "{key:?}");
        assert!(reported.is_empty(), "{key:?} reported {reported:?}");
    }
    Ok(())
}

#[test]
fn horizontal_bar_takes_right_and_l_but_not_up() -> TestResult {
    for key in [KeyEvent::key(KeyCode::Right), KeyEvent::char('l')] {
        let (handled, position, reported) = press_at_40(SliderOrientation::Horizontal, key)?;
        assert!(handled, "{key:?} not handled");
        assert_eq!(position, 44.0, "{key:?}");
        assert_eq!(reported, vec![44.0], "{key:?}");
    }
    for key in [KeyEvent::key(KeyCode::Up), KeyEvent::char('k')] {
        let (handled, position, reported) = press_at_40(SliderOrientation::Horizontal, key)?;
        assert!(!handled, "{key:?} handled");
        assert_eq!(position, 40.0, "{key:?}");
        assert!(reported.is_empty(), "{key:?} reported {reported:?}");
    }
    Ok(())
}

#[test]
fn home_at_zero_is_handled_without_a_callback() -> TestResult {
    let (mut bar, rx) = bar_at(SliderOrientation::Vertical, 0.0)?;
    let handled = bar.handle_key_press(&KeyEvent::key(KeyCode::Home));
    assert!(handled);
    assert_eq!(bar.scroll_position(), 0.0);
    assert!(rx.try_recv().is_err());
    // A key that matches nothing is not handled either.
    assert!(!bar.handle_key_press(&KeyEvent::char('x')));
    Ok(())
}
