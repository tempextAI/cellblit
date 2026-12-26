//! Behaviour tests for the value setters of [`InputRenderable`], mirroring the
//! `value` and `maxLength` setters in `src/renderables/Input.ts` of
//! `anomalyco/opentui`.

use std::error::Error;
use std::sync::{Arc, Mutex};

use crate::retained::{
    InputOptions, InputRenderable, InputValueCallback, Renderable, RenderableOptions,
};

type TestResult = Result<(), Box<dyn Error>>;

/// The values one callback was given, in order.
type Seen = Arc<Mutex<Vec<String>>>;

/// An empty field with the given limit and an input callback that records
/// each value it is given.
fn field(max_length: Option<usize>) -> (InputRenderable, Seen) {
    let mut field = InputRenderable::new(
        "field",
        RenderableOptions {
            width: Some(30),
            height: Some(1),
            ..Default::default()
        },
        InputOptions {
            max_length,
            ..Default::default()
        },
    );
    let seen: Seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let callback: InputValueCallback = Box::new(move |value: &str| {
        if let Ok(mut values) = sink.lock() {
            values.push(value.to_owned());
        }
    });
    field.set_on_input(Some(callback));
    (field, seen)
}

fn values(seen: &Seen) -> Result<Vec<String>, Box<dyn Error>> {
    Ok(seen.lock().map_err(|_| "poisoned recorder")?.clone())
}

fn clear(seen: &Seen) -> TestResult {
    seen.lock().map_err(|_| "poisoned recorder")?.clear();
    Ok(())
}

/// V1: a value longer than the limit is cut, and the cursor goes to the
/// end, as upstream (`maxLength` 4, `abcdefgh` gives `abcd`, cursor 4).
/// Newlines go before the cut, so `ab\ncdef` is `abcdef` cut to `abcd`,
/// the value the field already holds.
#[test]
fn set_text_cuts_to_the_limit_and_puts_the_cursor_at_the_end() -> TestResult {
    let (mut field, seen) = field(Some(4));

    field.set_text("abcdefgh");
    assert_eq!(
        (field.plain_text(), field.cursor_offset(), values(&seen)?),
        ("abcd".to_owned(), 4, vec!["abcd".to_owned()]),
        "(value, cursor, input callbacks) after the first set"
    );

    field.set_text("ab\ncdef");
    assert_eq!(
        (field.plain_text(), field.cursor_offset(), values(&seen)?),
        ("abcd".to_owned(), 4, vec!["abcd".to_owned()]),
        "(value, cursor, input callbacks) after the second set"
    );
    Ok(())
}

/// V2: setting the value the field already holds changes nothing: the
/// cursor stays, no input callback runs, and the field is not redrawn.
#[test]
fn setting_the_same_text_changes_nothing() -> TestResult {
    let (mut field, seen) = field(None);
    field.set_text("hello");
    field.set_cursor_offset(2);
    field.mark_clean();
    clear(&seen)?;

    field.set_text("hello");

    assert_eq!(
        (field.cursor_offset(), values(&seen)?, field.is_dirty()),
        (2, Vec::<String>::new(), false),
        "(cursor, input callbacks, dirty)"
    );
    Ok(())
}

/// V3: a limit below the length cuts the value and puts the cursor at the
/// start, with no input callback, as upstream; a limit above the length
/// changes nothing.
#[test]
fn a_lower_limit_cuts_the_value_and_moves_the_cursor_to_the_start() -> TestResult {
    let (mut field, seen) = field(None);
    field.set_text("abcdefgh");
    field.set_cursor_offset(2);
    clear(&seen)?;

    field.set_max_length(Some(4));
    assert_eq!(
        (field.plain_text(), field.cursor_offset(), values(&seen)?),
        ("abcd".to_owned(), 0, Vec::<String>::new()),
        "(value, cursor, input callbacks) after the limit of 4"
    );

    field.set_max_length(Some(10));
    assert_eq!(
        (field.plain_text(), field.cursor_offset()),
        ("abcd".to_owned(), 0),
        "(value, cursor) after the limit of 10"
    );
    Ok(())
}
