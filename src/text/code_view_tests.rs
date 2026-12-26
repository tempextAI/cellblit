use super::*;
use crate::highlight::languages::rust::RustTokenizer;

fn sample(count: usize) -> String {
    (0..count)
        .map(|i| format!("line {i}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn view(lines: usize, height: u32) -> CodeView {
    CodeView::new(&sample(lines), Rect::new(0, 0, 40, height))
}

/// A one- or two-column viewport with a diff mark has no room for a line
/// number. It must render without panicking (debug used to underflow at
/// the number's right edge) and must not silently wrap in release; the
/// mark keeps the last gutter column and the number is skipped on purpose
///.
#[test]
fn narrow_gutter_skips_the_number_instead_of_underflowing() {
    for (width, marked, expected) in [
        (1u32, false, ""), // no room for "1": skipped
        (1, true, "+"),    // the mark owns the only column
        (2, false, "1"),   // number fits with its padding column
        (2, true, " +"),   // mark in the last column, number skipped
    ] {
        let mut v = CodeView::new("a\nb\n", Rect::new(0, 0, width, 2));
        if marked {
            v.set_mark(0, DiffMark::Added);
        }
        let mut buffer = OptimizedBuffer::new(width, 2);
        v.render(&mut buffer);
        // `row_text` trims trailing blanks.
        let row = row_text(&buffer, 0);
        assert_eq!(row, expected, "width {width}, marked {marked}");
    }
    // set_min_gutter_width(0) reached the same underflow.
    let mut v = CodeView::new("a\nb\n", Rect::new(0, 0, 1, 2));
    v.set_min_gutter_width(0);
    v.set_mark(0, DiffMark::Added);
    let mut buffer = OptimizedBuffer::new(1, 2);
    v.render(&mut buffer);
    assert_eq!(row_text(&buffer, 0), "+");
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    let mut out = String::new();
    for x in 0..buffer.width() {
        out.push(
            buffer
                .get(x, y)
                .and_then(|cell| cell.content.as_char())
                .unwrap_or(' '),
        );
    }
    out.trim_end().to_string()
}

// The gutter must widen with the largest *displayed* number, or line
// numbers would overwrite the first code columns as files grow.
#[test]
fn gutter_width_tracks_displayed_number_digits() {
    assert_eq!(view(5, 10).gutter_width(), 3); // 1 digit, min width floor
    assert_eq!(view(120, 10).gutter_width(), 5); // 3 digits + 2 padding
    let mut v = view(5, 10);
    v.set_first_line_number(998); // last shown number is 1002
    assert_eq!(v.gutter_width(), 6); // 4 digits + 2 padding
}

// Sign columns are chrome; they may only steal code columns while a mark
// or diagnostic actually exists, and must return them when cleared.
#[test]
fn sign_columns_exist_only_while_marks_or_diagnostics_do() {
    let mut v = view(5, 10);
    assert_eq!(v.gutter_width(), 3);
    v.set_mark(1, DiffMark::Removed);
    assert_eq!(v.gutter_width(), 4);
    v.push_diagnostic(Diagnostic {
        line: 2,
        cols: 0..3,
        severity: Severity::Warning,
        message: "w".into(),
    });
    assert_eq!(v.gutter_width(), 5);
    v.clear_marks();
    v.clear_diagnostics();
    assert_eq!(v.gutter_width(), 3);
}

// Hiding numbers must collapse the number region entirely — a diff-only
// gutter should cost one column, not a blank number block.
#[test]
fn hiding_line_numbers_collapses_to_sign_columns() {
    let mut v = view(50, 10);
    v.set_show_line_numbers(false);
    assert_eq!(v.gutter_width(), 0);
    v.set_mark(0, DiffMark::Added);
    assert_eq!(v.gutter_width(), 1);
}

// Upstream #452: the line_number gutter stopped displaying numbers beyond
// line 99. Numbers must render for every visible line in a 100+ line file.
#[test]
fn gutter_renders_line_numbers_beyond_99() {
    let mut v = view(120, 10);
    v.set_scroll_offset(99); // first visible row is line 100
    let mut buffer = OptimizedBuffer::new(40, 10);
    v.render(&mut buffer);

    assert_eq!(row_text(&buffer, 0), " 100 line 99");
    assert_eq!(row_text(&buffer, 9), " 109 line 108");
}

// Numbers must keep rendering as files grow past every digit boundary, not
// only past 99: each extra digit widens the gutter, and a width rule that
// stops growing would clip the number or overwrite the first code column.
#[test]
fn gutter_renders_line_numbers_beyond_999() {
    for (first, expected_width, expected_number) in [(995usize, 6u32, " 1000"), (9995, 7, " 10000")]
    {
        let mut v = view(10, 10);
        v.set_first_line_number(first);
        assert_eq!(v.gutter_width(), expected_width);
        let mut buffer = OptimizedBuffer::new(40, 10);
        v.render(&mut buffer);
        // Line index 5 shows first + 5, the first number of the new width.
        assert!(
            row_text(&buffer, 5).starts_with(expected_number),
            "row 5 was {:?}, expected it to start with {expected_number:?}",
            row_text(&buffer, 5)
        );
    }
}

// The viewport must never show blank rows past the end of the file: every
// scroll mutation clamps, and content that fits cannot scroll at all.
#[test]
fn scrolling_clamps_to_content() {
    let mut v = view(100, 10);
    v.set_scroll_offset(10_000);
    assert_eq!(v.scroll_offset(), 90);
    assert_eq!(v.visible_range(), (90, 100));
    v.scroll_by(i64::MIN);
    assert_eq!(v.scroll_offset(), 0);

    let mut short = view(5, 10);
    short.scroll_by(100);
    assert_eq!(short.scroll_offset(), 0);
    assert_eq!(short.max_scroll_offset(), 0);
}

// Replacing the content must re-clamp the offset, or a view scrolled deep
// into a long file would render nothing after switching to a short one.
#[test]
fn set_content_reclamps_scroll() {
    let mut v = view(100, 10);
    v.set_scroll_offset(90);
    v.set_content(&sample(20));
    assert_eq!(v.scroll_offset(), 10);
    assert_eq!(v.line_count(), 20);
}

// Marks and numbers must track content lines, not screen rows — after
// scrolling, the glyph for line N has to move with line N.
#[test]
fn marks_and_numbers_follow_lines_when_scrolled() -> Result<(), &'static str> {
    let mut v = view(30, 5);
    v.set_mark(12, DiffMark::Added);
    v.set_scroll_offset(10);
    let mut buffer = OptimizedBuffer::new(40, 5);
    v.render(&mut buffer);

    // Line 12 is the third visible row (offset 10). Gutter is 5 wide
    // (2 digits + 2 padding + 1 mark column); the glyph sits in the last
    // gutter column and the number "13" right-aligned before it.
    let gutter_w = v.gutter_width();
    assert_eq!(gutter_w, 5);
    let mark_cell = buffer.get(gutter_w - 1, 2).ok_or("missing mark cell")?;
    assert_eq!(mark_cell.content.as_char(), Some('+'));
    assert!(row_text(&buffer, 2).starts_with(" 13"));
    // The row above (line 11) carries no mark.
    let unmarked_cell = buffer.get(gutter_w - 1, 1).ok_or("missing unmarked cell")?;
    assert_eq!(unmarked_cell.content.as_char(), None);
    assert!(row_text(&buffer, 1).starts_with(" 12"));
    Ok(())
}

// A diagnostic underline that drifts even one cell points the user at the
// wrong token, so the range must map exactly onto content columns.
#[test]
fn diagnostic_underlines_exactly_its_column_range() -> Result<(), &'static str> {
    let mut v = view(3, 3);
    v.push_diagnostic(Diagnostic {
        line: 1,
        cols: 2..5,
        severity: Severity::Error,
        message: "bad".into(),
    });
    let mut buffer = OptimizedBuffer::new(40, 3);
    v.render(&mut buffer);

    let content_x = v.gutter_width(); // viewport starts at x=0
    let underlined = |x: u32| -> Result<bool, &'static str> {
        Ok(buffer
            .get(content_x + x, 1)
            .ok_or("missing diagnostic content cell")?
            .attributes
            .contains(TextAttributes::UNDERLINE))
    };
    assert!(!underlined(1)?);
    assert!(underlined(2)?);
    assert!(underlined(3)?);
    assert!(underlined(4)?);
    assert!(!underlined(5)?);
    // The underlined cells adopt the severity color; adjacent cells keep baseline fg.
    let underlined_cell = buffer
        .get(content_x + 2, 1)
        .ok_or("missing underlined cell")?;
    let adjacent_cell = buffer
        .get(content_x + 5, 1)
        .ok_or("missing adjacent cell")?;
    assert_eq!(underlined_cell.fg, Severity::Error.color());
    assert_eq!(adjacent_cell.fg, v.theme().foreground());
    assert_ne!(underlined_cell.fg, adjacent_cell.fg);
    Ok(())
}

