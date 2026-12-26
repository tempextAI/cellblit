use super::*;

/// The styles of the parsed spans, dropping the ranges.
fn styles(text: &str) -> Vec<Style> {
    parse_sgr_spans(text).into_iter().map(|(_, s)| s).collect()
}

/// The stripped text each span covers, so a test can assert on what the
/// reader sees rather than on raw offsets.
fn pieces<'a>(text: &'a str, stripped: &'a str) -> Vec<&'a str> {
    parse_sgr_spans(text)
        .into_iter()
        .map(|(range, _)| &stripped[range])
        .collect()
}

#[test]
fn text_without_escapes_is_one_unstyled_span() {
    // The common log line. One span with no style is what lets a caller run
    // the same drawing loop for plain and colored entries.
    let spans = parse_sgr_spans("renderer started");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].0, 0..16);
    assert_eq!(spans[0].1, Style::NONE);
    assert!(
        parse_sgr_spans("").is_empty(),
        "expected empty, got {:?}",
        parse_sgr_spans("")
    );
}

#[test]
fn spans_index_the_stripped_text_and_tile_it_exactly() {
    // The contract the console depends on: a range slices the stripped text
    // directly. Indexing the raw text instead would put every span past the
    // escape bytes and draw the wrong characters.
    let raw = "ab\x1b[1mcd\x1b[0mef";
    let stripped = "abcdef";
    let spans = parse_sgr_spans(raw);
    assert_eq!(
        spans.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(),
        [0..2, 2..4, 4..6]
    );
    assert_eq!(pieces(raw, stripped), ["ab", "cd", "ef"]);
    // Tiling: no gaps, and the last span ends at the stripped length.
    assert_eq!(spans.last().map(|(r, _)| r.end), Some(stripped.len()));
}

#[test]
fn adjacent_escapes_produce_no_empty_spans() {
    // Real output stacks escapes back to back (`ESC[1m ESC[31m`). An empty
    // span between them would be a zero-width draw and a wrong span count.
    let spans = parse_sgr_spans("\x1b[1m\x1b[31mhi\x1b[0m\x1b[0m");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].0, 0..2);
    assert!(spans[0].1.attributes.contains(TextAttributes::BOLD));
    assert_eq!(spans[0].1.fg, Some(Rgba::from_256_color(1)));
}

#[test]
fn attribute_codes_map_onto_text_attributes() {
    // Each attribute we can render must survive the round trip; a code that
    // silently did nothing would drop emphasis the writer asked for.
    let cases = [
        (1u16, TextAttributes::BOLD),
        (2, TextAttributes::DIM),
        (3, TextAttributes::ITALIC),
        (4, TextAttributes::UNDERLINE),
        (5, TextAttributes::BLINK),
        (6, TextAttributes::BLINK),
        (7, TextAttributes::INVERSE),
        (8, TextAttributes::HIDDEN),
        (9, TextAttributes::STRIKETHROUGH),
    ];
    for (code, attr) in cases {
        let spans = parse_sgr_spans(&format!("\x1b[{code}mx"));
        assert_eq!(spans.len(), 1, "code {code}");
        assert_eq!(spans[0].0, 0..1, "code {code}");
        assert_eq!(spans[0].1.attributes, attr, "code {code}");
    }
}

#[test]
fn off_codes_clear_only_their_own_attribute() {
    // Turning one attribute off must not take the others with it, which is
    // how `bold ... italic ... no italic` keeps its bold.
    let spans = parse_sgr_spans("\x1b[1;3;4;9ma\x1b[23mb\x1b[24mc\x1b[29md\x1b[22me");
    let attrs: Vec<TextAttributes> = spans.iter().map(|(_, s)| s.attributes).collect();
    assert_eq!(
        attrs[0],
        TextAttributes::BOLD
            | TextAttributes::ITALIC
            | TextAttributes::UNDERLINE
            | TextAttributes::STRIKETHROUGH
    );
    assert_eq!(
        attrs[1],
        TextAttributes::BOLD | TextAttributes::UNDERLINE | TextAttributes::STRIKETHROUGH
    );
    assert_eq!(
        attrs[2],
        TextAttributes::BOLD | TextAttributes::STRIKETHROUGH
    );
    assert_eq!(attrs[3], TextAttributes::BOLD);
    assert_eq!(attrs[4], TextAttributes::empty());
    // 22 clears dim as well as bold, and `4:0` is underline off.
    assert_eq!(
        styles("\x1b[2m\x1b[22mx")[0].attributes,
        TextAttributes::empty()
    );
    assert_eq!(
        styles("\x1b[4m\x1b[4:0mx")[0].attributes,
        TextAttributes::empty()
    );
    // A styled underline we cannot render still counts as underlined.
    assert_eq!(
        styles("\x1b[4:3mx")[0].attributes,
        TextAttributes::UNDERLINE
    );
}

