use super::{
    App, ClipRect, Focus, GrayscaleBuffer, OptimizedBuffer, PixelBuffer, PreallocatedLinks, Rect,
    Rgba, Style, Theme, content, opentui,
};

/// Draw the editor panel content with file name, line numbers, and syntax coloring.
///
/// Features demonstrated:
/// - File content display with line numbers
/// - Basic syntax highlighting (keywords, comments, strings)
/// - Focus border highlighting
pub fn draw_editor_panel(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, app: &App) {
    if rect.is_empty() {
        return;
    }

    let x = u32::try_from(rect.x).unwrap_or(0);
    let y = u32::try_from(rect.y).unwrap_or(0);
    let is_focused = app.focus == Focus::Editor;

    // Header bar with file name
    let header_bg = if is_focused {
        theme.accent_primary.with_alpha(0.3)
    } else {
        theme.bg1
    };
    for col in 0..rect.w {
        buffer.draw_text(x + col, y, " ", Style::bg(header_bg));
    }

    // File name with language indicator
    let file_name = app.current_file_name();
    let lang_indicator = match app.current_file_language() {
        content::Language::Rust => " [Rust]",
        content::Language::Markdown => " [Markdown]",
        content::Language::Python => " [Python]",
        content::Language::Toml => " [TOML]",
        content::Language::Plain => "",
    };
    let header_text = format!(" {file_name}{lang_indicator}");
    let header_style = if is_focused {
        Style::fg(theme.fg0).with_bg(header_bg).with_bold()
    } else {
        Style::fg(theme.fg1).with_bg(header_bg)
    };
    buffer.draw_text(x, y, &header_text, header_style);

    // Calculate content area (below header)
    let content_y = y + 1;
    let content_h = rect.h.saturating_sub(1);
    let gutter_width = 4_u32; // "NNN " format
    let text_x = x + gutter_width;
    let text_w = rect.w.saturating_sub(gutter_width);

    // Get file content and display lines
    let content = app.current_file_content();
    let lines: Vec<&str> = content.lines().collect();
    let language = app.current_file_language();

    for (line_idx, line) in lines.iter().enumerate() {
        let row = content_y + u32::try_from(line_idx).unwrap_or(0);
        if row >= content_y + content_h {
            break;
        }

        // Draw line number in gutter
        let line_num = line_idx + 1;
        let gutter_text = format!("{line_num:>3} ");
        buffer.draw_text(x, row, &gutter_text, Style::fg(theme.fg2));

        // Draw line content with basic syntax highlighting
        let line_style = get_line_style(line, language, theme);
        let display_line = if opentui::unicode::text_width(line) > text_w {
            let cut =
                opentui::unicode::find_position_by_display_width(line, text_w.saturating_sub(1), 1);
            format!("{}…", &line[..cut])
        } else {
            (*line).to_string()
        };
        buffer.draw_text(text_x, row, &display_line, line_style);
    }

    // Focus indicator on left edge
    if is_focused {
        for row in y..y + rect.h {
            buffer.draw_text(x.saturating_sub(1), row, "│", Style::fg(theme.focus_border));
        }
    }
}

/// Get style for a line based on basic syntax analysis.
pub fn get_line_style(line: &str, language: content::Language, theme: &Theme) -> Style {
    let trimmed = line.trim();

    match language {
        content::Language::Rust => rust_line_style(trimmed, theme),
        content::Language::Markdown => markdown_line_style(trimmed, theme),
        content::Language::Python => python_line_style(trimmed, theme),
        content::Language::Toml => toml_line_style(trimmed, theme),
        content::Language::Plain => Style::fg(theme.fg0),
    }
}

fn rust_line_style(trimmed: &str, theme: &Theme) -> Style {
    const KEYWORDS: &[&str] = &[
        "fn ",
        "let ",
        "mut ",
        "pub ",
        "use ",
        "impl ",
        "struct ",
        "enum ",
        "const ",
        "static ",
        "mod ",
        "trait ",
        "where ",
        "async ",
        "await ",
        "match ",
        "if ",
        "else ",
        "for ",
        "while ",
        "loop ",
        "return ",
        "break ",
        "continue ",
    ];

    if trimmed.starts_with("//") {
        return Style::fg(theme.fg2);
    }
    for kw in KEYWORDS {
        if trimmed.starts_with(kw) || trimmed.contains(&format!(" {kw}")) {
            return Style::fg(theme.accent_primary);
        }
    }
    if trimmed.contains('"') {
        return Style::fg(theme.accent_secondary);
    }
    Style::fg(theme.fg0)
}

