use super::{
    App, AppMode, GraphemePool, LayoutMode, OptimizedBuffer, Overlay, PanelLayout, Renderer, Rgba,
    Section, Style, Theme, Toast, ToastLevel, ToastManager, draw_animations_section,
    draw_capabilities_section, draw_colors_section, draw_drawing_section, draw_editing_section,
    draw_editor_panel, draw_gradient_bar, draw_help_overlay, draw_input_section, draw_logs_panel,
    draw_palette_overlay, draw_pass_debug, draw_preview_panel, draw_rect_bg, draw_sidebar,
    draw_too_small_message, draw_tour_overlay, draw_unicode_showcase, emit_nonterminal_stderr,
    hit_ids, opentui,
};

/// Pre-allocated hyperlink IDs for OSC 8 links.
///
/// Link IDs are allocated from the renderer's `LinkPool` at the start of each frame.
/// Only valid for the current frame; reset before next frame.
#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_field_names)]
pub struct PreallocatedLinks {
    /// Link to `CellBlit` GitHub repo.
    pub(super) repo_url: Option<u32>,
    /// Link to `CellBlit` documentation.
    pub(super) docs_url: Option<u32>,
}

impl PreallocatedLinks {
    /// Allocate all links from the renderer's link pool.
    ///
    /// Returns None values if hyperlinks are disabled.
    pub(super) fn allocate(link_pool: &mut opentui::LinkPool, hyperlinks_enabled: bool) -> Self {
        if !hyperlinks_enabled {
            return Self::default();
        }

        Self {
            repo_url: Some(link_pool.alloc("https://github.com/tempextAI/cellblit")),
            docs_url: Some(link_pool.alloc("https://docs.rs/cellblit")),
        }
    }
}

/// Data needed for the inspector/debug panel.
#[derive(Clone, Debug)]
#[allow(clippy::struct_excessive_bools)] // Capabilities naturally map to booleans
pub struct InspectorData {
    /// Render stats from the renderer.
    pub(super) fps: f32,
    pub(super) frame_time_ms: f32,
    pub(super) cells_updated: usize,
    pub(super) total_bytes: usize,
    /// Terminal capabilities.
    pub(super) truecolor: bool,
    pub(super) sync_output: bool,
    pub(super) hyperlinks: bool,
    pub(super) mouse: bool,
    pub(super) focus: bool,
    pub(super) bracketed_paste: bool,
    /// Demo mode flags.
    pub(super) tour_active: bool,
    pub(super) threaded: bool,
    pub(super) fps_cap: u32,
}

impl InspectorData {
    /// Gather inspector data from renderer and app.
    pub(super) fn gather(
        stats: &opentui::RenderStats,
        caps: &opentui::terminal::Capabilities,
        app: &App,
        threaded: bool,
        fps_cap: u32,
    ) -> Self {
        Self {
            fps: stats.fps,
            frame_time_ms: stats.last_frame_time.as_secs_f32() * 1000.0,
            cells_updated: stats.last_frame_cells,
            total_bytes: stats.total_bytes,
            truecolor: caps.has_true_color(),
            sync_output: caps.sync_output,
            hyperlinks: caps.hyperlinks,
            mouse: caps.mouse,
            focus: caps.focus,
            bracketed_paste: caps.bracketed_paste,
            tour_active: app.mode == AppMode::Tour,
            threaded,
            fps_cap,
        }
    }
}

