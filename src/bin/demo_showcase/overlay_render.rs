use super::{
    Align, ClipRect, Focus, HelpState, InspectorData, OptimizedBuffer, PaletteState, PanelLayout,
    PreallocatedLinks, Rect, Rgba, Style, TOUR_SCRIPT, Theme, TourAction, TourState, draw_rect_bg,
    opentui,
};

/// Pass 6: Draw the debug/inspector panel.
///
/// Shows real-time performance stats, terminal capabilities, and demo mode flags.
/// Positioned in the top-right corner to avoid obscuring main content.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_pass_debug(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    data: &InspectorData,
) {
    let panel_w = 36_u32;
    let panel_h = 14_u32;
    let panel_x = panels.screen.w.saturating_sub(panel_w + 1);
    let panel_y = panels.top_bar.y as u32 + panels.top_bar.h + 1;

    draw_debug_panel_frame(buffer, panel_x, panel_y, panel_w, panel_h, theme);

    let content_x = panel_x + 2;
    draw_debug_perf_stats(buffer, content_x, panel_y + 2, theme, data);
    draw_debug_capabilities(buffer, content_x, panel_y + 5, theme, data);
    draw_debug_demo_flags(buffer, content_x, panel_y + 9, theme, data);
}

fn draw_debug_panel_frame(
    buffer: &mut OptimizedBuffer,
    panel_x: u32,
    panel_y: u32,
    panel_w: u32,
    panel_h: u32,
    theme: &Theme,
) {
    // Semi-transparent dark background
    let bg_color = Rgba::new(0.05, 0.05, 0.1, 0.92);
    for y in panel_y..panel_y + panel_h {
        for x in panel_x..panel_x + panel_w {
            buffer.set(x, y, opentui::Cell::clear(bg_color));
        }
    }

    let border_style = Style::fg(theme.accent_primary.with_alpha(0.6));

    // Top and bottom borders
    buffer.draw_text(panel_x, panel_y, "╭", border_style);
    buffer.draw_text(panel_x, panel_y + panel_h - 1, "╰", border_style);
    for x in panel_x + 1..panel_x + panel_w - 1 {
        buffer.draw_text(x, panel_y, "─", border_style);
        buffer.draw_text(x, panel_y + panel_h - 1, "─", border_style);
    }
    buffer.draw_text(panel_x + panel_w - 1, panel_y, "╮", border_style);
    buffer.draw_text(
        panel_x + panel_w - 1,
        panel_y + panel_h - 1,
        "╯",
        border_style,
    );

    // Side borders
    for y in panel_y + 1..panel_y + panel_h - 1 {
        buffer.draw_text(panel_x, y, "│", border_style);
        buffer.draw_text(panel_x + panel_w - 1, y, "│", border_style);
    }

    buffer.draw_text_aligned(
        panel_x,
        panel_y,
        panel_w,
        " Inspector ",
        Align::Center,
        Style::fg(theme.accent_primary).with_bold(),
    );
}

fn draw_debug_perf_stats(
    buffer: &mut OptimizedBuffer,
    content_x: u32,
    start_y: u32,
    theme: &Theme,
    data: &InspectorData,
) {
    let label_style = Style::fg(theme.fg2);
    let value_style = Style::fg(theme.fg1).with_bold();
    let fps_style = if data.fps >= 55.0 {
        Style::fg(theme.accent_success)
    } else {
        Style::fg(theme.accent_warning)
    };

    buffer.draw_text(content_x, start_y, "FPS:", label_style);
    let fps_text = format!("{:.1}", data.fps);
    buffer.draw_text(content_x + 5, start_y, &fps_text, fps_style);

    buffer.draw_text(content_x + 12, start_y, "Frame:", label_style);
    let frame_text = format!("{:.1}ms", data.frame_time_ms);
    buffer.draw_text(content_x + 19, start_y, &frame_text, value_style);

    let next_y = start_y + 1;
    buffer.draw_text(content_x, next_y, "Cells:", label_style);
    buffer.draw_text(
        content_x + 7,
        next_y,
        &data.cells_updated.to_string(),
        value_style,
    );

    buffer.draw_text(content_x + 14, next_y, "Mem:", label_style);
    let mem_kb = data.total_bytes / 1024;
    buffer.draw_text(content_x + 19, next_y, &format!("{mem_kb}KB"), value_style);
}

