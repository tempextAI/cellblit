use super::{
    App, CapPreset, Cell, Focus, OptimizedBuffer, Rect, Rgba, Style, Theme, draw_gradient_bar,
    draw_rect_bg, easing, hsv_to_rgb, opentui,
};

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_section_header(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, title: &str) {
    let x = rect.x as u32;
    let y = rect.y as u32;

    draw_rect_bg(buffer, rect, theme.bg1);

    let header_style = Style::fg(theme.accent_primary).with_bold();
    buffer.draw_text(x + 2, y + 1, title, header_style);

    let divider: String = "─".repeat(rect.w.saturating_sub(4) as usize);
    buffer.draw_text(x + 2, y + 2, &divider, Style::fg(theme.fg2));
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_editor_focus_border(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    theme: &Theme,
    is_focused: bool,
) {
    if is_focused {
        let x = rect.x as u32;
        let y = rect.y as u32;
        for row in y..y + rect.h {
            buffer.draw_text(x.saturating_sub(1), row, "│", Style::fg(theme.focus_border));
        }
    }
}

/// Draw the Colors section showcasing color systems and alpha blending.
///
/// Features demonstrated:
/// - Gradient strips
/// - Alpha blending with overlapping layers
/// - Opacity stacking
/// - Color interpolation
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub fn draw_colors_section(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, app: &App) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let is_focused = app.focus == Focus::Editor;

    draw_section_header(buffer, rect, theme, "Color System Showcase");

    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let mut row = y + 4;
    let gradient_w = rect.w.saturating_sub(6).min(50);

    // Section 1: Horizontal Gradients
    buffer.draw_text(x + 2, row, "Horizontal Gradients:", label_style);
    row += 2;
    if row + 4 < y + rect.h {
        draw_color_gradients(buffer, x, row, gradient_w, theme);
        row += 4;
    }

    // Section 2: HSV Color Wheel (simplified as gradient)
    if row + 3 < y + rect.h {
        buffer.draw_text(x + 2, row, "HSV Hue Sweep:", label_style);
        row += 2;
        for i in 0..gradient_w {
            let hue = (i as f32 / gradient_w as f32) * 360.0;
            let color = hsv_to_rgb(hue, 0.9, 0.9);
            buffer.draw_text(x + 4 + i, row, "█", Style::fg(color));
        }
        row += 2;
    }

    // Section 3: Alpha Blending Demo
    if row + 6 < y + rect.h {
        buffer.draw_text(x + 2, row, "Alpha Blending Layers:", label_style);
        row += 2;
        draw_alpha_blending_demo(buffer, x, row);
        row += 7;
    }

    // Section 4: Opacity Stack Demo
    if row + 4 < y + rect.h {
        buffer.draw_text(x + 2, row, "Opacity Stack:", label_style);
        row += 2;
        draw_opacity_stack_demo(buffer, rect, row, theme);
    }

    draw_editor_focus_border(buffer, rect, theme, is_focused);
}

#[allow(clippy::cast_possible_wrap)]
fn draw_color_gradients(
    buffer: &mut OptimizedBuffer,
    x: u32,
    row: u32,
    gradient_w: u32,
    theme: &Theme,
) {
    let dim_style = Style::fg(theme.fg2);
    let bars = [
        ("Accent: ", theme.accent_primary, theme.accent_secondary),
        ("Status: ", theme.accent_success, theme.accent_error),
        ("Gray:   ", theme.fg0, theme.bg0),
    ];

    for (idx, (label, start, end)) in bars.into_iter().enumerate() {
        let bar_y = row + u32::try_from(idx).unwrap_or(0);
        buffer.draw_text(x + 2, bar_y, label, dim_style);
        let grad_rect = Rect::new((x + 10) as i32, bar_y as i32, gradient_w, 1);
        draw_gradient_bar(buffer, &grad_rect, start, end);
    }
}

fn blend_bg_box(buffer: &mut OptimizedBuffer, x: u32, y: u32, w: u32, h: u32, color: Rgba) {
    for by in y..y + h {
        for bx in x..x + w {
            if let Some(cell) = buffer.get(bx, by) {
                let mut new_cell = *cell;
                new_cell.bg = color.blend_over(cell.bg);
                buffer.set(bx, by, new_cell);
            }
        }
    }
}

