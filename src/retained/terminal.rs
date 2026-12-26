//! Retained terminal screen rendering backed by `vt100`.

use std::cell::RefCell;
use std::error::Error;
use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellContent};
use crate::color::Rgba;
use crate::input::{KeyEvent, ParsedKey};
use crate::retained::base::{Renderable, RenderableOptions, RenderableState, options_to_state};
use crate::style::{ExtendedStyle, Style, TextAttributes};

mod key_encoding;
#[cfg(test)]
mod palette_tests;
mod query_replies;
mod selection;

use key_encoding::{encode_key_for_child, encode_parsed_key_for_child};
use query_replies::{OscScan, QueryReplies, ScanEvent};
pub use selection::DEFAULT_TERMINAL_AUTO_SCROLL_SPEED;
use selection::TerminalSelection;

const DEFAULT_COLS: u16 = 80;
const DEFAULT_ROWS: u16 = 24;
const DEFAULT_SCROLLBACK: usize = 10_000;

/// Whether bytes delivered by a terminal callback came from user input or the
/// terminal model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalDataSource {
    /// Keyboard or paste input intended for the child process.
    Input,
    /// A terminal-generated reply intended for the child process.
    Response,
}

/// The cursor state included in a [`TerminalScreen`] snapshot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalCursor {
    /// Zero-based column.
    pub x: u16,
    /// Zero-based row.
    pub y: u16,
    /// Whether the child application requested a visible cursor.
    pub visible: bool,
}

/// A plain-text snapshot of the visible terminal screen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalScreen {
    /// Visible rows joined with newlines.
    pub text: String,
    /// Visible rows with trailing spaces removed.
    pub lines: Vec<String>,
    /// Terminal columns.
    pub columns: u16,
    /// Terminal rows.
    pub rows: u16,
    /// Cursor position and visibility.
    pub cursor: TerminalCursor,
}

/// Viewport and scrollback geometry for [`TerminalRenderable::scroll_state`].
///
/// Upstream parity: `EmbeddedTerminalRenderable.getScroll()` /
/// `ot_embedded_terminal_scrollbar` (anomalyco/opentui PR #1934, GH #60).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TerminalScrollState {
    /// Rows scrolled above the live screen (`0` on the live screen,
    /// `total - visible` at the top of scrollback history).
    pub offset: usize,
    /// Total rows available (`scrollback + visible`, or `visible` on the
    /// alternate screen).
    pub total: usize,
    /// Visible viewport rows.
    pub visible: usize,
}

/// Invalid terminal dimensions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalError {
    /// A terminal requires at least one row and one column.
    ZeroDimension,
    /// A retained dimension exceeded the `u16` range used by `vt100`.
    DimensionTooLarge,
}

impl fmt::Display for TerminalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroDimension => {
                f.write_str("terminal rows and columns must be greater than zero")
            }
            Self::DimensionTooLarge => {
                f.write_str("terminal rows and columns must not exceed 65535")
            }
        }
    }
}

impl Error for TerminalError {}

/// Callback for encoded input or terminal-generated response bytes.
pub type TerminalDataCallback = Box<dyn FnMut(&[u8], TerminalDataSource)>;
/// Callback for terminal size changes.
pub type TerminalResizeCallback = Box<dyn FnMut(u16, u16)>;
/// Callback run after the terminal screen is drawn.
pub type TerminalScreenCallback = Box<dyn FnMut()>;

/// Options for [`TerminalRenderable`].
pub struct TerminalOptions {
    /// Initial terminal columns. Falls back to the retained width, then 80.
    pub cols: Option<u16>,
    /// Initial terminal rows. Falls back to the retained height, then 24.
    pub rows: Option<u16>,
    /// Maximum retained scrollback rows. Default: 10,000.
    pub max_scrollback: usize,
    /// Leave cells with the default terminal background transparent.
    pub transparent_background: bool,
    /// Whether selection may start in this terminal. Selection storage is not
    /// available in `vt100`, so this is descriptive until a caller supplies it.
    pub selectable: bool,
    /// Receives encoded user input, tagged `Input`, and the replies the
    /// terminal owes the child for its queries, tagged `Response`.
    pub on_data: Option<TerminalDataCallback>,
    /// Receives effective dimensions after a resize.
    pub on_terminal_resize: Option<TerminalResizeCallback>,
    /// Runs after each screen composition.
    pub on_screen_change: Option<TerminalScreenCallback>,
    /// Position, size, visibility, and inherited retained style.
    pub renderable: RenderableOptions,
}