fn draw_debug_capabilities(
    buffer: &mut OptimizedBuffer,
    content_x: u32,
    start_y: u32,
    theme: &Theme,
    data: &InspectorData,
) {
    buffer.draw_text(content_x, start_y, "─ Capabilities ─", Style::fg(theme.fg2));

    let cap_on = Style::fg(theme.accent_success);
    let cap_off = Style::fg(theme.accent_error);
    let cap_style = |enabled| if enabled { cap_on } else { cap_off };

    let row1 = start_y + 1;
    buffer.draw_text(content_x, row1, "TC", cap_style(data.truecolor));
    buffer.draw_text(content_x + 4, row1, "Sync", cap_style(data.sync_output));
    buffer.draw_text(content_x + 10, row1, "Link", cap_style(data.hyperlinks));
    buffer.draw_text(content_x + 16, row1, "Mouse", cap_style(data.mouse));

    let row2 = start_y + 2;
    buffer.draw_text(content_x, row2, "Focus", cap_style(data.focus));
    buffer.draw_text(
        content_x + 7,
        row2,
        "Paste",
        cap_style(data.bracketed_paste),
    );
}

fn draw_debug_demo_flags(
    buffer: &mut OptimizedBuffer,
    content_x: u32,
    start_y: u32,
    theme: &Theme,
    data: &InspectorData,
) {
    let label_style = Style::fg(theme.fg2);
    let value_style = Style::fg(theme.fg1).with_bold();

    buffer.draw_text(content_x, start_y, "─ Demo ─", label_style);

    let row1 = start_y + 1;
    let (tour_text, tour_style) = if data.tour_active {
        ("Tour: ON", Style::fg(theme.accent_success))
    } else {
        ("Tour: off", label_style)
    };
    buffer.draw_text(content_x, row1, tour_text, tour_style);

    let threaded_text = if data.threaded { "Threaded" } else { "Direct" };
    buffer.draw_text(content_x + 12, row1, threaded_text, value_style);

    let fps_cap_text = format!("FPS Cap: {}", data.fps_cap);
    buffer.draw_text(content_x, start_y + 2, &fps_cap_text, label_style);
}