fn markdown_line_style(trimmed: &str, theme: &Theme) -> Style {
    if trimmed.starts_with('#') {
        return Style::fg(theme.accent_primary).with_bold();
    }
    if trimmed.starts_with("```") {
        return Style::fg(theme.fg2);
    }
    if trimmed.starts_with('*') || trimmed.starts_with('-') {
        return Style::fg(theme.accent_secondary);
    }
    if trimmed.contains('[') && trimmed.contains("](") {
        return Style::fg(theme.accent_primary);
    }
    Style::fg(theme.fg0)
}

fn python_line_style(trimmed: &str, theme: &Theme) -> Style {
    const KEYWORDS: &[&str] = &[
        "def ", "class ", "if ", "else:", "elif ", "for ", "while ", "import ", "from ", "return ",
        "async ", "await ", "with ", "try:", "except ", "finally:", "raise ", "pass", "break",
        "continue", "yield ", "lambda ", "None", "True", "False",
    ];

    if trimmed.starts_with('#') {
        return Style::fg(theme.fg2);
    }
    if trimmed.starts_with("\"\"\"") || trimmed.starts_with("'''") {
        return Style::fg(theme.accent_success);
    }
    if trimmed.starts_with('@') {
        return Style::fg(theme.accent_secondary);
    }
    for kw in KEYWORDS {
        if trimmed.starts_with(kw) || trimmed.contains(&format!(" {kw}")) {
            return Style::fg(theme.accent_primary);
        }
    }
    if trimmed.contains('"') || trimmed.contains('\'') {
        return Style::fg(theme.accent_secondary);
    }
    Style::fg(theme.fg0)
}

fn toml_line_style(trimmed: &str, theme: &Theme) -> Style {
    if trimmed.starts_with('#') {
        return Style::fg(theme.fg2);
    }
    if trimmed.starts_with('[') {
        return Style::fg(theme.accent_primary).with_bold();
    }
    if trimmed.contains('=') {
        return Style::fg(theme.accent_secondary);
    }
    Style::fg(theme.fg0)
}

