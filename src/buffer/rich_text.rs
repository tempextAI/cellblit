//! Immediate-mode multi-span line and wrapped scrollable paragraph drawing on [`OptimizedBuffer`].

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::renderer::Rect;
use crate::style::Style;

/// Styled text segment inside a [`TextLine`].
#[derive(Clone, Debug, PartialEq)]
pub struct TextSpan {
    /// Text content of this span.
    pub text: String,
    /// Style applied to each cell of this span.
    pub style: Style,
}

impl TextSpan {
    /// Create a styled span.
    #[must_use]
    pub fn new(text: impl Into<String>, style: Style) -> Self {
        Self {
            text: text.into(),
            style,
        }
    }

    /// Create an unstyled span.
    #[must_use]
    pub fn raw(text: impl Into<String>) -> Self {
        Self::new(text, Style::NONE)
    }
}

/// A horizontal line composed of styled [`TextSpan`] segments.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextLine {
    /// Ordered spans that form this line.
    pub spans: Vec<TextSpan>,
}

impl TextLine {
    /// Create a line from spans.
    #[must_use]
    pub fn new(spans: Vec<TextSpan>) -> Self {
        Self { spans }
    }

    /// Create a single-span line.
    #[must_use]
    pub fn from_text(text: impl Into<String>, style: Style) -> Self {
        Self {
            spans: vec![TextSpan::new(text, style)],
        }
    }

    /// Return the total terminal display width of all spans in columns.
    #[must_use]
    pub fn display_width(&self) -> u32 {
        self.spans.iter().fold(0_u32, |acc, span| {
            let w = u32::try_from(UnicodeWidthStr::width(span.text.as_str())).unwrap_or(u32::MAX);
            acc.saturating_add(w)
        })
    }
}

/// Layout and scrolling options for [`draw_paragraph`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ParagraphOptions {
    /// Whether lines wrap across `rect.width`.
    pub wrap: bool,
    /// Number of visual rows to skip from the top.
    pub scroll_y: u32,
    /// Number of horizontal columns to skip when `wrap` is `false`.
    pub scroll_x: u32,
    /// Base style merged under span styles.
    pub base_style: Style,
}

/// Draw a multi-span line into `buffer` at `(x, y)` clipped to `width` columns after `scroll_x`.
///
/// Returns the number of columns drawn.
pub fn draw_line(
    buffer: &mut OptimizedBuffer,
    x: u32,
    y: u32,
    width: u32,
    scroll_x: u32,
    line: &TextLine,
) -> u32 {
    if width == 0 || y >= buffer.height() || x >= buffer.width() {
        return 0;
    }
    let max_cols = width.min(buffer.width().saturating_sub(x));
    let mut logical_col: u32 = 0;
    let mut drawn: u32 = 0;

    for span in &line.spans {
        for ch in span.text.chars() {
            let cw = u32::try_from(UnicodeWidthChar::width(ch).unwrap_or(0)).unwrap_or(0);
            if cw == 0 {
                continue;
            }
            let next_logical = logical_col.saturating_add(cw);
            if next_logical <= scroll_x {
                logical_col = next_logical;
                continue;
            }
            if logical_col < scroll_x {
                // Wide char straddling scroll_x boundary: skip remaining hidden cell.
                let visible_pad = next_logical.saturating_sub(scroll_x).min(max_cols - drawn);
                drawn = drawn.saturating_add(visible_pad);
                logical_col = next_logical;
                if drawn >= max_cols {
                    return drawn;
                }
                continue;
            }
            if drawn.saturating_add(cw) > max_cols {
                return drawn;
            }
            buffer.set(x.saturating_add(drawn), y, Cell::new(ch, span.style));
            drawn = drawn.saturating_add(cw);
            logical_col = next_logical;
            if drawn >= max_cols {
                return drawn;
            }
        }
    }
    drawn
}