impl fmt::Debug for TerminalOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalOptions")
            .field("cols", &self.cols)
            .field("rows", &self.rows)
            .field("max_scrollback", &self.max_scrollback)
            .field("transparent_background", &self.transparent_background)
            .field("selectable", &self.selectable)
            .field("on_data", &self.on_data.as_ref().map(|_| "callback"))
            .field(
                "on_terminal_resize",
                &self.on_terminal_resize.as_ref().map(|_| "callback"),
            )
            .field(
                "on_screen_change",
                &self.on_screen_change.as_ref().map(|_| "callback"),
            )
            .field("renderable", &self.renderable)
            .finish()
    }
}

impl Default for TerminalOptions {
    fn default() -> Self {
        Self {
            cols: None,
            rows: None,
            max_scrollback: DEFAULT_SCROLLBACK,
            transparent_background: false,
            selectable: true,
            on_data: None,
            on_terminal_resize: None,
            on_screen_change: None,
            renderable: RenderableOptions::default(),
        }
    }
}

/// A retained terminal screen that accepts child-process output as bytes.
///
/// This type deliberately owns no process or PTY. Feed child output through
/// [`write`](Self::write), and send bytes from [`encode_key`](Self::encode_key)
/// or [`encode_paste`](Self::encode_paste) back to the child.
///
/// The `vt100` model is smaller than upstream's Ghostty model. It has row-based
/// rather than byte-based scrollback; no Kitty keyboard, focus, or mouse
/// encoder; no terminal-reply buffer; no local selection model; and no cursor
/// shape, blink, or wide-tail metadata. It keeps the OSC 12 cursor colour
/// (see [`cursor_color`](Self::cursor_color)) but does not draw a cursor. It
/// does preserve the visible
/// screen, ANSI colours, bold/dim/italic/underline/inverse attributes, wide
/// cells, resize, cursor position and visibility, application-cursor mode, and
/// bracketed paste mode.
pub struct TerminalRenderable {
    /// Shared retained-tree state.
    pub state: RenderableState,
    parser: vt100::Parser<QueryReplies>,
    osc_scan: OscScan,
    /// Current scrollback row count on the active screen, refreshed after
    /// `write` and `resize` so `scroll_state(&self)` stays O(1) and read-only.
    available_scrollback: usize,
    selection: TerminalSelection,
    transparent_background: bool,
    selectable: bool,
    on_data: Option<TerminalDataCallback>,
    on_terminal_resize: Option<TerminalResizeCallback>,
    on_screen_change: RefCell<Option<TerminalScreenCallback>>,
}

impl fmt::Debug for TerminalRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalRenderable")
            .field("state", &self.state)
            .field("screen", &self.screen())
            .field("transparent_background", &self.transparent_background)
            .field("selectable", &self.selectable)
            .finish_non_exhaustive()
    }
}

impl TerminalRenderable {
    /// Create a terminal renderable with upstream-compatible defaults.
    pub fn new(id: impl Into<String>, options: TerminalOptions) -> Result<Self, TerminalError> {
        let TerminalOptions {
            cols,
            rows,
            max_scrollback,
            transparent_background,
            selectable,
            on_data,
            on_terminal_resize,
            on_screen_change,
            renderable,
        } = options;
        let cols = resolve_dimension(cols, renderable.width, DEFAULT_COLS)?;
        let rows = resolve_dimension(rows, renderable.height, DEFAULT_ROWS)?;
        let mut state = options_to_state(renderable);
        state.id = id.into();
        state.width = Some(u32::from(cols));
        state.height = Some(u32::from(rows));

        Ok(Self {
            state,
            parser: vt100::Parser::new_with_callbacks(
                std::num::NonZeroU16::new(rows).unwrap_or(std::num::NonZeroU16::MIN),
                std::num::NonZeroU16::new(cols).unwrap_or(std::num::NonZeroU16::MIN),
                max_scrollback,
                QueryReplies::default(),
            ),
            osc_scan: OscScan::Ground,
            available_scrollback: 0,
            selection: TerminalSelection::default(),
            transparent_background,
            selectable,
            on_data,
            on_terminal_resize,
            on_screen_change: RefCell::new(on_screen_change),
        })
    }