/// Convert HSV to RGB color.
///
/// H: 0.0-360.0, S: 0.0-1.0, V: 0.0-1.0
#[allow(
    clippy::many_single_char_names,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Rgba {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;

    let (r, g, b) = match h as u32 {
        0..=59 => (c, x, 0.0),
        60..=119 => (x, c, 0.0),
        120..=179 => (0.0, c, x),
        180..=239 => (0.0, x, c),
        240..=299 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    Rgba::new(r + m, g + m, b + m, 1.0)
}

const PREVIEW_CHART_HEIGHT: u32 = 4;
const PREVIEW_OVERLAY_HEIGHT: u32 = 3;

/// Draw the preview panel with animated graphics demos.
///
/// Features demonstrated:
/// - `PixelBuffer` for high-resolution animated gradient orb
/// - `GrayscaleBuffer` for sparkline chart
/// - Alpha blending overlay (glass effect)
/// - Focus highlighting
pub fn draw_preview_panel(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme, app: &App) {
    if rect.is_empty() || rect.w < 10 || rect.h < 6 {
        return;
    }

    let px = u32::try_from(rect.x).unwrap_or(0);
    let py = u32::try_from(rect.y).unwrap_or(0);
    let is_focused = app.focus == Focus::Preview;

    // Draw left border of preview panel
    let border_color = if is_focused {
        theme.focus_border
    } else {
        Rgba::from_hex("#333366").unwrap_or(theme.bg2)
    };
    for row in py..py + rect.h {
        buffer.draw_text(px, row, "│", Style::fg(border_color));
    }

    // Draw "Preview" label with focus styling
    let label = " Preview ";
    let label_style = if is_focused {
        Style::fg(theme.accent_primary).with_bold()
    } else {
        Style::fg(theme.fg2)
    };
    buffer.draw_text(px + 1, py, label, label_style);

    // Content area (inset from border)
    let content_x = px + 2;
    let content_y = py + 2;
    let content_w = rect.w.saturating_sub(4);
    let content_h = rect.h.saturating_sub(4);

    if content_w < 8 || content_h < 4 {
        return;
    }

    // Section 1: Animated Gradient Orb using PixelBuffer
    let orb_size = content_w.min(content_h * 2).min(24);
    draw_preview_orb(buffer, content_x, content_y, orb_size, app.clock.t);

    // Section 2: Sparkline Chart using GrayscaleBuffer
    let chart_y = content_y + (orb_size / 2) + 2;
    let chart_w = content_w.min(32);
    if chart_y + PREVIEW_CHART_HEIGHT < py + rect.h {
        draw_preview_sparkline(buffer, content_x, chart_y, chart_w, theme, app);
    }

    // Section 3: Alpha Blending Overlay (Glass Effect)
    let overlay_y = chart_y.saturating_add(PREVIEW_CHART_HEIGHT + 2);
    let overlay_w = content_w.min(28);
    if overlay_y + PREVIEW_OVERLAY_HEIGHT < py + rect.h {
        draw_preview_glass_overlay(buffer, content_x, overlay_y, overlay_w, theme, app);
    }

    // Frame counter at bottom
    let frame_y = py + rect.h - 2;
    let frame_info = format!("Frame {}", app.frame_count);
    buffer.draw_text(content_x, frame_y, &frame_info, Style::fg(theme.fg2));
}

#[allow(clippy::cast_precision_loss, clippy::suboptimal_flops)]
fn draw_preview_orb(
    buffer: &mut OptimizedBuffer,
    content_x: u32,
    content_y: u32,
    orb_size: u32,
    t: f32,
) {
    let orb_pixel_w = orb_size * 2; // 2 pixels per cell width
    let orb_pixel_h = orb_size; // 1 pixel per cell height (quadrant blocks)
    let mut orb_buf = PixelBuffer::new(orb_pixel_w, orb_pixel_h);

    let base_hue = (t * 60.0) % 360.0; // Full rotation every 6 seconds
    let cx = orb_pixel_w as f32 / 2.0;
    let cy = orb_pixel_h as f32 / 2.0;
    let radius = cx.min(cy) * 0.9;

    for y in 0..orb_pixel_h {
        for x in 0..orb_pixel_w {
            let dx = x as f32 - cx;
            let dy = (y as f32 - cy) * 2.0; // Compensate for cell aspect ratio
            let dist = dx.hypot(dy);

            if dist < radius {
                let angle = dy.atan2(dx);
                let hue = (base_hue + angle.to_degrees() + 360.0) % 360.0;
                let sat = 0.7 + 0.3 * (1.0 - dist / radius);
                let val = 0.9 - 0.3 * (dist / radius);
                let color = hsv_to_rgb(hue, sat, val);
                orb_buf.set(x, y, color);
            } else {
                orb_buf.set(x, y, Rgba::TRANSPARENT);
            }
        }
    }

    buffer.draw_supersample_buffer(content_x, content_y, &orb_buf, 0.5);
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::suboptimal_flops
)]
fn draw_preview_sparkline(
    buffer: &mut OptimizedBuffer,
    content_x: u32,
    chart_y: u32,
    chart_w: u32,
    theme: &Theme,
    app: &App,
) {
    let mut chart_buf = GrayscaleBuffer::new(chart_w, PREVIEW_CHART_HEIGHT);

    let fps = app.metrics.fps as f32;
    let target = app.target_fps as f32;
    let t = app.clock.t;

    // Simulated FPS history (oscillating around current fps)
    for x in 0..chart_w {
        let phase = (x as f32 / chart_w as f32) * std::f32::consts::PI * 4.0 + t * 2.0;
        let value = fps + (phase.sin() * 5.0);
        let normalized = (value / target).clamp(0.0, 1.0);
        let bar_height = (normalized * PREVIEW_CHART_HEIGHT as f32) as u32;

        for y in 0..PREVIEW_CHART_HEIGHT {
            let intensity = if y >= PREVIEW_CHART_HEIGHT - bar_height {
                0.8 + 0.2 * (1.0 - y as f32 / PREVIEW_CHART_HEIGHT as f32)
            } else {
                0.1
            };
            chart_buf.set(x, y, intensity);
        }
    }

    buffer.draw_grayscale_buffer_unicode(
        content_x,
        chart_y,
        &chart_buf,
        theme.accent_primary,
        theme.bg0,
    );

    let fps_label = format!("{fps:.0} FPS");
    buffer.draw_text(
        content_x + chart_w + 1,
        chart_y + PREVIEW_CHART_HEIGHT / 2,
        &fps_label,
        Style::fg(theme.fg1),
    );
}

#[allow(clippy::cast_precision_loss)]
fn draw_preview_glass_overlay(
    buffer: &mut OptimizedBuffer,
    content_x: u32,
    overlay_y: u32,
    overlay_w: u32,
    theme: &Theme,
    app: &App,
) {
    let glass_bg = Rgba::new(0.1, 0.1, 0.2, 0.7);

    for row in overlay_y..overlay_y + PREVIEW_OVERLAY_HEIGHT {
        for col in content_x..content_x + overlay_w {
            if let Some(cell) = buffer.get(col, row) {
                let mut new_cell = *cell;
                new_cell.bg = glass_bg.blend_over(cell.bg);
                buffer.set(col, row, new_cell);
            }
        }
    }

    let mem_mb = app.metrics.memory_bytes as f64 / (1024.0 * 1024.0);
    let mem_text = format!("Mem: {mem_mb:.1} MB");
    let cpu_text = format!("CPU: {}%", app.metrics.cpu_percent);

    buffer.draw_text(
        content_x + 1,
        overlay_y + 1,
        &mem_text,
        Style::fg(theme.fg0),
    );
    buffer.draw_text(
        content_x + 14,
        overlay_y + 1,
        &cpu_text,
        Style::fg(theme.fg0),
    );
}

