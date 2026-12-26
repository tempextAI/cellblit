//! Interactive terminal session loop helpers.
//!
//! Coordinates renderer-owned raw mode, `SIGWINCH` resize synchronization,
//! capability probe filtering, post-present cursor sync, and timeout-flushed
//! lone-`Esc` input decoding.

use std::io::{self, Read};
use std::time::{Duration, Instant};

use crate::Event;
use crate::input::{InputBuffer, InputParser, InputPump, KeyCode, TaggedEvent};
use crate::renderer::{Renderer, RendererOptions};
use crate::retained::{CliRenderer, CliRendererConfig, InputOutcome};
use crate::terminal::{
    install_resize_handler, poll_stdin, remove_resize_handler, take_resize_pending, terminal_size,
};

/// Configuration for [`TerminalLoop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalLoopConfig {
    /// Enter the alternate screen buffer on startup.
    pub alt_screen: bool,
    /// Enable terminal mouse tracking on startup.
    pub mouse: bool,
    /// Hide the hardware cursor by default (re-shown when `present_with_cursor(Some(..))` is called).
    pub hide_cursor: bool,
}

impl Default for TerminalLoopConfig {
    fn default() -> Self {
        Self {
            alt_screen: true,
            mouse: false,
            hide_cursor: true,
        }
    }
}

impl TerminalLoopConfig {
    /// Set whether to enter the alternate screen buffer on startup.
    #[must_use]
    pub const fn with_alt_screen(mut self, alt_screen: bool) -> Self {
        self.alt_screen = alt_screen;
        self
    }

    /// Set whether to enable terminal mouse tracking on startup.
    #[must_use]
    pub const fn with_mouse(mut self, mouse: bool) -> Self {
        self.mouse = mouse;
        self
    }

    /// Set whether to hide the hardware cursor by default.
    #[must_use]
    pub const fn with_hide_cursor(mut self, hide_cursor: bool) -> Self {
        self.hide_cursor = hide_cursor;
        self
    }
}

/// Stateful byte-stream decoder that pairs [`InputBuffer`] and [`InputParser`] and guarantees
/// lone held `ESC` (`0x1b`) bytes flush cleanly on read timeout.
#[derive(Debug, Default)]
pub struct InteractiveInputPump {
    buffer: InputBuffer,
    parser: InputParser,
    pending_escape: bool,
}

impl InteractiveInputPump {
    /// Create a fresh interactive input pump.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a newly read chunk of terminal bytes and return all decoded events.
    pub fn feed_chunk(&mut self, bytes: &[u8]) -> Vec<Event> {
        let events = self.buffer.feed(bytes, &mut self.parser);
        if bytes.is_empty() {
            self.pending_escape = false;
        } else {
            let ended_with_esc = bytes.last() == Some(&0x1b);
            let emitted_esc = events
                .iter()
                .any(|e| matches!(e, Event::Key(k) if k.code == KeyCode::Esc));
            self.pending_escape = ended_with_esc && !emitted_esc;
        }
        events
    }

    /// Flush any pending held escape byte on read timeout (equivalent to feeding an empty slice).
    pub fn flush_timeout(&mut self) -> Vec<Event> {
        self.pending_escape = false;
        self.buffer.feed(&[], &mut self.parser)
    }

    /// Return whether a lone `ESC` byte is currently held waiting for a follow-up byte or timeout.
    #[must_use]
    pub const fn has_pending_escape(&self) -> bool {
        self.pending_escape
    }
}

/// Managed interactive terminal session built on [`Renderer`].
///
/// Owns raw mode through [`Renderer::enter_raw_mode`] so panic/signal restore
/// hooks and [`Renderer::cleanup`] always restore terminal modes in the safe
/// order, installs the `SIGWINCH` resize handler while open, and filters
/// terminal capability probe replies through [`InputPump`].
pub struct TerminalLoop {
    renderer: Renderer,
    pump: InteractiveInputPump,
    input_pump: InputPump,
    resize_handler_installed: bool,
    cleaned_up: bool,
}

impl TerminalLoop {
    /// Open an interactive terminal session on stdout with renderer-owned raw
    /// mode and `SIGWINCH` resize handling enabled.
    pub fn open(width: u32, height: u32, config: TerminalLoopConfig) -> io::Result<Self> {
        Self::open_inner(width, height, config, true)
    }

