use crate::buffer::OptimizedBuffer;

use crate::cell::CellContent;
use crate::color::Rgba;
use crate::highlight::{Theme, TokenKind};
use crate::markdown::{MarkdownStyle, render_markdown_to_buffer};
use crate::unicode::display_width_char;

mod code_fences;

type MarkdownTestResult = Result<(), Box<dyn std::error::Error>>;

/// Render `md` into a fresh buffer and hand back the buffer and row count.
fn render_buffer(width: u32, md: &str) -> (OptimizedBuffer, u32) {
    let mut buffer = OptimizedBuffer::new(width, 60);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, md, &style);
    (buffer, rows)
}

/// Read painted rows back as text.
///
/// These tests assert on what a reader would see, so cells are read back as
/// strings rather than inspected one at a time.
fn lines_of(buffer: &OptimizedBuffer, rows: u32) -> Vec<String> {
    let width = buffer.width();
    (0..=rows.min(buffer.height().saturating_sub(1)))
        .map(|y| {
            (0..width)
                .map(|x| {
                    buffer
                        .get(x, y)
                        .and_then(|cell| cell.content.as_char())
                        .unwrap_or(' ')
                })
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect()
}

/// Render `md` and return the painted rows as text.
fn render_lines(width: u32, md: &str) -> Vec<String> {
    let (buffer, rows) = render_buffer(width, md);
    lines_of(&buffer, rows)
}

/// Indent of a line, or `None` for a blank line.
fn indent_of(line: &str) -> Option<usize> {
    line.find(|ch: char| !ch.is_whitespace())
}

/// Column (not byte offset) where `needle` starts in `line`.
fn column_of(line: &str, needle: &str) -> Option<usize> {
    let byte = line.find(needle)?;
    Some(line[..byte].chars().count())
}

/// Row and column of the first occurrence of `needle`.
fn position_of(lines: &[String], needle: &str) -> (u32, u32) {
    lines
        .iter()
        .enumerate()
        .find_map(|(y, line)| column_of(line, needle).map(|x| (y as u32, x as u32)))
        .unwrap_or_else(|| panic!("{needle:?} was not rendered: {lines:#?}"))
}

/// Foreground color of one painted cell.
fn fg_at(buffer: &OptimizedBuffer, x: u32, y: u32) -> Rgba {
    buffer
        .get(x, y)
        .unwrap_or_else(|| panic!("no cell at ({x}, {y})"))
        .fg
}

// Upstream anomalyco/opentui #711: table cells were given a fixed height of
// one row with hidden overflow, so any cell longer than its column was
// silently cut off. Silent truncation is the worst failure mode for a table
// — the reader cannot tell that data is missing and may act on a partial
// value. Cell text must wrap and the row must grow to hold it.
#[test]
fn backslash_escapes_render_literally_not_as_markup() {
    // Upstream anomalyco/opentui #1369: their markdown pipeline rendered a
    // backslash escape literally (kept the backslash). Ours is
    // pulldown-cmark, which resolves an escape to the literal character
    // before we ever see the text, so `\*` is the character '*' — not a
    // backslash and not emphasis (: confirms our
    // parser choice already handles this class).
    let lines = render_lines(40, r"\*not emphasized\* and \# not a heading");
    let joined = lines.join("\n");
    assert!(
        joined.contains("*not emphasized*"),
        "escaped asterisks should render as literal '*': {lines:#?}"
    );
    assert!(
        joined.contains("# not a heading"),
        "escaped hash should render as literal '#': {lines:#?}"
    );
    assert!(
        !joined.contains('\\'),
        "no backslash should survive into the rendered output: {lines:#?}"
    );
}

#[test]
fn adjacent_inline_runs_have_no_spurious_space() -> MarkdownTestResult {
    // The word-spacing bug the escape case exposed is general: any inline
    // run with no whitespace before it in the source (bold, code, a link)
    // arrives as its own pulldown-cmark Text event, and position alone
    // would insert a space before it.
    let (buffer, rows) = render_buffer(40, "before**bold**after");
    let unspaced = lines_of(&buffer, rows);
    let unspaced_line = unspaced
        .iter()
        .find(|line| !line.is_empty())
        .ok_or("missing unspaced rendered line")?;
    assert_eq!(
        unspaced_line.trim(),
        "beforeboldafter",
        "adjacent bold run must not gain a spurious space: {unspaced:?}"
    );
    let (y, bold_col) = position_of(&unspaced, "bold");
    let before_col = bold_col.saturating_sub(6);
    assert!(
        !buffer
            .get(before_col, y)
            .ok_or("missing prefix cell")?
            .attributes
            .contains(crate::style::TextAttributes::BOLD)
    );
    assert!(
        buffer
            .get(bold_col, y)
            .ok_or("missing bold cell")?
            .attributes
            .contains(crate::style::TextAttributes::BOLD)
    );

    // A real space in the source is still honored.
    let spaced = render_lines(40, "before **bold** after");
    let spaced_line = spaced
        .iter()
        .find(|line| !line.is_empty())
        .ok_or("missing spaced rendered line")?;
    assert_eq!(
        spaced_line.trim(),
        "before bold after",
        "a source space between runs must survive: {spaced:?}"
    );
    assert_ne!(unspaced_line.trim(), spaced_line.trim());
    Ok(())
}

#[test]
fn test_markdown_table_cell_wraps_instead_of_truncating() {
    let md = "| Column A | Column B | Column C |\n\
              |----------|----------|----------|\n\
              | This is a very long cell content that should wrap | Another long text here | Short |\n";
    let lines = render_lines(46, md);
    let body: Vec<&String> = lines.iter().filter(|line| line.contains('│')).collect();

    assert!(
        body.len() > 2,
        "the long row must grow past a single line: {lines:#?}"
    );
    let joined = body
        .iter()
        .map(|line| line.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    for word in "This is a very long cell content that should wrap".split(' ') {
        assert!(
            joined.contains(word),
            "word {word:?} was dropped instead of wrapped: {lines:#?}"
        );
    }
    assert!(
        !joined.contains('\u{2026}'),
        "nothing needed truncating at this width: {lines:#?}"
    );
}

// Upstream anomalyco/opentui PR #1024: the alignment markers in the
// delimiter row (`:---`, `:---:`, `---:`) were ignored, so numeric columns
// meant to line up on the right rendered ragged. Alignment is the only tool
// a markdown author has to make a column scannable, so it must be honored.
#[test]
fn test_markdown_table_column_alignment_is_honored() -> MarkdownTestResult {
    let md = "| left | center | right |\n\
              |:-----|:------:|------:|\n\
              | a | b | c |\n";
    let lines = render_lines(60, md);
    let row = lines
        .iter()
        .find(|line| line.contains('a') && line.contains('│'))
        .ok_or("data row not rendered")?;

    let chars: Vec<char> = row.chars().collect();
    let seps: Vec<usize> = chars
        .iter()
        .enumerate()
        .filter(|(_, ch)| **ch == '│')
        .map(|(index, _)| index)
        .collect();
    assert_eq!(seps.len(), 3, "one separator per column: {row:?}");

    // Column spans between the left margin and the separators.
    let cells = [
        &chars[2..seps[0]],
        &chars[seps[0] + 1..seps[1]],
        &chars[seps[1] + 1..seps[2]],
    ];
    let gaps: Vec<(usize, usize)> = cells
        .iter()
        .map(|cell| {
            let left = cell.iter().take_while(|ch| ch.is_whitespace()).count();
            let right = cell
                .iter()
                .rev()
                .take_while(|ch| ch.is_whitespace())
                .count();
            (left, right)
        })
        .collect();

    assert_eq!(gaps[0].0, 0, "`:---` must sit flush left: {row:?}");
    assert_eq!(gaps[2].1, 0, "`---:` must sit flush right: {row:?}");
    assert!(gaps[2].0 > 0, "`---:` must be padded on the left: {row:?}");
    assert!(
        gaps[1].0.abs_diff(gaps[1].1) <= 1,
        "`:---:` must be centered, got {gaps:?} in {row:?}"
    );
    Ok(())
}

// Upstream anomalyco/opentui PR #841 (filed as a failing test): a long URL
// in a table cell was split across lines, which destroys the link — the
// reader can neither click nor copy it. A word is never split by column
// wrapping; the column is widened to hold it when the terminal allows.
#[test]
fn test_markdown_table_long_url_is_not_split() {
    const URL: &str = "https://github.com/charmbracelet/glamour/issues/149#issuecomment-1234567890";
    let md = format!("| Name | Link |\n|------|------|\n| Example | {URL} |\n");

    let lines = render_lines(100, &md);
    assert!(
        lines.iter().any(|line| line.contains(URL)),
        "the URL must stay intact on one line: {lines:#?}"
    );
    assert_eq!(
        lines
            .iter()
            .filter(|line| line.contains("https://"))
            .count(),
        1,
        "the URL must not be spread over several lines: {lines:#?}"
    );

    // Too narrow to ever fit: the URL still may not be split. It is cut
    // with an ellipsis so the loss is visible rather than silent.
    let narrow = render_lines(40, &md);
    let url_lines: Vec<&String> = narrow
        .iter()
        .filter(|line| line.contains("https://"))
        .collect();
    assert_eq!(
        url_lines.len(),
        1,
        "a URL too wide for its column keeps one line: {narrow:#?}"
    );
    assert!(
        url_lines[0].contains('\u{2026}'),
        "a cut URL must show it was cut: {narrow:#?}"
    );
}

// Upstream anomalyco/opentui PR #826: when a list item wrapped, the
// continuation lines fell back to column 0 instead of staying under the
// item's own text, so the list stopped reading as a list. Continuation
// lines must hang under the item's text — level with the first word, past
// the marker — and one item must never be painted over another.
#[test]
fn test_markdown_wrapped_list_item_keeps_hanging_indent() -> MarkdownTestResult {
    let md = "- This is a long list item that must wrap across lines\n- second\n";
    let lines = render_lines(30, md);
    let written: Vec<&String> = lines.iter().filter(|line| !line.is_empty()).collect();

    let marker_column = indent_of(written[0]).ok_or("first item not rendered")?;
    // "• " is two columns wide, so the text hangs two columns further in.
    let text_column = marker_column + 2;
    assert_eq!(
        column_of(written[0], "This"),
        Some(text_column),
        "the item's first word starts after its marker: {lines:#?}"
    );
    for line in &written {
        let expected = if line.contains('\u{2022}') {
            marker_column
        } else {
            text_column
        };
        assert_eq!(
            indent_of(line),
            Some(expected),
            "wrapped lines hang under the item text, markers sit at the item indent: {lines:#?}"
        );
    }
    assert!(
        written
            .iter()
            .any(|line| line.trim() == format!("{} second", '\u{2022}')),
        "the next item must start its own line, not overwrite the wrap: {lines:#?}"
    );
    let joined = written
        .iter()
        .map(|line| line.trim())
        .collect::<Vec<_>>()
        .join(" ");
    for word in "This is a long list item that must wrap across lines".split(' ') {
        assert!(
            joined.contains(word),
            "word {word:?} lost while wrapping: {lines:#?}"
        );
    }
    Ok(())
}

// Companion to PR #826: indentation is the only cue that a nested list is
// nested, so a child list must sit further right than its parent.
#[test]
fn test_markdown_nested_list_indents_under_parent() -> MarkdownTestResult {
    let lines = render_lines(40, "- outer\n  - inner\n");
    let outer_line = lines
        .iter()
        .find(|line| line.contains("outer"))
        .ok_or("outer item not rendered")?;
    let inner_line = lines
        .iter()
        .find(|line| line.contains("inner"))
        .ok_or("inner item not rendered")?;
    let outer = indent_of(outer_line).ok_or("outer indent missing")?;
    let inner = indent_of(inner_line).ok_or("inner indent missing")?;
    assert_eq!(outer_line.trim(), format!("{} outer", '\u{2022}'));
    assert_eq!(inner_line.trim(), format!("{} inner", '\u{2022}'));
    assert_ne!(inner, outer);
    assert!(
        inner > outer,
        "nested item must be indented past its parent: {lines:#?}"
    );
    Ok(())
}

// Upstream anomalyco/opentui PR #898: a `---` thematic break at the start of
// a block was read as the opening fence of a YAML frontmatter block, and
// everything after it rendered as unstyled metadata. A rule is a rule: the
// document after it must still render as markdown.
#[test]
fn test_markdown_leading_rule_is_not_frontmatter() -> MarkdownTestResult {
    let style = MarkdownStyle::default();
    let (buffer, rows) = render_buffer(40, "---\n\n# Heading\n\nBody text here.\n");
    let lines = lines_of(&buffer, rows);

    assert!(
        lines
            .iter()
            .any(|line| line.chars().filter(|ch| *ch == style.rule_char).count() > 3),
        "the leading `---` must render as a rule: {lines:#?}"
    );

    let (y, x) = lines
        .iter()
        .enumerate()
        .find_map(|(y, line)| line.find("Heading").map(|x| (y as u32, x as u32)))
        .ok_or("heading after the rule was swallowed")?;
    assert_eq!(lines[y as usize].trim(), "Heading");
    let cell = buffer.get(x, y).ok_or("heading cell missing")?;
    assert_eq!(cell.content.as_char(), Some('H'));
    assert!(
        cell.attributes.contains(crate::style::TextAttributes::BOLD),
        "the heading must still be styled as a heading, not as metadata"
    );
    let body_line = lines
        .iter()
        .find(|line| line.contains("Body text here."))
        .ok_or("body after the rule was swallowed")?;
    assert_eq!(body_line.trim(), "Body text here.");
    Ok(())
}

// Companion to PR #898: we do not parse YAML frontmatter, so a frontmatter
// block renders as ordinary markdown. What must never happen is the failure
// the upstream bug caused — content disappearing between two `---` lines.
#[test]
fn test_markdown_frontmatter_block_swallows_nothing() {
    let lines = render_lines(40, "---\ntitle: Doc\n---\n\n# Heading\n\nBody.\n");
    let joined = lines.join("\n");
    for expected in ["title", "Doc", "Heading", "Body."] {
        assert!(
            joined.contains(expected),
            "{expected:?} disappeared into a frontmatter block: {lines:#?}"
        );
    }
}

// Upstream anomalyco/opentui PR #1195 covers markdown streamed into a
// scroll region. Our renderer is one-shot, so the equivalent is re-rendering
// a document that grows: already-painted rows must not move, and a reused
// renderer must not carry state (list depth, table capture) between renders.
#[test]
fn test_markdown_growing_document_renders_stably() {
    let steps = [
        "# Title",
        "# Title\n\nFirst paragraph of the answer.",
        "# Title\n\nFirst paragraph of the answer.\n\n- one\n- two",
        "# Title\n\nFirst paragraph of the answer.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |",
    ];

    let mut streaming = crate::markdown::MarkdownRenderer::new(MarkdownStyle::default());
    let mut previous: Vec<String> = Vec::new();
    for step in steps {
        let mut buffer = OptimizedBuffer::new(40, 60);
        buffer.clear(Rgba::BLACK);
        let rows = streaming.render_to(&mut buffer, 0, 0, step);
        let streamed = lines_of(&buffer, rows);

        let fresh = render_lines(40, step);
        assert_eq!(
            streamed, fresh,
            "a reused renderer must match a fresh one for {step:?}"
        );

        let settled = previous.len().saturating_sub(1);
        assert_eq!(
            streamed[..settled],
            previous[..settled],
            "rows already shown must not move when the document grows: {step:?}"
        );
        previous = streamed;
    }
}

#[test]
fn test_markdown_empty_input() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "", &style);
    assert_eq!(rows, 0);
}

// The margin applies to every block, including the first one: a document
// whose first heading sits flush against the left edge while everything
// below it is indented reads as a layout error.
#[test]
fn test_markdown_heading_rendered() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "# Hello", &style);
    assert!(rows > 0);

    let mut found = false;
    for y in 0..rows {
        if let Some(cell) = buffer.get(style.margin, y) {
            if cell.content.as_char() == Some('H') {
                found = true;
                assert!(
                    cell.attributes.contains(crate::style::TextAttributes::BOLD),
                    "H1 text should be bold"
                );
                break;
            }
        }
    }
    assert!(found, "Heading text not found at the margin");
}