// Diagnostics on scrolled-out lines must not paint anything: their row
// slot on screen belongs to a different line.
#[test]
fn offscreen_diagnostics_do_not_draw() -> Result<(), &'static str> {
    let mut v = view(30, 3);
    v.push_diagnostic(Diagnostic {
        line: 20,
        cols: 0..4,
        severity: Severity::Error,
        message: "far away".into(),
    });
    let mut buffer = OptimizedBuffer::new(40, 3);
    v.render(&mut buffer); // offset 0: lines 0..3 visible

    let mut underlined_count = 0usize;
    for y in 0..3 {
        for x in 0..buffer.width() {
            let cell = buffer.get(x, y).ok_or("missing offscreen buffer cell")?;
            if cell.attributes.contains(TextAttributes::UNDERLINE) {
                underlined_count += 1;
            }
        }
    }
    assert_eq!(
        underlined_count, 0,
        "no underline may appear while line 20 is offscreen"
    );
    let top_gutter = buffer.get(0, 0).ok_or("missing offscreen gutter cell")?;
    assert_eq!(top_gutter.content.as_char(), None);

    // Positive control: once scrolled to line 20, both the gutter glyph and underline render.
    v.set_scroll_offset(20);
    let mut scrolled = OptimizedBuffer::new(40, 3);
    v.render(&mut scrolled);
    let content_x = v.gutter_width();
    let scrolled_gutter = scrolled.get(0, 0).ok_or("missing scrolled gutter cell")?;
    assert_eq!(scrolled_gutter.content.as_char(), Some('x'));
    let scrolled_cell = scrolled
        .get(content_x, 0)
        .ok_or("missing scrolled diagnostic cell")?;
    assert!(scrolled_cell.attributes.contains(TextAttributes::UNDERLINE));
    assert_eq!(scrolled_cell.fg, Severity::Error.color());
    Ok(())
}

