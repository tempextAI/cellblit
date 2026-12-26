use std::borrow::Cow;

use super::{
    BoxBorderGlyphs, BoxOptions, BoxSides, BoxStyle, Cell, CellContent, GraphemePool,
    OptimizedBuffer, Rgba, Style, TAB_COLUMNS, TitleAlign, ascii_override_width, classify_cluster,
    cluster_columns, place_cluster, place_tab,
};
use crate::buffer::{
    BorderStyle, BoxCorner, BoxSideColors, BoxSideStyles, border::border_style_edges,
    box_corner_char,
};
pub fn draw_text(buffer: &mut OptimizedBuffer, x: u32, y: u32, text: &str, style: Style) {
    let mut col = x;
    let mut row = y;
    let fg = style.fg.unwrap_or(Rgba::WHITE);
    let bg = style.bg.unwrap_or(Rgba::TRANSPARENT);
    let attrs = style.attributes;

    // Fast path: pure ASCII text (very common case)
    if text.is_ascii() && !crate::unicode::has_active_char_overrides() {
        if buffer.try_draw_ascii_blended(x, y, text, fg, bg, attrs) {
            return;
        }
        let overrides = false;
        for &byte in text.as_bytes() {
            if byte == b'\n' {
                let Some(next_row) = row.checked_add(1) else {
                    break;
                };
                if next_row >= buffer.height() {
                    break;
                }
                row = next_row;
                col = x;
                continue;
            }
            if byte == b'\r' {
                col = x;
                continue;
            }
            if byte == b'\t' {
                col = place_tab(buffer, None, col, row, fg, bg, attrs);
                continue;
            }
            // Other C0 bytes and DEL never enter a cell.
            if byte < 0x20 || byte == 0x7f {
                continue;
            }
            let ch = byte as char;
            if let Some(width) = ascii_override_width(overrides, ch) {
                let mut encoded = [0_u8; 4];
                let grapheme = ch.encode_utf8(&mut encoded);
                place_cluster(
                    buffer,
                    None,
                    col,
                    row,
                    grapheme,
                    Some(ch),
                    width,
                    fg,
                    bg,
                    attrs,
                );
                col = col.saturating_add(cluster_columns(width));
                continue;
            }
            let width = u32::from((' '..='~').contains(&ch));
            let cell = Cell {
                content: CellContent::Char(ch),
                fg,
                bg,
                attributes: attrs,
                ext: crate::style::ExtendedStyle::NONE,
                ..Cell::default()
            };
            buffer.set_blended(col, row, cell);
            // Saturate: a caller such as the HAST renderer can start at a
            // column that a width override pushed to `u32::MAX`.
            col = col.saturating_add(width);
        }
        return;
    }

    // Slow path: Unicode text with grapheme segmentation
    for grapheme in crate::unicode::graphemes_with_method(text, crate::unicode::width_method()) {
        if grapheme == "\n" {
            let Some(next_row) = row.checked_add(1) else {
                break;
            };
            if next_row >= buffer.height() {
                break;
            }
            row = next_row;
            col = x;
            continue;
        }
        if grapheme == "\r" {
            col = x;
            continue;
        }
        if grapheme == "\t" {
            col = place_tab(buffer, None, col, row, fg, bg, attrs);
            continue;
        }
        // A cluster holding a control scalar ("\r\n" is one cluster, ESC is
        // its own) is dropped rather than stored.
        if grapheme.chars().any(crate::unicode::is_terminal_control) {
            continue;
        }

        let (single, width) = classify_cluster(grapheme);
        place_cluster(
            buffer, None, col, row, grapheme, single, width, fg, bg, attrs,
        );
        col = col.saturating_add(cluster_columns(width));
    }
}

/// Horizontal alignment of text within a field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Align {
    /// The text starts at the field's first column. This is the default.
    #[default]
    Start,
    /// The text is centered in the field; an odd leftover column goes to the
    /// right of it.
    Center,
    /// The text ends at the field's last column.
    End,
}