fn draw_alpha_blending_demo(buffer: &mut OptimizedBuffer, x: u32, row: u32) {
    let box_w = 12_u32;
    let box_h = 4_u32;
    let overlap = 4_u32;

    // First box (red, fully opaque base)
    let base_color = Rgba::new(0.8, 0.2, 0.2, 1.0);
    for by in row..row + box_h {
        for bx in x + 4..x + 4 + box_w {
            buffer.set(bx, by, Cell::clear(base_color));
        }
    }
    buffer.draw_text(x + 5, row + 1, "Base", Style::fg(Rgba::WHITE));

    // Second box (green, 70% opacity, overlapping)
    let second_x = x + 4 + box_w - overlap;
    blend_bg_box(
        buffer,
        second_x,
        row + 1,
        box_w,
        box_h,
        Rgba::new(0.2, 0.8, 0.2, 0.7),
    );
    buffer.draw_text(second_x + 1, row + 2, "70%", Style::fg(Rgba::WHITE));

    // Third box (blue, 50% opacity, overlapping more)
    let third_x = x + 4 + 2 * (box_w - overlap);
    blend_bg_box(
        buffer,
        third_x,
        row + 2,
        box_w,
        box_h,
        Rgba::new(0.2, 0.2, 0.9, 0.5),
    );
    buffer.draw_text(third_x + 1, row + 3, "50%", Style::fg(Rgba::WHITE));
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_opacity_stack_demo(buffer: &mut OptimizedBuffer, rect: &Rect, row: u32, theme: &Theme) {
    let x = rect.x as u32;
    let dim_style = Style::fg(theme.fg2);
    let opacities = [1.0_f32, 0.8, 0.6, 0.4, 0.2];
    let mut col = x + 4;

    for (i, &opacity) in opacities.iter().enumerate() {
        let text = format!("{:.0}%", opacity * 100.0);
        let color = theme.accent_primary.with_alpha(opacity);
        buffer.draw_text(col, row, &text, Style::fg(color).with_bold());
        col += 6;
        if col > x + rect.w - 10 {
            break;
        }
        if i < opacities.len() - 1 {
            buffer.draw_text(col - 2, row, "→", dim_style);
        }
    }
}

/// Draw the Input section showcasing input handling features.
///
/// Features demonstrated:
/// - Cursor styles (Block, Underline, Bar)
/// - Focus events
/// - Bracketed paste indication
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_input_section(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, app: &App) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let is_focused = app.focus == Focus::Editor;

    draw_section_header(buffer, rect, theme, "Input Handling Showcase");

    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let dim_style = Style::fg(theme.fg2);
    let mut row = y + 4;

    // Section 1: Cursor Styles
    buffer.draw_text(x + 2, row, "Cursor Styles:", label_style);
    row += 2;
    if row + 5 < y + rect.h {
        draw_cursor_styles_demo(buffer, x, row, theme);
        row += 4;
    }

    // Section 2: Focus State
    if row + 4 < y + rect.h {
        buffer.draw_text(x + 2, row, "Focus State:", label_style);
        row += 2;

        let focus_status = if is_focused { "FOCUSED" } else { "UNFOCUSED" };
        let focus_color = if is_focused {
            theme.accent_success
        } else {
            theme.fg2
        };
        buffer.draw_text(x + 4, row, "Current: ", dim_style);
        buffer.draw_text(
            x + 13,
            row,
            focus_status,
            Style::fg(focus_color).with_bold(),
        );
        row += 1;
        buffer.draw_text(x + 4, row, "(Tab to cycle, click to focus)", dim_style);
        row += 2;
    }

    // Section 3: Key Events (simulated display)
    if row + 5 < y + rect.h {
        buffer.draw_text(x + 2, row, "Key Event Display:", label_style);
        row += 2;
        buffer.draw_text(x + 4, row, "Last key: ", dim_style);
        buffer.draw_text(x + 14, row, "(press any key)", Style::fg(theme.fg2));
        row += 1;
        buffer.draw_text(x + 4, row, "Modifiers:", dim_style);
        buffer.draw_text(x + 15, row, "Ctrl Shift Alt", Style::fg(theme.fg2));
        row += 2;
    }

    // Section 4: Bracketed Paste
    if row + 4 < y + rect.h {
        buffer.draw_text(x + 2, row, "Bracketed Paste:", label_style);
        row += 2;
        buffer.draw_text(x + 4, row, "Status: ", dim_style);
        buffer.draw_text(
            x + 12,
            row,
            "Enabled (if supported)",
            Style::fg(theme.accent_success),
        );
        row += 1;
        buffer.draw_text(
            x + 4,
            row,
            "Paste into terminal to test",
            Style::fg(theme.fg2),
        );
    }

    draw_editor_focus_border(buffer, rect, theme, is_focused);
}