#[test]
fn test_markdown_paragraph_rendered() -> MarkdownTestResult {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "Simple paragraph text.", &style);
    assert!(rows > 0);
    let lines = lines_of(&buffer, rows);
    let (y, x) = position_of(&lines, "Simple paragraph text.");
    assert_eq!(x, style.margin);
    assert_eq!(lines[y as usize].trim(), "Simple paragraph text.");
    let first_cell = buffer.get(x, y).ok_or("missing paragraph first cell")?;
    assert_eq!(first_cell.content.as_char(), Some('S'));
    assert!(
        !first_cell
            .attributes
            .contains(crate::style::TextAttributes::BOLD)
    );
    Ok(())
}

#[test]
fn test_markdown_multiple_elements() -> MarkdownTestResult {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let md = "# Title\n\nSome **bold** text.\n\n- Item 1\n- Item 2\n\n---\n\n> A quote";
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, md, &style);
    assert!(rows > 3, "Multiple elements should produce several rows");
    let lines = lines_of(&buffer, rows);
    let (title_row, title_col) = position_of(&lines, "Title");
    let (body_row, _) = position_of(&lines, "Some bold text.");
    let (item1_row, _) = position_of(&lines, "Item 1");
    let (item2_row, _) = position_of(&lines, "Item 2");
    let (quote_row, _) = position_of(&lines, "A quote");
    assert!(title_row < body_row);
    assert!(body_row < item1_row);
    assert!(item1_row < item2_row);
    assert!(item2_row < quote_row);
    assert_eq!(
        lines[item1_row as usize].trim(),
        format!("{} Item 1", '\u{2022}')
    );
    assert_eq!(
        lines[item2_row as usize].trim(),
        format!("{} Item 2", '\u{2022}')
    );
    let title_cell = buffer
        .get(title_col, title_row)
        .ok_or("missing title cell")?;
    assert!(
        title_cell
            .attributes
            .contains(crate::style::TextAttributes::BOLD)
    );
    Ok(())
}