    /// Feed terminal output bytes into the screen model.
    ///
    /// Replies the output asks for (device attributes, status and cursor
    /// position reports) go to the data callback as
    /// [`TerminalDataSource::Response`], to be written to the child.
    pub fn write(&mut self, data: impl AsRef<[u8]>) {
        let data = data.as_ref();
        self.parser.callbacks_mut().configured_bg = self.state.bg.unwrap_or(Rgba::BLACK);
        // `vt100` drops the terminator of an OSC string, and a colour reply
        // must end as its query did. A part fed to the parser ends at each
        // OSC terminator, so the flag holds for the OSC dispatched in it.
        // A part also ends at each full reset (`ESC c`), which `vt100`
        // handles without a callback, so the palette and reverse video
        // reset after it and before the bytes that follow it.
        let mut start = 0;
        for (index, &byte) in data.iter().enumerate() {
            match self.osc_scan.advance(byte) {
                Some(ScanEvent::OscEnd { bel_terminated }) => {
                    self.parser.callbacks_mut().bel_terminated = bel_terminated;
                    self.parser.process(&data[start..=index]);
                    start = index + 1;
                }
                Some(ScanEvent::FullReset) => {
                    self.parser.process(&data[start..=index]);
                    self.parser.callbacks_mut().full_reset();
                    start = index + 1;
                }
                None => {}
            }
        }
        self.parser.process(&data[start..]);
        let old_scrollback = self.available_scrollback;
        self.refresh_scrollback_len();
        self.selection.on_screen_updated(
            self.parser.screen_mut(),
            old_scrollback,
            self.available_scrollback,
        );
        let replies = std::mem::take(&mut self.parser.callbacks_mut().pending);
        self.send(&replies, TerminalDataSource::Response);
        self.mark_dirty();
    }

    /// Return the visible terminal screen as plain text.
    #[must_use]
    pub fn screen(&self) -> TerminalScreen {
        let screen = self.parser.screen();
        let (rows, columns) = screen.size();
        let (rows, columns) = (rows.get(), columns.get());
        let mut lines: Vec<String> = screen
            .rows(0, columns)
            .map(|line| line.trim_end().to_owned())
            .collect();
        // Drop the blank rows below the last row that holds text.
        let kept = lines
            .iter()
            .rposition(|line| !line.is_empty())
            .map_or(0, |last| last + 1);
        lines.truncate(kept);
        let (y, x) = screen.cursor_position();
        TerminalScreen {
            text: lines.join("\n"),
            lines,
            columns,
            rows,
            cursor: TerminalCursor {
                x,
                y,
                visible: !screen.hide_cursor() && screen.scrollback() == 0,
            },
        }
    }

    /// Return the current cursor position and visibility.
    #[must_use]
    pub fn cursor(&self) -> TerminalCursor {
        self.screen().cursor
    }

    /// Return the cursor colour set by OSC 12 or configured host defaults, if any.
    ///
    /// Returns `None` when neither an OSC 12 colour nor a host default cursor
    /// colour is set. A full reset (`ESC c`) keeps OSC 12, as xterm does; OSC
    /// 112 restores the configured host default (or `None`). An OSC 12 query
    /// replies with this colour, falling back to the effective default
    /// foreground when `None`. This renderable does not draw a cursor, so an
    /// application that shows one uses this colour for it.
    #[must_use]
    pub fn cursor_color(&self) -> Option<Rgba> {
        self.parser.callbacks().effective_cursor()
    }

    /// Return the current colour for an entry in the 256-colour palette.
    ///
    /// Each entry starts at [`Rgba::from_256_color`] (or the host palette set
    /// via [`set_default_colors`](Self::set_default_colors)), updates on OSC 4,
    /// and resets to its default on OSC 104, `DECSTR` (`CSI ! p`), or `RIS`
    /// (`ESC c`).
    #[must_use]
    pub fn palette_color(&self, index: u8) -> Rgba {
        self.parser.callbacks().palette[usize::from(index)]
    }

    /// Configure host terminal default colours (foreground, background,
    /// cursor, and 256-colour palette defaults; `anomalyco/opentui` PR #2281).
    ///
    /// Active child OSC 4/10/11/12 overrides are preserved until the child
    /// resets them with OSC 104/110/111/112, `DECSTR`, or `RIS`, at which
    /// point the configured host defaults are restored.
    pub fn set_default_colors(&mut self, colors: &crate::terminal::TerminalColors) {
        self.parser.callbacks_mut().set_default_colors(colors);
        self.mark_dirty();
    }

