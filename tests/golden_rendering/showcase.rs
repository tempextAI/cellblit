use super::{
    BoxStyle, CYAN, Cell, GraphemePool, LinkPool, OptimizedBuffer, Rgba, Style, YELLOW,
    assert_golden, render_buffer_to_ansi, render_buffer_to_ansi_with_links,
};

#[test]
fn test_golden_tour_screen_1() {
    let mut buffer = OptimizedBuffer::new(120, 40);
    let dark_bg = Rgba::from_rgb_u8(32, 32, 48); // Dark blue-gray
    buffer.clear(dark_bg);

    // Title bar
    let title_bg = Rgba::from_rgb_u8(64, 64, 96);
    buffer.fill_rect(0, 0, 120, 1, title_bg);
    buffer.draw_text(
        2,
        0,
        " [H] Help  [/] Palette  [T] Tour  ",
        Style::fg(Rgba::WHITE).with_bold(),
    );
    buffer.draw_text(100, 0, " demo_showcase ", Style::fg(CYAN));

    // Main content area with welcome message
    buffer.draw_text(
        45,
        10,
        "Welcome to OpenTUI",
        Style::fg(Rgba::WHITE).with_bold(),
    );
    buffer.draw_text(
        35,
        12,
        "A terminal UI rendering engine in Rust",
        Style::fg(Rgba::from_rgb_u8(180, 180, 200)),
    );

    // Feature list
    buffer.draw_text(
        40,
        16,
        "\u{2022} Porter-Duff alpha blending",
        Style::fg(Rgba::GREEN),
    );
    buffer.draw_text(40, 17, "\u{2022} Scissor clipping", Style::fg(Rgba::GREEN));
    buffer.draw_text(
        40,
        18,
        "\u{2022} Double-buffered rendering",
        Style::fg(Rgba::GREEN),
    );
    buffer.draw_text(
        40,
        19,
        "\u{2022} Unicode & emoji support",
        Style::fg(Rgba::GREEN),
    );

    // Status bar
    buffer.fill_rect(0, 39, 120, 1, title_bg);
    buffer.draw_text(
        2,
        39,
        " Step 1/10  Press Space to continue ",
        Style::fg(Rgba::WHITE),
    );

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("tour_screen_1", &output, 120, 40);
}

#[test]
fn test_golden_tour_screen_5() {
    let mut buffer = OptimizedBuffer::new(120, 40);
    let dark_bg = Rgba::from_rgb_u8(32, 32, 48);
    buffer.clear(dark_bg);

    // Title bar
    let title_bg = Rgba::from_rgb_u8(64, 64, 96);
    buffer.fill_rect(0, 0, 120, 1, title_bg);
    buffer.draw_text(
        2,
        0,
        " [H] Help  [/] Palette  [T] Tour  ",
        Style::fg(Rgba::WHITE).with_bold(),
    );

    // Demo: Alpha blending showcase
    buffer.draw_text(
        10,
        3,
        "Alpha Blending Demo",
        Style::fg(Rgba::WHITE).with_bold(),
    );

    // Base layers
    buffer.fill_rect(15, 6, 30, 15, Rgba::RED);
    buffer.fill_rect(35, 8, 30, 15, Rgba::new(0.0, 0.0, 1.0, 0.7)); // Semi-transparent blue
    buffer.fill_rect(55, 10, 30, 15, Rgba::new(0.0, 1.0, 0.0, 0.5)); // More transparent green

    // Labels
    buffer.draw_text(20, 22, "Red (100%)", Style::fg(Rgba::WHITE));
    buffer.draw_text(38, 24, "Blue (70%)", Style::fg(Rgba::WHITE));
    buffer.draw_text(58, 26, "Green (50%)", Style::fg(Rgba::WHITE));

    // Status
    buffer.fill_rect(0, 39, 120, 1, title_bg);
    buffer.draw_text(
        2,
        39,
        " Step 5/10  Porter-Duff 'over' compositing ",
        Style::fg(Rgba::WHITE),
    );

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("tour_screen_5", &output, 120, 40);
}