// `render_to` takes an origin so a document can be placed inside a pane.
// Every left edge — margin, list indent, rule, table — must be measured
// from that origin. When only the first block honoured it and the rest fell
// back to the absolute margin, a document rendered into a pane came out
// ragged, and the old test could not see it because it only counted rows.
#[test]
fn test_markdown_render_to_buffer_respects_offset() {
    const ORIGIN: u32 = 7;
    const MD: &str = "# Title\n\n\
                      A paragraph long enough to wrap at this width.\n\n\
                      - first item\n- second item\n\n\
                      ---\n\n\
                      ```rust\nlet x = 42;\n```\n\n\
                      | a | b |\n|---|---|\n| 1 | 2 |\n";

    let base = render_lines(40, MD);

    let mut shifted_buffer = OptimizedBuffer::new(40 + ORIGIN, 60);
    shifted_buffer.clear(Rgba::BLACK);
    let rows = render_markdown_to_buffer(
        &mut shifted_buffer,
        ORIGIN,
        0,
        MD,
        &MarkdownStyle::default(),
    );
    let shifted = lines_of(&shifted_buffer, rows);

    assert_eq!(
        shifted.len(),
        base.len(),
        "the origin must not change how many rows the document takes"
    );
    for (index, (base_line, shifted_line)) in base.iter().zip(&shifted).enumerate() {
        let expected = if base_line.is_empty() {
            String::new()
        } else {
            format!("{}{base_line}", " ".repeat(ORIGIN as usize))
        };
        assert_eq!(
            *shifted_line, expected,
            "row {index} must be the same content shifted by the origin\n\
             at origin 0: {base:#?}\nat origin {ORIGIN}: {shifted:#?}"
        );
    }
}