    /// Clear configured host default colours, restoring built-in defaults
    /// while preserving any active child OSC overrides.
    pub fn clear_default_colors(&mut self) {
        self.parser.callbacks_mut().clear_default_colors();
        self.mark_dirty();
    }

    /// Effective default foreground colour (OSC 10 override, else host
    /// default foreground, else white).
    #[must_use]
    pub fn default_foreground_color(&self) -> Rgba {
        self.parser.callbacks().effective_fg()
    }

    /// Effective default background colour (OSC 11 override, else host
    /// default background, else renderable background, else black).
    #[must_use]
    pub fn default_background_color(&self) -> Rgba {
        self.parser.callbacks().effective_bg(self.state.bg)
    }

    /// Select an inclusive cell range in viewport-relative coordinates, where
    /// negative rows reach into scrollback history (`anomalyco/opentui` PR #2304).
    pub fn set_selection(
        &mut self,
        start_col: u32,
        start_row: i32,
        end_col: u32,
        end_row: i32,
    ) -> bool {
        let active = self.selection.set_programmatic(
            self.parser.screen_mut(),
            self.available_scrollback,
            start_col,
            start_row,
            end_col,
            end_row,
        );
        self.mark_dirty();
        active
    }

    /// Clear any active terminal selection.
    pub fn clear_selection(&mut self) {
        if self.selection.clear() {
            self.mark_dirty();
        }
    }

    /// Whether this terminal currently has an active selection.
    #[must_use]
    pub const fn has_selection(&self) -> bool {
        self.selection.has_selection()
    }

