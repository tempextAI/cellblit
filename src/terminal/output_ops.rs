use super::{
    ClipboardTarget, CursorStyle, MousePointerStyle, Terminal, Write, clipboard, io, keep_first,
    sequences, suspend,
};

impl<W: Write> Terminal<W> {
    /// Hide cursor.
    pub fn hide_cursor(&mut self) -> io::Result<()> {
        if self.cursor.visible {
            self.writer.write_all(sequences::CURSOR_HIDE.as_bytes())?;
            self.cursor.visible = false;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Show cursor.
    pub fn show_cursor(&mut self) -> io::Result<()> {
        if !self.cursor.visible {
            self.writer.write_all(sequences::CURSOR_SHOW.as_bytes())?;
            self.cursor.visible = true;
            self.publish_suspend_state();
        }
        Ok(())
    }

    /// Set cursor style.
    pub fn set_cursor_style(&mut self, style: CursorStyle, blinking: bool) -> io::Result<()> {
        let seq = match (style, blinking) {
            (CursorStyle::Block, true) => sequences::cursor_style::BLOCK_BLINK,
            (CursorStyle::Block, false) => sequences::cursor_style::BLOCK_STEADY,
            (CursorStyle::Underline, true) => sequences::cursor_style::UNDERLINE_BLINK,
            (CursorStyle::Underline, false) => sequences::cursor_style::UNDERLINE_STEADY,
            (CursorStyle::Bar, true) => sequences::cursor_style::BAR_BLINK,
            (CursorStyle::Bar, false) => sequences::cursor_style::BAR_STEADY,
        };
        self.writer.write_all(seq.as_bytes())?;
        self.cursor.style = style;
        self.cursor.blinking = blinking;
        Ok(())
    }

    /// Set the terminal mouse pointer with OSC 22.
    ///
    /// The sequence is sent only when the style changes. Terminals without
    /// OSC 22 support ignore it; upstream defines no capability query.
    pub fn set_mouse_pointer(&mut self, style: MousePointerStyle) -> io::Result<()> {
        if self.mouse_pointer != Some(style) {
            write!(self.writer, "\x1b]22;{}\x1b\\", style.name())?;
            self.mouse_pointer = Some(style);
        }
        Ok(())
    }

    /// Restore the terminal's default mouse pointer.
    pub fn reset_mouse_pointer(&mut self) -> io::Result<()> {
        self.writer.write_all(b"\x1b]22;\x1b\\")?;
        self.mouse_pointer = None;
        Ok(())
    }

    /// Move cursor to position.
    pub fn move_cursor(&mut self, x: u32, y: u32) -> io::Result<()> {
        let seq = crate::ansi::cursor_position(y, x);
        self.writer.write_all(seq.as_bytes())?;
        self.cursor.x = x;
        self.cursor.y = y;
        Ok(())
    }

    /// Save cursor position using DEC sequence.
    pub fn save_cursor(&mut self) -> io::Result<()> {
        self.writer.write_all(sequences::CURSOR_SAVE.as_bytes())
    }

    /// Restore cursor position using DEC sequence.
    pub fn restore_cursor(&mut self) -> io::Result<()> {
        self.writer.write_all(sequences::CURSOR_RESTORE.as_bytes())
    }

    /// Set cursor color using OSC 12.
    pub fn set_cursor_color(&mut self, color: crate::color::Rgba) -> io::Result<()> {
        let (r, g, b) = color.to_rgb_u8();
        let seq = sequences::cursor_color(r, g, b);
        self.cursor_color_set = true;
        self.writer.write_all(seq.as_bytes())
    }

    /// Reset cursor color to default using OSC 112.
    pub fn reset_cursor_color(&mut self) -> io::Result<()> {
        self.cursor_color_set = false;
        self.writer
            .write_all(sequences::CURSOR_COLOR_RESET.as_bytes())
    }

    /// Clear the screen.
    pub fn clear(&mut self) -> io::Result<()> {
        self.clear_screen_prefix = ClearScreenPrefix::None;
        self.bump_kitty_image_epoch();
        self.writer.write_all(sequences::CLEAR_SCREEN.as_bytes())?;
        self.writer.write_all(sequences::CURSOR_HOME.as_bytes())?;
        Ok(())
    }

    /// Set window title.
    ///
    /// Control characters are filtered out to prevent escape sequence injection attacks.
    /// This includes:
    /// - C0 controls (U+0000-U+001F): Contains ESC (0x1B) and BEL (0x07) which could
    ///   terminate the OSC sequence early and inject terminal commands
    /// - DEL (U+007F): Another control character
    /// - C1 controls (U+0080-U+009F): Contains CSI (0x9B), OSC (0x9D), and ST (0x9C)
    ///   which some terminals interpret as control sequences
    pub fn set_title(&mut self, title: &str) -> io::Result<()> {
        self.title_set = true;
        write!(self.writer, "{}", sequences::TITLE_PREFIX)?;
        // Filter out control characters to prevent escape sequence injection
        // Using char::is_control() which covers C0, DEL, and C1 control characters
        for ch in title.chars() {
            if !ch.is_control() {
                write!(self.writer, "{ch}")?;
            }
        }
        write!(self.writer, "{}", sequences::TITLE_SUFFIX)?;
        Ok(())
    }

    /// Send a desktop notification.
    ///
    /// Writes nothing at all unless
    /// [`capabilities().notifications`](crate::terminal::Capabilities::notifications) is set: a
    /// terminal that does not implement the sequence prints it as text, so
    /// there is no useful fallback.
    ///
    /// The form follows the arguments. An empty `title` emits OSC 9, the
    /// single-field notification iTerm2, kitty, `WezTerm` and Ghostty accept;
    /// a non-empty `title` emits OSC 777, the two-field form from urxvt.
    /// iTerm2 does not implement OSC 777, so callers targeting it should pass
    /// an empty title. kitty outside tmux, which reads no OSC 777, gets its
    /// own OSC 99 form instead, titled or not. Callers that need one specific form regardless of the
    /// arguments can use the emitters in [`crate::ansi::notify`] directly.
    ///
    /// Control characters in `title` and `body` become single spaces (and `;`
    /// in OSC 777 fields becomes a space), so caller text cannot end the
    /// sequence early or start a new one. OSC 9 prepends a leading space when
    /// text starts with an ASCII digit.
    pub fn notify(&mut self, title: &str, body: &str) -> io::Result<()> {
        self.notify_with_title(title, body)
    }

    /// Write UTF-8 text to a terminal clipboard through OSC 52.
    pub fn write_clipboard(&mut self, target: ClipboardTarget, text: &str) -> io::Result<()> {
        clipboard::write_osc52(
            &mut self.writer,
            target,
            text.as_bytes(),
            self.capabilities.tmux,
            self.capabilities.screen,
            self.osc52_support,
        )
    }

    /// Copy UTF-8 text to the standard clipboard target.
    pub fn copy_to_clipboard(&mut self, text: &str) -> io::Result<()> {
        self.write_clipboard(ClipboardTarget::Clipboard, text)
    }

    /// Clear a terminal clipboard target through OSC 52 (empty payload).
    pub fn clear_clipboard(&mut self, target: ClipboardTarget) -> io::Result<()> {
        self.write_clipboard(target, "")
    }

    /// Current OSC 52 support state from capability probing.
    #[must_use]
    pub const fn osc52_support(&self) -> super::Osc52Support {
        self.osc52_support
    }

    /// Reset terminal state.
    pub fn reset(&mut self) -> io::Result<()> {
        self.writer.write_all(sequences::RESET.as_bytes())?;
        self.writer
            .write_all(sequences::cursor_style::DEFAULT.as_bytes())?;
        Ok(())
    }

    /// Flush the output.
    pub fn flush(&mut self) -> io::Result<()> {
        self.writer.flush()
    }

    pub(crate) const fn kitty_image_epoch(&self) -> usize {
        self.kitty_image_epoch
    }

    pub(crate) fn bump_kitty_image_epoch(&mut self) {
        self.kitty_image_epoch = self.kitty_image_epoch.wrapping_add(1);
    }

    pub(crate) fn write_output(&mut self, output: &[u8]) -> io::Result<()> {
        if self.clear_screen_prefix.scan(output) {
            // Even a failed write may have delivered the clear.
            self.bump_kitty_image_epoch();
        }
        let result = self.writer.write_all(output);
        if result.is_err() {
            // The end of this write might not have reached the terminal.
            self.clear_screen_prefix = ClearScreenPrefix::None;
        }
        result
    }

    pub(crate) fn writer_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    /// Begin synchronized update (for flicker-free rendering).
    pub fn begin_sync(&mut self) -> io::Result<()> {
        self.writer.write_all(sequences::sync::BEGIN.as_bytes())
    }

    /// End synchronized update.
    pub fn end_sync(&mut self) -> io::Result<()> {
        self.writer.write_all(sequences::sync::END.as_bytes())
    }

    /// Cleanup terminal on exit.
    ///
    /// Ordering matters and is the subject of upstream anomalyco/opentui #904
    /// / PR #905: every mode the application turned on must be turned off,
    /// **and the bytes that do so must reach the terminal**, before cooked
    /// mode returns. `stdout` is line buffered and frame output contains no
    /// newlines, so an unflushed mouse-disable sits in the buffer; restoring
    /// cooked mode first re-enables echo, and mouse reports arriving in that
    /// window are echoed into the shell as `35;89;19M35;84;20M...`.
    ///
    /// Restoring the saved terminal settings uses `TCSAFLUSH`, which discards
    /// input that has arrived but not been read. That keeps a probe reply the
    /// application never read (upstream #1034) from landing on the shell
    /// prompt after exit. A reply still on its way when cooked mode returns
    /// is not discarded: the line discipline echoes it. For the cursor report
    /// that a split-footer resize requests, cleanup therefore waits, while
    /// raw mode is still on, until the reply arrives or 120 ms have passed
    /// since the request. The startup probe's replies are not waited for; an
    /// application that exits within their round trip can still see them
    /// echoed.
    pub fn cleanup(&mut self) -> io::Result<()> {
        // Every step runs even when an earlier one fails, and the first error
        // is returned at the end. Stopping at the first `?` — an EIO from a
        // dropped SSH session, an EPIPE from a closed pty — would leave raw
        // mode, the alternate screen, mouse tracking, and focus reporting all
        // on, and `Drop` discards the error, so the leak would be silent.
        let mut failure: Option<io::Error> = None;
        keep_first(&mut failure, self.finish_status());
        keep_first(&mut failure, self.show_cursor());
        keep_first(&mut failure, self.disable_mouse());
        keep_first(&mut failure, self.disable_focus_reporting());
        keep_first(&mut failure, self.disable_color_scheme_updates());
        // Restore DEC mode 2027 to its pre-setup state only if this terminal
        // touched mode 2027 and it is mutable (DECRPM 0, 1, or 2; never touch
        // permanently set/reset 3 or 4, upstream PR #1986). Clear state only
        // once restoration succeeds so out-of-band handlers retain it on error
        // and a subsequent Drop cleanup is an idempotent no-op.
        if self.unicode_grapheme_mode_touched {
            let mut restored = true;
            if self.initial_mode_2027.unwrap_or(0) < 3 {
                let before = self.initial_mode_2027 == Some(1);
                if self.unicode_grapheme_mode != before {
                    let seq = if before {
                        sequences::UNICODE_GRAPHEME_ON
                    } else {
                        sequences::UNICODE_GRAPHEME_OFF
                    };
                    let write_result = self.writer.write_all(seq.as_bytes());
                    restored = write_result.is_ok();
                    keep_first(&mut failure, write_result);
                }
            }
            if restored {
                self.unicode_grapheme_mode = false;
                self.unicode_grapheme_mode_touched = false;
                self.publish_suspend_state();
            }
        }
        keep_first(&mut failure, self.disable_modify_other_keys());
        keep_first(&mut failure, self.disable_kitty_keyboard());
        keep_first(&mut failure, self.reset_mouse_pointer());
        keep_first(&mut failure, self.leave_alt_screen());
        // Undo only what this terminal changed, as upstream `resetOutputModes`
        // and `performShutdownSequence` reset the title and cursor colour.
        if self.background_set {
            keep_first(&mut failure, self.reset_terminal_bg_color());
        }
        if self.title_set {
            keep_first(&mut failure, self.set_title(""));
            self.title_set = false;
        }
        if self.cursor_color_set {
            keep_first(&mut failure, self.reset_cursor_color());
        }
        keep_first(&mut failure, self.reset());
        // Flush while raw mode is still on, so echo is still off when the
        // mode-disabling bytes reach the terminal.
        let flushed = self.flush();
        // The handlers stay armed through this wait, so a signal during it
        // still restores cooked mode.
        if flushed.is_ok() {
            self.await_owed_cursor_report();
        }

        // The handlers stay armed until the restore has actually reached the
        // terminal. Disarming first opens a window in which a `SIGTERM` writes
        // nothing and the process dies with the modes still on; and if the
        // flush failed, nothing has restored the terminal yet, so the handlers
        // are the only thing left that can. Each step above republishes the
        // modes as it turns them off, so a signal landing mid-cleanup restores
        // what is still on and nothing more.
        if flushed.is_ok() {
            self.restore_armed = false;
            suspend::disarm();
            suspend::disarm_terminate();
        }
        keep_first(&mut failure, flushed);

        // Cooked mode last, and unconditionally: it is the one mode that makes
        // the shell unusable if it is left behind.
        keep_first(&mut failure, self.exit_raw_mode());
        failure.map_or(Ok(()), Err)
    }
}

/// Recognize `ESC[2J` and `ESC[3J` across raw writes. Both can cause Kitty
/// and Ghostty to free unplaced graphics images (upstream PR #2251).
#[derive(Clone, Copy, Debug, Default)]
pub(super) enum ClearScreenPrefix {
    #[default]
    None,
    Escape,
    Csi,
    EraseParameter,
}

impl ClearScreenPrefix {
    fn scan(&mut self, bytes: &[u8]) -> bool {
        let mut cleared = false;
        for &byte in bytes {
            *self = match (*self, byte) {
                (_, b'\x1b') => Self::Escape,
                (Self::Escape, b'[') => Self::Csi,
                (Self::Csi, b'2' | b'3') => Self::EraseParameter,
                (Self::EraseParameter, b'J') => {
                    cleared = true;
                    Self::None
                }
                _ => Self::None,
            };
        }
        cleared
    }
}