#[test]
fn test_golden_help_overlay() {
    let mut buffer = OptimizedBuffer::new(120, 40);
    let mut link_pool = LinkPool::new();

    // Background content (simulated main UI)
    let dark_bg = Rgba::from_rgb_u8(32, 32, 48);
    buffer.clear(dark_bg);
    buffer.draw_text(10, 5, "Main UI Content Here", Style::fg(Rgba::WHITE));

    // Semi-transparent overlay
    buffer.push_opacity(0.85);
    let overlay_bg = Rgba::from_rgb_u8(16, 16, 32);
    buffer.fill_rect(20, 5, 80, 30, overlay_bg);
    buffer.pop_opacity();

    // Help box
    buffer.draw_box(20, 5, 80, 30, BoxStyle::double(Style::fg(CYAN)));
    buffer.draw_text(50, 6, " Help ", Style::fg(CYAN).with_bold());

    // Help content
    buffer.draw_text(
        25,
        9,
        "Keyboard Shortcuts:",
        Style::fg(Rgba::WHITE).with_bold(),
    );
    buffer.draw_text(25, 11, "  H       Toggle this help", Style::fg(Rgba::WHITE));
    buffer.draw_text(
        25,
        12,
        "  /       Open command palette",
        Style::fg(Rgba::WHITE),
    );
    buffer.draw_text(25, 13, "  T       Start/stop tour", Style::fg(Rgba::WHITE));
    buffer.draw_text(
        25,
        14,
        "  D       Toggle debug panel",
        Style::fg(Rgba::WHITE),
    );
    buffer.draw_text(25, 15, "  Q       Quit application", Style::fg(Rgba::WHITE));
    buffer.draw_text(25, 17, "Mouse:", Style::fg(Rgba::WHITE).with_bold());
    buffer.draw_text(25, 19, "  Click   Select item", Style::fg(Rgba::WHITE));
    buffer.draw_text(25, 20, "  Scroll  Navigate lists", Style::fg(Rgba::WHITE));
    let docs_link = link_pool.alloc("https://example.com/opentui/help");
    buffer.draw_text(
        25,
        22,
        "  Docs    Online help reference",
        Style::fg(CYAN).with_underline().with_link(docs_link),
    );

    buffer.draw_text(
        45,
        32,
        "Press H or Esc to close",
        Style::fg(Rgba::from_rgb_u8(128, 128, 160)),
    );

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi_with_links(&buffer, &pool, &link_pool);
    let rendered = String::from_utf8_lossy(&output);
    assert!(rendered.contains("Online help reference"));
    assert!(rendered.contains("\x1b]8;id="));
    assert_golden("help_overlay", &output, 120, 40);
}

#[test]
fn test_golden_debug_panel() {
    let mut buffer = OptimizedBuffer::new(120, 40);
    let dark_bg = Rgba::from_rgb_u8(32, 32, 48);
    buffer.clear(dark_bg);

    // Main content area
    buffer.draw_text(10, 5, "Application Content", Style::fg(Rgba::WHITE));

    // Debug panel on the right side
    let panel_bg = Rgba::from_rgb_u8(24, 24, 36);
    buffer.fill_rect(85, 0, 35, 40, panel_bg);
    buffer.draw_text(87, 1, "Debug Panel", Style::fg(YELLOW).with_bold());

    // Stats
    buffer.draw_text(87, 3, "FPS: 60.0", Style::fg(Rgba::GREEN));
    buffer.draw_text(87, 4, "Frame: 12345", Style::fg(Rgba::WHITE));
    buffer.draw_text(87, 5, "Dirty: 142 cells", Style::fg(Rgba::WHITE));

    buffer.draw_text(87, 7, "Buffer", Style::fg(CYAN).with_bold());
    buffer.draw_text(87, 8, "  Size: 120x40", Style::fg(Rgba::WHITE));
    buffer.draw_text(87, 9, "  Cells: 4800", Style::fg(Rgba::WHITE));

    buffer.draw_text(87, 11, "Memory", Style::fg(CYAN).with_bold());
    buffer.draw_text(87, 12, "  Cells: 48.0 KB", Style::fg(Rgba::WHITE));
    buffer.draw_text(87, 13, "  Graphemes: 128", Style::fg(Rgba::WHITE));
    buffer.draw_text(87, 14, "  Links: 5", Style::fg(Rgba::WHITE));

    buffer.draw_text(87, 16, "Input", Style::fg(CYAN).with_bold());
    buffer.draw_text(87, 17, "  Events: 2341", Style::fg(Rgba::WHITE));
    buffer.draw_text(87, 18, "  Keys: 1823", Style::fg(Rgba::WHITE));
    buffer.draw_text(87, 19, "  Mouse: 518", Style::fg(Rgba::WHITE));

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("debug_panel", &output, 120, 40);
}