#[test]
fn basic_and_bright_colors_map_to_palette_entries() {
    // The 16 legacy colors are what most colored programs actually emit.
    assert_eq!(styles("\x1b[31mx")[0].fg, Some(Rgba::from_256_color(1)));
    assert_eq!(styles("\x1b[37mx")[0].fg, Some(Rgba::from_256_color(7)));
    assert_eq!(styles("\x1b[44mx")[0].bg, Some(Rgba::from_256_color(4)));
    assert_eq!(styles("\x1b[92mx")[0].fg, Some(Rgba::from_256_color(10)));
    assert_eq!(styles("\x1b[107mx")[0].bg, Some(Rgba::from_256_color(15)));
    // 39/49 return to the terminal default, which is `None`, not black.
    let reverted = styles("\x1b[31;44m\x1b[39;49mx");
    assert_eq!(reverted[0].fg, None);
    assert_eq!(reverted[0].bg, None);
}

#[test]
fn truecolor_and_256_color_parse_in_both_separator_forms() {
    // Programs emit both spellings; reading only the `;` form would leave
    // the `:` form's numbers to be misread as attribute codes.
    let cyan = Rgba::from_rgb_u8(0, 200, 255);
    assert_eq!(styles("\x1b[38;2;0;200;255mx")[0].fg, Some(cyan));
    assert_eq!(styles("\x1b[38:2:0:200:255mx")[0].fg, Some(cyan));
    // T.416 puts an empty color space between the kind and the components.
    assert_eq!(styles("\x1b[38:2::0:200:255mx")[0].fg, Some(cyan));
    assert_eq!(
        styles("\x1b[48;2;10;20;30mx")[0].bg,
        Some(Rgba::from_rgb_u8(10, 20, 30))
    );
    assert_eq!(
        styles("\x1b[38;5;208mx")[0].fg,
        Some(Rgba::from_256_color(208))
    );
    assert_eq!(
        styles("\x1b[38:5:208mx")[0].fg,
        Some(Rgba::from_256_color(208))
    );
    assert_eq!(
        styles("\x1b[48;5;236mx")[0].bg,
        Some(Rgba::from_256_color(236))
    );
    // A component outside the byte range is malformed, not clamped silently.
    assert_eq!(styles("\x1b[38;2;300;0;0mx")[0].fg, None);
}

#[test]
fn reset_mid_string_closes_every_attribute() {
    // `ESC[0m` at the end of a colored run is how nearly every program
    // returns the terminal to normal; anything it leaks stains the rest of
    // the line.
    let raw = "\x1b[1;3;4;38;2;255;0;0;48;5;17mloud\x1b[0mquiet";
    let spans = parse_sgr_spans(raw);
    assert_eq!(pieces(raw, "loudquiet"), ["loud", "quiet"]);
    assert_eq!(spans[0].1.fg, Some(Rgba::from_rgb_u8(255, 0, 0)));
    assert_eq!(spans[0].1.bg, Some(Rgba::from_256_color(17)));
    assert!(spans[0].1.attributes.contains(TextAttributes::BOLD));
    assert_eq!(spans[1].1, Style::NONE);
    // A bare `ESC[m` is a reset too.
    assert_eq!(styles("\x1b[1;31ma\x1b[mb")[1], Style::NONE);
}

#[test]
fn nested_attribute_runs_accumulate_and_unwind() {
    // Nesting is how colored output is composed: an inner run adds to the
    // outer one and closing it must leave the outer run intact.
    let raw = "\x1b[1mbold \x1b[31mred \x1b[4munder\x1b[24m back\x1b[39m out\x1b[22m done";
    let spans = parse_sgr_spans(raw);
    let stripped = "bold red under back out done";
    assert_eq!(
        pieces(raw, stripped),
        ["bold ", "red ", "under", " back", " out", " done"]
    );
    let red = Some(Rgba::from_256_color(1));
    assert_eq!(spans[0].1.attributes, TextAttributes::BOLD);
    assert_eq!(spans[1].1.fg, red);
    assert!(spans[2].1.attributes.contains(TextAttributes::UNDERLINE));
    assert!(spans[2].1.attributes.contains(TextAttributes::BOLD));
    assert_eq!(spans[2].1.fg, red);
    // Underline closed, bold and red still standing.
    assert_eq!(spans[3].1.attributes, TextAttributes::BOLD);
    assert_eq!(spans[3].1.fg, red);
    // Color closed, bold still standing.
    assert_eq!(spans[4].1.fg, None);
    assert_eq!(spans[4].1.attributes, TextAttributes::BOLD);
    assert_eq!(spans[5].1, Style::NONE);
}