// When several diagnostics share a line the gutter has one glyph cell, so
// the most severe one must win — hiding an error behind a hint would
// misreport the line's health.
#[test]
fn most_severe_diagnostic_wins_the_gutter_glyph() -> Result<(), &'static str> {
    let mut v = view(3, 3);
    for severity in [Severity::Hint, Severity::Error, Severity::Warning] {
        v.push_diagnostic(Diagnostic {
            line: 0,
            cols: 0..0,
            severity,
            message: String::new(),
        });
    }
    for severity in [Severity::Hint, Severity::Warning] {
        v.push_diagnostic(Diagnostic {
            line: 1,
            cols: 0..0,
            severity,
            message: String::new(),
        });
    }
    v.push_diagnostic(Diagnostic {
        line: 2,
        cols: 0..0,
        severity: Severity::Hint,
        message: String::new(),
    });
    let mut buffer = OptimizedBuffer::new(40, 3);
    v.render(&mut buffer);

    let err_cell = buffer.get(0, 0).ok_or("missing error gutter cell")?;
    let warn_cell = buffer.get(0, 1).ok_or("missing warning gutter cell")?;
    let hint_cell = buffer.get(0, 2).ok_or("missing hint gutter cell")?;
    assert_eq!(err_cell.content.as_char(), Some('x'));
    assert_eq!(err_cell.fg, Severity::Error.color());
    assert_eq!(warn_cell.content.as_char(), Some('!'));
    assert_eq!(warn_cell.fg, Severity::Warning.color());
    assert_eq!(hint_cell.content.as_char(), Some('*'));
    assert_eq!(hint_cell.fg, Severity::Hint.color());
    assert_ne!(err_cell.fg, warn_cell.fg);
    Ok(())
}

