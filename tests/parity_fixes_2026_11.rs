//! Behavioral tests for approved parity fixes (`lf20wi`, `bvg1vt`).

use cellblit::retained::{
    CodeOptions, CodeRenderable, InputOptions, InputRenderable, RenderableOptions,
};
use cellblit::text::DiffMark;
use cellblit::unicode::{
    WidthMethod, display_width, display_width_char, display_width_char_with_method,
    display_width_with_method, grapheme_indices,
};

///  (upstream `f7ae3316`):
/// - U+1F6D9 takes 1 cell in every width method.
/// - A consonant after U+1CF5 starts its own grapheme cluster.
/// - Negative control: standard wide emoji U+1F600 remains 2 cells wide.
#[test]
fn t1_unicode_17_u1f6d9_width_and_u1cf5_consonant() {
    let methods = [
        WidthMethod::WcWidth,
        WidthMethod::Unicode,
        WidthMethod::UnicodeWide,
        WidthMethod::NoZwj,
    ];

    assert_eq!(display_width("\u{1F6D9}"), 1);
    assert_eq!(display_width_char('\u{1F6D9}'), 1);

    for method in methods {
        assert_eq!(
            display_width_with_method("\u{1F6D9}", method),
            1,
            "U+1F6D9 must measure 1 cell under {method:?}"
        );
        assert_eq!(
            display_width_char_with_method('\u{1F6D9}', method),
            1,
            "U+1F6D9 char width must be 1 under {method:?}"
        );
        // Negative control: a standard wide emoji remains 2 cells wide.
        assert_eq!(
            display_width_with_method("\u{1F600}", method),
            2,
            "negative control U+1F600 must remain 2 cells under {method:?}"
        );
        // Consonant after U+1CF5 takes its own cell alongside U+1CF5.
        assert_eq!(
            display_width_with_method("\u{1CF5}\u{0915}", method),
            2,
            "U+1CF5 + Devanagari KA must measure 2 cells under {method:?}"
        );
    }

    let clusters: Vec<_> = grapheme_indices("\u{1CF5}\u{0915}").collect();
    assert_eq!(
        clusters,
        vec![(0, "\u{1CF5}"), (3, "\u{0915}")],
        "consonant after U+1CF5 must start its own grapheme cluster"
    );
}

/// :
/// `CodeRenderable::show_line_numbers` reports the stored flag rather than
/// `gutter_width() > 0`, so adding a diff mark with line numbers disabled does
/// not make `show_line_numbers()` report `true`.
#[test]
fn t2_code_renderable_show_line_numbers_ignores_diff_marks() {
    let mut block = CodeRenderable::new(
        "code",
        CodeOptions {
            content: "alpha\nbeta".into(),
            show_line_numbers: false,
            renderable: RenderableOptions {
                width: Some(30),
                height: Some(4),
                ..RenderableOptions::default()
            },
            ..CodeOptions::default()
        },
    );

    assert!(!block.show_line_numbers());
    block.set_mark(0, DiffMark::Added);

    assert!(
        block.view().gutter_width() > 0,
        "precondition: diff mark must keep the sign gutter visible"
    );
    assert!(
        !block.show_line_numbers(),
        "show_line_numbers must stay false when only a diff mark occupies the gutter"
    );

    // Negative control: enabling line numbers flips the getter to true, and
    // disabling them again flips it back to false while the mark stays present.
    block.set_show_line_numbers(true);
    assert!(block.show_line_numbers());
    block.set_show_line_numbers(false);
    assert!(!block.show_line_numbers());
}

/// :
/// `InputRenderable::new` cuts its initial value to `max_length` (after
/// stripping newlines) and puts the cursor at the end of the resulting value,
/// matching upstream `Input` constructor semantics.
#[test]
fn t3_input_new_cuts_initial_value_to_max_length_and_sets_cursor_to_end() {
    let truncated = InputRenderable::new(
        "truncated",
        RenderableOptions {
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        InputOptions {
            value: "abcdefgh".into(),
            max_length: Some(4),
            ..InputOptions::default()
        },
    );
    assert_eq!(truncated.plain_text(), "abcd");
    assert_eq!(truncated.cursor_offset(), 4);

    let multiline = InputRenderable::new(
        "multiline",
        RenderableOptions {
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        InputOptions {
            value: "ab\ncdef".into(),
            max_length: Some(4),
            ..InputOptions::default()
        },
    );
    assert_eq!(multiline.plain_text(), "abcd");
    assert_eq!(multiline.cursor_offset(), 4);

    let unbounded = InputRenderable::new(
        "unbounded",
        RenderableOptions {
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        InputOptions {
            value: "abc".into(),
            max_length: None,
            ..InputOptions::default()
        },
    );
    assert_eq!(unbounded.plain_text(), "abc");
    assert_eq!(unbounded.cursor_offset(), 3);

    // Negative control: empty initial value leaves cursor at 0.
    let empty = InputRenderable::new(
        "empty",
        RenderableOptions {
            width: Some(20),
            height: Some(1),
            ..RenderableOptions::default()
        },
        InputOptions::default(),
    );
    assert_eq!(empty.plain_text(), "");
    assert_eq!(empty.cursor_offset(), 0);
}