#[test]
fn unknown_parameters_are_skipped_without_disturbing_their_neighbours() {
    // The point of the test: an unrepresentable code must not shift the
    // reading of the codes around it. 53 (overline) and 11 (alternate font)
    // have no argument; 58 (underline color) has three, and reading them as
    // codes would switch on blink and strikethrough.
    let bold_red = styles("\x1b[1;53;31mx")[0];
    assert_eq!(bold_red.attributes, TextAttributes::BOLD);
    assert_eq!(bold_red.fg, Some(Rgba::from_256_color(1)));

    let across_font = styles("\x1b[11m\x1b[3mx")[0];
    assert_eq!(across_font.attributes, TextAttributes::ITALIC);

    let with_underline_color = styles("\x1b[1;58;5;9;31mx")[0];
    assert_eq!(
        with_underline_color.attributes,
        TextAttributes::BOLD,
        "58's arguments were read as SGR codes"
    );
    assert_eq!(with_underline_color.fg, Some(Rgba::from_256_color(1)));

    let with_underline_truecolor = styles("\x1b[58;2;1;2;3;32mx")[0];
    assert_eq!(with_underline_truecolor.attributes, TextAttributes::empty());
    assert_eq!(with_underline_truecolor.fg, Some(Rgba::from_256_color(2)));
}

#[test]
fn malformed_and_non_sgr_sequences_leave_the_style_alone() {
    // Captured output carries cursor moves, OSC titles and truncated tails.
    // Applying any of them, or reading their numbers as SGR, would color
    // text that was never colored.
    assert_eq!(styles("\x1b[2Jx")[0], Style::NONE);
    assert_eq!(styles("\x1b[?25hx")[0], Style::NONE);
    assert_eq!(styles("\x1b]0;title\x07x")[0], Style::NONE);
    assert_eq!(styles("\x1b(Bx")[0], Style::NONE);
    // A truncated extended color swallows its remainder rather than letting
    // `2` be read as dim.
    assert_eq!(styles("\x1b[38;2;255mx")[0], Style::NONE);
    assert_eq!(styles("\x1b[38mx")[0], Style::NONE);
    // An escape cut off at the end of the line contributes no span.
    let spans = parse_sgr_spans("tail\x1b[38;2;1");
    assert_eq!(spans.len(), 1);
    assert_eq!(spans[0].0, 0..4);
}

#[test]
fn multibyte_text_keeps_byte_offsets_on_character_boundaries() {
    // Ranges are byte offsets, so a CJK run must still slice cleanly out of
    // the stripped string.
    let raw = "\x1b[31m日本\x1b[0m語";
    let stripped = "日本語";
    assert_eq!(pieces(raw, stripped), ["日本", "語"]);
}

/// Inputs where an `ESC` is followed by a non-ASCII byte, paired with the
/// text that remains once the escape bytes are removed.
const STRAY_ESCAPES: [(&str, &str); 6] = [
    ("\x1b日本", "日本"),
    ("\x1b(日本", "日本"),
    ("\x1b🎉done", "🎉done"),
    ("\x1béclair", "éclair"),
    ("\x1b[日本", "日本"),
    ("tail\x1b", "tail"),
];

#[test]
fn a_stray_escape_before_a_multibyte_character_never_splits_it() {
    // Captured output is arbitrary bytes, so an `ESC` can sit in front of
    // any character. Reading the first byte of that character as part of
    // the sequence puts the span offsets inside it, and the console slices
    // its stripped text with those offsets: the slice panics, and under
    // `panic = "abort"` the process dies with the terminal in raw mode, the
    // alternate screen on and mouse tracking on. The escape bytes must go
    // and the character must survive whole.
    for (raw, stripped) in STRAY_ESCAPES {
        let spans = parse_sgr_spans(raw);
        for (range, _) in &spans {
            assert!(
                stripped.is_char_boundary(range.start) && stripped.is_char_boundary(range.end),
                "{raw:?} produced {range:?}, which cuts {stripped:?} inside a character"
            );
        }
        // Slicing is the operation that panicked; the spans must also still
        // tile the whole stripped text rather than dropping a character.
        assert_eq!(pieces(raw, stripped).concat(), stripped, "for {raw:?}");
    }
}

#[test]
fn skip_escape_stops_at_the_first_non_ascii_byte() -> Result<(), &'static str> {
    // The guarantee the callers rely on, checked at the scanner rather than
    // through a caller: the returned index is a boundary of the input, so
    // no caller can be handed an index inside a character.
    for (raw, _) in STRAY_ESCAPES {
        let bytes = raw.as_bytes();
        let esc = bytes
            .iter()
            .position(|&b| b == ESC)
            .ok_or("test input missing ESC")?;
        let end = skip_escape(bytes, esc);
        assert!(
            raw.is_char_boundary(end),
            "skip_escape({raw:?}, {esc}) returned {end}, which is inside a character"
        );
        assert!(end > esc, "the ESC itself must always be consumed");
    }
    Ok(())
}