/// Draw text aligned within a field of the given width, using display width
/// (not byte length) to compute the start column.
///
/// `x` is the field's starting column and `width` is the field's width in
/// terminal columns. Text wider than `width` is not clipped by this function;
/// it draws starting at the computed column and may overflow the field, the
/// same as [`draw_text`].
pub fn draw_text_aligned(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    width: u32,
    text: &str,
    align: Align,
    style: Style,
) {
    let text_width = crate::unicode::text_width(text);
    let start_x = match align {
        Align::Start => Some(x),
        Align::Center => x.checked_add(width.saturating_sub(text_width) / 2),
        Align::End => x.checked_add(width.saturating_sub(text_width)),
    };
    let Some(start_x) = start_x else {
        return;
    };
    draw_text(buffer, start_x, y, text, style);
}

/// Fit single-row `text` into at most `max_width` terminal columns without
/// cutting inside a grapheme cluster.
///
/// Returns `(fitted, width)` where `width` is the display width of `fitted` in
/// columns. When `text` fits within `max_width`, it is borrowed unchanged.
/// When `text` overflows and `ellipsis` is `true`, keeps the longest grapheme
/// prefix that leaves room for `…` and appends it; otherwise stops before the
/// first grapheme that would end past `max_width`. A `max_width` of `0`
/// returns an empty string with width `0`.
///
/// This primitive measures raw input directly without stripping escape
/// sequences. Callers passing untrusted terminal text must sanitize first with
/// [`crate::projection::sanitize_untrusted_terminal_text`] or call
/// [`fit_sanitized_text_to_width`].
#[must_use]
pub fn fit_text_to_width(text: &str, max_width: u32, ellipsis: bool) -> (Cow<'_, str>, u32) {
    if max_width == 0 || text.is_empty() {
        return (Cow::Borrowed(""), 0);
    }
    let method = crate::unicode::width_method();
    let ellipsis_width = if ellipsis {
        cluster_columns(classify_cluster("…").1)
    } else {
        0
    };
    let ellipsis_budget = max_width.saturating_sub(ellipsis_width);
    let mut total = 0u32;
    let mut fit_end = 0usize;
    let mut fit_width = 0u32;
    let mut ellipsis_end = 0usize;
    let mut ellipsis_prefix_width = 0u32;
    let mut overflowed = false;
    let mut byte_offset = 0usize;

    for grapheme in crate::unicode::graphemes_with_method(text, method) {
        let next_offset = byte_offset + grapheme.len();
        let width = if grapheme == "\t" {
            TAB_COLUMNS
        } else if grapheme.chars().any(crate::unicode::is_terminal_control) {
            0
        } else {
            cluster_columns(classify_cluster(grapheme).1)
        };
        if let Some(next_total) = total.checked_add(width)
            && next_total <= max_width
        {
            total = next_total;
            fit_end = next_offset;
            fit_width = next_total;
            if ellipsis && next_total <= ellipsis_budget {
                ellipsis_end = next_offset;
                ellipsis_prefix_width = next_total;
            }
        } else {
            overflowed = true;
            break;
        }
        byte_offset = next_offset;
    }

    if !overflowed {
        return (Cow::Borrowed(text), total);
    }
    if !ellipsis {
        return (Cow::Borrowed(&text[..fit_end]), fit_width);
    }
    if max_width < ellipsis_width {
        return (Cow::Borrowed(""), 0);
    }
    let mut out = String::with_capacity(ellipsis_end + '…'.len_utf8());
    out.push_str(&text[..ellipsis_end]);
    out.push('…');
    (
        Cow::Owned(out),
        ellipsis_prefix_width.saturating_add(ellipsis_width),
    )
}