fn wrap_line(line: &TextLine, max_width: u32, base_style: Style) -> Vec<TextLine> {
    if max_width == 0 {
        return Vec::new();
    }
    let mut tokens: Vec<(String, Style, bool)> = Vec::new();
    for span in &line.spans {
        let style = base_style.merge(span.style);
        let mut current = String::new();
        let mut current_ws: Option<bool> = None;
        for ch in span.text.chars() {
            let is_ws = ch.is_whitespace();
            if current_ws == Some(is_ws) {
                current.push(ch);
            } else {
                if !current.is_empty() {
                    tokens.push((
                        std::mem::take(&mut current),
                        style,
                        current_ws.unwrap_or(false),
                    ));
                }
                current.push(ch);
                current_ws = Some(is_ws);
            }
        }
        if !current.is_empty() {
            tokens.push((current, style, current_ws.unwrap_or(false)));
        }
    }

    if tokens.is_empty() {
        return vec![TextLine::default()];
    }

    let mut rows: Vec<TextLine> = Vec::new();
    let mut current_spans: Vec<TextSpan> = Vec::new();
    let mut current_w: u32 = 0;

    for (tok, style, is_ws) in tokens {
        let tok_w = u32::try_from(UnicodeWidthStr::width(tok.as_str())).unwrap_or(0);
        if current_w == 0 && is_ws && !rows.is_empty() {
            continue;
        }
        if current_w > 0 && current_w.saturating_add(tok_w) > max_width {
            rows.push(TextLine::new(std::mem::take(&mut current_spans)));
            current_w = 0;
            if is_ws {
                continue;
            }
        }
        if tok_w <= max_width {
            current_spans.push(TextSpan::new(tok, style));
            current_w = current_w.saturating_add(tok_w);
        } else {
            // Hard-break a single token wider than max_width.
            let mut chunk = String::with_capacity(tok.len());
            let mut chunk_w: u32 = 0;
            for ch in tok.chars() {
                let cw = u32::try_from(UnicodeWidthChar::width(ch).unwrap_or(0)).unwrap_or(0);
                if chunk_w > 0 && chunk_w.saturating_add(cw) > max_width {
                    current_spans.push(TextSpan::new(std::mem::take(&mut chunk), style));
                    rows.push(TextLine::new(std::mem::take(&mut current_spans)));
                    chunk_w = 0;
                    current_w = 0;
                }
                chunk.push(ch);
                chunk_w = chunk_w.saturating_add(cw);
            }
            if !chunk.is_empty() {
                current_spans.push(TextSpan::new(chunk, style));
                current_w = chunk_w;
            }
        }
    }

    if !current_spans.is_empty() || rows.is_empty() {
        rows.push(TextLine::new(current_spans));
    }
    rows
}

/// Draw multi-span lines inside `rect` with optional word wrapping and vertical scroll.
///
/// Returns the total visual row count after wrapping.
pub fn draw_paragraph(
    buffer: &mut OptimizedBuffer,
    rect: Rect,
    lines: &[TextLine],
    options: &ParagraphOptions,
) -> u32 {
    if rect.width == 0 || rect.height == 0 {
        return 0;
    }
    let visual_lines: Vec<TextLine> = if options.wrap {
        lines
            .iter()
            .flat_map(|line| wrap_line(line, rect.width, options.base_style))
            .collect()
    } else {
        lines
            .iter()
            .map(|line| {
                TextLine::new(
                    line.spans
                        .iter()
                        .map(|s| TextSpan::new(s.text.clone(), options.base_style.merge(s.style)))
                        .collect(),
                )
            })
            .collect()
    };

    let total_rows = u32::try_from(visual_lines.len()).unwrap_or(u32::MAX);
    let scroll_x = if options.wrap { 0 } else { options.scroll_x };
    for (row_idx, line) in visual_lines
        .iter()
        .skip(options.scroll_y as usize)
        .take(rect.height as usize)
        .enumerate()
    {
        let y = rect
            .y
            .saturating_add(u32::try_from(row_idx).unwrap_or(u32::MAX));
        let _cols = draw_line(buffer, rect.x, y, rect.width, scroll_x, line);
    }
    total_rows
}
