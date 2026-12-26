//! Markdown code blocks and fenced code: line structure, highlighting and
//! per-language token styles.

use super::*;

#[test]
fn test_markdown_code_block_rendered() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    let style = MarkdownStyle::default();
    let rows = render_markdown_to_buffer(&mut buffer, 0, 0, "```\nlet x = 42;\n```", &style);
    // The fence lines are not drawn; the code line is, as written.
    let lines = lines_of(&buffer, rows);
    assert!(
        lines.iter().any(|line| line.contains("let x = 42;")),
        "{lines:?}"
    );
    assert!(!lines.iter().any(|line| line.contains("```")), "{lines:?}");
}

// A fenced code block's newlines are content, not spacing. The paragraph
// path splits on whitespace, so routing a code block through it collapsed
// the whole block onto one run-on line and destroyed the indentation and
// blank lines that make code readable.
#[test]
fn test_markdown_code_block_preserves_line_structure() {
    let source = ["fn main() {", "", "    let x = 42;", "}"];
    let md = format!("```rust\n{}\n```\n", source.join("\n"));
    let lines = render_lines(60, &md);

    let (first_row, left) = position_of(&lines, "fn main");
    for (offset, expected) in source.iter().enumerate() {
        let row = &lines[first_row as usize + offset];
        let painted = row.get(left as usize..).unwrap_or("").trim_end();
        assert_eq!(
            painted,
            expected.trim_end(),
            "source line {offset} must occupy its own buffer row: {lines:#?}"
        );
    }
    assert!(
        !lines.iter().any(|line| line.contains("fn main() { let x")),
        "code lines must not be flowed together like a paragraph: {lines:#?}"
    );
}

// Indentation carries meaning in code, so an indented (non-fenced) block
// must keep its line structure too, even with no language to highlight.
#[test]
fn test_markdown_indented_code_block_preserves_line_structure() {
    let lines = render_lines(60, "    one\n    two\n");
    let (row, _) = position_of(&lines, "one");
    assert!(
        lines[row as usize + 1].contains("two"),
        "each indented code line keeps its own row: {lines:#?}"
    );
}

// A fence names its language so the block can be highlighted; discarding it
// meant every code block rendered in one flat color. Aliases must resolve
// (```rs is ```rust), and a language we have no tokenizer for must fall
// back to plain text rather than losing the block.
#[test]
fn test_markdown_fenced_code_block_is_highlighted_by_language() -> Result<(), &'static str> {
    let theme = Theme::dark();
    let keyword = theme
        .style_for(TokenKind::Keyword)
        .fg
        .ok_or("dark theme must color keywords")?;
    let number = theme
        .style_for(TokenKind::Number)
        .fg
        .ok_or("dark theme must color numbers")?;
    let plain = MarkdownStyle::default()
        .code_block
        .fg
        .ok_or("code blocks have a foreground")?;

    let (buffer, rows) = render_buffer(60, "```rust\nlet x = 42;\n```\n");
    let lines = lines_of(&buffer, rows);
    let (row, left) = position_of(&lines, "let x = 42;");
    assert_eq!(
        fg_at(&buffer, left, row),
        keyword,
        "`let` must be painted as a keyword: {lines:#?}"
    );
    assert_eq!(
        fg_at(&buffer, left + 8, row),
        number,
        "`42` must be painted as a number: {lines:#?}"
    );

    // The alias has to reach the same tokenizer, or ```rs silently loses
    // its highlighting even though the tokenizer exists.
    let (aliased, alias_rows) = render_buffer(60, "```rs\nlet x = 42;\n```\n");
    assert_eq!(rows, alias_rows);
    let alias_lines = lines_of(&aliased, alias_rows);
    let (alias_row, alias_left) = position_of(&alias_lines, "let x = 42;");
    for offset in 0..11 {
        assert_eq!(
            fg_at(&aliased, alias_left + offset, alias_row),
            fg_at(&buffer, left + offset, row),
            "```rs must render exactly like ```rust: {alias_lines:#?}"
        );
    }

    // No tokenizer for the language: the block still renders, in the plain
    // code-block color.
    let (unknown, unknown_rows) = render_buffer(60, "```cobol\nlet x = 42;\n```\n");
    let unknown_lines = lines_of(&unknown, unknown_rows);
    let (unknown_row, unknown_left) = position_of(&unknown_lines, "let x = 42;");
    for offset in 0..11 {
        assert_eq!(
            fg_at(&unknown, unknown_left + offset, unknown_row),
            plain,
            "an unknown language falls back to plain code: {unknown_lines:#?}"
        );
    }
    Ok(())
}

// The diff tokenizer marks added lines as functions, so a theme could
// not colour a diff's added lines apart from function names in code. A
// per-language style must reach diff fences only, and a theme without one
// must render diff fences as before.
#[test]
fn test_markdown_code_fence_uses_language_style() {
    let orange = Rgba::from_rgb_u8(255, 165, 0);
    let green = Rgba::from_rgb_u8(0, 200, 0);
    let plain_theme =
        Theme::new("ayv9fi").with_style(TokenKind::Function, crate::style::Style::fg(orange));
    let diff_theme = plain_theme.clone().with_language_style(
        "diff",
        TokenKind::Function,
        crate::style::Style::fg(green),
    );
    let md = "```diff\n+added\n```\n\n```rust\nfn main() {}\n```\n";

    let render = |theme: Theme| {
        let style = MarkdownStyle {
            code_theme: theme,
            ..MarkdownStyle::default()
        };
        let mut buffer = OptimizedBuffer::new(60, 20);
        buffer.clear(Rgba::BLACK);
        let rows = render_markdown_to_buffer(&mut buffer, 0, 0, md, &style);
        let lines = lines_of(&buffer, rows);
        (buffer, lines)
    };

    let (buffer, lines) = render(diff_theme);
    let (added_row, added_left) = position_of(&lines, "+added");
    let (rust_row, rust_left) = position_of(&lines, "fn main() {}");
    for offset in 0..6 {
        assert_eq!(
            fg_at(&buffer, added_left + offset, added_row),
            green,
            "the diff's added line takes the diff style: {lines:#?}"
        );
    }
    for offset in 3..7 {
        assert_eq!(
            fg_at(&buffer, rust_left + offset, rust_row),
            orange,
            "`main` in Rust keeps the Function style: {lines:#?}"
        );
    }

    let (buffer, lines) = render(plain_theme);
    let (added_row, added_left) = position_of(&lines, "+added");
    for offset in 0..6 {
        assert_eq!(
            fg_at(&buffer, added_left + offset, added_row),
            orange,
            "without a diff style the added line keeps the Function style: {lines:#?}"
        );
    }
}
