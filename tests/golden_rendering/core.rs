use super::showcase::color_256_to_rgba;
use super::{
    BoxStyle, CYAN, Cell, ClipRect, GraphemePool, MAGENTA, OptimizedBuffer, Rgba, Style, YELLOW,
    assert_golden, opentui, render_buffer_to_ansi,
};

#[test]
fn test_golden_empty_buffer_80x24() {
    let buffer = OptimizedBuffer::new(80, 24);
    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("empty_buffer_80x24", &output, 80, 24);
}

#[test]
fn test_golden_single_char_center() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    buffer.set(40, 12, Cell::new('X', Style::fg(Rgba::WHITE)));
    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("single_char_center", &output, 80, 24);
}

#[test]
fn test_golden_full_screen_text() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Fill with a pattern
    for y in 0..24 {
        for x in 0..80 {
            let ch = if (x + y) % 2 == 0 { '#' } else { '.' };
            buffer.set(x, y, Cell::new(ch, Style::fg(Rgba::WHITE)));
        }
    }

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("full_screen_text", &output, 80, 24);
}

#[test]
fn test_golden_box_single_line() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    buffer.draw_box(10, 5, 30, 10, BoxStyle::single(Style::fg(Rgba::WHITE)));

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("box_single_line", &output, 80, 24);
}

#[test]
fn test_golden_box_double_line() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);
    buffer.draw_box(10, 5, 30, 10, BoxStyle::double(Style::fg(CYAN)));

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("box_double_line", &output, 80, 24);
}

// ============================================================================
// Color Rendering (5 cases)
// ============================================================================

#[test]
fn test_golden_truecolor_gradient() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);

    // Create a horizontal RGB gradient
    for x in 0u8..80 {
        let r = f32::from(x) / 79.0;
        for y in 0u8..24 {
            let g = f32::from(y) / 23.0;
            let b = 0.5;
            let color = Rgba::new(r, g, b, 1.0);
            buffer.set(u32::from(x), u32::from(y), Cell::new(' ', Style::bg(color)));
        }
    }

    let top_left = buffer.get(0, 0).ok_or("missing gradient origin cell")?;
    let bottom_right = buffer
        .get(79, 23)
        .ok_or("missing gradient far-corner cell")?;
    assert_eq!(top_left.bg.to_rgba_u8(), (0, 0, 128, 255));
    assert_eq!(bottom_right.bg.to_rgba_u8(), (255, 255, 128, 255));
    assert_ne!(top_left.bg.to_rgba_u8(), bottom_right.bg.to_rgba_u8());

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("truecolor_gradient", &output, 80, 24);
    Ok(())
}

#[test]
fn test_golden_color256_palette() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Display 256 color palette (16x16 grid)
    for i in 0u8..=255 {
        let x = u32::from((i % 16) * 4);
        let y = u32::from(i / 16);

        // Convert 256 color index to approximate RGB
        let color = color_256_to_rgba(i);
        buffer.fill_rect(x, y, 4, 1, color);
    }

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("color256_palette", &output, 80, 24);
}