// Without a tokenizer the viewer must still show the code (upstream's
// draw-unstyled-text fallback); with one, token kinds must restyle it.
#[test]
fn plain_fallback_and_highlight_styles() -> Result<(), &'static str> {
    let mut v = CodeView::new("fn main() {}", Rect::new(0, 0, 40, 3));
    let mut plain = OptimizedBuffer::new(40, 3);
    v.render(&mut plain);
    let content_x = v.gutter_width();
    assert!(row_text(&plain, 0).ends_with("fn main() {}"));
    let plain_fg = plain.get(content_x, 0).ok_or("missing plain cell")?.fg;
    assert_eq!(plain_fg, v.theme().foreground());

    v.highlight(&RustTokenizer::new());
    let mut styled = OptimizedBuffer::new(40, 3);
    v.render(&mut styled);
    // Same text, but the `fn` keyword now carries the keyword style.
    assert!(row_text(&styled, 0).ends_with("fn main() {}"));
    let keyword_fg = styled.get(content_x, 0).ok_or("missing styled cell")?.fg;
    assert_ne!(keyword_fg, plain_fg);
    Ok(())
}

// Default background is transparent (matching upstream TextBufferRenderable)
// so underlying buffer cells show through unless a caller opts into an
// explicit background color such as `Theme::background()`.
#[test]
fn code_area_defaults_transparent_and_explicit_background_fills_area() -> Result<(), &'static str> {
    let mut v = CodeView::new("fn main() {}\nlet x = 1;", Rect::new(0, 0, 40, 6));
    v.set_theme(Theme::light());
    assert_eq!(v.background(), None, "default background must be None");

    let mut transparent_buf = OptimizedBuffer::new(40, 6);
    transparent_buf.clear(Rgba::BLACK);
    v.render(&mut transparent_buf);

    let content_x = v.gutter_width();
    let theme = v.theme();
    // Default transparent background preserves underlying buffer cells.
    let glyph = transparent_buf
        .get(content_x, 0)
        .ok_or("missing glyph cell")?;
    assert_eq!(glyph.content.as_char(), Some('f'));
    assert_eq!(glyph.bg, Rgba::BLACK);
    assert_eq!(glyph.fg, theme.foreground());
    let blank_right = transparent_buf
        .get(39, 1)
        .ok_or("missing right blank cell")?;
    assert_eq!(blank_right.bg, Rgba::BLACK);
    let past_eof = transparent_buf
        .get(content_x, 5)
        .ok_or("missing past-eof content cell")?;
    assert_eq!(past_eof.bg, Rgba::BLACK);
    // The gutter still paints its own theme background.
    let gutter_cell = transparent_buf.get(0, 0).ok_or("missing gutter cell")?;
    assert_eq!(gutter_cell.bg, theme.gutter());

    // Opting into the theme background via `set_background` fills every code cell.
    let theme_bg = v.theme().background();
    v.set_background(Some(theme_bg));
    assert_eq!(v.background(), Some(theme_bg));
    let mut opaque_buf = OptimizedBuffer::new(40, 6);
    opaque_buf.clear(Rgba::BLACK);
    v.render(&mut opaque_buf);

    let glyph = opaque_buf.get(content_x, 0).ok_or("missing glyph cell")?;
    assert_eq!(glyph.content.as_char(), Some('f'));
    assert_eq!(glyph.bg, theme_bg);
    assert_eq!(glyph.fg, v.theme().foreground());
    let blank_right = opaque_buf.get(39, 1).ok_or("missing right blank cell")?;
    assert_eq!(blank_right.bg, theme_bg);
    let past_eof = opaque_buf
        .get(content_x, 5)
        .ok_or("missing past-eof content cell")?;
    assert_eq!(past_eof.bg, theme_bg);
    let gutter_cell = opaque_buf.get(0, 0).ok_or("missing gutter cell")?;
    assert_eq!(gutter_cell.bg, v.theme().gutter());
    Ok(())
}

// The baseline must come from the theme rather than a hard-coded color:
// a theme that sets a default style has to reach unhighlighted code.
#[test]
fn baseline_style_follows_the_theme_default_style() -> Result<(), &'static str> {
    let mut v = CodeView::new("plain", Rect::new(0, 0, 20, 2));
    let tinted = Rgba::from_rgb_u8(0x11, 0x99, 0x33);
    v.set_theme(Theme::light().with_default_style(Style::fg(tinted).with_italic()));
    let mut buffer = OptimizedBuffer::new(20, 2);
    v.render(&mut buffer);
    let cell = buffer
        .get(v.gutter_width(), 0)
        .ok_or("missing baseline cell")?;
    assert_eq!(cell.content.as_char(), Some('p'));
    assert_eq!(cell.fg, tinted);
    assert_eq!(cell.bg, Rgba::TRANSPARENT);
    assert_ne!(cell.fg, Theme::light().foreground());
    assert!(cell.attributes.contains(TextAttributes::ITALIC));
    Ok(())
}