fn contains_terminal_control_bytes(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b < 0x20 || b == 0x7f {
            return true;
        }
        if b == 0xc2 && i + 1 < bytes.len() && (0x80..=0x9f).contains(&bytes[i + 1]) {
            return true;
        }
        i += 1;
    }
    false
}

/// Fit `text` to at most `max_width` display columns, stripping raw ANSI/VT
/// ESC, CSI, OSC, DCS, APC, C1, and C0 control sequences before measurement.
///
/// Uses a zero-allocation fast path when `text` contains no C0, DEL, or C1
/// control bytes.
#[must_use]
pub fn fit_sanitized_text_to_width(
    text: &str,
    max_width: u32,
    ellipsis: bool,
) -> (Cow<'_, str>, u32) {
    if !contains_terminal_control_bytes(text) {
        return fit_text_to_width(text, max_width, ellipsis);
    }
    let clean = crate::projection::sanitize_untrusted_terminal_text(text);
    let (fitted, width) = fit_text_to_width(&clean, max_width, ellipsis);
    (Cow::Owned(fitted.into_owned()), width)
}

/// Draw `text` fitted to at most `max_width` display columns, with an optional
/// trailing `…` when truncated, and return the drawn width in columns.
///
/// Callers passing untrusted terminal text must sanitize escape sequences
/// first with [`crate::projection::sanitize_untrusted_terminal_text`] or call
/// [`draw_text_fitted_sanitized`].
pub fn draw_text_fitted(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    text: &str,
    max_width: u32,
    ellipsis: bool,
    style: Style,
) -> u32 {
    let (fitted, width) = fit_text_to_width(text, max_width, ellipsis);
    if !fitted.is_empty() {
        draw_text(buffer, x, y, &fitted, style);
    }
    width
}

/// Sanitize raw terminal escape sequences from `text`, fit it to at most
/// `max_width` display columns (optionally ending with `…`), draw it into
/// `buffer`, and return the drawn width in columns.
pub fn draw_text_fitted_sanitized(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    text: &str,
    max_width: u32,
    ellipsis: bool,
    style: Style,
) -> u32 {
    let (fitted, width) = fit_sanitized_text_to_width(text, max_width, ellipsis);
    if !fitted.is_empty() {
        draw_text(buffer, x, y, &fitted, style);
    }
    width
}