/// Draw a single frame using the render pass system.
///
/// Render passes (back-to-front):
/// 1. Background - fill screen
/// 2. Chrome - top bar, status bar
/// 3. Panels - sidebar, editor, preview
/// 4. Overlays - modals (placeholder)
/// 5. Toasts - notifications (placeholder)
/// 6. Debug - performance stats
pub fn draw_frame(renderer: &mut Renderer, app: &App, inspector: Option<&InspectorData>) {
    let (width, height) = renderer.size();
    if let Some(review) = app.review.as_ref().filter(|review| review.visible()) {
        let (buffer, pool) = renderer.buffer_with_pool();
        if let Err(error) = review.render(buffer, pool) {
            emit_nonterminal_stderr(format_args!(
                "REVIEW_V1_RENDER_ERROR category={}",
                error.category()
            ));
            review.render_error_fallback(buffer, pool);
        }
        return;
    }

    let panels = PanelLayout::compute(width, height);
    let theme = app.ui_theme.tokens();

    // Pre-allocate hyperlinks (only if terminal supports them)
    let links = PreallocatedLinks::allocate(renderer.link_pool(), app.effective_caps.hyperlinks);

    // Use buffer_with_pool for proper grapheme handling in Unicode section
    let (buffer, pool) = renderer.buffer_with_pool();

    // === Pass 1: Background ===
    draw_pass_background(buffer, &theme);

    // Handle TooSmall mode (special case).
    if panels.mode == LayoutMode::TooSmall {
        draw_too_small_message(buffer, width, height, &theme);
        return;
    }

    // Apply global dim when paused (focus lost) via opacity stack
    if app.paused {
        buffer.push_opacity(0.5);
    }

    // === Pass 2: Chrome ===
    draw_pass_chrome(buffer, &panels, &theme, app);

    // === Pass 3: Panels ===
    draw_pass_panels(buffer, pool, &panels, &theme, app, &links);

    // === Pass 4: Overlays ===
    draw_pass_overlays(buffer, &panels, &theme, app, &links);

    // === Pass 5: Toasts ===
    draw_pass_toasts(buffer, &panels, &theme, app);

    // === Pass 6: Debug/Inspector Panel ===
    if app.show_debug
        && let Some(data) = inspector
    {
        draw_pass_debug(buffer, &panels, &theme, data);
    }

    // Pop dim opacity if paused
    if app.paused {
        buffer.pop_opacity();
    }

    // === Pass 7: Register hit areas ===
    register_hit_areas(renderer, &panels, app);
}

/// Marks each visible panel, sidebar row and palette item in the renderer's
/// hit grid with its hit ID, so a mouse event maps back to what was clicked.
#[allow(clippy::cast_sign_loss, clippy::cast_possible_truncation)] // UI coordinates fit in u32
pub fn register_hit_areas(renderer: &mut Renderer, panels: &PanelLayout, app: &App) {
    use hit_ids::{
        PALETTE_ITEM_BASE, PANEL_EDITOR, PANEL_LOGS, PANEL_PREVIEW, PANEL_SIDEBAR, SIDEBAR_ROW_BASE,
    };

    // Register panel focus areas
    if !panels.sidebar.is_empty() {
        let r = &panels.sidebar;
        renderer.register_hit_area(r.x as u32, r.y as u32, r.w, r.h, PANEL_SIDEBAR);
    }
    {
        let r = &panels.editor;
        renderer.register_hit_area(r.x as u32, r.y as u32, r.w, r.h, PANEL_EDITOR);
    }
    if !panels.preview.is_empty() {
        let r = &panels.preview;
        renderer.register_hit_area(r.x as u32, r.y as u32, r.w, r.h, PANEL_PREVIEW);
    }
    {
        let r = &panels.logs;
        renderer.register_hit_area(r.x as u32, r.y as u32, r.w, r.h, PANEL_LOGS);
    }

    // Register sidebar rows (section navigation) - only in full/compact layout
    if !panels.sidebar.is_empty() {
        let sidebar = &panels.sidebar;
        for (i, _section) in Section::ALL.iter().enumerate() {
            // Each sidebar row is 2 lines high (title + desc), plus padding
            let row_y = sidebar.y as u32 + 2 + (i as u32 * 2);
            if row_y < (sidebar.y as u32 + sidebar.h - 2) {
                renderer.register_hit_area(
                    sidebar.x as u32,
                    row_y,
                    sidebar.w,
                    2, // Row height
                    SIDEBAR_ROW_BASE + i as u32,
                );
            }
        }
    }

    // Register palette items when command palette is open
    if let Some(Overlay::Palette(state)) = &app.overlays.active {
        // Palette overlay is centered, need to calculate position
        let overlay_w = (panels.screen.w * 50 / 100).clamp(40, 60);
        let overlay_h = (state.filtered.len() as u32 + 4)
            .min(panels.screen.h * 50 / 100)
            .max(6);
        let overlay_x = (panels.screen.w - overlay_w) / 2;
        let overlay_y = panels.screen.h / 4;

        // Register each palette item
        let list_y = overlay_y + 4;
        let max_items = (overlay_h - 5).min(state.filtered.len() as u32);
        for i in 0..max_items as usize {
            renderer.register_hit_area(
                overlay_x,
                list_y + i as u32,
                overlay_w,
                1, // One row per item
                PALETTE_ITEM_BASE + i as u32,
            );
        }
    }
}

/// Pass 1: Draw background fill.
pub fn draw_pass_background(buffer: &mut OptimizedBuffer, theme: &Theme) {
    buffer.clear(theme.bg0);
}

