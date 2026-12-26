//! Widths of an emoji-modifier base followed by a modifier.
//!
//! Upstream commit 8e679cad (#1762) gives such a sequence two cells in every
//! mode except `UnicodeWide`. Expected values come from upstream
//! `text-corpus.json`; `WcWidth` is pinned to 2 per sequence, not upstream
//! `wcwidth`'s 3, because here it measures clusters.

use cellblit as opentui;
use opentui::OptimizedBuffer;
use opentui::cell::CellContent;
use opentui::style::Style;
use opentui::unicode::{WidthMethod, display_width_with_method, set_width_method};

const THREE_MODES: [WidthMethod; 3] = [
    WidthMethod::WcWidth,
    WidthMethod::NoZwj,
    WidthMethod::UnicodeWide,
];

/// Nine sequences: a text-default base plus a skin-tone modifier.
const MODIFIER_SEQUENCES: &str = "\u{1F574}\u{1F3FB}\u{1F575}\u{1F3FD}\u{1F590}\u{1F3FF}\u{261D}\u{1F3FB}\u{270C}\u{1F3FC}\u{270D}\u{1F3FD}\u{26F9}\u{1F3FE}\u{1F3CB}\u{1F3FF}\u{1F3CC}\u{1F3FB}";

/// Corpus `text-default-emoji-vs15`: 45 text-default symbols, each with U+FE0E.
const TEXT_DEFAULT_VS15: &str = "\u{203C}\u{FE0E}\u{2049}\u{FE0E}\u{2622}\u{FE0E}\u{2623}\u{FE0E}\u{269B}\u{FE0E}\u{26D1}\u{FE0E}\u{2763}\u{FE0E}\u{2764}\u{FE0E}\u{1F549}\u{FE0E}\u{1F54A}\u{FE0E}\u{1F56F}\u{FE0E}\u{1F570}\u{FE0E}\u{1F573}\u{FE0E}\u{1F574}\u{FE0E}\u{1F575}\u{FE0E}\u{1F576}\u{FE0E}\u{1F577}\u{FE0E}\u{1F578}\u{FE0E}\u{1F579}\u{FE0E}\u{1F587}\u{FE0E}\u{1F58A}\u{FE0E}\u{1F58B}\u{FE0E}\u{1F58C}\u{FE0E}\u{1F58D}\u{FE0E}\u{1F590}\u{FE0E}\u{1F5A5}\u{FE0E}\u{1F5A8}\u{FE0E}\u{1F5B1}\u{FE0E}\u{1F5B2}\u{FE0E}\u{1F5BC}\u{FE0E}\u{1F5C2}\u{FE0E}\u{1F5C3}\u{FE0E}\u{1F5C4}\u{FE0E}\u{1F5D1}\u{FE0E}\u{1F5D2}\u{FE0E}\u{1F5D3}\u{FE0E}\u{1F5DC}\u{FE0E}\u{1F5DD}\u{FE0E}\u{1F5DE}\u{FE0E}\u{1F5E1}\u{FE0E}\u{1F5E3}\u{FE0E}\u{1F5E8}\u{FE0E}\u{1F5EF}\u{FE0E}\u{1F5F3}\u{FE0E}\u{1F5FA}\u{FE0E}";

fn assert_width(text: &str, modes: &[WidthMethod], expected: usize) {
    for &mode in modes {
        assert_eq!(
            display_width_with_method(text, mode),
            expected,
            "{text:?} under {mode:?}"
        );
    }
}

/// M1: corpus `width/neutral-symbols/emoji-modifier-sequences`, `unicode` and `no_zwj`.
#[test]
fn modifier_sequence_on_text_default_base_takes_two_cells() {
    assert_width(MODIFIER_SEQUENCES, &[WidthMethod::WcWidth], 18);
    assert_width(MODIFIER_SEQUENCES, &[WidthMethod::NoZwj], 18);
    assert_width(MODIFIER_SEQUENCES, &[WidthMethod::Unicode], 18);
}

/// M2 (guard): the same corpus row, `unicode_wide`.
#[test]
fn modifier_sequence_stays_one_cell_under_unicode_wide() {
    assert_width(MODIFIER_SEQUENCES, &[WidthMethod::UnicodeWide], 9);
}

/// M3: sets the process-wide width method, so both modes run in this one
/// test and the default is restored at the end.
#[test]
fn draw_puts_next_letter_after_modifier_sequence() {
    let text = "\u{1F574}\u{1F3FB}x";
    let draw = || {
        let mut buffer = OptimizedBuffer::new(8, 1);
        buffer.draw_text(0, 0, text, Style::NONE);
        buffer
    };
    let column_of_x = |buffer: &OptimizedBuffer| {
        (0..8).find(|&x| {
            buffer
                .get(x, 0)
                .is_some_and(|cell| cell.content == CellContent::Char('x'))
        })
    };

    let buffer = draw();
    assert_eq!(column_of_x(&buffer), Some(2), "default mode");
    assert!(
        buffer.get(1, 0).is_some_and(opentui::Cell::is_continuation),
        "cell (1,0) should continue the sequence under the default mode"
    );

    set_width_method(WidthMethod::UnicodeWide);
    let buffer = draw();
    assert_eq!(column_of_x(&buffer), Some(1), "UnicodeWide");
    set_width_method(WidthMethod::default());
}

/// M4 (guard): corpus `all-skin-tone-modifiers`, `all-emoji-skin-tones-in-sequence`,
/// `skin-tone-with-zwj`.
#[test]
fn presentation_base_with_modifier_stays_two_cells() {
    let mode = [WidthMethod::WcWidth];
    assert_width("\u{1F44B}\u{1F3FB}", &mode, 2);
    assert_width(
        "\u{1F44B}\u{1F3FB}\u{1F44B}\u{1F3FC}\u{1F44B}\u{1F3FD}\u{1F44B}\u{1F3FE}\u{1F44B}\u{1F3FF}",
        &mode,
        10,
    );
    assert_width(
        "\u{1F468}\u{1F3FF}\u{200D}\u{1F469}\u{1F3FB}\u{200D}\u{1F476}",
        &mode,
        2,
    );
}

/// M5 (guard): a modifier after a non-base keeps its width (upstream code
/// for the first; map run 0x1F3F8..0x1F43E for the second).
#[test]
fn modifier_after_non_base_or_alone_keeps_width() {
    assert_width("a\u{1F3FB}", &THREE_MODES, 1);
    assert_width("\u{1F3FB}", &THREE_MODES, 2);
}

/// M6 (guard): corpus `general-punctuation-203c-2049`,
/// `miscellaneous-symbols-2622-26d1`, `text-default-emoji-vs15`.
/// `Unicode` is left out: it gives ambiguous characters two cells.
#[test]
fn neutral_symbols_take_one_cell() {
    assert_width("\u{203C}\u{2049}", &THREE_MODES, 2);
    assert_width("\u{2622}\u{2623}\u{269B}\u{26D1}", &THREE_MODES, 4);
    assert_width(TEXT_DEFAULT_VS15, &THREE_MODES, 45);
}