/// Draw text at position, allocating grapheme IDs from the pool.
///
/// This version properly allocates multi-codepoint graphemes (emoji, ZWJ sequences)
/// in the pool, allowing them to be resolved during rendering.
///
/// Newlines (`\n`) advance to the next row, resetting to the starting X column.
/// Carriage returns (`\r`) reset to the starting X column without advancing rows.
///
/// # Arguments
///
/// * `buffer` - The buffer to draw to
/// * `pool` - The grapheme pool for allocating multi-codepoint graphemes
/// * `x` - Starting X position
/// * `y` - Y position
/// * `text` - The text to draw
/// * `style` - Style to apply to the text
pub fn draw_text_with_pool(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    x: u32,
    y: u32,
    text: &str,
    style: Style,
) {
    let mut col = x;
    let mut row = y;
    let fg = style.fg.unwrap_or(Rgba::WHITE);
    let bg = style.bg.unwrap_or(Rgba::TRANSPARENT);
    let attrs = style.attributes;

    // Fast path: pure ASCII text (very common case). Mirrors draw_text's ASCII
    // path but writes through set_blended_with_pool, which decrefs an
    // overwritten pooled grapheme immediately rather than deferring to the
    // orphaned-grapheme drain, so ASCII overwriting an emoji cell keeps pool
    // refcounts correct.
    if text.is_ascii() && !crate::unicode::has_active_char_overrides() {
        buffer.drain_orphaned_graphemes(pool);
        if !buffer.has_graphemes() && buffer.try_draw_ascii_blended(x, y, text, fg, bg, attrs) {
            return;
        }
        let overrides = false;
        for &byte in text.as_bytes() {
            if byte == b'\n' {
                let Some(next_row) = row.checked_add(1) else {
                    break;
                };
                if next_row >= buffer.height() {
                    break;
                }
                row = next_row;
                col = x;
                continue;
            }
            if byte == b'\r' {
                col = x;
                continue;
            }
            if byte == b'\t' {
                col = place_tab(buffer, Some(pool), col, row, fg, bg, attrs);
                continue;
            }
            // Other C0 bytes and DEL never enter a cell.
            if byte < 0x20 || byte == 0x7f {
                continue;
            }
            let ch = byte as char;
            if let Some(width) = ascii_override_width(overrides, ch) {
                let mut encoded = [0_u8; 4];
                let grapheme = ch.encode_utf8(&mut encoded);
                place_cluster(
                    buffer,
                    Some(pool),
                    col,
                    row,
                    grapheme,
                    Some(ch),
                    width,
                    fg,
                    bg,
                    attrs,
                );
                col = col.saturating_add(cluster_columns(width));
                continue;
            }
            let width = u32::from((' '..='~').contains(&ch));
            let cell = Cell {
                content: CellContent::Char(ch),
                fg,
                bg,
                attributes: attrs,
                ext: crate::style::ExtendedStyle::NONE,
                ..Cell::default()
            };
            buffer.set_blended_with_pool(pool, col, row, cell);
            col = col.saturating_add(width);
        }
        return;
    }

    for grapheme in crate::unicode::graphemes_with_method(text, crate::unicode::width_method()) {
        if grapheme == "\n" {
            let Some(next_row) = row.checked_add(1) else {
                break;
            };
            if next_row >= buffer.height() {
                break;
            }
            row = next_row;
            col = x;
            continue;
        }
        if grapheme == "\r" {
            col = x;
            continue;
        }
        if grapheme == "\t" {
            col = place_tab(buffer, Some(pool), col, row, fg, bg, attrs);
            continue;
        }
        // A cluster holding a control scalar ("\r\n" is one cluster, ESC is
        // its own) is dropped rather than stored.
        if grapheme.chars().any(crate::unicode::is_terminal_control) {
            continue;
        }

        let (single, width) = classify_cluster(grapheme);
        place_cluster(
            buffer,
            Some(pool),
            col,
            row,
            grapheme,
            single,
            width,
            fg,
            bg,
            attrs,
        );
        col = col.saturating_add(cluster_columns(width));
    }
}

/// Draw a single character at position, allocating from pool if needed.
///
/// For single codepoints, stores directly. For multi-codepoint graphemes,
/// allocates from the pool.
pub fn draw_char_with_pool(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    x: u32,
    y: u32,
    grapheme: &str,
    style: Style,
) {
    let fg = style.fg.unwrap_or(Rgba::WHITE);
    let bg = style.bg.unwrap_or(Rgba::TRANSPARENT);
    let attrs = style.attributes;

    if grapheme.chars().any(crate::unicode::is_terminal_control) {
        return;
    }

    let (single, width) = classify_cluster(grapheme);
    place_cluster(
        buffer,
        Some(pool),
        x,
        y,
        grapheme,
        single,
        width,
        fg,
        bg,
        attrs,
    );
}

/// Draw a box border.
pub fn draw_box(buffer: &mut OptimizedBuffer, x: u32, y: u32, w: u32, h: u32, box_style: BoxStyle) {
    draw_box_with_options(buffer, x, y, w, h, BoxOptions::new(box_style));
}

/// Draw a box border with extended options.
pub fn draw_box_with_options(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    options: BoxOptions,
) {
    draw_box_with_title_color(buffer, x, y, w, h, options, None);
}

fn draw_box_with_title_color(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    options: BoxOptions,
    title_color: Option<Rgba>,
) {
    let glyphs = BoxBorderGlyphs::from(&options.style);
    draw_box_with_glyphs(buffer, x, y, w, h, options, title_color, glyphs);
}