#[test]
fn test_golden_command_palette() {
    let mut buffer = OptimizedBuffer::new(120, 40);
    let dark_bg = Rgba::from_rgb_u8(32, 32, 48);
    buffer.clear(dark_bg);

    // Background content (dimmed)
    buffer.push_opacity(0.3);
    buffer.draw_text(10, 5, "Main Application", Style::fg(Rgba::WHITE));
    buffer.draw_text(10, 7, "Some content here", Style::fg(Rgba::WHITE));
    buffer.pop_opacity();

    // Command palette overlay
    let palette_bg = Rgba::from_rgb_u8(40, 40, 60);
    buffer.fill_rect(25, 8, 70, 20, palette_bg);
    buffer.draw_box(25, 8, 70, 20, BoxStyle::rounded(Style::fg(CYAN)));

    // Search input
    let input_bg = Rgba::from_rgb_u8(60, 60, 80);
    buffer.fill_rect(27, 10, 66, 1, input_bg);
    buffer.draw_text(28, 10, "> theme", Style::fg(Rgba::WHITE));
    buffer.set(35, 10, Cell::new('\u{2588}', Style::fg(Rgba::WHITE))); // Cursor

    // Results
    buffer.draw_text(28, 12, "\u{2192} Switch Theme", Style::fg(CYAN));
    buffer.draw_text(28, 13, "   Theme: Dark", Style::fg(Rgba::WHITE));
    buffer.draw_text(28, 14, "   Theme: Light", Style::fg(Rgba::WHITE));
    buffer.draw_text(28, 15, "   Theme: Monokai", Style::fg(Rgba::WHITE));
    buffer.draw_text(28, 16, "   Theme: Dracula", Style::fg(Rgba::WHITE));

    // Hint
    buffer.draw_text(
        35,
        26,
        "Type to search, Enter to select, Esc to cancel",
        Style::fg(Rgba::from_rgb_u8(100, 100, 140)),
    );

    let pool = GraphemePool::new();
    let output = render_buffer_to_ansi(&buffer, &pool);
    assert_golden("command_palette", &output, 120, 40);
}

// ============================================================================
// Helper Functions
// ============================================================================

/// Convert 256-color index to approximate RGBA.
pub fn color_256_to_rgba(index: u8) -> Rgba {
    if index < 16 {
        // Standard colors
        let colors: [(u8, u8, u8); 16] = [
            (0, 0, 0),
            (128, 0, 0),
            (0, 128, 0),
            (128, 128, 0),
            (0, 0, 128),
            (128, 0, 128),
            (0, 128, 128),
            (192, 192, 192),
            (128, 128, 128),
            (255, 0, 0),
            (0, 255, 0),
            (255, 255, 0),
            (0, 0, 255),
            (255, 0, 255),
            (0, 255, 255),
            (255, 255, 255),
        ];
        let (r, g, b) = colors[index as usize];
        Rgba::from_rgb_u8(r, g, b)
    } else if index < 232 {
        // 6x6x6 color cube
        let i = index - 16;
        let r = (i / 36) % 6;
        let g = (i / 6) % 6;
        let b = i % 6;
        let to_255 = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        Rgba::from_rgb_u8(to_255(r), to_255(g), to_255(b))
    } else {
        // Grayscale ramp
        let gray = 8 + (index - 232) * 10;
        Rgba::from_rgb_u8(gray, gray, gray)
    }
}