#[test]
fn test_golden_color16_palette() -> Result<(), &'static str> {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Standard 16 ANSI colors
    let colors = [
        Rgba::from_rgb_u8(0, 0, 0),       // Black
        Rgba::from_rgb_u8(128, 0, 0),     // Red
        Rgba::from_rgb_u8(0, 128, 0),     // Green
        Rgba::from_rgb_u8(128, 128, 0),   // Yellow
        Rgba::from_rgb_u8(0, 0, 128),     // Blue
        Rgba::from_rgb_u8(128, 0, 128),   // Magenta
        Rgba::from_rgb_u8(0, 128, 128),   // Cyan
        Rgba::from_rgb_u8(192, 192, 192), // White
        Rgba::from_rgb_u8(128, 128, 128), // Bright Black
        Rgba::from_rgb_u8(255, 0, 0),     // Bright Red
        Rgba::from_rgb_u8(0, 255, 0),     // Bright Green
        Rgba::from_rgb_u8(255, 255, 0),   // Bright Yellow
        Rgba::from_rgb_u8(0, 0, 255),     // Bright Blue
        Rgba::from_rgb_u8(255, 0, 255),   // Bright Magenta
        Rgba::from_rgb_u8(0, 255, 255),   // Bright Cyan
        Rgba::from_rgb_u8(255, 255, 255), // Bright White
    ];

    for (i, color) in (0u32..16).zip(colors) {
        let x = (i % 8) * 10;
        let y = (i / 8) * 3;
        buffer.fill_rect(x, y, 10, 3, color);
    }

    let black = buffer.get(0, 0).ok_or("missing palette swatch 0 cell")?;
    let red = buffer.get(10, 0).ok_or("missing palette swatch 1 cell")?;
    let bright_white = buffer.get(70, 3).ok_or("missing palette swatch 15 cell")?;
    assert_eq!(black.bg.to_rgba_u8(), (0, 0, 0, 255));
    assert_eq!(red.bg.to_rgba_u8(), (128, 0, 0, 255));
    assert_eq!(bright_white.bg.to_rgba_u8(), (255, 255, 255, 255));
    assert_ne!(black.bg.to_rgba_u8(), bright_white.bg.to_rgba_u8());

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("color16_palette", &output, 80, 24);
    Ok(())
}

#[test]
fn test_golden_bold_colors() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Draw text with bold attribute
    let bold_style = Style::fg(Rgba::WHITE).with_bold();
    buffer.draw_text(10, 5, "Bold White Text", bold_style);

    let bold_red = Style::fg(Rgba::RED).with_bold();
    buffer.draw_text(10, 7, "Bold Red Text", bold_red);

    let bold_green = Style::fg(Rgba::GREEN).with_bold();
    buffer.draw_text(10, 9, "Bold Green Text", bold_green);

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("bold_colors", &output, 80, 24);
}

#[test]
fn test_golden_dim_colors() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Draw text with dim attribute
    let dim_style = Style::fg(Rgba::WHITE).with_attributes(opentui::TextAttributes::DIM);
    buffer.draw_text(10, 5, "Dim White Text", dim_style);

    let dim_red = Style::fg(Rgba::RED).with_attributes(opentui::TextAttributes::DIM);
    buffer.draw_text(10, 7, "Dim Red Text", dim_red);

    let dim_green = Style::fg(Rgba::GREEN).with_attributes(opentui::TextAttributes::DIM);
    buffer.draw_text(10, 9, "Dim Green Text", dim_green);

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("dim_colors", &output, 80, 24);
}

// ============================================================================
// Complex Rendering (5 cases)
// ============================================================================

#[test]
fn test_golden_alpha_blend_50() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLUE);

    // Draw a base layer
    buffer.fill_rect(10, 5, 30, 10, Rgba::RED);

    // Overlay with 50% opacity
    buffer.push_opacity(0.5);
    buffer.fill_rect(20, 8, 30, 10, Rgba::GREEN);
    buffer.pop_opacity();

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("alpha_blend_50", &output, 80, 24);
}

#[test]
fn test_golden_scissor_clipped() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Push scissor to restrict to a region
    buffer.push_scissor(ClipRect::new(10, 5, 40, 14));

    // Draw something larger than the scissor region
    buffer.fill_rect(0, 0, 80, 24, Rgba::RED);
    buffer.draw_text(
        5,
        10,
        "This text should be clipped!",
        Style::fg(Rgba::WHITE),
    );

    buffer.pop_scissor();

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("scissor_clipped", &output, 80, 24);
}