/// Pass 2: Draw chrome (top bar and status bar).
pub fn draw_pass_chrome(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    app: &App,
) {
    draw_top_bar(buffer, panels, theme, app);
    draw_status_bar(buffer, panels, theme, app);
}

#[allow(clippy::cast_precision_loss)] // Precision loss acceptable for gradient
fn draw_top_bar(buffer: &mut OptimizedBuffer, panels: &PanelLayout, theme: &Theme, app: &App) {
    // Subtle gradient from bg1 to slightly lighter for polish
    let gradient_end = Theme::lerp(theme.bg1, theme.bg2, 0.3);
    draw_gradient_bar(buffer, &panels.top_bar, theme.bg1, gradient_end);

    let top_y = u32::try_from(panels.top_bar.y).unwrap_or(0);
    let top_x = u32::try_from(panels.top_bar.x).unwrap_or(0);

    // Left: Brand name
    buffer.draw_text(
        top_x + 2,
        top_y,
        "CellBlit",
        Style::fg(theme.accent_primary).with_bold(),
    );
    buffer.draw_text(top_x + 11, top_y, "Showcase", Style::fg(theme.fg1));

    // Center: Current section (if there's enough space)
    if panels.top_bar.w > 60 {
        let section_text = app.section.name();
        let section_len =
            i32::try_from(opentui::unicode::text_width(section_text)).unwrap_or(i32::MAX);
        #[allow(clippy::cast_possible_wrap)]
        let center_x = (panels.top_bar.w as i32 / 2) - (section_len / 2);
        #[allow(clippy::cast_possible_wrap)]
        let draw_x = top_x as i32 + center_x;
        buffer.draw_text(
            u32::try_from(draw_x).unwrap_or(0),
            top_y,
            section_text,
            Style::fg(theme.fg0),
        );
    }

    // Right: Mode badge + Focus indicator
    let mode_badge = format!("[{}]", app.mode_name());
    let focus_text = format!(" {} ", app.focus_name());

    let focus_len = i32::try_from(opentui::unicode::text_width(&focus_text)).unwrap_or(i32::MAX);
    let mode_len = i32::try_from(opentui::unicode::text_width(&mode_badge)).unwrap_or(i32::MAX);

    let focus_x = panels.top_bar.right() - focus_len - 1;
    buffer.draw_text(
        u32::try_from(focus_x).unwrap_or(0),
        top_y,
        &focus_text,
        Style::fg(theme.bg0).with_bg(theme.accent_primary),
    );

    let mode_x = focus_x - mode_len - 2;
    let mode_color = match app.mode {
        AppMode::Normal => theme.fg2,
        AppMode::Help => theme.accent_primary,
        AppMode::CommandPalette => theme.accent_secondary,
        AppMode::Tour => theme.accent_success,
    };
    buffer.draw_text(
        u32::try_from(mode_x).unwrap_or(0),
        top_y,
        &mode_badge,
        Style::fg(mode_color),
    );
}

fn draw_status_bar(buffer: &mut OptimizedBuffer, panels: &PanelLayout, theme: &Theme, app: &App) {
    draw_rect_bg(buffer, &panels.status_bar, theme.bg2);
    let status_y = u32::try_from(panels.status_bar.y).unwrap_or(0);

    // Left: Context-sensitive hints with styled keys
    let hints = match app.mode {
        AppMode::Normal => "Ctrl+Q Quit │ F1 Help │ Ctrl+N Theme │ Tab Focus",
        AppMode::Help => "Esc Close │ ↑/↓ Scroll │ PgUp/PgDn Page",
        AppMode::CommandPalette => "Esc Close │ ↑/↓ Navigate │ Enter Select",
        AppMode::Tour => {
            if app.tour_step < app.tour_total.saturating_sub(1) {
                "Enter Next │ Backspace Prev │ Esc Exit"
            } else {
                "✓ Tour Complete! │ Esc Exit"
            }
        }
    };

    let status_left = if app.paused {
        format!("⏸ PAUSED │ {hints}")
    } else {
        hints.to_string()
    };
    buffer.draw_text(2, status_y, &status_left, Style::fg(theme.fg2));

    // Right: Theme + FPS + Frame counter
    let fps_estimate = 60; // Placeholder until we track actual FPS
    let stats = format!(
        "{} │ {}fps │ F:{}",
        app.ui_theme.name(),
        fps_estimate,
        app.frame_count
    );
    let stats_len = i32::try_from(opentui::unicode::text_width(&stats)).unwrap_or(i32::MAX);
    let stats_x = panels.status_bar.right() - stats_len - 2;
    buffer.draw_text(
        u32::try_from(stats_x).unwrap_or(0),
        status_y,
        &stats,
        Style::fg(theme.fg1),
    );
}