// Fence info strings arrive as markdown wrote them: aliased, cased, with
// trailing attributes. They must normalize before the tokenizer lookup or
// a ```rs block renders unhighlighted next to an identical ```rust block.
#[test]
fn fence_info_aliases_resolve_to_the_same_highlighting() -> Result<(), &'static str> {
    let registry = TokenizerRegistry::with_builtins();
    let render_with = |info: &str| -> Result<(bool, Rgba), &'static str> {
        let mut v = CodeView::new("fn main() {}", Rect::new(0, 0, 40, 2));
        let matched = v.highlight_fence(&registry, info);
        let mut buffer = OptimizedBuffer::new(40, 2);
        v.render(&mut buffer);
        let fg = buffer
            .get(v.gutter_width(), 0)
            .ok_or("missing highlighted cell")?
            .fg;
        Ok((matched, fg))
    };

    let (matched, canonical_fg) = render_with("rust")?;
    assert!(matched);
    for info in [
        "rs",
        "RS",
        "Rust",
        "rs,ignore",
        "rs no_run",
        "rs{.line-numbers}",
    ] {
        let (matched, fg) = render_with(info)?;
        assert!(matched, "{info:?} should resolve to the rust tokenizer");
        assert_eq!(fg, canonical_fg, "{info:?} highlighted differently");
    }

    // An unknown language is not an error: it falls back to plain text.
    let (matched, fg) = render_with("cobol")?;
    assert!(!matched);
    assert_ne!(fg, canonical_fg);
    assert!(!render_with("")?.0);
    Ok(())
}

// The current-line tint orients the user; it must cover the content area
// of exactly the selected line.
#[test]
fn current_line_tints_its_content_row() -> Result<(), &'static str> {
    let mut v = view(5, 5);
    v.set_current_line(Some(2));
    let mut buffer = OptimizedBuffer::new(40, 5);
    v.render(&mut buffer);
    let last_x = buffer.width() - 1;
    let current_cell = buffer.get(last_x, 2).ok_or("missing current row cell")?;
    let other_cell = buffer
        .get(last_x, 1)
        .ok_or("missing non-current row cell")?;
    assert_eq!(current_cell.bg, v.theme().selection());
    assert_eq!(other_cell.bg, Rgba::TRANSPARENT);
    assert_ne!(other_cell.bg, v.theme().selection());
    Ok(())
}

// Long lines must clip at the viewport edge, never spill into whatever is
// drawn to the right of the view.
#[test]
fn long_lines_clip_at_the_viewport_edge() -> Result<(), &'static str> {
    let long = "x".repeat(100);
    let v = CodeView::new(&long, Rect::new(0, 0, 20, 3));
    let mut buffer = OptimizedBuffer::new(40, 3);
    v.render(&mut buffer);
    let inside_edge = buffer.get(19, 0).ok_or("missing inside-edge cell")?;
    let outside_edge = buffer.get(20, 0).ok_or("missing outside-edge cell")?;
    assert_eq!(inside_edge.content.as_char(), Some('x'));
    assert_eq!(outside_edge.content.as_char(), None);
    Ok(())
}

#[test]
fn a_line_number_override_replaces_the_sequential_number() {
    let mut v = CodeView::new("a\nb", Rect::new(0, 0, 20, 4));
    v.set_line_number(1, Some(400));
    assert_eq!(v.displayed_line_number(0), Some(1));
    assert_eq!(v.displayed_line_number(1), Some(400));
}

#[test]
fn a_line_number_override_of_none_hides_the_number() {
    let mut v = CodeView::new("a\nb", Rect::new(0, 0, 20, 4));
    v.set_line_number(1, None);
    assert_eq!(v.displayed_line_number(1), None);

    let mut buffer = OptimizedBuffer::new(20, 4);
    v.render(&mut buffer);
    let row: String = (0..v.gutter_width())
        .filter_map(|x| buffer.get(x, 1).and_then(|cell| cell.content.as_char()))
        .collect();
    assert!(row.trim().is_empty(), "{row:?}");
}

