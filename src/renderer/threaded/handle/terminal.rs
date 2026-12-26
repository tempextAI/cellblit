//! Terminal command round trips for [`ThreadedRenderer`](super::super::ThreadedRenderer).

use super::super::{
    RenderCommand, RenderReply, StatusCommand, TerminalArm, ThreadedRenderer, bound_dims,
};
use crate::ansi::status::{StatusId, StatusReport};
use crate::buffer::OptimizedBuffer;
use crate::terminal::{
    ClipboardTarget, ColorScheme, CursorStyle, MousePointerStyle, ScannedInput, TerminalResponse,
};
use crate::text::EditorView;
use std::io;

impl ThreadedRenderer {
    fn send_command(&self, command: RenderCommand) -> io::Result<()> {
        self.tx.send(command).map_err(|err| {
            io::Error::new(
                io::ErrorKind::BrokenPipe,
                format!("render thread disconnected: {err}"),
            )
        })
    }

    /// Resize the renderer.
    ///
    /// Dimensions are bounded (see `bound_dims`), so a bogus size query
    /// cannot drive the render thread's reservations and the reported
    /// `size()` keeps matching the back buffer.
    ///
    /// It clears the screen, and the next [`present`](Self::present) repaints
    /// every cell of the new size. A renderer from
    /// [`new_unmanaged`](Self::new_unmanaged) writes nothing here; the repaint
    /// alone covers the new size.
    pub fn resize(&mut self, width: u32, height: u32) -> io::Result<()> {
        let (width, height) = bound_dims(width, height);
        self.send_command(RenderCommand::Resize { width, height })?;

        match self.rx.recv() {
            Ok(RenderReply::ResizeComplete {
                width,
                height,
                result,
            }) => {
                // The worker resizes its buffers before clearing the terminal.
                // Keep this handle in sync even when that terminal write fails.
                self.width = width;
                self.height = height;
                self.back_buffer = Some(OptimizedBuffer::new(width, height));
                result
            }
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Queue rows to append above the footer in split-footer mode.
    ///
    /// Matches [`Renderer::append_above_footer`](crate::renderer::Renderer::append_above_footer):
    /// the next frame writes the queued rows above the footer in the same
    /// terminal write as the footer itself. Row `y` of `rows` contributes its
    /// first `row_widths[y]` cells.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode, or [`io::ErrorKind::BrokenPipe`] when the render
    /// thread is gone.
    pub fn append_above_footer(
        &mut self,
        rows: OptimizedBuffer,
        row_widths: Vec<u32>,
        start_on_new_line: bool,
        trailing_newline: bool,
    ) -> io::Result<()> {
        self.terminal_write(RenderCommand::AppendAboveFooter {
            rows,
            row_widths,
            start_on_new_line,
            trailing_newline,
        })
    }

    /// Change the footer height in split-footer mode.
    ///
    /// Updates both the render thread's split footer and this handle's back
    /// buffer height (clamped to the terminal height) so [`size`](Self::size)
    /// and [`buffer`](Self::buffer) reflect the new height immediately.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode or `footer_height` is `0`, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn set_split_footer_height(&mut self, footer_height: u32) -> io::Result<()> {
        self.send_command(RenderCommand::SetSplitFooterHeight { footer_height })?;

        match self.rx.recv() {
            Ok(RenderReply::SplitFooterHeightSet { height, result }) => {
                result?;
                if height != self.height {
                    self.height = height;
                    self.back_buffer = Some(OptimizedBuffer::new(self.width, height));
                }
                Ok(())
            }
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Erase the screen and restart the split footer at the top for full
    /// output replay with explicit options.
    ///
    /// Matches [`Renderer::reset_split_footer_for_replay_with`](crate::renderer::Renderer::reset_split_footer_for_replay_with).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode, a terminal write error on I/O failure, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn reset_split_footer_for_replay_with(
        &mut self,
        options: crate::renderer::SplitFooterReplayResetOptions,
    ) -> io::Result<()> {
        self.terminal_write(RenderCommand::ResetSplitFooterForReplay {
            clear_saved_lines: options.clear_saved_lines,
            defer_until_next_frame: options.defer_until_next_frame,
        })
    }

    /// Erase the screen and restart the split footer at the top for full
    /// output replay.
    ///
    /// Matches [`Renderer::reset_split_footer_for_replay`](crate::renderer::Renderer::reset_split_footer_for_replay).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when the renderer is not in
    /// split-footer mode, a terminal write error on I/O failure, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn reset_split_footer_for_replay(&mut self, clear_saved_lines: bool) -> io::Result<()> {
        self.reset_split_footer_for_replay_with(
            crate::renderer::SplitFooterReplayResetOptions::new()
                .with_clear_saved_lines(clear_saved_lines),
        )
    }

    /// The requested footer height in split-footer mode, or `None` when the
    /// renderer is not in split-footer mode or the render thread is gone.
    #[must_use]
    pub fn split_footer_height(&self) -> Option<u32> {
        self.tx.send(RenderCommand::QuerySplitFooterHeight).ok()?;
        match self.rx.recv() {
            Ok(RenderReply::SplitFooterHeight(height)) => height,
            _ => None,
        }
    }

    /// Set cursor position and visibility.
    pub fn set_cursor(&mut self, x: u32, y: u32, visible: bool) -> io::Result<()> {
        self.send_command(RenderCommand::SetCursor { x, y, visible })?;

        match self.rx.recv() {
            Ok(RenderReply::CursorComplete(result)) => result,
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Set cursor style.
    pub fn set_cursor_style(&mut self, style: CursorStyle, blinking: bool) -> io::Result<()> {
        self.send_command(RenderCommand::SetCursorStyle { style, blinking })?;

        match self.rx.recv() {
            Ok(RenderReply::CursorComplete(result)) => result,
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Set window title.
    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        self.send_command(RenderCommand::SetTitle {
            title: title.to_string(),
        })?;

        match self.rx.recv() {
            Ok(RenderReply::TitleComplete(result)) => result,
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Set the terminal mouse pointer shape.
    pub fn set_mouse_pointer(&mut self, style: MousePointerStyle) -> io::Result<()> {
        self.terminal_write(RenderCommand::SetMousePointer(style))
    }

    /// Write UTF-8 text to a terminal clipboard through OSC 52.
    pub fn write_clipboard(&mut self, target: ClipboardTarget, text: &str) -> io::Result<()> {
        self.terminal_write(RenderCommand::WriteClipboard {
            target,
            text: text.to_string(),
        })
    }

    /// Copy UTF-8 text to the standard clipboard target.
    pub fn copy_to_clipboard(&mut self, text: &str) -> io::Result<()> {
        self.write_clipboard(ClipboardTarget::Clipboard, text)
    }

    /// Clear a terminal clipboard target through OSC 52.
    pub fn clear_clipboard(&mut self, target: ClipboardTarget) -> io::Result<()> {
        self.write_clipboard(target, "")
    }

    /// Copy an editor's selected text to the standard clipboard target.
    ///
    /// Returns `false` and writes nothing when the editor has no selection.
    pub fn copy_editor_selection(&mut self, editor: &EditorView) -> io::Result<bool> {
        let Some(text) = editor.selected_text() else {
            return Ok(false);
        };
        self.copy_to_clipboard(&text)?;
        Ok(true)
    }

    /// Report the program's state through the render thread's terminal.
    ///
    /// See [`crate::terminal::Terminal::set_status`] for the forms, the change
    /// filter and the rate limit. A report held by the rate limit goes out
    /// before a later frame.
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error, or a broken-pipe error when the
    /// render thread is gone.
    pub fn set_status(&mut self, report: &StatusReport) -> io::Result<()> {
        self.terminal_write(RenderCommand::Status(StatusCommand::Set(report.clone())))
    }

    /// Remove a program status record and its children; `None` removes every
    /// record. See [`crate::terminal::Terminal::clear_status`].
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error, or a broken-pipe error when the
    /// render thread is gone.
    pub fn clear_status(&mut self, id: Option<&StatusId>) -> io::Result<()> {
        self.terminal_write(RenderCommand::Status(StatusCommand::Clear(id.cloned())))
    }

    /// Set the root record's progress; `None` is indeterminate. See
    /// [`crate::terminal::Terminal::set_progress`].
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error, or a broken-pipe error when the
    /// render thread is gone.
    pub fn set_progress(&mut self, percent: Option<u8>) -> io::Result<()> {
        self.terminal_write(RenderCommand::Status(StatusCommand::Progress(percent)))
    }

    fn terminal_write(&self, command: RenderCommand) -> io::Result<()> {
        self.send_command(command)?;
        match self.rx.recv() {
            Ok(RenderReply::TerminalWriteComplete(result)) => result,
            Ok(RenderReply::Error(message)) => Err(io::Error::other(message)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Force synchronized-output brackets (DEC private mode 2026) on or off
    /// around every frame, or `None` to follow the terminal's detected
    /// capability. Mirrors the direct renderer's `set_synchronized_output`
    /// for the threaded path, whose render thread otherwise uses detection
    /// alone. The override is applied on the render thread; this call
    /// round-trips and returns once it is in effect.
    pub fn set_synchronized_output(&mut self, forced: Option<bool>) -> io::Result<()> {
        self.send_command(RenderCommand::SetSynchronizedOutput(forced))?;

        match self.rx.recv() {
            Ok(RenderReply::SyncOutputComplete) => {
                self.sync_output_override = forced;
                Ok(())
            }
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// The synchronized-output override, or `None` when the render thread
    /// follows its detected capability. This is the forced value, not the
    /// effective per-frame decision, which also depends on detection.
    #[must_use]
    pub const fn synchronized_output_override(&self) -> Option<bool> {
        self.sync_output_override
    }

    /// Set the synchronized-output policy (`Auto`, `On`, or `Off`; upstream PR #1851).
    pub fn set_synchronized_output_mode(
        &mut self,
        mode: crate::renderer::SynchronizedOutputMode,
    ) -> io::Result<()> {
        let forced = match mode {
            crate::renderer::SynchronizedOutputMode::Auto => None,
            crate::renderer::SynchronizedOutputMode::On => Some(true),
            crate::renderer::SynchronizedOutputMode::Off => Some(false),
        };
        self.set_synchronized_output(forced)
    }

    /// Current synchronized-output policy (`Auto`, `On`, or `Off`).
    #[must_use]
    pub const fn synchronized_output_mode(&self) -> crate::renderer::SynchronizedOutputMode {
        match self.sync_output_override {
            None => crate::renderer::SynchronizedOutputMode::Auto,
            Some(true) => crate::renderer::SynchronizedOutputMode::On,
            Some(false) => crate::renderer::SynchronizedOutputMode::Off,
        }
    }

    /// Explicitly mark this threaded renderer session as remote (`true`) or
    /// local (`false`) for [`SynchronizedOutputMode::Auto`](crate::renderer::SynchronizedOutputMode::Auto)
    /// (upstream PR #1851).
    pub fn set_remote(&mut self, remote: bool) -> io::Result<()> {
        self.send_command(RenderCommand::SetRemote(remote))?;
        match self.rx.recv() {
            Ok(RenderReply::SyncOutputComplete) => {
                self.remote_override = Some(remote);
                Ok(())
            }
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// The explicit remote-session override, or `None` when the render thread
    /// follows its detected remote capability.
    #[must_use]
    pub const fn remote_override(&self) -> Option<bool> {
        self.remote_override
    }

    /// Enable or disable scroll detection for incremental frames.
    ///
    /// When on, rows that moved as a block between frames are emitted as one
    /// DECSTBM-bracketed `SU`/`SD` instead of being repainted, as
    /// [`Renderer::set_scroll_optimization`](crate::renderer::Renderer::set_scroll_optimization) does. It starts on when the
    /// renderer uses the alternate screen and off otherwise, because in the
    /// primary screen a scrolled-off row can enter the terminal's scrollback.
    /// Turn it off for a terminal that mishandles scroll regions.
    ///
    /// The setting travels to the render thread with the next frame, so this
    /// call writes nothing and needs no round trip. The render thread looks
    /// for a scroll only when the frame changes more cells than one row holds
    /// plus the scroll's own cost; no smaller change can pay for a scroll, so
    /// such frames skip the row hashing. Unlike the direct renderer, this
    /// renderer does not also rewrite single-row edits as insert, delete or
    /// erase sequences.
    pub fn set_scroll_optimization(&mut self, enabled: bool) {
        self.scroll_optimization = enabled;
    }

    /// Whether scroll detection is on; see [`Self::set_scroll_optimization`].
    #[must_use]
    pub const fn scroll_optimization(&self) -> bool {
        self.scroll_optimization
    }

    /// Send a desktop notification through the render thread's terminal.
    /// Capability-gated and fire-and-forget: writes nothing unless the
    /// terminal handles OSC 9 or OSC 777. Empty `title` emits OSC 9,
    /// non-empty OSC 777; see [`crate::terminal::Terminal::notify`].
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error, or a broken-pipe error when the
    /// render thread is gone.
    pub fn notify(&mut self, title: &str, body: &str) -> io::Result<()> {
        self.send_command(RenderCommand::Notify {
            title: title.to_string(),
            body: body.to_string(),
        })?;

        match self.rx.recv() {
            Ok(RenderReply::NotifyComplete(result)) => result,
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Force a full redraw on next present.
    pub fn invalidate(&mut self) -> io::Result<()> {
        self.send_command(RenderCommand::Invalidate)?;

        match self.rx.recv() {
            Ok(RenderReply::InvalidateComplete) => Ok(()),
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Request default terminal colors, then indexed palette entries.
    ///
    /// The palette queries go out only once the terminal has reported a
    /// default color (upstream PR #2262): replies passed through
    /// [`filter_input_with_responses`](Self::filter_input_with_responses) reach
    /// the render thread, which then writes them. `size` is capped at 256.
    /// This writes queries on the render thread and never reads stdin.
    ///
    /// # Errors
    ///
    /// Returns a terminal write error or [`io::ErrorKind::BrokenPipe`] when the
    /// render thread is unavailable.
    pub fn request_terminal_palette(&mut self, size: u16) -> io::Result<()> {
        self.terminal_query(RenderCommand::RequestPalette { size })
    }

    /// Request the foreground/background colors used to infer theme mode.
    ///
    /// This writes queries on the render thread. The application remains the
    /// stdin owner and must pass replies through
    /// [`filter_input_with_responses`](Self::filter_input_with_responses).
    ///
    /// # Errors
    ///
    /// Returns a terminal write error or [`io::ErrorKind::BrokenPipe`] when the
    /// render thread is unavailable.
    pub fn request_theme_mode(&mut self) -> io::Result<()> {
        self.terminal_query(RenderCommand::RequestThemeMode)
    }

    /// Return the light or dark scheme last inferred on the render thread.
    ///
    /// [`ColorScheme::Unknown`] is returned until a theme notice or OSC 11
    /// background-color report has been filtered through the renderer.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn color_scheme(&self) -> io::Result<ColorScheme> {
        self.send_command(RenderCommand::QueryColorScheme)?;
        match self.rx.recv() {
            Ok(RenderReply::ColorScheme(scheme)) => Ok(scheme),
            Ok(RenderReply::Error(message)) => Err(io::Error::other(message)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    fn terminal_query(&self, command: RenderCommand) -> io::Result<()> {
        self.send_command(command)?;
        match self.rx.recv() {
            Ok(RenderReply::TerminalQueryComplete(result)) => result,
            Ok(RenderReply::Error(message)) => Err(io::Error::other(message)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Remove terminal probe replies from a chunk of input bytes.
    ///
    /// The renderer does not read stdin; the application does. Every chunk the
    /// application reads must go through this method, and only the returned
    /// bytes may be handed to [`InputParser`](crate::input::InputParser).
    /// Otherwise the replies to the startup capability queries are delivered as
    /// keystrokes and, after teardown, land on the shell prompt, where the
    /// shell runs them as a command (upstream anomalyco/opentui #1034).
    ///
    /// The terminal lives on the render thread, so this is a round trip on the
    /// same channel as [`present`](Self::present).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn filter_input(&mut self, bytes: &[u8]) -> io::Result<Vec<u8>> {
        self.feed_input(bytes.to_vec(), false)
            .map(|scanned| scanned.passthrough)
    }

    /// Remove terminal replies and report each typed reply in wire order.
    ///
    /// The callback runs on the application thread after terminal state has
    /// already been updated on the render thread.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn filter_input_with_responses<F>(
        &mut self,
        bytes: &[u8],
        mut on_response: F,
    ) -> io::Result<Vec<u8>>
    where
        F: FnMut(&TerminalResponse),
    {
        let scanned = self.feed_input(bytes.to_vec(), false)?;
        for response in &scanned.responses {
            on_response(response);
        }
        Ok(scanned.passthrough)
    }

    /// Release input bytes held mid-sequence after a read times out.
    ///
    /// A lone `ESC` keypress is indistinguishable from the start of a probe
    /// reply, so [`filter_input`](Self::filter_input) holds it until the next
    /// read. An application that waits on input with a timeout must call this
    /// when the wait expires and pass the result to the parser, or the key
    /// never arrives.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn take_pending_input(&mut self) -> io::Result<Vec<u8>> {
        self.feed_input(Vec::new(), true)
            .map(|scanned| scanned.passthrough)
    }

    fn feed_input(&self, bytes: Vec<u8>, release_pending: bool) -> io::Result<ScannedInput> {
        self.send_command(RenderCommand::FeedInput {
            bytes,
            release_pending,
        })?;

        match self.rx.recv() {
            Ok(RenderReply::InputFiltered(scanned)) => Ok(scanned),
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Whether the render thread's terminal owns raw mode.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn is_raw_mode(&self) -> io::Result<bool> {
        self.send_command(RenderCommand::QueryRawMode)?;

        match self.rx.recv() {
            Ok(RenderReply::RawMode(raw)) => Ok(raw),
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Ask the terminal for its text area size in pixels (`CSI 14 t`) and
    /// nothing else, as
    /// [`Terminal::query_cell_pixel_size`](crate::terminal::Terminal::query_cell_pixel_size)
    /// does. The reply fills the profile only when input goes through
    /// `filter_input`; read the result with
    /// `profile_snapshot()?.cell_pixel_size()`. From then on
    /// a resize to a new size asks again and refills the size from its reply.
    ///
    /// Returns `Ok(false)` and writes nothing when a pixel query already
    /// waits, when the terminal is suspended, or when stdin is a terminal
    /// still in canonical mode (call it after `enter_raw_mode`, so the reply
    /// is not echoed).
    ///
    /// # Errors
    ///
    /// Returns the error of the write or the flush, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is unavailable.
    pub fn query_cell_pixel_size(&mut self) -> io::Result<bool> {
        self.send_command(RenderCommand::QueryCellPixelSize)?;
        match self.rx.recv() {
            Ok(RenderReply::CellPixelQuery(result)) => result,
            Ok(RenderReply::Error(message)) => Err(io::Error::other(message)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Return a clone of the render thread's terminal profile.
    ///
    /// The threaded renderer owns its [`Terminal`](crate::terminal::Terminal) on the render thread, so
    /// the profile it built up from probe replies and resize-driven cell
    /// geometry updates lives there. This round-trips a snapshot back to the
    /// main thread without exposing mutable access to the render thread's
    /// `Terminal`.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn profile_snapshot(&self) -> io::Result<crate::terminal::TerminalProfile> {
        self.send_command(RenderCommand::ProfileSnapshot)?;
        match self.rx.recv() {
            Ok(RenderReply::ProfileSnapshot(profile)) => Ok(profile),
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }

    /// Enter raw mode with the guard owned by the render thread's terminal.
    ///
    /// [`install_suspend_handler`](Self::install_suspend_handler) and
    /// [`install_panic_hook`](Self::install_panic_hook) restore the settings
    /// saved when raw mode was entered, so that guard must live with the
    /// terminal — which, for this renderer, is the render thread. An
    /// application holding its own guard from
    /// [`enable_raw_mode`](crate::terminal::enable_raw_mode) must use this
    /// instead if it wants those handlers.
    ///
    /// This is also where the restore paths are armed by default; see
    /// [`Terminal::enter_raw_mode`](crate::terminal::Terminal::enter_raw_mode)
    /// for what that installs and why.
    ///
    /// # Errors
    ///
    /// Returns the underlying `termios` error when stdin is not a terminal, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn enter_raw_mode(&mut self) -> io::Result<()> {
        self.arm_terminal(TerminalArm::RawMode)
    }

    /// Choose whether [`enter_raw_mode`](Self::enter_raw_mode) arms the
    /// out-of-band restore paths on the render thread's terminal. On by
    /// default.
    ///
    /// Only read when raw mode is entered, so set it before that. To stand
    /// the handlers down later, use
    /// [`remove_suspend_handler`](Self::remove_suspend_handler) and
    /// [`remove_terminate_handler`](Self::remove_terminate_handler). See
    /// [`Terminal::set_auto_restore`](crate::terminal::Terminal::set_auto_restore).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn set_auto_restore(&mut self, enabled: bool) -> io::Result<()> {
        self.arm_terminal(TerminalArm::AutoRestore(enabled))
    }

    /// Restore the terminal on suspend (`Ctrl+Z`) and re-arm it on resume.
    ///
    /// Requires raw mode, so call [`enter_raw_mode`](Self::enter_raw_mode)
    /// first — which arms this already unless the terminal was told not to.
    /// What this adds is the unconditional claim on `SIGTSTP` and `SIGCONT`.
    ///
    /// The `SIGCONT` handler the terminal installs supersedes the renderer's own
    /// resume handler, so [`crate::renderer::register_resume_handler`] runs
    /// first (it is idempotent) to record that the repaint flag has an owner.
    /// The reverse order is safe too: the weaker handler is refused, not
    /// installed.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn install_suspend_handler(&mut self) -> io::Result<()> {
        crate::renderer::register_resume_handler();
        self.arm_terminal(TerminalArm::SuspendHandler)
    }

    /// Stop restoring the terminal on suspend.
    ///
    /// See
    /// [`Terminal::remove_suspend_handler`](crate::terminal::Terminal::remove_suspend_handler).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn remove_suspend_handler(&mut self) -> io::Result<()> {
        self.arm_terminal(TerminalArm::RemoveSuspendHandler)
    }

    /// Restore the terminal when the process is killed by `SIGINT` or
    /// `SIGTERM`, and claim both signals even if the program has already
    /// taken them.
    ///
    /// [`enter_raw_mode`](Self::enter_raw_mode) arms this handler on its own
    /// only when both signals are unclaimed. Call
    /// [`enter_raw_mode`](Self::enter_raw_mode) first. See
    /// [`Terminal::install_terminate_handler`](crate::terminal::Terminal::install_terminate_handler).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn install_terminate_handler(&mut self) -> io::Result<()> {
        crate::renderer::register_resume_handler();
        self.arm_terminal(TerminalArm::TerminateHandler)
    }

    /// Return `SIGINT` and `SIGTERM` to the default action.
    ///
    /// See
    /// [`Terminal::remove_terminate_handler`](crate::terminal::Terminal::remove_terminate_handler).
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn remove_terminate_handler(&mut self) -> io::Result<()> {
        self.arm_terminal(TerminalArm::RemoveTerminateHandler)
    }

    /// Restore the terminal if the process panics.
    ///
    /// Requires raw mode for the same reason as
    /// [`install_suspend_handler`](Self::install_suspend_handler), and is
    /// ordered with [`crate::renderer::register_resume_handler`] for the same
    /// reason.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] when raw mode is not active, or
    /// [`io::ErrorKind::BrokenPipe`] when the render thread is gone.
    pub fn install_panic_hook(&mut self) -> io::Result<()> {
        crate::renderer::register_resume_handler();
        self.arm_terminal(TerminalArm::PanicHook)
    }

    /// Hand the terminal back without stopping the process, for example to
    /// run an editor.
    ///
    /// See [`Terminal::suspend`](crate::terminal::Terminal::suspend). While
    /// suspended, [`present`](Self::present) and
    /// [`present_with_sideband`](Self::present_with_sideband) write nothing and
    /// keep the back buffer intact. The first present after
    /// [`resume`](Self::resume) repaints every cell.
    ///
    /// # Errors
    ///
    /// Returns the error [`Terminal::suspend`](crate::terminal::Terminal::suspend)
    /// returns, or [`io::ErrorKind::BrokenPipe`] when the render thread is
    /// gone.
    pub fn suspend(&mut self) -> io::Result<()> {
        self.arm_terminal(TerminalArm::Suspend)
    }

    /// Take the terminal again after [`suspend`](Self::suspend).
    ///
    /// See [`Terminal::resume`](crate::terminal::Terminal::resume). The next
    /// [`present`](Self::present) repaints every cell.
    ///
    /// # Errors
    ///
    /// Returns the error [`Terminal::resume`](crate::terminal::Terminal::resume)
    /// returns, or [`io::ErrorKind::BrokenPipe`] when the render thread is
    /// gone.
    pub fn resume(&mut self) -> io::Result<()> {
        self.arm_terminal(TerminalArm::Resume)
    }

    fn arm_terminal(&self, request: TerminalArm) -> io::Result<()> {
        self.send_command(RenderCommand::ArmTerminal(request))?;

        match self.rx.recv() {
            Ok(RenderReply::TerminalArmed(result)) => result,
            Ok(RenderReply::Error(msg)) => Err(io::Error::other(msg)),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "render thread disconnected",
            )),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "unexpected reply",
            )),
        }
    }
}