/// Pass 3: Draw main panels (sidebar, editor, preview).
pub fn draw_pass_panels(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    panels: &PanelLayout,
    theme: &Theme,
    app: &App,
    links: &PreallocatedLinks,
) {
    // --- Sidebar ---
    if !panels.sidebar.is_empty() {
        draw_rect_bg(buffer, &panels.sidebar, theme.bg2);
        draw_sidebar(buffer, &panels.sidebar, panels.mode, theme, app);
    }

    // --- Editor panel ---
    if !panels.editor.is_empty() {
        // Different sections get different content in the editor area
        match app.section {
            Section::Unicode => {
                draw_unicode_showcase(buffer, pool, &panels.editor, theme);
            }
            Section::Drawing => {
                draw_drawing_section(buffer, &panels.editor, theme, app);
            }
            Section::Colors => {
                draw_colors_section(buffer, &panels.editor, theme, app);
            }
            Section::Input => {
                draw_input_section(buffer, &panels.editor, theme, app);
            }
            Section::Editing => {
                draw_editing_section(buffer, &panels.editor, theme, app);
            }
            Section::Capabilities => {
                draw_capabilities_section(buffer, &panels.editor, theme, app);
            }
            Section::Animations => {
                draw_animations_section(buffer, &panels.editor, theme, app);
            }
            _ => {
                draw_editor_panel(buffer, &panels.editor, theme, app);
            }
        }
    }

    // --- Preview panel ---
    if !panels.preview.is_empty() {
        draw_preview_panel(buffer, &panels.preview, theme, app);
    }

    // --- Logs panel ---
    if !panels.logs.is_empty() {
        draw_rect_bg(buffer, &panels.logs, theme.bg1);
        draw_logs_panel(buffer, &panels.logs, theme, app, links);
    }
}

/// Pass 4: Draw overlays (help, command palette, tour).
///
/// Overlays render at the highest z-order with:
/// - Semi-transparent backdrop that dims the underlying UI
/// - Glass-like panel with alpha blending
/// - Animated enter/exit transitions
#[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
pub fn draw_pass_overlays(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    app: &App,
    links: &PreallocatedLinks,
) {
    // Skip if no overlay is active
    if !app.overlays.is_active() {
        return;
    }

    let opacity = app.overlays.anim.opacity();
    if opacity <= 0.0 {
        return;
    }

    // --- Backdrop ---
    // Draw a semi-transparent overlay that dims the entire screen
    let backdrop_alpha = 0.6 * opacity;
    let backdrop_color = Rgba::new(0.0, 0.0, 0.0, backdrop_alpha);

    // Use opacity stack for proper alpha blending
    buffer.push_opacity(opacity);

    // Fill backdrop with blended dark color
    for y in 0..panels.screen.h {
        for x in 0..panels.screen.w {
            let cell = buffer.get(x, y);
            if let Some(cell) = cell {
                let mut new_cell = *cell;
                // Blend backdrop color over existing background
                let existing_bg = new_cell.bg;
                new_cell.bg = backdrop_color.blend_over(existing_bg);
                buffer.set(x, y, new_cell);
            }
        }
    }

    // --- Overlay panel ---
    match &app.overlays.active {
        Some(Overlay::Help(state)) => {
            draw_help_overlay(buffer, panels, theme, state, opacity, links);
        }
        Some(Overlay::Palette(state)) => {
            draw_palette_overlay(buffer, panels, theme, state, opacity, links);
        }
        Some(Overlay::Tour(state)) => {
            draw_tour_overlay(buffer, panels, theme, state, opacity);
        }
        None => {}
    }

    buffer.pop_opacity();
}

/// Pass 5: Draw toast notifications.
///
/// Toasts stack in the bottom-right corner, above the status bar.
/// Each toast has a severity color, title, optional detail, and fade animation.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub fn draw_pass_toasts(
    buffer: &mut OptimizedBuffer,
    panels: &PanelLayout,
    theme: &Theme,
    app: &App,
) {
    if app.toasts.is_empty() {
        return;
    }

    let toast_w = ToastManager::TOAST_WIDTH;
    let toast_x = panels.screen.w.saturating_sub(toast_w + 2);
    let mut toast_y = panels.status_bar.y.saturating_sub(1) as u32;

    for toast in app.toasts.iter().rev() {
        let opacity = toast.opacity();
        if opacity <= 0.0 {
            continue;
        }

        let toast_h = if toast.detail.is_some() { 4_u32 } else { 3_u32 };
        if toast_y < toast_h + 2 {
            break;
        }
        toast_y = toast_y.saturating_sub(toast_h + ToastManager::TOAST_GAP);

        draw_single_toast(
            buffer,
            (toast_x, toast_y),
            (toast_w, toast_h),
            theme,
            toast,
            opacity,
        );
    }
}