    /// Open an interactive terminal session without installing the global
    /// `SIGWINCH` resize handler (for hosts that own signal handling).
    pub fn open_without_resize_handler(
        width: u32,
        height: u32,
        config: TerminalLoopConfig,
    ) -> io::Result<Self> {
        Self::open_inner(width, height, config, false)
    }

    fn open_inner(
        width: u32,
        height: u32,
        config: TerminalLoopConfig,
        install_resize: bool,
    ) -> io::Result<Self> {
        let opts = RendererOptions {
            use_alt_screen: config.alt_screen,
            enable_mouse: config.mouse,
            hide_cursor: config.hide_cursor,
            ..RendererOptions::default()
        };
        let mut renderer = Renderer::new_with_options(width.max(1), height.max(1), opts)?;
        if let Err(err) = renderer.enter_raw_mode() {
            let _cleanup = renderer.cleanup();
            return Err(err);
        }
        let resize_handler_installed = if install_resize {
            matches!(install_resize_handler(), Ok(true))
        } else {
            false
        };
        Ok(Self {
            renderer,
            pump: InteractiveInputPump::new(),
            input_pump: InputPump::new(),
            resize_handler_installed,
            cleaned_up: false,
        })
    }

    /// Construct a headless/custom-writer session for deterministic testing without raw mode.
    pub fn with_renderer(renderer: Renderer) -> Self {
        Self {
            renderer,
            pump: InteractiveInputPump::new(),
            input_pump: InputPump::new(),
            resize_handler_installed: false,
            cleaned_up: false,
        }
    }

    /// Borrow the underlying [`Renderer`].
    #[must_use]
    pub const fn renderer(&self) -> &Renderer {
        &self.renderer
    }

    /// Mutably borrow the underlying [`Renderer`].
    pub fn renderer_mut(&mut self) -> &mut Renderer {
        &mut self.renderer
    }

    /// Mutably borrow the legacy [`InteractiveInputPump`].
    pub fn pump_mut(&mut self) -> &mut InteractiveInputPump {
        &mut self.pump
    }

    /// Mutably borrow the probe-filtering [`InputPump`].
    pub fn input_pump_mut(&mut self) -> &mut InputPump {
        &mut self.input_pump
    }

    /// Filter raw terminal bytes through the renderer's probe filter and decode
    /// application-visible [`TaggedEvent`]s.
    pub fn feed_bytes(&mut self, bytes: &[u8]) -> Vec<TaggedEvent> {
        self.input_pump.ingest_filtered(bytes, &mut self.renderer)
    }

    /// Release bytes held mid-sequence by the probe filter and flush any lone
    /// `ESC` that has exceeded [`crate::input::LONE_ESC_DELAY`].
    pub fn flush_pending_input(&mut self) -> Vec<TaggedEvent> {
        let mut events = self.input_pump.flush_pending(&mut self.renderer);
        events.extend(
            self.input_pump
                .release_lone_escape_at(Instant::now(), false),
        );
        events
    }

    /// Poll stdin up to `timeout`, automatically applying any pending `SIGWINCH`
    /// resize and filtering terminal capability replies.
    pub fn poll_events(&mut self, timeout: Duration) -> io::Result<Vec<TaggedEvent>> {
        let _resized = self.sync_pending_resize()?;
        self.input_pump.poll(timeout, &mut self.renderer)
    }

    /// Synchronize the renderer to `(width, height)` if dimensions changed.
    ///
    /// Returns `Ok(true)` if a resize occurred, `Ok(false)` if unchanged or zero.
    pub fn sync_size(&mut self, width: u32, height: u32) -> io::Result<bool> {
        if width == 0 || height == 0 {
            return Ok(false);
        }
        let (cur_w, cur_h) = self.renderer.size();
        if cur_w == width && cur_h == height {
            return Ok(false);
        }
        self.renderer.resize(width, height)?;
        Ok(true)
    }

    /// Check the `SIGWINCH` pending flag and resize the renderer to the current
    /// terminal dimensions when a resize occurred.
    pub fn sync_pending_resize(&mut self) -> io::Result<Option<(u32, u32)>> {
        if !take_resize_pending() {
            return Ok(None);
        }
        let Ok((cols, rows)) = terminal_size() else {
            return Ok(None);
        };
        let (w, h) = (u32::from(cols), u32::from(rows));
        if self.sync_size(w, h)? {
            Ok(Some((w, h)))
        } else {
            Ok(None)
        }
    }