// pulldown-cmark emits no text for a list marker, so without one drawn here
// a list rendered as bare indented text and stopped reading as a list.
#[test]
fn test_markdown_unordered_list_draws_bullets() {
    let lines = render_lines(40, "- alpha\n- beta\n");
    for item in ["alpha", "beta"] {
        let (row, _) = position_of(&lines, item);
        assert_eq!(
            lines[row as usize].trim(),
            format!("{} {item}", '\u{2022}'),
            "each unordered item is marked with a bullet: {lines:#?}"
        );
    }
}

// An ordered list's numbers are its content: they tell the reader the order
// and the count, so they must be drawn and must count up.
#[test]
fn test_markdown_ordered_list_numbers_items() {
    let lines = render_lines(40, "3. third\n4. fourth\n5. fifth\n");
    for (number, item) in [(3, "third"), (4, "fourth"), (5, "fifth")] {
        let (row, _) = position_of(&lines, item);
        assert_eq!(
            lines[row as usize].trim(),
            format!("{number}. {item}"),
            "ordered items keep the author's numbering: {lines:#?}"
        );
    }
}

// A two-column character (CJK, emoji) must own two buffer columns. Drawing
// one cell per character and measuring the same way is self-consistent but
// wrong on screen: the glyph paints over the next cell and the line runs
// past the wrap width.
#[test]
fn test_markdown_wide_characters_do_not_overrun_the_wrap_width() {
    const WIDTH: u32 = 20;
    let md = "漢字漢字 漢字漢字 漢字漢字 🎉🎉 tail\n";
    let (buffer, rows) = render_buffer(WIDTH, md);

    let mut wide_chars_checked = 0usize;
    for y in 0..=rows {
        for x in 0..WIDTH {
            let Some(ch) = buffer.get(x, y).and_then(|cell| cell.content.as_char()) else {
                continue;
            };
            if display_width_char(ch) == 2 {
                wide_chars_checked += 1;
                assert!(
                    matches!(
                        buffer.get(x + 1, y).map(|cell| cell.content),
                        Some(CellContent::Continuation)
                    ),
                    "{ch:?} at ({x}, {y}) must reserve its second column"
                );
            }
        }
    }
    assert!(
        wide_chars_checked > 0,
        "expected wide characters to be rendered and checked"
    );

    // Nothing may be pushed off the right edge by the mis-measurement.
    let mut seen = String::new();
    for y in 0..=rows {
        let mut x = 0;
        while x < WIDTH {
            if let Some(ch) = buffer.get(x, y).and_then(|cell| cell.content.as_char()) {
                seen.push(ch);
                x += display_width_char(ch).max(1) as u32;
            } else {
                x += 1;
            }
        }
    }
    assert!(
        !seen.is_empty(),
        "rendered markdown output must not be empty"
    );
    for word in md.split_whitespace() {
        assert!(
            seen.contains(word),
            "word {word:?} was lost or clipped: {seen:?}"
        );
    }
}