#[derive(Clone, Copy)]
struct BoxFrame {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    right: Option<u32>,
    bottom: Option<u32>,
    sides: BoxSides,
    style: Style,
}

#[derive(Clone, Copy)]
struct ResolvedSideEdges {
    top_left: Option<char>,
    top_right: Option<char>,
    bottom_left: Option<char>,
    bottom_right: Option<char>,
    top_horizontal: Option<char>,
    bottom_horizontal: Option<char>,
    left_vertical: Option<char>,
    right_vertical: Option<char>,
    top_style: Style,
    bottom_style: Style,
    left_style: Style,
    right_style: Style,
}

fn resolve_corner_glyph(
    corner: BoxCorner,
    custom_ch: Option<char>,
    base_ch: Option<char>,
    base_border_style: Option<BorderStyle>,
    h_override: Option<BorderStyle>,
    v_override: Option<BorderStyle>,
) -> Option<char> {
    if custom_ch.is_some() {
        return custom_ch;
    }
    if h_override.is_some() || v_override.is_some() {
        let fallback = base_border_style.unwrap_or(BorderStyle::Single);
        let h = h_override.unwrap_or(fallback);
        let v = v_override.unwrap_or(fallback);
        return Some(box_corner_char(corner, h, v));
    }
    base_ch
}

const fn resolve_side_style(base_style: Style, override_fg: Option<Rgba>) -> Style {
    Style {
        fg: match override_fg {
            Some(color) => Some(color),
            None => base_style.fg,
        },
        ..base_style
    }
}

fn resolve_edge_glyph(
    custom_ch: Option<char>,
    side_override: Option<BorderStyle>,
    base_ch: Option<char>,
    horizontal: bool,
) -> Option<char> {
    if custom_ch.is_some() {
        return custom_ch;
    }
    if let Some(style) = side_override {
        let (h_char, v_char) = border_style_edges(style);
        return Some(if horizontal { h_char } else { v_char });
    }
    base_ch
}

impl ResolvedSideEdges {
    const fn uniform(glyphs: BoxBorderGlyphs, style: Style) -> Self {
        Self {
            top_left: glyphs.top_left,
            top_right: glyphs.top_right,
            bottom_left: glyphs.bottom_left,
            bottom_right: glyphs.bottom_right,
            top_horizontal: glyphs.horizontal,
            bottom_horizontal: glyphs.horizontal,
            left_vertical: glyphs.vertical,
            right_vertical: glyphs.vertical,
            top_style: style,
            bottom_style: style,
            left_style: style,
            right_style: style,
        }
    }