    /// Present the current frame and synchronize the hardware cursor position and visibility.
    pub fn present_with_cursor(&mut self, cursor: Option<(u32, u32)>) -> io::Result<()> {
        self.renderer.present()?;
        match cursor {
            Some((x, y)) => self.renderer.set_cursor(x, y, true),
            None => self.renderer.set_cursor(0, 0, false),
        }
    }

    /// Explicitly tear down resize handling, raw mode, and terminal state.
    pub fn finish(mut self) -> io::Result<()> {
        self.teardown()
    }

    fn teardown(&mut self) -> io::Result<()> {
        if self.cleaned_up {
            return Ok(());
        }
        self.cleaned_up = true;
        let resize_result = if self.resize_handler_installed {
            self.resize_handler_installed = false;
            remove_resize_handler()
        } else {
            Ok(())
        };
        let cleanup_result = self.renderer.cleanup();
        cleanup_result.and(resize_result)
    }
}

impl Drop for TerminalLoop {
    fn drop(&mut self) {
        if !self.cleaned_up {
            let _teardown_result = self.teardown();
        }
    }
}

/// Managed interactive terminal session built on the retained [`CliRenderer`].
///
/// Pairs `CliRenderer::with_terminal_config` with renderer-owned raw mode
/// ([`CliRenderer::enter_raw_mode`]), `SIGWINCH` resize handling, and
/// probe-filtered stdin polling via [`CliRenderer::feed_input`].
pub struct CliTerminalLoop {
    renderer: CliRenderer,
    scratch: [u8; 1024],
    resize_handler_installed: bool,
    cleaned_up: bool,
}

impl CliTerminalLoop {
    /// Open an interactive retained terminal session with renderer-owned raw
    /// mode and `SIGWINCH` resize handling enabled.
    pub fn open(config: CliRendererConfig) -> io::Result<Self> {
        Self::open_inner(config, true)
    }

    /// Open an interactive retained terminal session without installing the
    /// global `SIGWINCH` resize handler.
    pub fn open_without_resize_handler(config: CliRendererConfig) -> io::Result<Self> {
        Self::open_inner(config, false)
    }

    fn open_inner(config: CliRendererConfig, install_resize: bool) -> io::Result<Self> {
        let mut renderer = CliRenderer::with_terminal_config(config)?;
        if let Err(err) = renderer.enter_raw_mode() {
            let _destroy = renderer.try_destroy();
            return Err(err);
        }
        let resize_handler_installed = if install_resize {
            matches!(install_resize_handler(), Ok(true))
        } else {
            false
        };
        Ok(Self {
            renderer,
            scratch: [0u8; 1024],
            resize_handler_installed,
            cleaned_up: false,
        })
    }

    /// Construct a headless or custom-writer retained session for testing.
    #[must_use]
    pub fn with_renderer(renderer: CliRenderer) -> Self {
        Self {
            renderer,
            scratch: [0u8; 1024],
            resize_handler_installed: false,
            cleaned_up: false,
        }
    }

    /// Borrow the underlying [`CliRenderer`].
    #[must_use]
    pub const fn renderer(&self) -> &CliRenderer {
        &self.renderer
    }

    /// Mutably borrow the underlying [`CliRenderer`].
    pub fn renderer_mut(&mut self) -> &mut CliRenderer {
        &mut self.renderer
    }

    /// Feed raw terminal bytes into [`CliRenderer::feed_input`], filtering
    /// capability probe replies and running key/mouse listeners.
    pub fn feed_input(&mut self, bytes: &[u8]) -> Vec<InputOutcome> {
        self.renderer.feed_input(bytes)
    }

