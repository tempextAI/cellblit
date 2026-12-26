use super::{
    Align, App, Focus, GraphemePool, OptimizedBuffer, Rect, Style, Theme, content, draw_rect_bg,
    opentui,
};

/// Draw the Unicode showcase panel demonstrating grapheme pool functionality.
///
/// This panel showcases:
/// - CJK wide characters (width 2)
/// - Single and multi-codepoint emoji
/// - ZWJ (Zero Width Joiner) emoji sequences
/// - Combining marks (diacritics)
/// - Width ruler for alignment verification
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_unicode_showcase(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    rect: &Rect,
    theme: &Theme,
) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let w = rect.w;
    let h = rect.h;

    draw_rect_bg(buffer, rect, theme.bg1);

    let header_style = Style::fg(theme.accent_primary).with_bold();
    buffer.draw_text(
        x + 2,
        y + 1,
        "Unicode & Grapheme Pool Showcase",
        header_style,
    );

    let divider: String = "─".repeat(w.saturating_sub(4) as usize);
    buffer.draw_text(x + 2, y + 2, &divider, Style::fg(theme.fg2));

    let mut row = y + 4;
    draw_unicode_basic_samples(buffer, pool, rect, &mut row, theme);
    draw_unicode_combining_and_tests(buffer, pool, rect, &mut row, theme);

    if h > 20 {
        let footer_y = y + h - 2;
        buffer.draw_text(
            x + 2,
            footer_y,
            "Note: Proper rendering requires terminal with Unicode support",
            Style::fg(theme.fg2),
        );
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_unicode_basic_samples(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    rect: &Rect,
    row: &mut u32,
    theme: &Theme,
) {
    use content::unicode;

    let x = rect.x as u32;
    let max_y = rect.y as u32 + rect.h;
    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let content_style = Style::fg(theme.fg0);
    let dim_style = Style::fg(theme.fg2);

    // Section 1: Width ruler (reference)
    buffer.draw_text(x + 2, *row, "Width Ruler:", label_style);
    *row += 1;
    let ruler = "0         1         2         3         4";
    buffer.draw_text(x + 4, *row, ruler, dim_style);
    *row += 1;
    let ruler_marks = "0123456789012345678901234567890123456789012";
    buffer.draw_text(x + 4, *row, ruler_marks, dim_style);
    *row += 2;

    // Sections 2-4: CJK Wide, Single Emoji, ZWJ Emoji
    let sample_sections = [
        ("CJK Wide (width 2 each):", unicode::CJK_WIDE),
        ("Single Emoji (width 2 each):", unicode::EMOJI_SINGLE),
        ("ZWJ Emoji Sequences (multi-codepoint):", unicode::EMOJI_ZWJ),
    ];
    for (title, sample) in sample_sections {
        if *row + 2 < max_y {
            buffer.draw_text(x + 2, *row, title, label_style);
            *row += 1;
            buffer.draw_text_with_pool(pool, x + 4, *row, sample, content_style);
            *row += 2;
        }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_unicode_combining_and_tests(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    rect: &Rect,
    row: &mut u32,
    theme: &Theme,
) {
    use content::unicode;

    let x = rect.x as u32;
    let max_y = rect.y as u32 + rect.h;
    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let content_style = Style::fg(theme.fg0);
    let dim_style = Style::fg(theme.fg2);

    // Section 5: Combining Marks
    if *row + 3 < max_y {
        buffer.draw_text(
            x + 2,
            *row,
            "Combining Marks (base + diacritic):",
            label_style,
        );
        *row += 1;
        buffer.draw_text(x + 4, *row, "Input:   ", dim_style);
        buffer.draw_text_with_pool(pool, x + 13, *row, unicode::COMBINING_MARKS, content_style);
        *row += 1;
        buffer.draw_text(x + 4, *row, "Display: ", dim_style);
        buffer.draw_text_with_pool(
            pool,
            x + 13,
            *row,
            unicode::COMBINING_DISPLAY,
            content_style,
        );
        *row += 2;
    }

    // Section 6: Mixed Content
    if *row + 2 < max_y {
        buffer.draw_text(x + 2, *row, "Mixed Content Line:", label_style);
        *row += 1;
        buffer.draw_text_with_pool(pool, x + 4, *row, unicode::MIXED_LINE, content_style);
        *row += 2;
    }

    // Section 7: Width Test Cases
    if *row + 6 < max_y {
        buffer.draw_text(x + 2, *row, "Width Test Cases:", label_style);
        *row += 1;
        for &(name, text, expected_width) in unicode::WIDTH_TEST_CASES {
            if *row >= max_y - 1 {
                break;
            }
            let line = format!("{name:10} \"{text}\" → width {expected_width}");
            buffer.draw_text_with_pool(pool, x + 4, *row, &line, content_style);
            *row += 1;
        }
    }
}

const DEMO_BOX_HEIGHT: u32 = 4;

/// Draw the Drawing section showcasing box styles and drawing primitives.
///
/// Features demonstrated:
/// - All 5 `BoxStyle` variants (Single, Double, Rounded, Heavy, ASCII)
/// - Titled boxes with different alignments
/// - Partial sides (omitting certain edges)
/// - Lines and fills
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_drawing_section(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, app: &App) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let is_focused = app.focus == Focus::Editor;

    draw_rect_bg(buffer, rect, theme.bg1);

    let header_style = Style::fg(theme.accent_primary).with_bold();
    buffer.draw_text(x + 2, y + 1, "Drawing Primitives Showcase", header_style);

    let divider: String = "─".repeat(rect.w.saturating_sub(4) as usize);
    buffer.draw_text(x + 2, y + 2, &divider, Style::fg(theme.fg2));

    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let mut row = y + 4;

    // Section 1: Box Styles
    buffer.draw_text(x + 2, row, "Box Styles:", label_style);
    row += 2;
    if row + DEMO_BOX_HEIGHT + 2 < y + rect.h {
        draw_box_styles_demo(buffer, rect, row, theme);
        row += DEMO_BOX_HEIGHT + 2;
    }

    // Section 2: Titled Boxes
    if row + DEMO_BOX_HEIGHT + 3 < y + rect.h {
        buffer.draw_text(x + 2, row, "Titled Boxes:", label_style);
        row += 2;
        draw_titled_boxes_demo(buffer, rect, row, theme);
        row += DEMO_BOX_HEIGHT + 2;
    }

    // Section 3: Partial Sides
    if row + DEMO_BOX_HEIGHT + 3 < y + rect.h {
        buffer.draw_text(x + 2, row, "Partial Sides:", label_style);
        row += 2;
        draw_partial_sides_demo(buffer, rect, row, theme);
        row += DEMO_BOX_HEIGHT + 2;
    }

    // Section 4: Filled Box
    if row + DEMO_BOX_HEIGHT + 3 < y + rect.h {
        buffer.draw_text(x + 2, row, "Filled Box:", label_style);
        row += 2;
        draw_filled_box_demo(buffer, x, row, theme);
    }

    if is_focused {
        for focus_row in y..y + rect.h {
            buffer.draw_text(
                x.saturating_sub(1),
                focus_row,
                "│",
                Style::fg(theme.focus_border),
            );
        }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_box_styles_demo(buffer: &mut OptimizedBuffer, rect: &Rect, row: u32, theme: &Theme) {
    use opentui::buffer::BoxStyle;

    let x = rect.x as u32;
    let box_w = 12_u32;
    let styles: [(BoxStyle, &str); 5] = [
        (BoxStyle::single(Style::fg(theme.fg0)), "Single"),
        (BoxStyle::double(Style::fg(theme.accent_primary)), "Double"),
        (
            BoxStyle::rounded(Style::fg(theme.accent_secondary)),
            "Rounded",
        ),
        (BoxStyle::heavy(Style::fg(theme.accent_success)), "Heavy"),
        (BoxStyle::ascii(Style::fg(theme.fg2)), "ASCII"),
    ];

    let mut col = x + 2;
    for (style, name) in styles {
        if col + box_w + 2 > x + rect.w {
            break;
        }
        buffer.draw_box(col, row, box_w, DEMO_BOX_HEIGHT, style);
        buffer.draw_text_aligned(
            col,
            row + DEMO_BOX_HEIGHT / 2,
            box_w,
            name,
            Align::Center,
            Style::fg(theme.fg1),
        );
        col += box_w + 2;
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_titled_boxes_demo(buffer: &mut OptimizedBuffer, rect: &Rect, row: u32, theme: &Theme) {
    use opentui::buffer::{BoxOptions, BoxSides, BoxStyle, TitleAlign};

    let x = rect.x as u32;
    let titled_w = 16_u32;
    let mut col = x + 2;

    let specs = [
        (
            BoxStyle::single(Style::fg(theme.fg0)),
            "Left",
            TitleAlign::Left,
            2_u32,
        ),
        (
            BoxStyle::rounded(Style::fg(theme.accent_primary)),
            "Center",
            TitleAlign::Center,
            2_u32,
        ),
        (
            BoxStyle::double(Style::fg(theme.accent_secondary)),
            "Right",
            TitleAlign::Right,
            0_u32,
        ),
    ];

    for (style, title, title_align, trailing_gap) in specs {
        if col + titled_w + trailing_gap <= x + rect.w {
            let options = BoxOptions {
                style,
                sides: BoxSides::default(),
                fill: None,
                title: Some(title.to_string()),
                title_align,
            };
            buffer.draw_box_with_options(col, row, titled_w, DEMO_BOX_HEIGHT, options);
            col += titled_w + trailing_gap;
        }
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_partial_sides_demo(buffer: &mut OptimizedBuffer, rect: &Rect, row: u32, theme: &Theme) {
    use opentui::buffer::{BoxOptions, BoxSides, BoxStyle, TitleAlign};

    let x = rect.x as u32;
    let partial_w = 10_u32;
    let dim_style = Style::fg(theme.fg2);
    let mut col = x + 2;

    let specs = [
        (
            BoxStyle::single(Style::fg(theme.fg0)),
            BoxSides {
                top: false,
                right: true,
                bottom: true,
                left: true,
            },
            "No top",
            2_u32,
        ),
        (
            BoxStyle::single(Style::fg(theme.fg0)),
            BoxSides {
                top: true,
                right: true,
                bottom: true,
                left: false,
            },
            "No left",
            2_u32,
        ),
        (
            BoxStyle::heavy(Style::fg(theme.accent_primary)),
            BoxSides {
                top: true,
                right: false,
                bottom: true,
                left: false,
            },
            "H lines",
            0_u32,
        ),
    ];

    for (style, sides, label, trailing_gap) in specs {
        if col + partial_w + trailing_gap <= x + rect.w {
            let options = BoxOptions {
                style,
                sides,
                fill: None,
                title: None,
                title_align: TitleAlign::Left,
            };
            buffer.draw_box_with_options(col, row, partial_w, DEMO_BOX_HEIGHT, options);
            buffer.draw_text(col + 1, row + 1, label, dim_style);
            col += partial_w + trailing_gap;
        }
    }
}

fn draw_filled_box_demo(buffer: &mut OptimizedBuffer, x: u32, row: u32, theme: &Theme) {
    use opentui::buffer::{BoxOptions, BoxSides, BoxStyle, TitleAlign};

    let fill_color = theme.accent_primary.with_alpha(0.2);
    let options = BoxOptions {
        style: BoxStyle::rounded(Style::fg(theme.accent_primary)),
        sides: BoxSides::default(),
        fill: Some(fill_color),
        title: Some("Filled".to_string()),
        title_align: TitleAlign::Center,
    };
    buffer.draw_box_with_options(x + 2, row, 20, DEMO_BOX_HEIGHT, options);
    buffer.draw_text(
        x + 4,
        row + DEMO_BOX_HEIGHT / 2,
        "Alpha: 0.2",
        Style::fg(theme.fg0),
    );
}