// Upstream #799: splitting a wide CJK run at a wrap boundary must paint
// every glyph once. These expected rows catch both duplication and loss.
#[test]
fn test_markdown_cjk_wrap_paints_each_boundary_glyph_once() {
    for (width, expected) in [
        (6, vec!["你 好", "世 界"]),
        (7, vec!["你 好", "世 界"]),
        (8, vec!["你 好 世", "界"]),
        (10, vec!["你 好 世 界"]),
    ] {
        let visible: Vec<_> = render_lines(width, "你好世界")
            .into_iter()
            .filter(|line| !line.trim().is_empty())
            .map(|line| line.trim_start().to_string())
            .collect();
        // `render_lines` represents each wide glyph's continuation cell
        // as a space, so these literals also fix the expected columns.
        assert_eq!(visible, expected, "buffer width {width}");
    }
}

#[test]
fn test_markdown_style_customization() -> MarkdownTestResult {
    let custom = MarkdownStyle {
        h1: crate::style::Style::fg(Rgba::RED).with_bold(),
        ..MarkdownStyle::default()
    };
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "# Red Heading", &custom);
    assert!(rows > 0);
    let lines = lines_of(&buffer, rows);
    let (y, x) = position_of(&lines, "Red Heading");
    let cell = buffer.get(x, y).ok_or("missing custom heading cell")?;
    assert_eq!(cell.content.as_char(), Some('R'));
    assert_eq!(cell.fg, Rgba::RED);
    assert!(cell.attributes.contains(crate::style::TextAttributes::BOLD));

    let (default_buf, default_rows) = render_buffer(80, "# Red Heading");
    let default_lines = lines_of(&default_buf, default_rows);
    let (dy, dx) = position_of(&default_lines, "Red Heading");
    let default_cell = default_buf
        .get(dx, dy)
        .ok_or("missing default heading cell")?;
    assert_ne!(cell.fg, default_cell.fg);
    Ok(())
}

