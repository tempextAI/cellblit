//! Behaviour tests for the minimum length and the input, change and enter
//! callbacks of [`InputRenderable`], after `minLength`, `focus`, `blur`,
//! `submit` and the `input` event in `src/renderables/Input.ts` of
//! `anomalyco/opentui`.

use std::cell::Cell;
use std::error::Error;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::retained::{
    EditBufferRenderable, InputOptions, InputRenderable, InputValueCallback, RenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// The values one callback was given, in order.
type Seen = Arc<Mutex<Vec<String>>>;

fn field(value: &str, max_length: Option<usize>) -> InputRenderable {
    InputRenderable::new(
        "field",
        RenderableOptions {
            width: Some(30),
            height: Some(1),
            ..Default::default()
        },
        InputOptions {
            value: value.into(),
            max_length,
            ..Default::default()
        },
    )
}

/// A callback that records each value it is given.
fn recorder() -> (Seen, InputValueCallback) {
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let callback = Box::new(move |value: &str| {
        if let Ok(mut values) = sink.lock() {
            values.push(value.to_owned());
        }
    });
    (seen, callback)
}

/// A callback that adds one to the returned counter for each call.
fn counter() -> (Rc<Cell<u32>>, InputValueCallback) {
    let count = Rc::new(Cell::new(0u32));
    let sink = Rc::clone(&count);
    (
        count,
        Box::new(move |_value: &str| sink.set(sink.get() + 1)),
    )
}

fn values(seen: &Seen) -> Result<Vec<String>, Box<dyn Error>> {
    Ok(seen.lock().map_err(|_| "poisoned recorder")?.clone())
}

#[test]
fn minimum_defaults_to_zero_and_refuses_a_value_above_the_maximum() -> TestResult {
    let mut input = field("", Some(4));
    assert_eq!(input.min_length(), 0);
    assert_eq!(input.max_length(), Some(4));
    let refused = input.set_min_length(5);
    assert!(refused.is_err(), "a minimum of 5 above a maximum of 4");
    let message = refused.err().map(|error| error.to_string());
    assert_eq!(
        message.as_deref(),
        Some("minimum length 5 is greater than maximum length 4")
    );
    assert_eq!(input.min_length(), 0, "a refused minimum is not kept");
    input.set_min_length(4)?;
    assert_eq!(input.min_length(), 4);
    Ok(())
}

#[test]
fn submit_below_the_minimum_returns_false_and_calls_nothing() -> TestResult {
    let mut input = field("", None);
    input.set_min_length(3)?;
    let (changes, on_change) = counter();
    let (enters, on_enter) = counter();
    input.set_on_change(Some(on_change));
    input.set_on_enter(Some(on_enter));
    input.insert("ab");
    assert!(!input.submit(), "two characters are below a minimum of 3");
    assert_eq!(changes.get(), 0);
    assert_eq!(enters.get(), 0);
    input.insert("c");
    assert!(input.submit(), "three characters meet a minimum of 3");
    assert_eq!(changes.get(), 1);
    assert_eq!(enters.get(), 1);
    Ok(())
}

#[test]
fn submit_reports_a_change_once_and_enter_on_every_submit() -> TestResult {
    let mut input = field("", None);
    let (changes, on_change) = recorder();
    let (enters, on_enter) = recorder();
    input.set_on_change(Some(on_change));
    input.set_on_enter(Some(on_enter));
    input.insert("ab");
    assert!(input.submit());
    assert_eq!(values(&changes)?, ["ab"]);
    assert_eq!(values(&enters)?, ["ab"]);
    assert!(input.submit(), "a second submit with no edit");
    assert_eq!(values(&changes)?, ["ab"], "no change without an edit");
    assert_eq!(values(&enters)?, ["ab", "ab"]);
    Ok(())
}

#[test]
fn blur_reports_a_change_only_when_the_value_differs_from_focus() -> TestResult {
    let mut input = field("x", None);
    let (changes, on_change) = recorder();
    input.set_on_change(Some(on_change));
    input.focus();
    input.blur();
    assert_eq!(values(&changes)?, Vec::<String>::new(), "focus then blur");
    input.focus();
    input.set_cursor_offset(1);
    input.insert("yz");
    input.blur();
    assert_eq!(values(&changes)?, ["xyz"]);
    assert!(!input.is_focused(), "blur still blurs");
    input.focus();
    input.blur();
    assert_eq!(values(&changes)?, ["xyz"], "no edit since the last blur");
    Ok(())
}

#[test]
fn input_reports_each_edit_that_changes_the_value() -> TestResult {
    let mut input = field("", None);
    let (inputs, on_input) = recorder();
    input.set_on_input(Some(on_input));
    input.insert("a");
    input.insert("b");
    input.delete_backward();
    assert_eq!(values(&inputs)?, ["a", "ab", "a"]);
    input.set_cursor_offset(0);
    input.delete_backward();
    assert_eq!(
        values(&inputs)?,
        ["a", "ab", "a"],
        "nothing before offset 0"
    );
    assert_eq!(input.plain_text(), "a");
    Ok(())
}

#[test]
fn without_callbacks_submit_returns_true_and_keeps_the_text() -> TestResult {
    let mut input = field("keep", Some(10));
    input.focus();
    assert!(input.submit());
    input.blur();
    assert_eq!(input.plain_text(), "keep");
    assert_eq!(input.min_length(), 0);
    assert!(!input.is_focused());
    Ok(())
}
