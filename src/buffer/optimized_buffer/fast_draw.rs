use super::super::{
    Cell, CellContent, OptimizedBuffer, Rgba, content_columns, is_fully_transparent,
};
use crate::cell::CellColorIntent;
use crate::style::{ExtendedStyle, Style, TextAttributes};

#[derive(Clone, Copy)]
enum DirectBlend {
    /// Overwrite every field of the destination cell directly.
    OverwriteAll { fg: Rgba, bg: Rgba },
    /// Opaque foreground over transparent background: keep destination bg and bg_intent.
    OpaqueFgKeepBg { fg: Rgba },
}

impl OptimizedBuffer {
    #[inline]
    fn classify_direct_blend(&self, opacity: f32, fg: Rgba, bg: Rgba) -> Option<DirectBlend> {
        let eff_fg = if opacity < 1.0 {
            fg.multiply_alpha(opacity)
        } else {
            fg
        };
        let eff_bg = if opacity < 1.0 {
            bg.multiply_alpha(opacity)
        } else {
            bg
        };
        if !self.respect_alpha || (eff_fg.a >= 1.0 && eff_bg.a >= 1.0) {
            Some(DirectBlend::OverwriteAll {
                fg: eff_fg,
                bg: eff_bg,
            })
        } else if eff_fg.a >= 1.0 && eff_bg.a <= 0.0 {
            Some(DirectBlend::OpaqueFgKeepBg { fg: eff_fg })
        } else {
            None
        }
    }

    #[inline]
    fn write_direct_single_col_cell(
        &mut self,
        idx: usize,
        col: u32,
        row: u32,
        ch: char,
        attrs: TextAttributes,
        blend: DirectBlend,
    ) {
        let new_content = CellContent::Char(ch);
        let old_content = self.cells[idx].content;
        let needs_repair = old_content != new_content
            && match old_content {
                CellContent::Empty => false,
                CellContent::Char(old_ch) => !old_ch.is_ascii(),
                CellContent::Grapheme(_) | CellContent::Continuation => true,
            };
        if needs_repair {
            self.orphan_displaced_content(old_content);
        }
        match blend {
            DirectBlend::OverwriteAll { fg, bg } => {
                self.cells[idx] = Cell {
                    content: new_content,
                    fg,
                    bg,
                    fg_intent: CellColorIntent::Rgba,
                    bg_intent: CellColorIntent::Rgba,
                    attributes: attrs,
                    ext: ExtendedStyle::NONE,
                };
            }
            DirectBlend::OpaqueFgKeepBg { fg } => {
                let cell = &mut self.cells[idx];
                cell.content = new_content;
                cell.fg = fg;
                cell.fg_intent = CellColorIntent::Rgba;
                cell.attributes = attrs;
                cell.ext = ExtendedStyle::NONE;
            }
        }
        if needs_repair {
            self.repair_wide_span(col, row, old_content, new_content);
        }
    }

