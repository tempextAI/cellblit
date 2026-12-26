//! Command dispatch and non-present handlers for the render worker thread.

use super::present::PresentRequest;
use super::{
    WorkerState, arm_terminal, filter_terminal_input, finish_shutdown, flush_split_footer_rows,
    reply, restore_if_managed, seed_split_footer, send_pending_capability_probe,
};
use crate::buffer::OptimizedBuffer;
use crate::renderer::threaded::{
    RenderCommand, RenderReply, StatusCommand, TerminalArm, bound_dims,
};
use crate::renderer::{SplitFooter, keep_first_error};
use crate::terminal::{is_tty, stdin_is_non_canonical};
use std::io;
use std::sync::mpsc::SyncSender;
use std::time::Instant;

impl WorkerState {
    fn set_split_footer_height(&mut self, footer_height: u32) -> RenderReply {
        let Some(split_footer) = self.split.as_mut() else {
            return RenderReply::SplitFooterHeightSet {
                height: self.current_height,
                result: Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "changing the footer height needs split-footer mode",
                )),
            };
        };
        if footer_height == 0 {
            return RenderReply::SplitFooterHeightSet {
                height: self.current_height,
                result: Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "split-footer mode needs a footer height greater than 0",
                )),
            };
        }
        split_footer.set_requested_height(footer_height);
        let (buf_width, buf_height) = bound_dims(self.current_width, split_footer.height());
        if buf_height != self.current_height || buf_width != self.current_width {
            self.resize_buffers(buf_width, buf_height);
        }
        RenderReply::SplitFooterHeightSet {
            height: self.current_height,
            result: Ok(()),
        }
    }

    fn handle_append_above_footer(
        &mut self,
        rows: OptimizedBuffer,
        row_widths: Vec<u32>,
        start_on_new_line: bool,
        trailing_newline: bool,
    ) -> io::Result<()> {
        self.split.as_mut().map_or_else(
            || {
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "appending above the footer needs split-footer mode",
                ))
            },
            |split_footer| {
                split_footer.append(rows, row_widths, start_on_new_line, trailing_newline);
                Ok(())
            },
        )
    }

    fn handle_reset_split_footer_for_replay(
        &mut self,
        clear_saved_lines: bool,
        defer_until_next_frame: bool,
    ) -> io::Result<()> {
        if self.split.is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "resetting the footer for replay needs split-footer mode",
            ));
        }
        seed_split_footer(&self.terminal, self.split.as_mut());
        let footer_rows_known = self
            .split
            .as_ref()
            .is_some_and(SplitFooter::footer_rows_known);
        self.held_sideband = None;
        if defer_until_next_frame {
            if let Some(split_footer) = self.split.as_mut() {
                split_footer.defer_replay_reset(clear_saved_lines);
            }
            self.terminal.bump_kitty_image_epoch();
            self.force_redraw = true;
            return Ok(());
        }
        let flushed = flush_split_footer_rows(
            &mut self.terminal,
            &mut self.split,
            &mut self.scratch_buffer,
        );
        let reset = self.split.as_mut().map_or_default(|split_footer| {
            split_footer.reset_for_replay(clear_saved_lines, footer_rows_known)
        });
        self.force_redraw = true;
        let synchronized = self.effective_synchronized();
        let written =
            crate::renderer::write_frame_output(&mut self.terminal, &reset, None, synchronized);
        flushed.and(written)
    }

    fn resize_terminal_geometry(
        &mut self,
        terminal_width: u32,
        terminal_height: u32,
    ) -> io::Result<()> {
        // Tell the profile the cell grid changed. Only an actual
        // change invalidates pixel geometry; a same-size resize
        // preserves any pixel reply already on record. While the
        // terminal keeps its pixel size current, a new size also
        // sends `CSI 14 t` (or owes it while one waits), and the
        // reply refills the profile.
        let columns = terminal_width.try_into().unwrap_or(u16::MAX);
        let rows = terminal_height.try_into().unwrap_or(u16::MAX);
        if self.terminal.pixel_tracking() {
            self.terminal.resize_text_cell_geometry(columns, rows)
        } else {
            self.terminal.profile_set_text_cell_geometry(columns, rows);
            Ok(())
        }
    }

    fn request_split_cursor_report(&mut self, needed: bool) -> io::Result<()> {
        let Some(split_footer) = self.split.as_mut().filter(|_| needed) else {
            return Ok(());
        };
        let requested = self.terminal.request_cursor_report();
        if matches!(requested, Ok(true)) {
            split_footer.wait_for_seed(Instant::now());
        } else {
            split_footer.cancel_relocation();
        }
        requested.map(|_| ())
    }

    fn request_split_narrow_probe(&mut self, needed: bool) -> io::Result<()> {
        let Some(split_footer) = self.split.as_mut().filter(|_| needed) else {
            return Ok(());
        };
        let requested = self.terminal.request_text_area_size();
        if matches!(requested, Ok(true)) {
            split_footer.wait_for_narrow_verify(Instant::now());
        } else {
            split_footer.cancel_narrow_verify();
        }
        requested.map(|_| ())
    }

    fn handle_resize(&mut self, tx: &SyncSender<RenderReply>, width: u32, height: u32) -> bool {
        // Bounded again for the same reason as at thread start: the
        // reservations below scale with the cell count.
        let (terminal_width, terminal_height) = bound_dims(width, height);
        let mut cursor_report_needed = false;
        let mut narrow_probe_needed = false;
        let footer_height = self.split.as_mut().map_or(terminal_height, |split_footer| {
            let plan = split_footer.resize(terminal_width, terminal_height);
            cursor_report_needed = plan.cursor_report_needed;
            narrow_probe_needed = plan.narrow_probe_needed;
            split_footer.height()
        });
        let (buf_width, buf_height) = bound_dims(terminal_width, footer_height);
        self.resize_buffers(buf_width, buf_height);
        let query_result = self.resize_terminal_geometry(terminal_width, terminal_height);
        let cursor_report_result = self.request_split_cursor_report(cursor_report_needed);
        let narrow_probe_result = self.request_split_narrow_probe(narrow_probe_needed);
        // An unmanaged renderer leaves the screen to its caller; the
        // forced repaint on the next present still covers every cell
        // of the new size. A split footer erases only its own rows.
        let clear_result = if self.terminal.restore_on_drop() && self.split.is_none() {
            self.terminal.clear()
        } else {
            Ok(())
        };
        let result = query_result
            .and(cursor_report_result)
            .and(narrow_probe_result)
            .and(clear_result);
        reply(
            tx,
            RenderReply::ResizeComplete {
                width: buf_width,
                height: buf_height,
                result,
            },
            "resize",
        )
    }

    fn handle_set_cursor(&mut self, x: u32, y: u32, visible: bool) -> io::Result<()> {
        if !visible {
            return self.terminal.hide_cursor();
        }
        self.terminal
            .show_cursor()
            .and_then(|()| match self.split.as_mut() {
                None => self.terminal.move_cursor(x, y),
                Some(split_footer) => split_footer.top().map_or(Ok(()), |top| {
                    let moved = self
                        .terminal
                        .move_cursor(x, y.saturating_add(top))
                        .and_then(|()| self.terminal.flush());
                    if moved.is_ok() {
                        split_footer.cursor_moved_to(y);
                    }
                    moved
                }),
            })
    }

    fn handle_status(&mut self, command: &StatusCommand) -> io::Result<()> {
        match command {
            StatusCommand::Set(report) => self.terminal.set_status(report),
            StatusCommand::Clear(id) => self.terminal.clear_status(id.as_ref()),
            StatusCommand::Progress(percent) => self.terminal.set_progress(*percent),
        }
    }

    fn handle_query_cell_pixel_size(&mut self) -> io::Result<bool> {
        if !self.custom_writer && is_tty(&io::stdin()) && !stdin_is_non_canonical() {
            Ok(false)
        } else {
            self.terminal.query_cell_pixel_size()
        }
    }

    fn handle_arm_terminal(&mut self, request: TerminalArm) -> io::Result<()> {
        let was_suspended = self.terminal.is_suspended();
        let result = arm_terminal(&mut self.terminal, request).and_then(|()| {
            if request == TerminalArm::RawMode {
                send_pending_capability_probe(
                    &mut self.terminal,
                    &mut self.capability_probe_pending,
                )?;
            }
            Ok(())
        });
        if request == TerminalArm::Resume && was_suspended {
            self.force_redraw = true;
        }
        result
    }

    fn handle_shutdown(&mut self, tx: &SyncSender<RenderReply>, attended: bool) {
        // Restore the terminal and hand the result back so `shutdown()`
        // reports a deferred write failure or a failed restore rather
        // than dropping it. Sending the reply, then breaking the loop,
        // makes the thread exit at once, so the caller's join returns
        // promptly. An unmanaged renderer restores nothing and reports
        // `Ok` unless a deferred non-blocking write failed.
        let mut failure = self.deferred_write_error.take();
        keep_first_error(
            &mut failure,
            restore_if_managed(
                &mut self.terminal,
                &mut self.split,
                &mut self.scratch_buffer,
            ),
        );
        let cleanup = failure.map_or(Ok(()), Err);
        finish_shutdown(tx, attended, cleanup);
    }

    pub(super) fn restore_after_channel_close(&mut self) {
        // The command channel closed without a Shutdown, so the main
        // thread has dropped its sender and no one waits for a reply.
        // The cleanup result cannot reach a public `Result` from here,
        // so log it rather than drop it silently; the subscriber, not
        // this thread, decides where it goes.
        if let Err(error) = restore_if_managed(
            &mut self.terminal,
            &mut self.split,
            &mut self.scratch_buffer,
        ) {
            tracing::error!(
                %error,
                "render thread terminal restore failed after command channel closed"
            );
        }
    }

    pub(super) fn handle_command(
        &mut self,
        tx: &SyncSender<RenderReply>,
        command: RenderCommand,
    ) -> bool {
        match command {
            RenderCommand::Present {
                buffer,
                grapheme_pool,
                link_pool,
                sideband,
                scroll_optimization,
            } => self.handle_present(
                tx,
                PresentRequest {
                    buffer,
                    grapheme_pool,
                    link_pool,
                    sideband,
                    scroll_optimization,
                    nonblocking: false,
                },
            ),
            RenderCommand::PresentAsync {
                buffer,
                grapheme_pool,
                link_pool,
                sideband,
                scroll_optimization,
            } => self.handle_present(
                tx,
                PresentRequest {
                    buffer,
                    grapheme_pool,
                    link_pool,
                    sideband,
                    scroll_optimization,
                    nonblocking: true,
                },
            ),
            RenderCommand::FlushPendingPresent => {
                let result = self.deferred_write_error.take().map_or(Ok(()), Err);
                reply(tx, RenderReply::FlushComplete(result), "flush pending")
            }
            RenderCommand::AppendAboveFooter {
                rows,
                row_widths,
                start_on_new_line,
                trailing_newline,
            } => {
                let result = self.handle_append_above_footer(
                    rows,
                    row_widths,
                    start_on_new_line,
                    trailing_newline,
                );
                reply(
                    tx,
                    RenderReply::TerminalWriteComplete(result),
                    "append above footer",
                )
            }
            RenderCommand::SetSplitFooterHeight { footer_height } => {
                let reply_msg = self.set_split_footer_height(footer_height);
                reply(tx, reply_msg, "split-footer height")
            }
            RenderCommand::ResetSplitFooterForReplay {
                clear_saved_lines,
                defer_until_next_frame,
            } => {
                let result = self.handle_reset_split_footer_for_replay(
                    clear_saved_lines,
                    defer_until_next_frame,
                );
                reply(
                    tx,
                    RenderReply::TerminalWriteComplete(result),
                    "split-footer replay reset",
                )
            }
            RenderCommand::QuerySplitFooterHeight => {
                let height = self.split.as_ref().map(SplitFooter::requested_height);
                reply(
                    tx,
                    RenderReply::SplitFooterHeight(height),
                    "split-footer height query",
                )
            }
            RenderCommand::Resize { width, height } => self.handle_resize(tx, width, height),
            RenderCommand::Shutdown { attended } => {
                self.handle_shutdown(tx, attended);
                false
            }
            other => self.handle_terminal_or_query_command(tx, &other),
        }
    }

    fn handle_terminal_or_query_command(
        &mut self,
        tx: &SyncSender<RenderReply>,
        command: &RenderCommand,
    ) -> bool {
        match command {
            RenderCommand::SetCursor { x, y, visible } => {
                let result = self.handle_set_cursor(*x, *y, *visible);
                reply(tx, RenderReply::CursorComplete(result), "cursor")
            }
            RenderCommand::SetCursorStyle { style, blinking } => {
                let result = self.terminal.set_cursor_style(*style, *blinking);
                reply(tx, RenderReply::CursorComplete(result), "cursor-style")
            }
            RenderCommand::SetTitle { title } => {
                let result = self.terminal.set_title(title);
                reply(tx, RenderReply::TitleComplete(result), "title")
            }
            RenderCommand::SetMousePointer(style) => {
                let result = self.terminal.set_mouse_pointer(*style);
                reply(
                    tx,
                    RenderReply::TerminalWriteComplete(result),
                    "terminal write",
                )
            }
            RenderCommand::WriteClipboard { target, text } => {
                let result = self.terminal.write_clipboard(*target, text);
                reply(tx, RenderReply::TerminalWriteComplete(result), "clipboard")
            }
            RenderCommand::Notify { title, body } => {
                let result = self.terminal.notify(title, body);
                reply(tx, RenderReply::NotifyComplete(result), "notification")
            }
            RenderCommand::Status(command) => {
                let result = self.handle_status(command);
                reply(tx, RenderReply::TerminalWriteComplete(result), "status")
            }
            RenderCommand::Invalidate => {
                self.force_redraw = true;
                reply(tx, RenderReply::InvalidateComplete, "invalidation")
            }
            RenderCommand::SetSynchronizedOutput(forced) => {
                self.sync_output_override = *forced;
                reply(tx, RenderReply::SyncOutputComplete, "synchronized-output")
            }
            RenderCommand::SetRemote(remote) => {
                self.remote_override = Some(*remote);
                reply(tx, RenderReply::SyncOutputComplete, "remote-override")
            }
            other => self.handle_query_or_lifecycle_command(tx, other),
        }
    }

    fn handle_query_or_lifecycle_command(
        &mut self,
        tx: &SyncSender<RenderReply>,
        command: &RenderCommand,
    ) -> bool {
        match command {
            RenderCommand::RequestPalette { size } => {
                let result = self.terminal.request_palette(*size);
                reply(
                    tx,
                    RenderReply::TerminalQueryComplete(result),
                    "palette query",
                )
            }
            RenderCommand::RequestThemeMode => {
                let result = self.terminal.request_theme_mode();
                reply(
                    tx,
                    RenderReply::TerminalQueryComplete(result),
                    "theme query",
                )
            }
            RenderCommand::QueryCellPixelSize => {
                let result = self.handle_query_cell_pixel_size();
                reply(tx, RenderReply::CellPixelQuery(result), "pixel-size query")
            }
            RenderCommand::QueryColorScheme => reply(
                tx,
                RenderReply::ColorScheme(self.terminal.color_scheme()),
                "color scheme",
            ),
            RenderCommand::FeedInput {
                bytes,
                release_pending,
            } => {
                let scanned = filter_terminal_input(&mut self.terminal, bytes, *release_pending);
                reply(tx, RenderReply::InputFiltered(scanned), "input filter")
            }
            RenderCommand::ArmTerminal(request) => {
                let result = self.handle_arm_terminal(*request);
                reply(tx, RenderReply::TerminalArmed(result), "terminal arm")
            }
            RenderCommand::QueryRawMode => reply(
                tx,
                RenderReply::RawMode(self.terminal.is_raw_mode()),
                "raw-mode",
            ),
            RenderCommand::ProfileSnapshot => reply(
                tx,
                RenderReply::ProfileSnapshot(self.terminal.profile().clone()),
                "profile",
            ),
            RenderCommand::Present { .. }
            | RenderCommand::PresentAsync { .. }
            | RenderCommand::FlushPendingPresent
            | RenderCommand::AppendAboveFooter { .. }
            | RenderCommand::SetSplitFooterHeight { .. }
            | RenderCommand::ResetSplitFooterForReplay { .. }
            | RenderCommand::QuerySplitFooterHeight
            | RenderCommand::Resize { .. }
            | RenderCommand::SetCursor { .. }
            | RenderCommand::SetCursorStyle { .. }
            | RenderCommand::SetTitle { .. }
            | RenderCommand::SetMousePointer(_)
            | RenderCommand::WriteClipboard { .. }
            | RenderCommand::Notify { .. }
            | RenderCommand::Status(_)
            | RenderCommand::Invalidate
            | RenderCommand::SetSynchronizedOutput(_)
            | RenderCommand::SetRemote(_)
            | RenderCommand::Shutdown { .. } => {
                tracing::error!("unexpected render command reached fallback dispatcher");
                true
            }
        }
    }
}