fn draw_cursor_styles_demo(buffer: &mut OptimizedBuffer, x: u32, row: u32, theme: &Theme) {
    let dim_style = Style::fg(theme.fg2);
    let content_style = Style::fg(theme.fg0);
    let cursor_style = Style::fg(theme.accent_primary);
    let cursors = [
        ("Block:     ", "█"),
        ("Underline: ", "_"),
        ("Bar:       ", "│"),
    ];

    for (idx, (label, glyph)) in cursors.into_iter().enumerate() {
        let cur_y = row + u32::try_from(idx).unwrap_or(0);
        buffer.draw_text(x + 4, cur_y, label, dim_style);
        buffer.draw_text(x + 15, cur_y, "Text", content_style);
        buffer.draw_text(x + 19, cur_y, glyph, cursor_style);
        buffer.draw_text(x + 20, cur_y, "here", content_style);
    }
}

/// Draw the Editing section showcasing `EditBuffer` features.
///
/// Features demonstrated:
/// - `EditBuffer` with text editing
/// - Undo/Redo history
/// - Wrap modes (None, Word, Char)
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_editing_section(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, app: &App) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let is_focused = app.focus == Focus::Editor;

    draw_section_header(buffer, rect, theme, "Editing Features Showcase");

    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let dim_style = Style::fg(theme.fg2);
    let content_style = Style::fg(theme.fg0);
    let mut row = y + 4;

    // Section 1: EditBuffer Info
    buffer.draw_text(x + 2, row, "EditBuffer Features:", label_style);
    row += 2;
    if row + 6 < y + rect.h {
        let features = [
            "• Rope-backed text storage (efficient for large files)",
            "• O(log n) edits, random access, and iteration",
            "• Grapheme-aware cursor movement",
            "• Line-indexed for fast line operations",
        ];
        for feat in features {
            if row >= y + rect.h - 2 {
                break;
            }
            buffer.draw_text(x + 4, row, feat, content_style);
            row += 1;
        }
        row += 1;
    }

    // Section 2: Undo/Redo
    if row + 5 < y + rect.h {
        buffer.draw_text(x + 2, row, "Undo/Redo System:", label_style);
        row += 2;
        buffer.draw_text(x + 4, row, "Ctrl+Z → Undo", dim_style);
        buffer.draw_text(x + 22, row, "Ctrl+Y → Redo", dim_style);
        row += 1;
        buffer.draw_text(x + 4, row, "History: ", dim_style);
        buffer.draw_text(x + 13, row, "[Edit1] → [Edit2] → [Edit3]", content_style);
        row += 1;
        buffer.draw_text(x + 22, row, "↑ current", Style::fg(theme.accent_primary));
        row += 2;
    }

    // Section 3: Wrap Modes
    if row + 8 < y + rect.h {
        buffer.draw_text(x + 2, row, "Wrap Modes:", label_style);
        row += 2;
        let wrap_modes = [
            ("None:", "Lines extend beyond visible area"),
            ("Word:", "Break at word boundaries"),
            ("Char:", "Break at any character"),
        ];
        for (mode, desc) in wrap_modes {
            if row >= y + rect.h - 2 {
                break;
            }
            buffer.draw_text(x + 4, row, mode, Style::fg(theme.accent_secondary));
            buffer.draw_text(x + 10, row, desc, dim_style);
            row += 1;
        }
        row += 1;
    }

    // Section 4: Sample Editor Area
    if row + 6 < y + rect.h {
        buffer.draw_text(x + 2, row, "Sample Text Area:", label_style);
        draw_sample_editor_area(buffer, rect, row + 1, theme);
    }

    draw_editor_focus_border(buffer, rect, theme, is_focused);
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_sample_editor_area(buffer: &mut OptimizedBuffer, rect: &Rect, row: u32, theme: &Theme) {
    let editor_w = rect.w.saturating_sub(6).min(40);
    let editor_h = 4_u32;
    let editor_x = rect.x as u32 + 4;
    let content_style = Style::fg(theme.fg0);

    buffer.draw_box(
        editor_x,
        row,
        editor_w,
        editor_h,
        opentui::buffer::BoxStyle::single(Style::fg(theme.fg2)),
    );

    let sample_lines = [
        "The quick brown fox jumps",
        "over the lazy dog.",
        "→ Type here to edit",
    ];
    for (i, line) in sample_lines.iter().enumerate() {
        let line_y = row + 1 + i as u32;
        if line_y < row + editor_h - 1 {
            buffer.draw_text(editor_x + 1, line_y, line, content_style);
        }
    }
}