    /// Plain text currently covered by this terminal's selection, including
    /// scrollback rows.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        self.selection.selected_text()
    }

    /// Override the background and foreground highlight colours used when
    /// painting selected cells.
    pub fn set_selection_colors(&mut self, bg: Option<Rgba>, fg: Option<Rgba>) {
        if self.selection.set_colors(bg, fg) && self.selection.has_selection() {
            self.mark_dirty();
        }
    }

    /// Current drag-edge auto-scroll speed in rows per second.
    #[must_use]
    pub const fn auto_scroll_speed(&self) -> f64 {
        self.selection.auto_scroll_speed()
    }

    /// Set drag-edge auto-scroll speed in rows per second.
    pub fn set_auto_scroll_speed(&mut self, rows_per_sec: f64) {
        self.selection.set_auto_scroll_speed(rows_per_sec);
    }

    /// Advance drag-edge auto-scroll while a pointer drags above or below the
    /// viewport, keeping the selection anchor pinned to its original text row.
    ///
    /// Returns the signed scrollback row delta applied (`> 0` scrolled deeper
    /// into history, `< 0` scrolled toward the live screen, `0` unchanged).
    pub fn step_selection_autoscroll(
        &mut self,
        focus_local_x: i32,
        focus_local_y: i32,
        delta_time_secs: f64,
    ) -> i32 {
        let moved = self.selection.step_autoscroll(
            self.parser.screen_mut(),
            self.available_scrollback,
            focus_local_x,
            focus_local_y,
            delta_time_secs,
        );
        if moved != 0 {
            self.mark_dirty();
        }
        moved
    }

    /// Reset any fractional drag-edge auto-scroll accumulator.
    pub fn reset_selection_autoscroll(&mut self) {
        self.selection.reset_auto_scroll();
    }

    /// Set the cell pixel dimensions `(width_px, height_px)` reported when the
    /// child sends `CSI 14 t` (text-area pixel size) or `CSI 16 t` (cell pixel
    /// size). Zero dimensions are clamped to `1`.
    pub fn set_cell_pixel_size(&mut self, width_px: u16, height_px: u16) {
        self.parser.callbacks_mut().cell_pixel_size = (width_px.max(1), height_px.max(1));
    }

    /// Current cell pixel dimensions `(width_px, height_px)` reported for
    /// `CSI 14 t` and `CSI 16 t` queries (defaults to `(8, 16)`).
    #[must_use]
    pub fn cell_pixel_size(&self) -> (u16, u16) {
        self.parser.callbacks().cell_pixel_size
    }

    /// Whether the child requested DEC synchronized output (mode 2026).
    ///
    /// The embedded terminal reports this state but does not defer cell
    /// rendering. A GPU presenter can use [`Self::sync_frame_state`] to hold frames.
    #[must_use]
    pub fn sync_output_active(&self) -> bool {
        self.parser.callbacks().sync_output
    }

    /// Snapshot DEC Mode 2026 synchronized-frame hold metadata (`sync_active`,
    /// `generation`, and `hold_elapsed`) for GPU presenters coordinating with
    /// a native GPU sync-frame queue.
    #[must_use]
    pub fn sync_frame_state(&self) -> crate::renderer::GpuSyncFrameState {
        let cb = self.parser.callbacks();
        let hold_elapsed = if cb.sync_output {
            cb.sync_started_at
                .map_or(std::time::Duration::ZERO, |started| started.elapsed())
        } else {
            std::time::Duration::ZERO
        };
        crate::renderer::GpuSyncFrameState {
            sync_active: cb.sync_output,
            generation: cb.sync_generation,
            hold_elapsed,
        }
    }

    /// Whether the child requested DEC Unicode grapheme-cluster mode (2027).
    ///
    /// The embedded terminal reports this state but does not change its
    /// cell-width calculations in response to it.
    #[must_use]
    pub fn grapheme_cluster_mode(&self) -> bool {
        self.parser.callbacks().grapheme_cluster_mode
    }

    /// Mark the retained terminal dirty so the next frame redraws it.
    pub fn invalidate(&mut self) {
        self.mark_dirty();
    }

    /// Resize the terminal model and retained bounds.
    pub fn resize(&mut self, cols: u32, rows: u32) -> Result<(), TerminalError> {
        let cols = checked_dimension(cols)?;
        let rows = checked_dimension(rows)?;
        self.parser.screen_mut().set_size(
            std::num::NonZeroU16::new(rows).unwrap_or(std::num::NonZeroU16::MIN),
            std::num::NonZeroU16::new(cols).unwrap_or(std::num::NonZeroU16::MIN),
        );
        let old_scrollback = self.available_scrollback;
        self.refresh_scrollback_len();
        self.selection.on_screen_updated(
            self.parser.screen_mut(),
            old_scrollback,
            self.available_scrollback,
        );
        self.state.width = Some(u32::from(cols));
        self.state.height = Some(u32::from(rows));
        self.mark_dirty();
        if let Some(callback) = &mut self.on_terminal_resize {
            callback(cols, rows);
        }
        Ok(())
    }

    /// Return the current scrollback offset in rows.
    #[must_use]
    pub fn scrollback(&self) -> usize {
        self.parser.screen().scrollback()
    }

    /// Return the viewport's scrollback offset, total rows, and visible rows
    /// (upstream PR #1934, GH #60).
    ///
    /// On the alternate screen, history is empty so `offset == 0` and
    /// `total == visible`. Hosts can use these values to paint a scrollbar or
    /// decide whether a wheel step moved the viewport.
    #[must_use]
    pub fn scroll_state(&self) -> TerminalScrollState {
        let screen = self.parser.screen();
        let visible = usize::from(screen.size().0.get());
        if screen.alternate_screen() {
            return TerminalScrollState {
                offset: 0,
                total: visible,
                visible,
            };
        }
        let offset = screen.scrollback();
        let available = self.available_scrollback.max(offset);
        TerminalScrollState {
            offset,
            total: visible.saturating_add(available),
            visible,
        }
    }

    /// Refresh the cached active-screen scrollback length in O(1) by clamping
    /// `set_scrollback(usize::MAX)` and immediately restoring the prior offset.
    fn refresh_scrollback_len(&mut self) {
        let screen = self.parser.screen_mut();
        let prev = screen.scrollback();
        screen.set_scrollback(usize::MAX);
        let available = screen.scrollback();
        screen.set_scrollback(prev);
        self.available_scrollback = available;
    }

    /// Set the scrollback offset in rows. The model clamps it to available history.
    pub fn set_scrollback(&mut self, rows: usize) {
        self.parser.screen_mut().set_scrollback(rows);
        self.mark_dirty();
    }

    /// Move through scrollback by a signed row count.
    pub fn scroll(&mut self, delta: i32) {
        let current = self.scrollback();
        let next = if delta < 0 {
            current.saturating_add(delta.unsigned_abs() as usize)
        } else {
            current.saturating_sub(delta as usize)
        };
        self.set_scrollback(next);
    }

    /// Encode a key for the child application's active keyboard protocol mode
    /// (legacy VT, Kitty keyboard `CSI u`, or xterm `modifyOtherKeys` level 2).
    #[must_use]
    pub fn encode_key(&self, key: KeyEvent) -> Vec<u8> {
        let callbacks = self.parser.callbacks();
        encode_key_for_child(
            key,
            self.parser.screen().application_cursor(),
            self.parser.screen().application_keypad() && callbacks.keypad_application_allowed,
            callbacks.kitty_keyboard_flags(),
            callbacks.modify_other_keys,
        )
    }

    /// Encode a parsed key record for the child application (GH #76, upstream PR #2187).
    ///
    /// Normalizes legacy-host `linefeed` (bare LF from Ctrl+J) to `j` with Ctrl
    /// (`J` with Shift), maps Kitty `meta`/`option` to Alt rather than Super,
    /// and preserves shifted text alongside unshifted base codepoints across
    /// legacy, Kitty keyboard, and `modifyOtherKeys` level 2 child modes.
    #[must_use]
    pub fn encode_parsed_key(&self, key: &ParsedKey) -> Vec<u8> {
        let callbacks = self.parser.callbacks();
        encode_parsed_key_for_child(
            key,
            self.parser.screen().application_cursor(),
            self.parser.screen().application_keypad() && callbacks.keypad_application_allowed,
            callbacks.kitty_keyboard_flags(),
            callbacks.modify_other_keys,
        )
    }

    /// Encode and deliver a parsed key record through the data callback.
    pub fn handle_parsed_key(&mut self, key: &ParsedKey) -> bool {
        let output = self.encode_parsed_key(key);
        let handled = !output.is_empty();
        self.send(&output, TerminalDataSource::Input);
        handled
    }

    /// Encode paste text for the child application.
    #[must_use]
    pub fn encode_paste(&self, text: impl AsRef<[u8]>) -> Vec<u8> {
        let text = text.as_ref();
        if !self.parser.screen().bracketed_paste() {
            return text.to_vec();
        }
        let mut encoded = Vec::with_capacity(text.len().saturating_add(12));
        encoded.extend_from_slice(b"\x1b[200~");
        encoded.extend_from_slice(text);
        encoded.extend_from_slice(b"\x1b[201~");
        encoded
    }

    /// Encode and deliver a key through the data callback.
    pub fn handle_key_press(&mut self, key: KeyEvent) -> bool {
        let output = self.encode_key(key);
        let handled = !output.is_empty();
        self.send(&output, TerminalDataSource::Input);
        handled
    }

    /// Encode and deliver pasted text through the data callback.
    pub fn handle_paste(&mut self, text: impl AsRef<[u8]>) {
        let output = self.encode_paste(text);
        self.send(&output, TerminalDataSource::Input);
    }

    /// Whether terminal default-background cells preserve the underlying buffer.
    #[must_use]
    pub const fn transparent_background(&self) -> bool {
        self.transparent_background
    }

    /// Change default-background composition.
    pub fn set_transparent_background(&mut self, transparent: bool) {
        if self.transparent_background != transparent {
            self.transparent_background = transparent;
            self.mark_dirty();
        }
    }

    /// Whether this terminal is eligible for selection owned by a caller.
    #[must_use]
    pub const fn selectable(&self) -> bool {
        self.selectable
    }

    /// Set whether a caller may begin selection in this terminal.
    pub const fn set_selectable(&mut self, selectable: bool) {
        self.selectable = selectable;
    }

    /// Replace the encoded-data callback.
    pub fn set_on_data(&mut self, callback: Option<TerminalDataCallback>) {
        self.on_data = callback;
    }

    /// Replace the resize callback.
    pub fn set_on_terminal_resize(&mut self, callback: Option<TerminalResizeCallback>) {
        self.on_terminal_resize = callback;
    }

    /// Replace the screen-composition callback.
    pub fn set_on_screen_change(&mut self, callback: Option<TerminalScreenCallback>) {
        *self.on_screen_change.get_mut() = callback;
    }

    fn send(&mut self, data: &[u8], source: TerminalDataSource) {
        if !data.is_empty()
            && let Some(callback) = &mut self.on_data
        {
            callback(data, source);
        }
    }
}