/// Draw the logs panel showing event stream with hyperlink support.
///
/// Features demonstrated:
/// - Styled text with log level colors
/// - OSC 8 hyperlinks for clickable URLs
/// - Scroll and scissor clipping
/// - Focus highlighting
pub fn draw_logs_panel(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    theme: &Theme,
    app: &App,
    _links: &PreallocatedLinks,
) {
    if rect.is_empty() {
        return;
    }

    let x = u32::try_from(rect.x).unwrap_or(0);
    let y = u32::try_from(rect.y).unwrap_or(0);
    let is_focused = app.focus == Focus::Logs;

    // Draw top border with separator
    let border_color = if is_focused {
        theme.focus_border
    } else {
        theme.bg2
    };
    let border_char = "─";
    for col in 0..rect.w {
        buffer.draw_text(x + col, y, border_char, Style::fg(border_color));
    }

    // Draw "Logs" label on the border
    let label = " Logs ";
    let label_style = if is_focused {
        Style::fg(theme.accent_primary).with_bold()
    } else {
        Style::fg(theme.fg2)
    };
    buffer.draw_text(x + 2, y, label, label_style);

    // Content area below the border
    let content_y = y + 1;
    let content_h = rect.h.saturating_sub(1);

    // Push scissor rect to clip log content to the panel bounds
    #[allow(clippy::cast_possible_wrap)]
    let clip = ClipRect::new(x as i32, content_y as i32, rect.w, content_h);
    buffer.push_scissor(clip);

    // Draw log entries
    let visible_rows = content_h.min(u32::try_from(app.logs.len()).unwrap_or(0));

    // Scroll to show most recent logs (display from bottom up)
    let start_idx = app
        .logs
        .len()
        .saturating_sub(usize::try_from(visible_rows).unwrap_or(0));

    for (row_offset, log) in app.logs.iter().skip(start_idx).enumerate() {
        let row = u32::try_from(row_offset).unwrap_or(0);
        if row >= content_h {
            break;
        }
        draw_log_entry(buffer, x, content_y + row, rect.w, theme, log);
    }

    // If no logs, show placeholder
    if app.logs.is_empty() {
        let placeholder = "No log entries yet...";
        buffer.draw_text(x + 2, content_y, placeholder, Style::fg(theme.fg2));
    }

    buffer.pop_scissor();
}

fn draw_log_entry(
    buffer: &mut OptimizedBuffer,
    x: u32,
    log_y: u32,
    rect_w: u32,
    theme: &Theme,
    log: &content::LogEntry,
) {
    let mut col = x + 1;

    // Timestamp (dim)
    buffer.draw_text(col, log_y, &log.timestamp, Style::fg(theme.fg2));
    col += opentui::unicode::text_width(&log.timestamp) + 1;

    // Log level with color
    let level_style = match log.level {
        content::LogLevel::Debug => Style::fg(theme.fg2),
        content::LogLevel::Info => Style::fg(theme.accent_primary),
        content::LogLevel::Warn => Style::fg(theme.accent_warning).with_bold(),
        content::LogLevel::Error => Style::fg(theme.accent_error).with_bold(),
    };
    buffer.draw_text(col, log_y, log.level.as_str(), level_style);
    col += opentui::unicode::text_width(log.level.as_str()) + 1;

    // Subsystem (bracketed)
    let subsystem_text = format!("[{}]", log.subsystem);
    buffer.draw_text(col, log_y, &subsystem_text, Style::fg(theme.fg1));
    col += opentui::unicode::text_width(&subsystem_text) + 1;

    // Message (with link if present)
    let message_style = if log.link.is_some() {
        Style::fg(theme.accent_secondary).with_underline()
    } else {
        Style::fg(theme.fg0)
    };

    // Truncate message if needed
    let available_width = rect_w.saturating_sub(col - x).saturating_sub(2);
    let message = if opentui::unicode::text_width(&log.message) > available_width {
        let cut = opentui::unicode::find_position_by_display_width(
            &log.message,
            available_width.saturating_sub(1),
            1,
        );
        format!("{}…", &log.message[..cut])
    } else {
        log.message.to_string()
    };

    buffer.draw_text(col, log_y, &message, message_style);
}