/// Draw the Capabilities section showing terminal feature detection.
///
/// Features demonstrated:
/// - Terminal capability detection results
/// - Color support levels
/// - Feature availability matrix
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_capabilities_section(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    theme: &Theme,
    app: &App,
) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let is_focused = app.focus == Focus::Editor;

    draw_section_header(buffer, rect, theme, "Terminal Capabilities");

    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let mut row = y + 4;

    // Section 1: Effective Capabilities
    buffer.draw_text(x + 2, row, "Detected Capabilities:", label_style);
    row += 2;
    if row + 8 < y + rect.h {
        draw_detected_capabilities(buffer, rect, &mut row, theme, app);
    }

    // Section 2: Environment Variables
    if row + 5 < y + rect.h {
        buffer.draw_text(x + 2, row, "Environment:", label_style);
        row += 2;
        draw_capabilities_environment(buffer, x, &mut row, theme);
    }

    // Section 3: Degraded Features Warning
    if row + 4 < y + rect.h && app.effective_caps.is_degraded() {
        buffer.draw_text(x + 2, row, "Degraded Features:", label_style);
        row += 2;
        for feature in &app.effective_caps.degraded {
            if row >= y + rect.h - 2 {
                break;
            }
            buffer.draw_text(x + 4, row, "⚠ ", Style::fg(theme.accent_warning));
            buffer.draw_text(x + 6, row, feature, Style::fg(theme.accent_warning));
            row += 1;
        }
    }

    // Section 4: Preset Info
    if row + 3 < y + rect.h {
        row += 1;
        buffer.draw_text(x + 2, row, "Active Preset:", label_style);
        let preset_name = match app.cap_preset {
            CapPreset::Auto => "Auto",
            CapPreset::Ideal => "Ideal",
            CapPreset::NoTruecolor => "No TrueColor",
            CapPreset::NoHyperlinks => "No Hyperlinks",
            CapPreset::NoMouse => "No Mouse",
            CapPreset::Minimal => "Minimal",
        };
        buffer.draw_text(x + 17, row, preset_name, Style::fg(theme.fg0));
    }

    draw_editor_focus_border(buffer, rect, theme, is_focused);
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_detected_capabilities(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    row: &mut u32,
    theme: &Theme,
    app: &App,
) {
    let x = rect.x as u32;
    let y = rect.y as u32;
    let caps = &app.effective_caps;
    let features = [
        ("TrueColor (24-bit)", caps.truecolor),
        ("Mouse Tracking", caps.mouse),
        ("Hyperlinks (OSC 8)", caps.hyperlinks),
        ("Focus Events", caps.focus),
        ("Sync Output", caps.sync_output),
    ];

    for (name, enabled) in features {
        if *row >= y + rect.h - 2 {
            break;
        }
        let (symbol, color) = if enabled {
            ("✓", theme.accent_success)
        } else {
            ("✗", theme.accent_error)
        };
        buffer.draw_text(x + 4, *row, symbol, Style::fg(color).with_bold());
        buffer.draw_text(x + 6, *row, name, Style::fg(theme.fg0));
        *row += 1;
    }
    *row += 1;
}

fn draw_capabilities_environment(
    buffer: &mut OptimizedBuffer,
    x: u32,
    row: &mut u32,
    theme: &Theme,
) {
    let dim_style = Style::fg(theme.fg2);
    let value_style = Style::fg(theme.fg0);

    buffer.draw_text(x + 4, *row, "TERM: ", dim_style);
    buffer.draw_text(
        x + 10,
        *row,
        std::env::var("TERM")
            .unwrap_or_else(|_| "unknown".to_string())
            .as_str(),
        value_style,
    );
    *row += 1;

    buffer.draw_text(x + 4, *row, "COLORTERM: ", dim_style);
    buffer.draw_text(
        x + 15,
        *row,
        std::env::var("COLORTERM")
            .unwrap_or_else(|_| "unset".to_string())
            .as_str(),
        value_style,
    );
    *row += 2;
}