/// Draw the Help overlay panel.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss
)]
pub fn draw_help_overlay(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    state: &HelpState,
    _opacity: f32,
    links: &PreallocatedLinks,
) {
    // Calculate overlay dimensions (centered, 60% of screen)
    let overlay_w = (panels.screen.w * 60 / 100).clamp(40, 80);
    let overlay_h = (panels.screen.h * 70 / 100).clamp(12, 30);
    let overlay_x = (panels.screen.w - overlay_w) / 2;
    let overlay_y = (panels.screen.h - overlay_h) / 2;

    let rect = Rect::new(overlay_x as i32, overlay_y as i32, overlay_w, overlay_h);

    // Draw glass panel background with subtle gradient
    let glass_bg = Rgba::new(
        theme.bg1.r,
        theme.bg1.g,
        theme.bg1.b,
        0.95, // Nearly opaque for readability
    );
    draw_rect_bg(buffer, &rect, glass_bg);

    // Draw border (double-line style for "premium" look)
    draw_overlay_border(buffer, &rect, theme);

    // Draw title bar
    let title = "═══ Help (F1) ═══";
    buffer.draw_text_aligned(
        overlay_x,
        overlay_y,
        overlay_w,
        title,
        Align::Center,
        Style::fg(theme.accent_primary).with_bold(),
    );

    // Draw content with scroll
    draw_help_sections(buffer, &rect, theme, state, links);

    // Draw footer with hint
    let footer = "Press Esc to close";
    buffer.draw_text_aligned(
        overlay_x,
        overlay_y + overlay_h - 1,
        overlay_w,
        footer,
        Align::Center,
        Style::fg(theme.fg2),
    );
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn draw_help_sections(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    theme: &Theme,
    state: &HelpState,
    links: &PreallocatedLinks,
) {
    let content_x = rect.x as u32 + 2;
    let mut content_y = rect.y as u32 + 2;
    let content_max_y = rect.y as u32 + rect.h - 2;
    let mut line_idx = 0;

    for (section_name, items) in HelpState::SECTIONS {
        if content_y >= content_max_y {
            break;
        }

        if line_idx >= state.scroll {
            buffer.draw_text(
                content_x,
                content_y,
                section_name,
                Style::fg(theme.accent_secondary).with_bold(),
            );
            content_y += 1;
        }
        line_idx += 1;

        for item in *items {
            if content_y >= content_max_y {
                break;
            }
            if line_idx < state.scroll {
                line_idx += 1;
                continue;
            }

            let style = help_item_style(section_name, item, theme, links);
            buffer.draw_text(content_x + 1, content_y, item, style);
            content_y += 1;
            line_idx += 1;
        }

        content_y += 1; // Blank line between sections
    }
}

fn help_item_style(
    section_name: &str,
    item: &str,
    theme: &Theme,
    links: &PreallocatedLinks,
) -> Style {
    if section_name != "Links" {
        return Style::fg(theme.fg1);
    }
    let link_id = if item.starts_with("Repo:") {
        links.repo_url
    } else if item.starts_with("Docs:") {
        links.docs_url
    } else {
        None
    };
    link_id.map_or_else(
        || Style::fg(theme.fg1),
        |id| {
            Style::fg(theme.accent_primary)
                .with_underline()
                .with_link(id)
        },
    )
}

/// Draw the Command Palette overlay.
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
pub fn draw_palette_overlay(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    state: &PaletteState,
    _opacity: f32,
    _links: &PreallocatedLinks,
) {
    // Palette is narrower and positioned higher
    let overlay_w = (panels.screen.w * 50 / 100).clamp(40, 60);
    let overlay_h = (state.filtered.len() as u32 + 4)
        .min(panels.screen.h * 50 / 100)
        .max(6);
    let overlay_x = (panels.screen.w - overlay_w) / 2;
    let overlay_y = panels.screen.h / 4; // Upper third

    let rect = Rect::new(overlay_x as i32, overlay_y as i32, overlay_w, overlay_h);

    // Draw glass background
    let glass_bg = Rgba::new(theme.bg1.r, theme.bg1.g, theme.bg1.b, 0.95);
    draw_rect_bg(buffer, &rect, glass_bg);
    draw_overlay_border(buffer, &rect, theme);

    // Title
    let title = "═══ Command Palette (Ctrl+P) ═══";
    buffer.draw_text_aligned(
        overlay_x,
        overlay_y,
        overlay_w,
        title,
        Align::Center,
        Style::fg(theme.accent_secondary).with_bold(),
    );

    // Search prompt
    let prompt = "> ";
    buffer.draw_text(
        overlay_x + 2,
        overlay_y + 2,
        prompt,
        Style::fg(theme.accent_primary),
    );

    // Query text (or placeholder)
    let query_display = if state.query.is_empty() {
        "Type to search..."
    } else {
        &state.query
    };
    let query_style = if state.query.is_empty() {
        Style::fg(theme.fg2)
    } else {
        Style::fg(theme.fg0)
    };
    buffer.draw_text(overlay_x + 4, overlay_y + 2, query_display, query_style);

    draw_palette_command_list(buffer, &rect, theme, state);
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss
)]
fn draw_palette_command_list(
    buffer: &mut OptimizedBuffer,
    rect: &Rect,
    theme: &Theme,
    state: &PaletteState,
) {
    let overlay_x = rect.x as u32;
    let overlay_y = rect.y as u32;
    let overlay_w = rect.w;
    let overlay_h = rect.h;

    let list_y = overlay_y + 4;
    let list_h = overlay_h.saturating_sub(5);
    let max_visible = list_h.min(state.filtered.len() as u32) as usize;

    let scroll_offset = if state.selected >= max_visible {
        state.selected - max_visible + 1
    } else {
        0
    };

    let list_clip = ClipRect::new(
        (overlay_x + 1) as i32,
        list_y as i32,
        overlay_w.saturating_sub(2),
        list_h,
    );
    buffer.push_scissor(list_clip);

    for (i, &cmd_idx) in state
        .filtered
        .iter()
        .skip(scroll_offset)
        .take(max_visible)
        .enumerate()
    {
        let y = list_y + i as u32;
        let Some(&(name, desc)) = PaletteState::COMMANDS.get(cmd_idx) else {
            continue;
        };

        let is_selected = (i + scroll_offset) == state.selected;
        let style = if is_selected {
            Style::fg(theme.bg0).with_bg(theme.accent_primary)
        } else {
            Style::fg(theme.fg0)
        };

        let indicator = if is_selected { "▸ " } else { "  " };
        buffer.draw_text(overlay_x + 2, y, indicator, Style::fg(theme.accent_primary));
        buffer.draw_text(overlay_x + 4, y, name, style);

        let desc_x = overlay_x + 4 + opentui::unicode::text_width(name) + 2;
        let desc_max = overlay_w.saturating_sub(desc_x - overlay_x + 2);
        if desc_max > 5 {
            let desc_truncated: String = desc.chars().take(desc_max as usize).collect();
            buffer.draw_text(desc_x, y, &desc_truncated, Style::fg(theme.fg2));
        }
    }

    buffer.pop_scissor();
}