#[test]
fn test_golden_nested_scissor() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    // Outer scissor
    buffer.push_scissor(ClipRect::new(5, 3, 70, 18));
    buffer.fill_rect(0, 0, 80, 24, Rgba::BLUE);

    // Inner scissor (should be intersection)
    buffer.push_scissor(ClipRect::new(20, 8, 40, 8));
    buffer.fill_rect(0, 0, 80, 24, Rgba::GREEN);

    buffer.pop_scissor();
    buffer.pop_scissor();

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("nested_scissor", &output, 80, 24);
}

#[test]
fn test_golden_opacity_stack() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::WHITE);

    // Stack multiple opacity levels
    buffer.push_opacity(0.8);
    buffer.fill_rect(10, 5, 60, 14, Rgba::RED);

    buffer.push_opacity(0.6);
    buffer.fill_rect(20, 8, 40, 8, Rgba::GREEN);

    buffer.push_opacity(0.4);
    buffer.fill_rect(30, 10, 20, 4, Rgba::BLUE);

    buffer.pop_opacity();
    buffer.pop_opacity();
    buffer.pop_opacity();

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("opacity_stack", &output, 80, 24);
}

#[test]
fn test_golden_wide_chars_cjk() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    let pool = GraphemePool::new();

    // CJK characters (each takes 2 cells)
    buffer.draw_text(5, 5, "Hello: ", Style::fg(Rgba::WHITE));

    // Draw CJK text - these are wide characters
    let cjk_text = "\u{4E2D}\u{6587}\u{5B57}\u{7B26}"; // 中文字符
    buffer.draw_text(12, 5, cjk_text, Style::fg(YELLOW));

    // Japanese hiragana
    let jp_text = "\u{3053}\u{3093}\u{306B}\u{3061}\u{306F}"; // こんにちは
    buffer.draw_text(5, 7, jp_text, Style::fg(CYAN));

    // Korean
    let kr_text = "\u{D55C}\u{AE00}"; // 한글
    buffer.draw_text(5, 9, kr_text, Style::fg(MAGENTA));

    let output = render_buffer_to_ansi(&buffer, &pool);
    let rendered = String::from_utf8_lossy(&output);
    assert!(rendered.contains(cjk_text));
    assert!(rendered.contains(jp_text));
    assert!(rendered.contains(kr_text));
    assert_golden("wide_chars_cjk", &output, 80, 24);
}

// ============================================================================
// Unicode (5 cases)
// ============================================================================

#[test]
fn test_golden_emoji_basic() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    let pool = GraphemePool::new();

    // Basic emoji (single codepoints, typically 2 cells wide)
    buffer.draw_text(5, 5, "Smileys: ", Style::fg(Rgba::WHITE));
    buffer.draw_text(14, 5, "\u{1F600}\u{1F601}\u{1F602}", Style::NONE); // 😀😁😂

    buffer.draw_text(5, 7, "Animals: ", Style::fg(Rgba::WHITE));
    buffer.draw_text(14, 7, "\u{1F436}\u{1F431}\u{1F42D}", Style::NONE); // 🐶🐱🐭

    buffer.draw_text(5, 9, "Foods: ", Style::fg(Rgba::WHITE));
    buffer.draw_text(12, 9, "\u{1F34E}\u{1F34F}\u{1F34A}", Style::NONE); // 🍎🍏🍊

    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("emoji_basic", &output, 80, 24);
}

#[test]
fn test_golden_emoji_zwj() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    let pool = GraphemePool::new();

    // ZWJ (Zero Width Joiner) sequences
    buffer.draw_text(5, 5, "Family: ", Style::fg(Rgba::WHITE));
    // Family: man, woman, girl, boy joined with ZWJ
    buffer.draw_text(
        13,
        5,
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
        Style::NONE,
    );

    buffer.draw_text(5, 7, "Flags: ", Style::fg(Rgba::WHITE));
    // Regional indicator sequences for US flag
    buffer.draw_text(12, 7, "\u{1F1FA}\u{1F1F8}", Style::NONE);

    buffer.draw_text(5, 9, "Profession: ", Style::fg(Rgba::WHITE));
    // Woman technologist (woman + ZWJ + laptop)
    buffer.draw_text(17, 9, "\u{1F469}\u{200D}\u{1F4BB}", Style::NONE);

    let output = render_buffer_to_ansi(&buffer, &pool);
    let rendered = String::from_utf8_lossy(&output);
    assert!(rendered.contains("👨‍👩‍👧‍👦"));
    assert!(rendered.contains("🇺🇸"));
    assert_golden("emoji_zwj", &output, 80, 24);
}