    /// Fast path for pure-ASCII `draw_text` when no width profile or width
    /// override is active. Returns `false` if alpha blending requires the full
    /// `set_blended` path.
    pub(crate) fn try_draw_ascii_blended(
        &mut self,
        x: u32,
        y: u32,
        text: &str,
        fg: Rgba,
        bg: Rgba,
        attrs: TextAttributes,
    ) -> bool {
        let opacity = self.opacity_stack.current();
        if is_fully_transparent(opacity, fg, bg) {
            return true;
        }
        let Some(blend) = self.classify_direct_blend(opacity, fg, bg) else {
            return false;
        };

        let scissor = self.scissor_stack.current();
        if scissor.is_empty() {
            return true;
        }
        let max_w = i32::try_from(self.width).unwrap_or(i32::MAX);
        let max_h = i32::try_from(self.height).unwrap_or(i32::MAX);
        let vis_x0 = scissor.x.max(0).min(max_w) as u32;
        let vis_y0 = scissor.y.max(0).min(max_h) as u32;
        let vis_x1 = scissor
            .x
            .saturating_add_unsigned(scissor.width)
            .max(0)
            .min(max_w) as u32;
        let vis_y1 = scissor
            .y
            .saturating_add_unsigned(scissor.height)
            .max(0)
            .min(max_h) as u32;
        if vis_x0 >= vis_x1 || vis_y0 >= vis_y1 {
            return true;
        }

        let row_width = self.width as usize;
        let mut col = x;
        let mut row = y;
        let mut row_visible = row >= vis_y0 && row < vis_y1;
        let mut row_base = (row as usize).saturating_mul(row_width);

        for &byte in text.as_bytes() {
            if byte == b'\n' {
                row = row.saturating_add(1);
                if row >= vis_y1 {
                    return true;
                }
                col = x;
                row_visible = row >= vis_y0;
                row_base = (row as usize).saturating_mul(row_width);
                continue;
            }
            if byte == b'\r' {
                col = x;
                continue;
            }
            if byte == b'\t' {
                for offset in 0..2u32 {
                    let c = col.saturating_add(offset);
                    if row_visible && c >= vis_x0 && c < vis_x1 {
                        self.write_direct_single_col_cell(
                            row_base + c as usize,
                            c,
                            row,
                            ' ',
                            attrs,
                            blend,
                        );
                    }
                }
                col = col.saturating_add(2);
                continue;
            }
            if byte < 0x20 || byte == 0x7f {
                continue;
            }
            if row_visible && col >= vis_x0 && col < vis_x1 {
                self.write_direct_single_col_cell(
                    row_base + col as usize,
                    col,
                    row,
                    byte as char,
                    attrs,
                    blend,
                );
            }
            col = col.saturating_add(1);
        }
        true
    }

    /// Fast path for a pre-clipped horizontal line of a single-column glyph.
    /// Returns `false` if width profiles/overrides or translucent blending
    /// require falling back to `set_blended`.
    pub(crate) fn try_draw_hline_blended(
        &mut self,
        start: u32,
        end: u32,
        y: u32,
        ch: char,
        style: Style,
    ) -> bool {
        if start >= end {
            return true;
        }
        if (!ch.is_ascii() && crate::unicode::has_active_width_profile())
            || crate::unicode::has_active_char_overrides()
            || content_columns(CellContent::Char(ch)) != 1
        {
            return false;
        }
        let fg = style.fg.unwrap_or(Rgba::WHITE);
        let bg = style.bg.unwrap_or(Rgba::TRANSPARENT);
        let opacity = self.opacity_stack.current();
        if is_fully_transparent(opacity, fg, bg) {
            return true;
        }
        let Some(blend) = self.classify_direct_blend(opacity, fg, bg) else {
            return false;
        };
        let row_base = (y as usize).saturating_mul(self.width as usize);
        let attrs = style.attributes;
        for col in start..end {
            self.write_direct_single_col_cell(row_base + col as usize, col, y, ch, attrs, blend);
        }
        true
    }

    /// Fast path for a pre-clipped vertical line of a single-column glyph.
    /// Returns `false` if width profiles/overrides or translucent blending
    /// require falling back to `set_blended`.
    pub(crate) fn try_draw_vline_blended(
        &mut self,
        x: u32,
        start: u32,
        end: u32,
        ch: char,
        style: Style,
    ) -> bool {
        if start >= end {
            return true;
        }
        if (!ch.is_ascii() && crate::unicode::has_active_width_profile())
            || crate::unicode::has_active_char_overrides()
            || content_columns(CellContent::Char(ch)) != 1
        {
            return false;
        }
        let fg = style.fg.unwrap_or(Rgba::WHITE);
        let bg = style.bg.unwrap_or(Rgba::TRANSPARENT);
        let opacity = self.opacity_stack.current();
        if is_fully_transparent(opacity, fg, bg) {
            return true;
        }
        let Some(blend) = self.classify_direct_blend(opacity, fg, bg) else {
            return false;
        };
        let stride = self.width as usize;
        let attrs = style.attributes;
        for row in start..end {
            let idx = (row as usize).saturating_mul(stride) + x as usize;
            self.write_direct_single_col_cell(idx, x, row, ch, attrs, blend);
        }
        true
    }
}