#[test]
fn test_markdown_horizontal_rule() -> MarkdownTestResult {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "---", &style);
    assert!(rows > 0);
    let lines = lines_of(&buffer, rows);
    let (rule_row, rule_line) = lines
        .iter()
        .enumerate()
        .find(|(_, line)| line.contains(style.rule_char))
        .ok_or("horizontal rule not rendered")?;
    let rule_count = rule_line
        .chars()
        .filter(|ch| *ch == style.rule_char)
        .count();
    assert!(
        rule_count >= 10,
        "rule should span multiple columns, got {rule_count}: {lines:?}"
    );
    let first_rule_cell = buffer
        .get(style.margin, rule_row as u32)
        .ok_or("missing rule cell at margin")?;
    assert_eq!(first_rule_cell.content.as_char(), Some(style.rule_char));
    Ok(())
}

#[test]
fn test_markdown_task_list() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "- [x] Done\n- [ ] Todo", &style);
    // One row per item, each with its own box.
    let lines = lines_of(&buffer, rows);
    let done = lines.iter().position(|line| line.contains("Done"));
    let todo = lines.iter().position(|line| line.contains("Todo"));
    assert!(
        done.is_some_and(|row| lines[row].contains("[x]")),
        "{lines:?}"
    );
    assert!(
        todo.is_some_and(|row| lines[row].contains("[ ]")),
        "{lines:?}"
    );
    assert!(done < todo);
}

