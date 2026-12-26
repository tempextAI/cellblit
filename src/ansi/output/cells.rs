use super::{AnsiWriter, Cell, GraphemePool, TextAttributes, keep_first_error};
use crate::ansi;
use std::io::{self, Write};

impl<W: Write> AnsiWriter<W> {
    /// Set the terminal scroll region to the given rows (0-indexed, inclusive).
    pub fn set_scroll_region(&mut self, top: u32, bottom: u32) {
        if top >= bottom {
            return;
        }
        keep_first_error(
            &mut self.pending_error,
            ansi::write_set_scroll_region(&mut self.buffer, top, bottom),
        );
    }

    /// Reset the terminal scroll region to full-screen.
    pub fn reset_scroll_region(&mut self) {
        keep_first_error(
            &mut self.pending_error,
            ansi::write_reset_scroll_region(&mut self.buffer),
        );
    }

    /// Scroll the content within the scroll region up by `lines`.
    pub fn scroll_up_in_region(&mut self, lines: u32) {
        keep_first_error(
            &mut self.pending_error,
            ansi::write_scroll_up(&mut self.buffer, lines),
        );
    }

    /// Scroll the content within the scroll region down by `lines`.
    pub fn scroll_down_in_region(&mut self, lines: u32) {
        keep_first_error(
            &mut self.pending_error,
            ansi::write_scroll_down(&mut self.buffer, lines),
        );
    }

    /// Erase from the start of the current line to the cursor position (EL 1).
    pub fn erase_line_to_cursor(&mut self) {
        self.write_str(ansi::CLEAR_LINE_LEFT);
    }

    /// Erase the entire current line (EL 2).
    pub fn erase_entire_line(&mut self) {
        self.write_str(ansi::CLEAR_LINE);
    }

    /// Erase from the start of the screen to the cursor position (ED 1).
    pub fn erase_screen_to_cursor(&mut self) {
        self.write_str(ansi::CLEAR_SCREEN_ABOVE);
    }

    /// Erase the entire screen (ED 2).
    pub fn erase_entire_screen(&mut self) {
        self.write_str(ansi::CLEAR_SCREEN);
    }

    /// Erase the scrollback buffer (ED 3).
    pub fn erase_scrollback(&mut self) {
        self.write_str(ansi::ERASE_SCROLLBACK);
    }

    /// Encode one cell character. A control scalar (C0, DEL, C1) is written as
    /// a space so cell content can never assemble an escape sequence on the
    /// wire.
    #[inline]
    fn push_char(&mut self, c: char) {
        if c.is_ascii() {
            let b = c as u8;
            self.buffer
                .push(if (0x20..=0x7e).contains(&b) { b } else { b' ' });
            return;
        }
        if crate::unicode::is_terminal_control(c) {
            self.buffer.push(b' ');
            return;
        }
        let mut buf = [0u8; 4];
        let s = c.encode_utf8(&mut buf);
        self.buffer.extend_from_slice(s.as_bytes());
    }

    /// Emit a multi-codepoint grapheme, optionally wrapped in an OSC 66
    /// explicit-width sequence with width capped at 7 cells (GH #36 /
    /// upstream PR #1779).
    ///
    /// Kitty Unicode placeholder clusters (`U+10EEEE`, upstream PR #2268) are
    /// always written plainly because kitty and Ghostty do not draw images for
    /// placeholder cells inside OSC 66.
    fn push_grapheme(&mut self, grapheme: &str, width: usize) {
        if self.explicit_width && width >= 2 && !grapheme.starts_with('\u{10EEEE}') {
            let capped = width.min(7);
            self.buffer.extend_from_slice(b"\x1b]66;w=");
            self.buffer.push(b'0' + (capped as u8));
            self.buffer.push(b';');
            self.buffer.extend_from_slice(grapheme.as_bytes());
            self.buffer.extend_from_slice(b"\x1b\\");
        } else {
            self.buffer.extend_from_slice(grapheme.as_bytes());
        }
    }

