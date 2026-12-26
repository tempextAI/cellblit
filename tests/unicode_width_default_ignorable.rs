//! Widths of the soft hyphen U+00AD and the Hangul filler U+1160.
//!
//! Upstream commit 781402a7 (#1675) gives both one cell in every width mode.
//! Expected values come from upstream `text-corpus.json` and `buffer_test.zig`.

use cellblit as opentui;
use opentui::OptimizedBuffer;
use opentui::cell::CellContent;
use opentui::style::Style;
use opentui::unicode::{
    WidthMethod, calculate_text_width, display_width_char_with_method, display_width_with_method,
    set_width_method,
};

const ALL_MODES: [WidthMethod; 4] = [
    WidthMethod::WcWidth,
    WidthMethod::Unicode,
    WidthMethod::NoZwj,
    WidthMethod::UnicodeWide,
];

const THREE_MODES: [WidthMethod; 3] = [
    WidthMethod::WcWidth,
    WidthMethod::NoZwj,
    WidthMethod::UnicodeWide,
];

fn assert_width(text: &str, modes: &[WidthMethod], expected: usize) {
    for &mode in modes {
        assert_eq!(
            display_width_with_method(text, mode),
            expected,
            "{text:?} under {mode:?}"
        );
    }
}

/// Column of the first `b` after drawing `text` into an 8x1 buffer.
fn column_of_b(text: &str) -> Option<u32> {
    let mut buffer = OptimizedBuffer::new(8, 1);
    buffer.draw_text(0, 0, text, Style::NONE);
    (0..8).find(|&x| {
        buffer
            .get(x, 0)
            .is_some_and(|cell| cell.content == CellContent::Char('b'))
    })
}

/// D1: corpus `width/soft-hyphen-takes-a-cell`.
#[test]
fn soft_hyphen_after_a_letter_takes_one_cell() {
    assert_width("a\u{AD}", &ALL_MODES, 2);
}

/// D2: map run 0x00A0..0x024F, string and character paths.
#[test]
fn lone_soft_hyphen_is_one_cell_as_string_and_char() {
    for mode in ALL_MODES {
        assert_eq!(
            display_width_with_method("\u{AD}", mode),
            1,
            "string path under {mode:?}"
        );
        assert_eq!(
            display_width_char_with_method('\u{AD}', mode),
            1,
            "char path under {mode:?}"
        );
    }
}

/// D3: corpus `width/hangul-jungseong-filler-keeps-its-width`.
#[test]
fn jungseong_filler_keeps_one_cell() {
    assert_width("a\u{1160}b", &THREE_MODES, 3);
}

/// D4 (guard): corpus `width/hangul-choseong-filler-keeps-its-width`.
#[test]
fn choseong_filler_keeps_two_cells() {
    assert_width("a\u{115F}\u{1161}b", &THREE_MODES, 4);
}

/// D5 (guard): corpus `width/default-ignorable-*`.
#[test]
fn other_default_ignorables_take_no_cell() {
    assert_width("a\u{200E}b", &ALL_MODES, 2);
    assert_width("\u{200B}", &ALL_MODES, 0);
    assert_width("\u{3164}", &ALL_MODES, 0);
    assert_width("\u{FFA0}", &ALL_MODES, 0);
    assert_width("\u{E0041}", &ALL_MODES, 0);
}

/// D6: `buffer_test.zig` rows. Sets the process-wide width method, so every
/// mode runs in this one test and the default is restored at the end.
#[test]
fn draw_puts_next_letter_after_soft_hyphen_and_filler() {
    // `None` is the default, before any `set_width_method` call.
    for mode in std::iter::once(None).chain(ALL_MODES.map(Some)) {
        if let Some(mode) = mode {
            set_width_method(mode);
        }
        assert_eq!(column_of_b("a\u{AD}b"), Some(2), "U+00AD under {mode:?}");
        assert_eq!(
            column_of_b("a\u{1160}\u{11A8}b"),
            Some(2),
            "U+1160 under {mode:?}"
        );
        assert_eq!(
            column_of_b("a\u{E0041}b"),
            Some(1),
            "U+E0041 under {mode:?}"
        );
        assert_eq!(
            column_of_b("a\u{115F}\u{AC00}b"),
            Some(3),
            "U+115F under {mode:?}"
        );
    }
    set_width_method(WidthMethod::default());
}

/// D7: the text width helper in `search.rs` follows the same rule.
#[test]
fn text_width_helper_counts_the_soft_hyphen() {
    assert_eq!(calculate_text_width("a\u{AD}", 4), 2);
}