#[test]
fn a_wide_line_number_override_widens_the_gutter() {
    let mut v = CodeView::new("a", Rect::new(0, 0, 20, 4));
    let before = v.gutter_width();
    v.set_line_number(0, Some(123_456));
    assert!(v.gutter_width() > before);
}

#[test]
fn clearing_the_overrides_returns_to_sequential_numbering() {
    let mut v = CodeView::new("a\nb", Rect::new(0, 0, 20, 4));
    v.set_line_number(1, Some(400));
    v.clear_line_numbers();
    assert_eq!(v.displayed_line_number(1), Some(2));
}

#[test]
fn replacing_the_content_drops_the_overrides() {
    // The overrides addressed rows of a document that is no longer here.
    let mut v = CodeView::new("a\nb", Rect::new(0, 0, 20, 4));
    v.set_line_number(1, Some(400));
    v.set_content("x\ny");
    assert_eq!(v.displayed_line_number(1), Some(2));
}

#[test]
fn diagnostic_underline_replaces_only_foreground_colour_intent() -> Result<(), &'static str> {
    use crate::cell::{Ansi16Color, Cell, CellColorIntent};

    let mut buffer = OptimizedBuffer::new(3, 1);
    let mut original = Cell::new('a', Style::fg(Rgba::WHITE).with_bg(Rgba::BLACK));
    original.fg_intent = CellColorIntent::Named(Ansi16Color::White);
    original.bg_intent = CellColorIntent::Default;
    for x in 0..3 {
        buffer.set(x, 0, original);
    }
    let diagnostic = Diagnostic {
        line: 0,
        cols: 1..2,
        severity: Severity::Warning,
        message: "warning".into(),
    };
    apply_underline(&mut buffer, (0, 3), 0, &diagnostic, 0);
    let underlined = buffer.get(1, 0).ok_or("missing underlined cell")?;
    assert_eq!(
        (underlined.fg.to_rgb_u8(), underlined.fg_intent),
        ((245, 158, 11), CellColorIntent::Rgba)
    );
    assert_eq!(
        (underlined.bg, underlined.bg_intent),
        (Rgba::BLACK, CellColorIntent::Default)
    );
    assert!(underlined.attributes.contains(TextAttributes::UNDERLINE));
    assert_eq!(buffer.get(0, 0), Some(&original));
    assert_eq!(buffer.get(2, 0), Some(&original));
    Ok(())
}

#[test]
fn text_align_shifts_unwrapped_rows_in_code_view() -> Result<(), &'static str> {
    let mut v = CodeView::new("ab\nabcd", Rect::new(0, 0, 10, 2));
    v.set_show_line_numbers(false);
    // Negative control: default alignment is Start and draws at column 0.
    assert_eq!(v.text_align(), Align::Start);
    let mut start_buf = OptimizedBuffer::new(10, 2);
    v.render(&mut start_buf);
    assert_eq!(
        start_buf.get(0, 0).and_then(|c| c.content.as_char()),
        Some('a')
    );
    assert_eq!(
        start_buf.get(3, 1).and_then(|c| c.content.as_char()),
        Some('d')
    );

    v.set_text_align(Align::Center);
    let mut center_buf = OptimizedBuffer::new(10, 2);
    v.render(&mut center_buf);
    assert_eq!(center_buf.get(0, 0).and_then(|c| c.content.as_char()), None);
    assert_eq!(
        center_buf.get(4, 0).and_then(|c| c.content.as_char()),
        Some('a')
    );
    assert_eq!(
        center_buf.get(3, 1).and_then(|c| c.content.as_char()),
        Some('a')
    );
    assert_eq!(
        center_buf.get(6, 1).and_then(|c| c.content.as_char()),
        Some('d')
    );

    v.set_text_align(Align::End);
    let mut end_buf = OptimizedBuffer::new(10, 2);
    v.render(&mut end_buf);
    assert_eq!(
        end_buf.get(8, 0).and_then(|c| c.content.as_char()),
        Some('a')
    );
    assert_eq!(
        end_buf.get(6, 1).and_then(|c| c.content.as_char()),
        Some('a')
    );
    assert_eq!(
        end_buf.get(9, 1).and_then(|c| c.content.as_char()),
        Some('d')
    );
    Ok(())
}