fn draw_single_toast(
    buffer: &mut OptimizedBuffer,
    origin: (u32, u32),
    size: (u32, u32),
    theme: &Theme,
    toast: &Toast,
    opacity: f32,
) {
    let (toast_x, toast_y) = origin;
    let (toast_w, toast_h) = size;

    let accent_color = match toast.level {
        ToastLevel::Info => theme.accent_primary,
        ToastLevel::Warn => Rgba::from_hex("#ffcc00").unwrap_or(theme.accent_warning),
        ToastLevel::Error => Rgba::from_hex("#ff4444").unwrap_or(theme.accent_error),
    };
    let icon = toast.level.icon();

    let bg_color = Rgba::new(theme.bg1.r, theme.bg1.g, theme.bg1.b, 0.9 * opacity);
    let fg_color = Rgba::new(theme.fg0.r, theme.fg0.g, theme.fg0.b, opacity);
    let accent_with_alpha = Rgba::new(accent_color.r, accent_color.g, accent_color.b, opacity);

    // Draw toast background
    for row in toast_y..toast_y + toast_h {
        for col in toast_x..toast_x + toast_w {
            if let Some(cell) = buffer.get(col, row) {
                let mut new_cell = *cell;
                new_cell.bg = bg_color.blend_over(cell.bg);
                buffer.set(col, row, new_cell);
            }
        }
    }

    // Draw left accent bar
    for row in toast_y..toast_y + toast_h {
        buffer.draw_text(
            toast_x,
            row,
            "▌",
            Style::fg(accent_with_alpha).with_bg(bg_color),
        );
    }

    // Draw icon and title
    let content_x = toast_x + 2;
    let title_y = toast_y + 1;
    buffer.draw_text(
        content_x,
        title_y,
        icon,
        Style::fg(accent_with_alpha).with_bold(),
    );

    let title = truncate_to_width(&toast.title, toast_w.saturating_sub(5));
    buffer.draw_text(
        content_x + 2,
        title_y,
        &title,
        Style::fg(fg_color).with_bold(),
    );

    // Draw detail if present
    if let Some(detail) = &toast.detail {
        let detail_text = truncate_to_width(detail, toast_w.saturating_sub(4));
        let detail_color = Rgba::new(theme.fg2.r, theme.fg2.g, theme.fg2.b, opacity);
        buffer.draw_text(
            content_x,
            title_y + 1,
            &detail_text,
            Style::fg(detail_color),
        );
    }

    let border_color = Rgba::new(theme.bg2.r, theme.bg2.g, theme.bg2.b, opacity * 0.5);
    draw_toast_border(buffer, origin, size, Style::fg(border_color));
}

fn truncate_to_width(text: &str, max_width: u32) -> String {
    if opentui::unicode::text_width(text) > max_width {
        let cut =
            opentui::unicode::find_position_by_display_width(text, max_width.saturating_sub(1), 1);
        format!("{}…", &text[..cut])
    } else {
        text.to_string()
    }
}

fn draw_toast_border(
    buffer: &mut OptimizedBuffer,
    origin: (u32, u32),
    size: (u32, u32),
    border_style: Style,
) {
    let (toast_x, toast_y) = origin;
    let (toast_w, toast_h) = size;

    buffer.draw_text(toast_x, toast_y, "╭", border_style);
    buffer.draw_text(toast_x, toast_y + toast_h - 1, "╰", border_style);
    for col in toast_x + 1..toast_x + toast_w - 1 {
        buffer.draw_text(col, toast_y, "─", border_style);
        buffer.draw_text(col, toast_y + toast_h - 1, "─", border_style);
    }
    buffer.draw_text(toast_x + toast_w - 1, toast_y, "╮", border_style);
    buffer.draw_text(
        toast_x + toast_w - 1,
        toast_y + toast_h - 1,
        "╯",
        border_style,
    );

    for row in toast_y + 1..toast_y + toast_h - 1 {
        buffer.draw_text(toast_x + toast_w - 1, row, "│", border_style);
    }
}