    fn from_overrides(
        base_glyphs: BoxBorderGlyphs,
        custom: Option<BoxBorderGlyphs>,
        base_border_style: Option<BorderStyle>,
        side_styles: BoxSideStyles,
        side_colors: BoxSideColors,
        base_style: Style,
    ) -> Self {
        let custom_h = custom.and_then(|c| c.horizontal);
        let custom_v = custom.and_then(|c| c.vertical);

        Self {
            top_left: resolve_corner_glyph(
                BoxCorner::TopLeft,
                custom.and_then(|c| c.top_left),
                base_glyphs.top_left,
                base_border_style,
                side_styles.top,
                side_styles.left,
            ),
            top_right: resolve_corner_glyph(
                BoxCorner::TopRight,
                custom.and_then(|c| c.top_right),
                base_glyphs.top_right,
                base_border_style,
                side_styles.top,
                side_styles.right,
            ),
            bottom_left: resolve_corner_glyph(
                BoxCorner::BottomLeft,
                custom.and_then(|c| c.bottom_left),
                base_glyphs.bottom_left,
                base_border_style,
                side_styles.bottom,
                side_styles.left,
            ),
            bottom_right: resolve_corner_glyph(
                BoxCorner::BottomRight,
                custom.and_then(|c| c.bottom_right),
                base_glyphs.bottom_right,
                base_border_style,
                side_styles.bottom,
                side_styles.right,
            ),
            top_horizontal: resolve_edge_glyph(
                custom_h,
                side_styles.top,
                base_glyphs.horizontal,
                true,
            ),
            bottom_horizontal: resolve_edge_glyph(
                custom_h,
                side_styles.bottom,
                base_glyphs.horizontal,
                true,
            ),
            left_vertical: resolve_edge_glyph(
                custom_v,
                side_styles.left,
                base_glyphs.vertical,
                false,
            ),
            right_vertical: resolve_edge_glyph(
                custom_v,
                side_styles.right,
                base_glyphs.vertical,
                false,
            ),
            top_style: resolve_side_style(base_style, side_colors.top),
            bottom_style: resolve_side_style(base_style, side_colors.bottom),
            left_style: resolve_side_style(base_style, side_colors.left),
            right_style: resolve_side_style(base_style, side_colors.right),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_box_with_glyphs(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    options: BoxOptions,
    title_color: Option<Rgba>,
    glyphs: BoxBorderGlyphs,
) {
    let edges = ResolvedSideEdges::uniform(glyphs, options.style.style);
    draw_box_resolved(buffer, x, y, w, h, options, title_color, edges);
}

/// Draw a box with optional per-side border styles and colours (`anomalyco/opentui`
/// PR #2114 / #2115), resolving mixed corner joins while letting explicit
/// `custom` glyphs take precedence.
#[allow(clippy::too_many_arguments)]
pub fn draw_box_with_side_overrides(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    options: BoxOptions,
    title_color: Option<Rgba>,
    base_glyphs: BoxBorderGlyphs,
    custom: Option<BoxBorderGlyphs>,
    base_border_style: Option<BorderStyle>,
    side_styles: BoxSideStyles,
    side_colors: BoxSideColors,
) {
    let edges = ResolvedSideEdges::from_overrides(
        base_glyphs,
        custom,
        base_border_style,
        side_styles,
        side_colors,
        options.style.style,
    );
    draw_box_resolved(buffer, x, y, w, h, options, title_color, edges);
}

#[allow(clippy::too_many_arguments)]
fn draw_box_resolved(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    options: BoxOptions,
    title_color: Option<Rgba>,
    edges: ResolvedSideEdges,
) {
    if w == 0 || h == 0 || x >= buffer.width() || y >= buffer.height() {
        return;
    }

    let frame = BoxFrame {
        x,
        y,
        w,
        h,
        right: x.checked_add(w - 1),
        bottom: y.checked_add(h - 1),
        sides: options.sides,
        style: edges.top_style,
    };

    fill_box_interior(buffer, frame, options.fill);
    draw_box_horizontal_sides(buffer, frame, edges);
    draw_box_vertical_sides(buffer, frame, edges);

    if let Some(title) = options.title.as_deref()
        && frame.sides.top
    {
        draw_box_title(buffer, frame, title, options.title_align, title_color);
    }
}

fn fill_box_interior(buffer: &mut OptimizedBuffer, frame: BoxFrame, fill: Option<Rgba>) {
    if let Some(bg) = fill
        && frame.w > 2
        && frame.h > 2
        && let (Some(fill_x), Some(fill_y)) = (frame.x.checked_add(1), frame.y.checked_add(1))
    {
        buffer.fill_rect(fill_x, fill_y, frame.w - 2, frame.h - 2, bg);
    }
}

fn draw_box_horizontal_sides(
    buffer: &mut OptimizedBuffer,
    frame: BoxFrame,
    edges: ResolvedSideEdges,
) {
    // Horizontal sides own their corners, even when a corner is absent.
    // On a one-row box, the bottom side takes precedence at shared cells.
    if frame.sides.top && (frame.h > 1 || !frame.sides.bottom) {
        draw_box_horizontal_side(
            buffer,
            frame,
            frame.y,
            edges.top_left,
            edges.top_right,
            edges.top_horizontal,
            edges.top_style,
        );
    }
    if frame.sides.bottom
        && let Some(row) = frame.bottom
    {
        draw_box_horizontal_side(
            buffer,
            frame,
            row,
            edges.bottom_left,
            edges.bottom_right,
            edges.bottom_horizontal,
            edges.bottom_style,
        );
    }
}

fn draw_box_horizontal_side(
    buffer: &mut OptimizedBuffer,
    frame: BoxFrame,
    row: u32,
    left_corner: Option<char>,
    right_corner: Option<char>,
    horizontal: Option<char>,
    style: Style,
) {
    let left = if frame.sides.left {
        left_corner
    } else if frame.w == 1 && frame.sides.right {
        right_corner
    } else {
        horizontal
    };
    if let Some(ch) = left {
        draw_border_cell(buffer, frame.x, row, ch, style);
    }
    if frame.w > 1
        && let Some(right_col) = frame.right
    {
        let right_glyph = if frame.sides.right {
            right_corner
        } else {
            horizontal
        };
        if let Some(ch) = right_glyph {
            draw_border_cell(buffer, right_col, row, ch, style);
        }
    }
    if frame.w > 2
        && let Some(ch) = horizontal
        && let Some(hline_x) = frame.x.checked_add(1)
    {
        draw_border_hline(buffer, hline_x, row, frame.w - 2, ch, style);
    }
}

fn draw_box_vertical_sides(
    buffer: &mut OptimizedBuffer,
    frame: BoxFrame,
    edges: ResolvedSideEdges,
) {
    // A vertical-only border includes both endpoints. A horizontal side
    // reserves its entire row; an absent custom corner does not clear it.
    let top_inset = u32::from(frame.sides.top);
    let bottom_inset = u32::from(frame.sides.bottom);
    let vertical_height = frame.h.saturating_sub(top_inset + bottom_inset);
    if vertical_height == 0 {
        return;
    }
    let Some(start_y) = frame.y.checked_add(top_inset) else {
        return;
    };
    if frame.sides.left
        && let Some(ch) = edges.left_vertical
    {
        draw_border_vline(
            buffer,
            frame.x,
            start_y,
            vertical_height,
            ch,
            edges.left_style,
        );
    }
    if frame.sides.right
        && (frame.w > 1 || !frame.sides.left)
        && let (Some(ch), Some(right_col)) = (edges.right_vertical, frame.right)
    {
        draw_border_vline(
            buffer,
            right_col,
            start_y,
            vertical_height,
            ch,
            edges.right_style,
        );
    }
}

fn sanitize_box_title(title: &str) -> Cow<'_, str> {
    if !title.chars().any(char::is_control) {
        return Cow::Borrowed(title);
    }
    // A title is one row: a tab becomes two spaces and other control
    // characters are dropped, so a `\n` cannot carry it onto the row
    // below and `"T\nO\x1bP"` reads `TOP`, as upstream draws it
    // (c1bb64ba and the buffer-api contract).
    let mut clean = String::with_capacity(title.len());
    for ch in title.chars() {
        match ch {
            '\t' => clean.push_str("  "),
            ch if ch.is_control() => {}
            ch => clean.push(ch),
        }
    }
    Cow::Owned(clean)
}

fn draw_box_title(
    buffer: &mut OptimizedBuffer,
    frame: BoxFrame,
    title: &str,
    align: TitleAlign,
    title_color: Option<Rgba>,
) {
    let clean = sanitize_box_title(title);
    let title_width = crate::unicode::display_width(&clean) as u64;
    let box_width = u64::from(frame.w);
    if title_width == 0 {
        return;
    }
    let Some(needed) = title_width.checked_add(4) else {
        return;
    };
    if box_width < needed {
        return;
    }
    let offset = match align {
        TitleAlign::Left => 2,
        TitleAlign::Center => ((box_width - title_width) / 2).max(2),
        TitleAlign::Right => box_width - 2 - title_width,
    };
    let title_x = u64::from(frame.x) + offset;
    if title_x < u64::from(buffer.width()) {
        let title_style = Style {
            fg: title_color.or(frame.style.fg),
            bg: None,
            attributes: frame.style.attributes,
        };
        buffer.draw_text(title_x as u32, frame.y, &clean, title_style);
    }
}

/// Draw one box-border cell. A space border glyph with a non-opaque background
/// preserves any underlying glyph (GH #32 / upstream PR #1810).
fn draw_border_cell(buffer: &mut OptimizedBuffer, x: u32, y: u32, ch: char, style: Style) {
    if ch == ' ' && style.attributes.is_empty() && style.bg.is_none_or(|c| c.a < 1.0) {
        if let Some(bg) = style.bg
            && bg.a > 0.0
        {
            buffer.set_blended(x, y, Cell::clear(bg));
        }
        return;
    }
    buffer.set_blended(x, y, Cell::new(ch, style));
}

fn draw_border_hline(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    len: u32,
    ch: char,
    style: Style,
) {
    if ch == ' ' && style.attributes.is_empty() && style.bg.is_none_or(|c| c.a < 1.0) {
        if let Some(bg) = style.bg
            && bg.a > 0.0
        {
            let end = x.saturating_add(len).min(buffer.width());
            for col in x..end {
                buffer.set_blended(col, y, Cell::clear(bg));
            }
        }
        return;
    }
    draw_hline(buffer, x, y, len, ch, style);
}

fn draw_border_vline(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    len: u32,
    ch: char,
    style: Style,
) {
    if ch == ' ' && style.attributes.is_empty() && style.bg.is_none_or(|c| c.a < 1.0) {
        if let Some(bg) = style.bg
            && bg.a > 0.0
        {
            let end = y.saturating_add(len).min(buffer.height());
            for row in y..end {
                buffer.set_blended(x, row, Cell::clear(bg));
            }
        }
        return;
    }
    draw_vline(buffer, x, y, len, ch, style);
}

/// Draw a horizontal line.
pub fn draw_hline(buffer: &mut OptimizedBuffer, x: u32, y: u32, len: u32, ch: char, style: Style) {
    let scissor = buffer.scissor_stack.current();
    if y >= buffer.height()
        || scissor.is_empty()
        || i64::from(y) < i64::from(scissor.y)
        || i64::from(y) >= i64::from(scissor.y) + i64::from(scissor.height)
    {
        return;
    }
    let start = x.max(scissor.x.max(0) as u32);
    let end = x
        .saturating_add(len)
        .min(buffer.width())
        .min(scissor.x.saturating_add_unsigned(scissor.width).max(0) as u32);
    if buffer.try_draw_hline_blended(start, end, y, ch, style) {
        return;
    }
    for col in start..end {
        buffer.set_blended(col, y, Cell::new(ch, style));
    }
}

/// Draw a vertical line.
pub fn draw_vline(buffer: &mut OptimizedBuffer, x: u32, y: u32, len: u32, ch: char, style: Style) {
    let scissor = buffer.scissor_stack.current();
    if x >= buffer.width()
        || scissor.is_empty()
        || i64::from(x) < i64::from(scissor.x)
        || i64::from(x) >= i64::from(scissor.x) + i64::from(scissor.width)
    {
        return;
    }
    let start = y.max(scissor.y.max(0) as u32);
    let end = y
        .saturating_add(len)
        .min(buffer.height())
        .min(scissor.y.saturating_add_unsigned(scissor.height).max(0) as u32);
    if buffer.try_draw_vline_blended(x, start, end, ch, style) {
        return;
    }
    for row in start..end {
        buffer.set_blended(x, row, Cell::new(ch, style));
    }
}