    /// Poll stdin up to `timeout`, applying any pending `SIGWINCH` resize and
    /// routing incoming bytes (or an empty timeout slice) through
    /// [`CliRenderer::feed_input`].
    pub fn poll_input(&mut self, timeout: Duration) -> io::Result<Vec<InputOutcome>> {
        let _resized = self.sync_pending_resize()?;
        if poll_stdin(timeout)? {
            match io::stdin().read(&mut self.scratch) {
                Ok(n) => Ok(self.renderer.feed_input(&self.scratch[..n])),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    Ok(self.renderer.feed_input(&[]))
                }
                Err(e) => Err(e),
            }
        } else {
            Ok(self.renderer.feed_input(&[]))
        }
    }

    /// Synchronize the retained renderer to `(width, height)` if dimensions changed.
    pub fn sync_size(&mut self, width: u32, height: u32) -> io::Result<bool> {
        if width == 0 || height == 0 {
            return Ok(false);
        }
        let cfg = self.renderer.config();
        if cfg.width == width && cfg.height == height {
            return Ok(false);
        }
        self.renderer.try_resize(width, height)?;
        Ok(true)
    }

    /// Check the `SIGWINCH` pending flag and resize the retained renderer when
    /// a resize occurred.
    pub fn sync_pending_resize(&mut self) -> io::Result<Option<(u32, u32)>> {
        if !take_resize_pending() {
            return Ok(None);
        }
        let Ok((cols, rows)) = terminal_size() else {
            return Ok(None);
        };
        let (w, h) = (u32::from(cols), u32::from(rows));
        if self.sync_size(w, h)? {
            Ok(Some((w, h)))
        } else {
            Ok(None)
        }
    }

    /// Render and present one frame through [`CliRenderer::render_frame`].
    pub fn render_frame(&mut self) -> io::Result<()> {
        self.renderer.render_frame()
    }

    /// Explicitly tear down resize handling, raw mode, and terminal state.
    pub fn finish(mut self) -> io::Result<()> {
        self.teardown()
    }

    fn teardown(&mut self) -> io::Result<()> {
        if self.cleaned_up {
            return Ok(());
        }
        self.cleaned_up = true;
        let resize_result = if self.resize_handler_installed {
            self.resize_handler_installed = false;
            remove_resize_handler()
        } else {
            Ok(())
        };
        let destroy_result = self.renderer.try_destroy();
        destroy_result.and(resize_result)
    }
}

impl Drop for CliTerminalLoop {
    fn drop(&mut self) {
        if !self.cleaned_up {
            let _teardown_result = self.teardown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::retained::{
        KeyInput, Renderable, RenderableOptions, TextRenderable, create_headless_renderer,
    };

    #[test]
    fn terminal_loop_config_builders_override_defaults() {
        let cfg = TerminalLoopConfig::default()
            .with_alt_screen(false)
            .with_mouse(true)
            .with_hide_cursor(false);
        assert!(!cfg.alt_screen);
        assert!(cfg.mouse);
        assert!(!cfg.hide_cursor);
    }

    #[test]
    fn terminal_loop_feed_bytes_filters_probe_replies_and_delivers_keys() -> io::Result<()> {
        let renderer = Renderer::new_with_writer(
            40,
            12,
            RendererOptions::default().with_query_capabilities(false),
            Box::new(Vec::<u8>::new()),
        )?;
        let mut session = TerminalLoop::with_renderer(renderer);

        // Interleave a DA1 capability reply with a real 'a' keystroke.
        let events = session.feed_bytes(b"\x1b[?62;c");
        assert!(
            events.is_empty(),
            "capability probe reply must be filtered, got {events:?}"
        );

        // Negative control: normal keystrokes pass through intact.
        let keys = session.feed_bytes(b"a");
        assert_eq!(keys.len(), 1);
        assert!(matches!(
            keys[0].event,
            Event::Key(ref k) if k.code == KeyCode::Char('a')
        ));

        assert!(session.sync_size(60, 20)?);
        assert!(!session.sync_size(60, 20)?);
        assert!(!session.sync_size(0, 20)?);
        session.finish()
    }

    #[test]
    fn cli_terminal_loop_drives_headless_tree_and_filters_probes() -> io::Result<()> {
        let renderer = create_headless_renderer(30, 6);
        let mut session = CliTerminalLoop::with_renderer(renderer);
        session
            .renderer_mut()
            .root()
            .add(Box::new(TextRenderable::new(
                "msg",
                "ready",
                RenderableOptions::default(),
            )));

        assert!(session.sync_size(40, 8)?);
        assert!(!session.sync_size(40, 8)?);
        assert!(!session.sync_size(0, 8)?);

        let probe_outcomes = session.feed_input(b"\x1b[?62;c");
        assert_eq!(probe_outcomes.len(), 0);

        let key_outcomes = session.feed_input(b"q");
        assert!(key_outcomes.iter().any(|outcome| matches!(
            outcome,
            InputOutcome::KeyInput {
                input: KeyInput::Key(k),
                ..
            } if k.code == KeyCode::Char('q')
        )));
        session.finish()
    }
}