    /// Columns the terminal cursor advanced for `cell`: one for a control
    /// scalar, which `push_char` replaced with a space, otherwise the cell's
    /// display width saturated to `u32::MAX`. A character-width override can
    /// make that width any `usize`.
    #[inline]
    fn written_width(cell: &Cell) -> u32 {
        match cell.content {
            crate::cell::CellContent::Char(c) => {
                if c.is_ascii() {
                    let b = c as u8;
                    if !(0x20..=0x7e).contains(&b) || !crate::unicode::has_active_char_overrides() {
                        return 1;
                    }
                } else if crate::unicode::is_terminal_control(c) {
                    return 1;
                }
                u32::try_from(cell.display_width()).unwrap_or(u32::MAX)
            }
            crate::cell::CellContent::Empty => 1,
            crate::cell::CellContent::Continuation => 0,
            crate::cell::CellContent::Grapheme(id) => id.width() as u32,
        }
    }

    /// Write a cell at the current cursor position.
    pub fn write_cell(&mut self, cell: &Cell) {
        self.write_cell_with_link(cell, None);
    }

    /// Write a cell at the current cursor position with optional hyperlink URL.
    pub fn write_cell_with_link(&mut self, cell: &Cell, link_url: Option<&str>) {
        self.set_link(cell.attributes.link_id(), link_url);

        // Update style state
        self.set_cell_style(cell.attributes, cell.ext);
        self.set_cell_colors(cell);

        // Write content using the cell's string representation
        // This handles all content types correctly without fixed-size buffer limitations
        match &cell.content {
            crate::cell::CellContent::Char(c) => self.push_char(*c),
            crate::cell::CellContent::Grapheme(id) => {
                for _ in 0..id.width() {
                    self.buffer.push(b' ');
                }
            }
            crate::cell::CellContent::Empty => {
                self.buffer.push(b' ');
            }
            crate::cell::CellContent::Continuation => {
                // No output for continuation cells
            }
        }

        // Track cursor movement
        self.cursor_col = self.cursor_col.saturating_add(Self::written_width(cell));
    }

    /// Write a cell at the current cursor position with optional hyperlink URL,
    /// resolving grapheme IDs via the pool.
    pub fn write_cell_with_link_and_pool(
        &mut self,
        cell: &Cell,
        link_url: Option<&str>,
        pool: &GraphemePool,
    ) {
        self.write_cell_with_pool_and_link_width(cell, pool, link_url);
    }

    /// Write a cell at a specific position.
    pub fn write_cell_at(&mut self, row: u32, col: u32, cell: &Cell) {
        self.move_cursor(row, col);
        self.write_cell(cell);
    }

    /// Write a cell at a specific position with optional hyperlink URL.
    pub fn write_cell_at_with_link(
        &mut self,
        row: u32,
        col: u32,
        cell: &Cell,
        link_url: Option<&str>,
    ) {
        self.move_cursor(row, col);
        self.write_cell_with_link(cell, link_url);
    }

    /// Write a cell at a specific position with optional hyperlink URL,
    /// resolving grapheme IDs via the pool.
    pub fn write_cell_at_with_link_and_pool(
        &mut self,
        row: u32,
        col: u32,
        cell: &Cell,
        link_url: Option<&str>,
        pool: &GraphemePool,
    ) {
        self.move_cursor(row, col);
        self.write_cell_with_link_and_pool(cell, link_url, pool);
    }

    /// Write a cell at the current cursor position, resolving grapheme IDs from the pool.
    ///
    /// Unlike [`Self::write_cell`], this properly renders multi-codepoint graphemes
    /// by looking them up in the provided pool.
    pub fn write_cell_with_pool(&mut self, cell: &Cell, pool: &crate::grapheme_pool::GraphemePool) {
        self.write_cell_with_pool_and_link(cell, pool, None);
    }

    /// Write a cell at the current cursor position with pool lookup and optional hyperlink.
    pub fn write_cell_with_pool_and_link(
        &mut self,
        cell: &Cell,
        pool: &crate::grapheme_pool::GraphemePool,
        link_url: Option<&str>,
    ) {
        self.write_cell_with_pool_and_link_width(cell, pool, link_url);
    }