// Upstream's grid table is boxed on all four sides, and a rendered table
// that opens on the left reads as cut off. `table_outer_border` closes the
// left edge; without it the edge stays open, as before, so existing layouts
// do not move.
#[test]
fn test_markdown_table_outer_border_closes_the_left_edge() {
    use crate::markdown::{MarkdownOptions, MarkdownRenderer};
    let md = "| Name | Value |\n|---|---|\n| a | 1 |\n| b | 2 |\n";
    let draw = |outer: bool| {
        let mut buffer = OptimizedBuffer::new(30, 10);
        buffer.clear(Rgba::BLACK);
        let options = MarkdownOptions {
            table_cell_padding: true,
            upstream_block_layout: true,
            table_outer_border: outer,
            ..MarkdownOptions::default()
        };
        let style = MarkdownStyle {
            margin: 0,
            ..MarkdownStyle::default()
        };
        MarkdownRenderer::with_options(style, options).render_to(&mut buffer, 0, 0, md);
        lines_of(&buffer, 6)
    };
    let boxed = draw(true);
    let expected = [
        "┌──────┬───────┐",
        "│ Name │ Value │",
        "├──────┼───────┤",
        "│ a    │ 1     │",
        "│ b    │ 2     │",
        "└──────┴───────┘",
    ];
    assert_eq!(&boxed[..6], &expected[..], "{boxed:#?}");
    let open = draw(false);
    assert_eq!(open[0], "─────┬───────┐", "{open:#?}");
    assert_eq!(open[1], "Name │ Value │", "{open:#?}");
}

// Operator order 2026-11-04 ("add outline to rows"): `table_row_rules`
// draws a rule between body rows, so each row reads as its own box. The
// rule takes one row each and none follows the last body row; without the
// option the rows touch, as before.
#[test]
fn test_markdown_table_row_rules_outline_each_body_row() {
    use crate::markdown::{MarkdownOptions, MarkdownRenderer};
    let md = "| Name | Value |\n|---|---|\n| a | 1 |\n| b | 2 |\n| c | 3 |\n";
    let draw = |row_rules: bool| {
        let mut buffer = OptimizedBuffer::new(30, 12);
        buffer.clear(Rgba::BLACK);
        let options = MarkdownOptions {
            table_cell_padding: true,
            upstream_block_layout: true,
            table_outer_border: true,
            table_row_rules: row_rules,
            ..MarkdownOptions::default()
        };
        let style = MarkdownStyle {
            margin: 0,
            ..MarkdownStyle::default()
        };
        let rows = MarkdownRenderer::with_options(style, options).render_to(&mut buffer, 0, 0, md);
        (rows, lines_of(&buffer, 10))
    };
    let (rows, outlined) = draw(true);
    let expected = [
        "┌──────┬───────┐",
        "│ Name │ Value │",
        "├──────┼───────┤",
        "│ a    │ 1     │",
        "├──────┼───────┤",
        "│ b    │ 2     │",
        "├──────┼───────┤",
        "│ c    │ 3     │",
        "└──────┴───────┘",
    ];
    assert_eq!(&outlined[..9], &expected[..], "{outlined:#?}");
    let (plain_rows, plain) = draw(false);
    assert_eq!(plain[3], "│ a    │ 1     │", "{plain:#?}");
    assert_eq!(plain[4], "│ b    │ 2     │", "{plain:#?}");
    assert_eq!(rows, plain_rows + 2, "two rules add two rows");
}