impl Renderable for TerminalRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn selectable(&self) -> bool {
        self.selectable
    }

    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        if !self.selectable || local_x < 0 || local_y < 0 {
            return false;
        }
        let (rows, cols) = self.parser.screen().size();
        local_x < i32::from(cols.get()) && local_y < i32::from(rows.get())
    }

    fn on_selection_changed(
        &mut self,
        selection: Option<&crate::retained::selection::LocalSelectionBounds>,
    ) -> bool {
        let Some(bounds) = selection else {
            self.clear_selection();
            return false;
        };
        if !self.selectable {
            self.clear_selection();
            return false;
        }
        let active = self.selection.apply_local_bounds(
            self.parser.screen_mut(),
            self.available_scrollback,
            bounds,
        );
        self.mark_dirty();
        active
    }

    fn selection_text(&self) -> Option<String> {
        self.selected_text()
    }

    fn has_selection(&self) -> bool {
        TerminalRenderable::has_selection(self)
    }

    fn clear_selection(&mut self) {
        TerminalRenderable::clear_selection(self);
    }

    fn on_lifecycle_pass_with_context(
        &mut self,
        _pass: crate::retained::base::LifecyclePass,
        ctx: &mut crate::retained::context::RenderContext,
    ) {
        if self
            .selection
            .sync_inherited_colors(ctx.selection_bg(), ctx.selection_fg())
            && self.selection.has_selection()
        {
            self.mark_dirty();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let screen = self.parser.screen();
        let (rows, cols) = screen.size();
        let left = i64::from(self.state.left);
        let top = i64::from(self.state.top);
        let colours = self.parser.callbacks();
        let palette = &colours.palette;
        let opaque_default = colours.effective_bg(self.state.bg);
        let default_fg = colours.effective_fg();
        // In reverse video every cell is drawn inverse, so a transparent
        // default background would become a transparent foreground.
        let reverse = colours.reverse_video;
        let transparent_background = self.transparent_background && !reverse;
        let current_scrollback = if screen.alternate_screen() {
            0
        } else {
            screen.scrollback()
        };
        let (sel_bg, sel_fg) = self.selection.effective_colors();

        let scissor = buffer.current_scissor();
        let buf_w = i64::from(buffer.width());
        let buf_h = i64::from(buffer.height());
        let vis_x0 = i64::from(scissor.x).max(0).min(buf_w);
        let vis_y0 = i64::from(scissor.y).max(0).min(buf_h);
        let vis_x1 = (i64::from(scissor.x) + i64::from(scissor.width))
            .max(0)
            .min(buf_w);
        let vis_y1 = (i64::from(scissor.y) + i64::from(scissor.height))
            .max(0)
            .min(buf_h);

        let row_start = (vis_y0 - top).clamp(0, i64::from(rows.get())) as u16;
        let row_end = (vis_y1 - top).clamp(0, i64::from(rows.get())) as u16;
        let col_start = (vis_x0 - left).clamp(0, i64::from(cols.get())) as u16;
        let col_end = (vis_x1 - left).clamp(0, i64::from(cols.get())) as u16;

        let ascii_fast_path = !crate::unicode::has_active_char_overrides();

        if !scissor.is_empty() && row_start < row_end && col_start < col_end {
            for row in row_start..row_end {
                let y = (top + i64::from(row)) as u32;
                for col in col_start..col_end {
                    let Some(source) = screen.cell(row, col) else {
                        continue;
                    };
                    let x = (left + i64::from(col)) as u32;
                    let selected =
                        self.selection
                            .contains_viewport_cell(col, row, current_scrollback);
                    let default_bg = source.bgcolor() == vt100::Color::Default;
                    if source.is_wide_continuation() {
                        let source_bg = if default_bg {
                            col.checked_sub(1)
                                .and_then(|prev| screen.cell(row, prev))
                                .map_or(vt100::Color::Default, vt100::Cell::bgcolor)
                        } else {
                            source.bgcolor()
                        };
                        let bg = if selected && let Some(bg) = sel_bg {
                            bg
                        } else if transparent_background && source_bg == vt100::Color::Default {
                            Rgba::TRANSPARENT
                        } else {
                            color(source_bg, opaque_default, palette)
                        };
                        // The wide character's head is off the left edge, so its
                        // visible half draws blank, as a torn character does.
                        let torn = x == 0 && left < 0;
                        let cell = if torn {
                            Cell::clear(bg)
                        } else {
                            Cell::continuation(bg)
                        };
                        buffer.set(x, y, cell);
                        continue;
                    }

                    let mut style = cell_style(
                        source,
                        default_fg,
                        opaque_default,
                        transparent_background,
                        palette,
                    );
                    if reverse {
                        style.attributes ^= TextAttributes::INVERSE;
                    }
                    if selected {
                        if let Some(bg) = sel_bg {
                            style.bg = Some(bg);
                            if let Some(fg) = sel_fg {
                                style.fg = Some(fg);
                            }
                        } else {
                            style.attributes ^= TextAttributes::INVERSE;
                        }
                    }
                    if source.has_contents() {
                        let contents = source.contents();
                        if ascii_fast_path
                            && contents.len() == 1
                            && let Some(&byte) = contents.as_bytes().first()
                            && (0x20..=0x7e).contains(&byte)
                        {
                            buffer.set_blended(
                                x,
                                y,
                                Cell {
                                    content: CellContent::Char(byte as char),
                                    fg: style.fg.unwrap_or(default_fg),
                                    bg: style.bg.unwrap_or(Rgba::TRANSPARENT),
                                    attributes: style.attributes,
                                    ext: ExtendedStyle::NONE,
                                    ..Cell::default()
                                },
                            );
                        } else {
                            buffer.draw_text(x, y, contents, style);
                        }
                    } else if transparent_background && default_bg && !selected {
                        buffer.set(x, y, Cell::transparent());
                    } else {
                        buffer.set(
                            x,
                            y,
                            Cell {
                                content: CellContent::Empty,
                                fg: style.fg.unwrap_or(default_fg),
                                bg: style.bg.unwrap_or(opaque_default),
                                attributes: style.attributes,
                                ext: ExtendedStyle::NONE,
                                ..Cell::default()
                            },
                        );
                    }
                }
            }
        }

        if let Some(callback) = &mut *self.on_screen_change.borrow_mut() {
            callback();
        }
    }
}