    /// Write a cell at the current cursor position with pool lookup and optional
    /// hyperlink, returning the number of terminal columns the cursor advanced.
    pub(crate) fn write_cell_with_pool_and_link_width(
        &mut self,
        cell: &Cell,
        pool: &crate::grapheme_pool::GraphemePool,
        link_url: Option<&str>,
    ) -> u32 {
        self.set_link(cell.attributes.link_id(), link_url);
        self.set_cell_style(cell.attributes, cell.ext);
        self.set_cell_colors(cell);

        match &cell.content {
            crate::cell::CellContent::Char(c) => self.push_char(*c),
            crate::cell::CellContent::Grapheme(id) => {
                let width = id.width();
                let wrote = crate::grapheme_pool::with_resolved_managed(pool, *id, |grapheme| {
                    if grapheme.chars().any(crate::unicode::is_terminal_control) {
                        false
                    } else {
                        self.push_grapheme(grapheme, width);
                        true
                    }
                })
                .unwrap_or(false);
                if !wrote {
                    // Fallback: write spaces matching width
                    for _ in 0..width {
                        self.buffer.push(b' ');
                    }
                }
            }
            crate::cell::CellContent::Empty => {
                self.buffer.push(b' ');
            }
            crate::cell::CellContent::Continuation => {
                // No output for continuation cells
            }
        }

        let width = Self::written_width(cell);
        self.cursor_col = self.cursor_col.saturating_add(width);
        width
    }

    /// Write a cell at a specific position, resolving grapheme IDs from the pool.
    pub fn write_cell_at_with_pool(
        &mut self,
        row: u32,
        col: u32,
        cell: &Cell,
        pool: &crate::grapheme_pool::GraphemePool,
    ) {
        self.move_cursor(row, col);
        self.write_cell_with_pool(cell, pool);
    }

    /// Write a cell at a specific position with pool lookup and optional hyperlink.
    pub fn write_cell_at_with_pool_and_link(
        &mut self,
        row: u32,
        col: u32,
        cell: &Cell,
        pool: &crate::grapheme_pool::GraphemePool,
        link_url: Option<&str>,
    ) {
        self.move_cursor(row, col);
        self.write_cell_with_pool_and_link(cell, pool, link_url);
    }

    /// Reset all ANSI attributes.
    ///
    /// SGR reset does not close an OSC 8 region, so an open link is closed
    /// explicitly first. Without that, a frame ending inside a link leaves it
    /// open and the next frame's text becomes clickable (upstream PR #1230).
    pub fn reset(&mut self) {
        self.set_link(None, None);
        self.write_str(ansi::RESET);
        self.current_fg = None;
        self.current_bg = None;
        self.current_attrs = TextAttributes::empty();
        self.clear_extended_state();
    }

    /// Flush the buffer to the underlying writer.
    pub fn flush(&mut self) -> io::Result<()> {
        if let Some(kind) = self.pending_error {
            self.pending_error = None;
            self.buffer.clear();
            return Err(io::Error::new(
                kind,
                "an ANSI encoder failed before this flush; the frame was dropped",
            ));
        }
        let write_result = self.writer.write_all(&self.buffer);
        if write_result.is_ok() {
            self.buffer.clear();
        }
        write_result?;
        self.writer.flush()
    }

    /// The encode buffer, for the next [`with_buffer`](Self::with_buffer).
    /// Bytes not yet flushed are dropped.
    pub(crate) fn into_buffer(self) -> Vec<u8> {
        self.buffer
    }

    /// Return the encoded buffer directly without copying through `self.writer`,
    /// surfacing any deferred encode error just as [`flush`](Self::flush) does.
    pub(crate) fn finish_into_buffer(mut self) -> io::Result<Vec<u8>> {
        if let Some(kind) = self.pending_error.take() {
            self.buffer.clear();
            return Err(io::Error::new(
                kind,
                "an ANSI encoder failed before this flush; the frame was dropped",
            ));
        }
        Ok(self.buffer)
    }

    /// Get the underlying writer.
    pub fn into_inner(self) -> W {
        self.writer
    }

    /// Get a reference to the buffer.
    pub fn buffer(&self) -> &[u8] {
        &self.buffer
    }

    /// Clear the buffer without flushing.
    pub fn clear_buffer(&mut self) {
        self.buffer.clear();
    }
}
