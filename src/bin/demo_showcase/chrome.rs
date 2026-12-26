use super::{
    Align, App, ClipRect, Focus, LayoutMode, OptimizedBuffer, Rect, Rgba, Section, Style, Theme,
    io, layout,
};

/// Draw a filled rectangle background.
pub fn draw_rect_bg(buffer: &mut OptimizedBuffer, rect: &Rect, color: Rgba) {
    if rect.is_empty() {
        return;
    }
    buffer.fill_rect(
        u32::try_from(rect.x).unwrap_or(0),
        u32::try_from(rect.y).unwrap_or(0),
        rect.w,
        rect.h,
        color,
    );
}

/// Draw a horizontal gradient bar.
#[allow(clippy::cast_precision_loss)] // Precision loss acceptable for gradient
pub fn draw_gradient_bar(buffer: &mut OptimizedBuffer, rect: &Rect, start: Rgba, end: Rgba) {
    if rect.is_empty() {
        return;
    }

    let x = u32::try_from(rect.x).unwrap_or(0);
    let y = u32::try_from(rect.y).unwrap_or(0);

    // Draw each column with interpolated color using fill_rect (1-column wide)
    for col in 0..rect.w {
        let t = if rect.w > 1 {
            col as f32 / (rect.w - 1) as f32
        } else {
            0.0
        };
        let color = Theme::lerp(start, end, t);
        buffer.fill_rect(x + col, y, 1, rect.h, color);
    }
}

/// Draw the "terminal too small" message.
pub fn draw_too_small_message(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    theme: &Theme,
) {
    let msg1 = "Terminal too small!";
    let msg2 = format!("Need at least {}x{}", layout::MIN_WIDTH, layout::MIN_HEIGHT);
    let msg3 = format!("Current: {width}x{height}");
    let msg4 = "Press any key to exit";

    let center_y = height / 2;

    // Draw messages centered.
    let draw_centered = |buf: &mut OptimizedBuffer, y: u32, text: &str, style: Style| {
        buf.draw_text_aligned(0, y, width, text, Align::Center, style);
    };

    draw_centered(
        buffer,
        center_y.saturating_sub(2),
        msg1,
        Style::fg(theme.accent_error).with_bold(),
    );
    draw_centered(
        buffer,
        center_y.saturating_sub(1),
        &msg2,
        Style::fg(theme.fg0),
    );
    draw_centered(buffer, center_y, &msg3, Style::fg(theme.fg0));
    draw_centered(
        buffer,
        center_y.saturating_add(2),
        msg4,
        Style::fg(theme.fg0),
    );
}

/// Draw the sidebar navigation panel.
///
/// Shows all sections with the current one highlighted. In compact mode,
/// only shows the key shortcut.
pub fn draw_sidebar(
    buffer: &mut OptimizedBuffer,
    sidebar: &Rect,
    mode: LayoutMode,
    theme: &Theme,
    app: &App,
) {
    let x = u32::try_from(sidebar.x).unwrap_or(0);
    let base_y = u32::try_from(sidebar.y).unwrap_or(0);
    let mut y = base_y + 1;
    let is_focused = app.focus == Focus::Sidebar;

    // Push scissor rect to clip sidebar content to the panel bounds
    #[allow(clippy::cast_possible_wrap)]
    let clip = ClipRect::new(sidebar.x, sidebar.y, sidebar.w, sidebar.h);
    buffer.push_scissor(clip);

    // Draw focused panel border indicator on left edge if focused
    if is_focused && mode != LayoutMode::Minimal {
        for row in 0..sidebar.h.saturating_sub(2) {
            buffer.draw_text(x, y + row, "│", Style::fg(theme.focus_border));
        }
    }

    let content_x = x + if mode == LayoutMode::Compact { 0 } else { 2 };

    for (i, section) in Section::ALL.iter().enumerate() {
        let bottom = u32::try_from(sidebar.bottom()).unwrap_or(u32::MAX);
        if y >= bottom.saturating_sub(1) {
            break;
        }

        let is_selected = *section == app.section;

        // Format text based on layout mode
        let label = section.name();
        #[allow(clippy::cast_possible_truncation)] // i is always 0..6
        let key = (b'1' + i as u8) as char;
        let text = if mode == LayoutMode::Compact {
            format!("{key}")
        } else {
            format!(" {key}. {label}")
        };

        // Style based on selection state
        let style = if is_selected {
            if is_focused {
                // Selected + focused: inverted colors
                Style::fg(theme.bg0)
                    .with_bg(theme.accent_primary)
                    .with_bold()
            } else {
                // Selected but not focused: highlight bg
                Style::fg(theme.fg0).with_bg(theme.selection_bg)
            }
        } else {
            // Normal item
            Style::fg(theme.fg1)
        };

        // Draw selection indicator
        if is_selected && mode != LayoutMode::Compact {
            buffer.draw_text(content_x, y, "▸", Style::fg(theme.accent_primary));
        }

        // Draw the text (with padding for alignment)
        let text_x = if mode == LayoutMode::Compact {
            content_x
        } else {
            content_x + 2
        };
        buffer.draw_text(text_x, y, &text, style);

        y += 1;
    }

    // Draw section count at bottom if there's room
    let bottom = u32::try_from(sidebar.bottom()).unwrap_or(0);
    if y < bottom.saturating_sub(1) && mode == LayoutMode::Full {
        let count_text = format!("{}/{}", Section::ALL.len(), Section::ALL.len());
        buffer.draw_text(
            content_x + 2,
            bottom.saturating_sub(2),
            &count_text,
            Style::fg(theme.fg2),
        );
    }

    buffer.pop_scissor();
}

// ============================================================================
// Platform-Specific Helpers
// ============================================================================

/// Check if stdout is a TTY.
#[cfg(unix)]
#[allow(clippy::missing_const_for_fn, clippy::must_use_candidate)] // libc::isatty is not const
pub fn is_tty() -> bool {
    // SAFETY: isatty is safe to call with any file descriptor.
    unsafe { libc::isatty(libc::STDOUT_FILENO) != 0 }
}

#[cfg(not(unix))]
pub const fn is_tty() -> bool {
    // Assume TTY on non-Unix platforms
    true
}

/// Set stdin to non-blocking mode on Unix.
///
/// NOTE: On macOS, setting stdin non-blocking on a PTY can affect stdout too,
/// causing `WouldBlock` errors on writes. Since we use `select()` for timeout
/// handling, we don't actually need non-blocking stdin - `select()` tells us
/// when data is available, and a blocking read will succeed immediately.
#[cfg(unix)]
#[allow(clippy::unnecessary_wraps, clippy::missing_const_for_fn)] // Return type needed for API consistency
pub fn set_stdin_nonblocking() -> io::Result<()> {
    // Disabled: On macOS PTYs, non-blocking mode affects both stdin and stdout,
    // causing stdout writes to return WouldBlock. We use select() for timeouts
    // so blocking stdin is fine.
    Ok(())
}

/// Stub for non-Unix platforms.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps, clippy::missing_const_for_fn)] // Return type needed for API consistency
pub fn set_stdin_nonblocking() -> io::Result<()> {
    // Non-blocking stdin not supported on this platform.
    Ok(())
}

// ============================================================================
// Content Pack
// ============================================================================