#[test]
fn test_golden_combining_marks() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    let pool = GraphemePool::new();

    // Combining diacritical marks
    buffer.draw_text(5, 5, "Accents: ", Style::fg(Rgba::WHITE));
    // e with acute, a with grave, n with tilde
    buffer.draw_text(14, 5, "e\u{0301} a\u{0300} n\u{0303}", Style::fg(YELLOW));

    buffer.draw_text(5, 7, "Multi: ", Style::fg(Rgba::WHITE));
    // a with multiple combining marks
    buffer.draw_text(12, 7, "a\u{0301}\u{0302}\u{0303}", Style::fg(CYAN));

    buffer.draw_text(5, 9, "Zalgo: ", Style::fg(Rgba::WHITE));
    // Text with many combining marks (zalgo-style)
    buffer.draw_text(
        12,
        9,
        "H\u{0336}\u{0335}E\u{0337}\u{0338}L\u{0336}P",
        Style::fg(Rgba::RED),
    );

    let output = render_buffer_to_ansi(&buffer, &pool);
    let rendered = String::from_utf8_lossy(&output);
    assert!(rendered.contains('\u{0301}'));
    assert!(rendered.contains('\u{0303}'));
    assert_golden("combining_marks", &output, 80, 24);
}

#[test]
fn test_golden_rtl_text() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    let pool = GraphemePool::new();

    // RTL text (Arabic and Hebrew)
    buffer.draw_text(5, 5, "Arabic: ", Style::fg(Rgba::WHITE));
    buffer.draw_text(
        13,
        5,
        "\u{0645}\u{0631}\u{062D}\u{0628}\u{0627}",
        Style::fg(YELLOW),
    ); // مرحبا

    buffer.draw_text(5, 7, "Hebrew: ", Style::fg(Rgba::WHITE));
    buffer.draw_text(13, 7, "\u{05E9}\u{05DC}\u{05D5}\u{05DD}", Style::fg(CYAN)); // שלום

    buffer.draw_text(5, 9, "Mixed: ", Style::fg(Rgba::WHITE));
    buffer.draw_text(
        12,
        9,
        "Hello \u{05E9}\u{05DC}\u{05D5}\u{05DD} World",
        Style::fg(Rgba::GREEN),
    );

    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("rtl_text", &output, 80, 24);
}

#[test]
fn test_golden_mixed_width() {
    let mut buffer = OptimizedBuffer::new(80, 24);
    buffer.clear(Rgba::BLACK);

    let pool = GraphemePool::new();

    // Mixed ASCII and wide characters on same line
    buffer.draw_text(
        5,
        5,
        "ASCII and \u{4E2D}\u{6587} mixed",
        Style::fg(Rgba::WHITE),
    );
    buffer.draw_text(
        5,
        7,
        "1234\u{3042}\u{3044}5678\u{3046}\u{3048}90",
        Style::fg(YELLOW),
    );
    buffer.draw_text(5, 9, "Tab\u{2192}ulation \u{2190}Arrow", Style::fg(CYAN));

    // Math symbols and special characters
    buffer.draw_text(
        5,
        11,
        "\u{221E} \u{2211} \u{220F} \u{222B}",
        Style::fg(MAGENTA),
    ); // ∞ ∑ ∏ ∫

    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("mixed_width", &output, 80, 24);
}

// ============================================================================
// Demo Showcase (5 cases)
// ============================================================================