fn resolve_dimension(
    explicit: Option<u16>,
    retained: Option<u32>,
    fallback: u16,
) -> Result<u16, TerminalError> {
    match (explicit, retained) {
        (Some(0), _) => Err(TerminalError::ZeroDimension),
        (Some(value), _) => Ok(value),
        (None, Some(value)) => checked_dimension(value),
        (None, None) => Ok(fallback),
    }
}

fn checked_dimension(value: u32) -> Result<u16, TerminalError> {
    if value == 0 {
        return Err(TerminalError::ZeroDimension);
    }
    u16::try_from(value).map_err(|_| TerminalError::DimensionTooLarge)
}

fn color(color: vt100::Color, default: Rgba, palette: &[Rgba; 256]) -> Rgba {
    match color {
        vt100::Color::Default => default,
        vt100::Color::Idx(index) => palette[usize::from(index)],
        vt100::Color::Rgb(r, g, b) => Rgba::from_rgb_u8(r, g, b),
    }
}

fn cell_style(
    cell: &vt100::Cell,
    default_fg: Rgba,
    default_bg: Rgba,
    transparent_background: bool,
    palette: &[Rgba; 256],
) -> Style {
    let mut attributes = TextAttributes::empty();
    if cell.bold() {
        attributes |= TextAttributes::BOLD;
    }
    if cell.dim() {
        attributes |= TextAttributes::DIM;
    }
    if cell.italic() {
        attributes |= TextAttributes::ITALIC;
    }
    if cell.underline() {
        attributes |= TextAttributes::UNDERLINE;
    }
    if cell.inverse() {
        attributes |= TextAttributes::INVERSE;
    }
    Style {
        fg: Some(color(cell.fgcolor(), default_fg, palette)),
        bg: Some(
            if transparent_background && cell.bgcolor() == vt100::Color::Default {
                Rgba::TRANSPARENT
            } else {
                color(cell.bgcolor(), default_bg, palette)
            },
        ),
        attributes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_constructor_rejects_zero_dimensions() {
        assert!(matches!(
            TerminalRenderable::new(
                "terminal",
                TerminalOptions {
                    cols: Some(0),
                    ..TerminalOptions::default()
                }
            ),
            Err(TerminalError::ZeroDimension)
        ));
        assert!(matches!(
            resolve_dimension(Some(0), None, DEFAULT_COLS),
            Err(TerminalError::ZeroDimension)
        ));
        assert!(matches!(
            checked_dimension(u32::from(u16::MAX) + 1),
            Err(TerminalError::DimensionTooLarge)
        ));
    }
}