/// Draw the Animations section showcasing easing functions.
///
/// Features demonstrated:
/// - Different easing curves visualized
/// - Animated dots showing easing in action
/// - Live timing display
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_animations_section(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    theme: &Theme,
    app: &App,
) {
    if rect.is_empty() {
        return;
    }

    let x = rect.x as u32;
    let y = rect.y as u32;
    let is_focused = app.focus == Focus::Editor;

    draw_section_header(buffer, rect, theme, "Animation & Easing Showcase");

    let label_style = Style::fg(theme.accent_secondary).with_bold();
    let dim_style = Style::fg(theme.fg2);
    let mut row = y + 4;
    let track_w = rect.w.saturating_sub(20).min(40);
    let t = (app.clock.t % 2.0_f32) / 2.0_f32;

    // Section 1: Easing Function Comparisons
    buffer.draw_text(x + 2, row, "Easing Functions:", label_style);
    row += 2;
    if row + 8 < y + rect.h && track_w >= 2 {
        draw_easing_comparisons(buffer, rect, &mut row, t, theme);
    }

    // Section 2: Pulse Animation
    if row + 4 < y + rect.h {
        buffer.draw_text(x + 2, row, "Pulse Animation:", label_style);
        row += 2;
        draw_pulse_animation(buffer, rect, row, theme, app.clock.t);
        row += 2;
    }

    // Section 3: Animation Clock Info
    if row + 4 < y + rect.h {
        buffer.draw_text(x + 2, row, "Animation Clock:", label_style);
        row += 2;

        let time_info = format!(
            "t = {:.2}s  dt = {:.3}s  paused = {}",
            app.clock.t,
            app.clock.dt,
            app.clock.is_paused()
        );
        buffer.draw_text(x + 4, row, &time_info, Style::fg(theme.fg0));
        row += 1;

        let frame_info = format!("Frame: {}  Target FPS: {}", app.frame_count, app.target_fps);
        buffer.draw_text(x + 4, row, &frame_info, dim_style);
    }

    draw_editor_focus_border(buffer, rect, theme, is_focused);
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::type_complexity
)]
fn draw_easing_comparisons(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    row: &mut u32,
    t: f32,
    theme: &Theme,
) {
    let x = rect.x as u32;
    let y = rect.y as u32;
    let track_w = rect.w.saturating_sub(20).min(40);
    let dim_style = Style::fg(theme.fg2);
    let easings: [(&str, fn(f32) -> f32); 4] = [
        ("Linear:   ", |v| v),
        ("Smoothstep:", easing::smoothstep),
        ("EaseInOut:", easing::ease_in_out_cubic),
        ("EaseOut:  ", easing::ease_out_cubic),
    ];

    for (name, ease_fn) in easings {
        if *row >= y + rect.h - 4 {
            break;
        }
        buffer.draw_text(x + 2, *row, name, dim_style);

        let track_x = x + 12;
        for i in 0..track_w {
            buffer.draw_text(track_x + i, *row, "─", Style::fg(theme.bg2));
        }

        let eased = ease_fn(t);
        let dot_pos = (eased * (track_w.saturating_sub(1)) as f32) as u32;
        buffer.draw_text(
            track_x + dot_pos,
            *row,
            "●",
            Style::fg(theme.accent_primary).with_bold(),
        );

        let pct = format!("{:3.0}%", eased * 100.0);
        buffer.draw_text(track_x + track_w + 2, *row, &pct, Style::fg(theme.fg1));
        *row += 2;
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn draw_pulse_animation(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    row: u32,
    theme: &Theme,
    clock_t: f32,
) {
    let x = rect.x as u32;
    let dim_style = Style::fg(theme.fg2);
    let frequencies = [1.0_f32, 2.0, 4.0];
    let mut col = x + 4;

    for freq in frequencies {
        let pulse = easing::pulse(clock_t, freq * std::f32::consts::TAU);
        let intensity = (pulse * 255.0) as u8;
        let color = Rgba::new(
            f32::from(intensity) / 255.0,
            theme.accent_primary.g * pulse,
            theme.accent_primary.b * pulse,
            1.0,
        );
        let label = format!("{freq:.0}Hz");
        buffer.draw_text(col, row, "●", Style::fg(color).with_bold());
        buffer.draw_text(col + 2, row, &label, dim_style);
        col += 8;
        if col > x + rect.w - 10 {
            break;
        }
    }
}