/// Draw the Tour overlay with spotlight effect.
///
/// The spotlight effect dims the entire screen except for the target panel,
/// creating a "punch-out" effect that draws the viewer's attention.
/// Draw spotlight effect: dim everything except the target rect.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub fn draw_spotlight_effect(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    target_rect: &Rect,
) {
    use opentui::Cell;

    // Dim the entire screen with a semi-transparent overlay
    let dim_color = Rgba::new(0.0, 0.0, 0.0, 0.4);

    // Draw dim overlay for areas outside the target rect
    for y in 0..panels.screen.h {
        for x in 0..panels.screen.w {
            // Check if this cell is outside the target rect
            let in_target = (x as i32) >= target_rect.x
                && (x as i32) < target_rect.x + target_rect.w as i32
                && (y as i32) >= target_rect.y
                && (y as i32) < target_rect.y + target_rect.h as i32;

            if !in_target {
                // Blend dim color over existing content
                if let Some(cell) = buffer.get(x, y) {
                    let new_bg = dim_color.blend_over(cell.bg);
                    let mut new_cell = *cell;
                    new_cell.bg = new_bg;
                    buffer.set(x, y, new_cell);
                }
            }
        }
    }

    // Draw a highlight border around the target rect
    let border_color = theme.accent_primary;
    let border_style = Style::fg(border_color).with_bold();

    // Top and bottom borders
    for x in target_rect.x.max(0) as u32
        ..(target_rect.x + target_rect.w as i32).min(panels.screen.w as i32) as u32
    {
        if target_rect.y >= 0 && (target_rect.y as u32) < panels.screen.h {
            buffer.set(x, target_rect.y as u32, Cell::new('─', border_style));
        }
        let bottom_y = target_rect.y + target_rect.h as i32 - 1;
        if bottom_y >= 0 && (bottom_y as u32) < panels.screen.h {
            buffer.set(x, bottom_y as u32, Cell::new('─', border_style));
        }
    }
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
pub fn draw_tour_overlay(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    state: &TourState,
    _opacity: f32,
) {
    // Title, text and count come from the script the tour runner executes.
    let script_step = TOUR_SCRIPT.get(state.step);
    let (title, desc) = script_step.map_or(("", ""), |step| (step.title, step.description));
    let spotlight_target = match script_step.map(|step| step.action) {
        Some(TourAction::SetFocus(Focus::Sidebar)) => Some("sidebar"),
        Some(TourAction::SetFocus(Focus::Editor)) => Some("editor"),
        Some(TourAction::SetFocus(Focus::Preview)) => Some("preview"),
        Some(TourAction::SetFocus(Focus::Logs)) => Some("logs"),
        _ => None,
    };

    // === Spotlight Effect ===
    // If there's a spotlight target, dim the screen and highlight the target.
    if let Some(target_name) = spotlight_target
        && let Some(target_rect) = panels.get_panel_rect(target_name)
    {
        draw_spotlight_effect(buffer, panels, theme, &target_rect);
    }

    // === Tour HUD Panel ===
    // Tour panel at bottom of screen (like a HUD)
    // Never wider than the screen: at 40 columns the 50-column minimum
    // would put the panel's origin left of column 0.
    let overlay_w = (panels.screen.w * 70 / 100)
        .clamp(50, 80)
        .min(panels.screen.w);
    let overlay_h = 8_u32;
    if overlay_w < 3 {
        return;
    }
    let overlay_x = (panels.screen.w - overlay_w) / 2;
    let overlay_y = panels.screen.h.saturating_sub(overlay_h + 2);

    let rect = Rect::new(overlay_x as i32, overlay_y as i32, overlay_w, overlay_h);

    // Draw glass background
    let glass_bg = Rgba::new(theme.bg1.r, theme.bg1.g, theme.bg1.b, 0.95);
    draw_rect_bg(buffer, &rect, glass_bg);
    draw_overlay_border(buffer, &rect, theme);

    // Step indicator
    let step_text = format!("═══ Tour Step {}/{} ═══", state.step + 1, TOUR_SCRIPT.len());
    buffer.draw_text_aligned(
        overlay_x,
        overlay_y,
        overlay_w,
        &step_text,
        Align::Center,
        Style::fg(theme.accent_success).with_bold(),
    );

    // Title
    buffer.draw_text(
        overlay_x + 3,
        overlay_y + 2,
        title,
        Style::fg(theme.fg0).with_bold(),
    );

    // Description (may have newlines)
    for (desc_y, line) in (overlay_y + 4..).zip(desc.lines()) {
        if desc_y >= overlay_y + overlay_h - 1 {
            break;
        }
        buffer.draw_text(overlay_x + 3, desc_y, line, Style::fg(theme.fg1));
    }

    // Navigation hint
    let nav_hint = "Enter: Next │ Backspace: Prev │ Esc: Exit";
    buffer.draw_text_aligned(
        overlay_x,
        overlay_y + overlay_h - 1,
        overlay_w,
        nav_hint,
        Align::Center,
        Style::fg(theme.fg2),
    );

    draw_tour_progress_bar(buffer, &rect, state.step, theme);
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]
fn draw_tour_progress_bar(buffer: &mut OptimizedBuffer, rect: &Rect, step: usize, theme: &Theme) {
    let overlay_x = rect.x as u32;
    let overlay_y = rect.y as u32;
    let progress_w = rect.w.saturating_sub(6);
    let filled = (progress_w as f32 * (step + 1) as f32 / TOUR_SCRIPT.len() as f32) as u32;
    let progress_x = overlay_x + 3;
    let progress_y = overlay_y + rect.h - 2;

    for i in 0..progress_w {
        let ch = if i < filled { '█' } else { '░' };
        let color = if i < filled {
            theme.accent_success
        } else {
            theme.fg2
        };
        buffer.draw_text(
            progress_x + i,
            progress_y,
            &ch.to_string(),
            Style::fg(color),
        );
    }
}

/// Draw a decorative border around an overlay panel.
pub fn draw_overlay_border(buffer: &mut OptimizedBuffer, rect: &Rect, theme: &Theme) {
    let x = u32::try_from(rect.x).unwrap_or(0);
    let y = u32::try_from(rect.y).unwrap_or(0);
    let w = rect.w;
    let h = rect.h;

    let border_style = Style::fg(theme.accent_primary);

    // Top and bottom edges
    for col in 1..w.saturating_sub(1) {
        buffer.draw_text(x + col, y, "═", border_style);
        buffer.draw_text(x + col, y + h - 1, "═", border_style);
    }

    // Left and right edges
    for row in 1..h.saturating_sub(1) {
        buffer.draw_text(x, y + row, "║", border_style);
        buffer.draw_text(x + w - 1, y + row, "║", border_style);
    }

    // Corners
    buffer.draw_text(x, y, "╔", border_style);
    buffer.draw_text(x + w - 1, y, "╗", border_style);
    buffer.draw_text(x, y + h - 1, "╚", border_style);
    buffer.draw_text(x + w - 1, y + h - 1, "╝", border_style);
}
