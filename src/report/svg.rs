//! SVG output for report cards: the drawn cell grid as SVG.

use std::fmt::Write as _;

use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;
use crate::color::Rgba;
use crate::style::TextAttributes;

fn hex(color: Rgba) -> String {
    let (r, g, b) = color.to_rgb_u8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn push_escaped(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

/// Write the cells of `buffer` as SVG.
///
/// One rectangle covers each run of cells with the same opaque background,
/// and one text element each run with the same foreground and weight, with
/// every glyph placed on its cell column.
#[must_use]
pub fn cells_to_svg(buffer: &OptimizedBuffer, cell_width: u32, cell_height: u32) -> String {
    let (cols, rows) = buffer.size();
    let px_w = cols * cell_width;
    let px_h = rows * cell_height;
    let font = cell_height * 4 / 5;
    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{px_w}\" height=\"{px_h}\" \
         viewBox=\"0 0 {px_w} {px_h}\" font-family=\"ui-monospace, Menlo, monospace\" \
         font-size=\"{font}\">\n"
    );
    for y in 0..rows {
        // Background runs.
        let mut x = 0;
        while x < cols {
            let bg = buffer.get(x, y).map(|cell| cell.bg);
            let mut end = x + 1;
            while end < cols && buffer.get(end, y).map(|cell| cell.bg) == bg {
                end += 1;
            }
            if let Some(bg) = bg
                && bg.a > 0.0
            {
                let _ = writeln!(
                    out,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{cell_height}\" fill=\"{}\"/>",
                    x * cell_width,
                    y * cell_height,
                    (end - x) * cell_width,
                    hex(bg)
                );
            }
            x = end;
        }
        // Text runs, one tspan per cell so each glyph sits on its column.
        let baseline = y * cell_height + cell_height * 4 / 5;
        let mut x = 0;
        while x < cols {
            let Some(cell) = buffer.get(x, y) else {
                break;
            };
            if matches!(cell.content, CellContent::Empty | CellContent::Continuation)
                || buffer
                    .cell_text(x, y, None)
                    .is_none_or(|text| text.trim().is_empty())
            {
                x += 1;
                continue;
            }
            let fg = cell.fg;
            let bold = cell.attributes.contains(TextAttributes::BOLD);
            let mut end = x;
            let mut spans = String::new();
            while end < cols {
                let Some(next) = buffer.get(end, y) else {
                    break;
                };
                let next_bold = next.attributes.contains(TextAttributes::BOLD);
                if next.fg != fg || next_bold != bold {
                    break;
                }
                if let Some(text) = buffer.cell_text(end, y, None)
                    && !matches!(next.content, CellContent::Continuation)
                {
                    let _ = write!(spans, "<tspan x=\"{}\">", end * cell_width);
                    push_escaped(&mut spans, &text);
                    spans.push_str("</tspan>");
                }
                end += 1;
            }
            let weight = if bold { " font-weight=\"bold\"" } else { "" };
            let _ = writeln!(
                out,
                "<text y=\"{baseline}\" fill=\"{}\"{weight} xml:space=\"preserve\">{spans}</text>",
                hex(fg)
            );
            x = end.max(x + 1);
        }
    }
    out.push_str("</svg>\n");
    out
}
