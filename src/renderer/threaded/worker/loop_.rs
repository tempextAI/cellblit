//! Render-thread setup, command dispatch, and terminal lifecycle helpers.

mod commands;
mod present;
mod startup;

use super::super::commands::WorkerConfig;
use super::super::{RenderCommand, RenderReply, TerminalArm};
use crate::ansi::AnsiWriter;
use crate::buffer::OptimizedBuffer;
use crate::renderer::{
    BufferDiff, FrameSideband, PlacementReport, RendererOptions, SplitFooter, keep_first_error,
};
use crate::terminal::{ConsoleWriter, ScannedInput, Terminal, stdin_is_non_canonical};
use startup::start_worker;
use std::io::{self, Stdout, Write};
use std::panic::AssertUnwindSafe;
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Instant;

/// Main function for the render thread.
pub fn render_thread_main(
    rx: Receiver<RenderCommand>,
    tx: SyncSender<RenderReply>,
    config: WorkerConfig,
) {
    // Wrap the main loop in catch_unwind for panic safety
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        render_thread_inner(rx, tx.clone(), config)
    }));

    // If we panicked, report it and restore whatever is still switched on.
    if let Err(e) = result {
        let msg = panic_message(e.as_ref());
        if tx.send(RenderReply::Error(msg)).is_err() {
            tracing::debug!("render-thread panic reply dropped: the caller is gone");
        }

        // Two things reach this point first. In a release build nothing does:
        // `panic = "abort"` means the process is already gone and the panic
        // hook was the restore path. In an unwinding build the loop's own
        // `Terminal` was dropped as the panic passed it, and `Drop` runs
        // `cleanup`; for an unmanaged renderer `Drop` writes nothing and
        // disarms the restore handlers instead. So the only state left to hand
        // back is a restore that started and did not finish — `cleanup`
        // deliberately leaves the handlers armed when its flush fails — which
        // is exactly what `restore_now` writes, and it writes nothing at all
        // once the handlers are disarmed.
        //
        // This used to construct a fresh `Terminal` and call `cleanup` on it.
        // That restored none of the modes the panicked terminal had switched
        // on, because a fresh terminal's mode flags are all false, but it was
        // not a no-op: `reset_mouse_pointer`, `reset_terminal_bg_color` and
        // `reset` write unconditionally, so it sent OSC 22, OSC 111, SGR 0 and
        // the default cursor style even when the caller owned the terminal.
        crate::terminal::suspend::restore_now();
    }
}

/// Feed a split footer any cursor report it is waiting for, once read.
fn seed_split_footer<W: Write>(terminal: &Terminal<W>, split: Option<&mut SplitFooter>) {
    let Some(split_footer) = split else {
        return;
    };
    let report = match split_footer.awaited_report() {
        Some(PlacementReport::Startup) => terminal.startup_cursor_position(),
        Some(PlacementReport::Requested) => terminal.cursor_report(),
        Some(PlacementReport::Nothing | PlacementReport::BelowScreen) | None => None,
    };
    if let Some(cursor) = report {
        split_footer.seed(cursor);
    }
    if split_footer.wants_size_report()
        && let Some(size) = terminal.text_area_size_report()
    {
        split_footer.seed_live_size(size, Instant::now());
    }
}

/// Write queued split-footer rows that have not yet been emitted by a frame.
fn flush_split_footer_rows<W: Write>(
    terminal: &mut Terminal<W>,
    split: &mut Option<SplitFooter>,
    scratch: &mut Vec<u8>,
) -> io::Result<()> {
    if !split.as_ref().is_some_and(SplitFooter::has_pending_rows) {
        return Ok(());
    }
    let color_mode = crate::ansi::ColorMode::from(terminal.capabilities().color);
    let styled_underlines = terminal.capabilities().styled_underlines;
    if let Some(split_footer) = split.as_mut() {
        let mut writer = AnsiWriter::with_buffer(io::sink(), color_mode, std::mem::take(scratch));
        writer.set_styled_underlines(styled_underlines);
        split_footer.write_prefix_without_replay(&mut writer);
        writer.reset();
        *scratch = writer.into_buffer();
    }
    let written = terminal.write_output(scratch);
    if written.is_ok()
        && let Some(split_footer) = split.as_mut()
    {
        split_footer.commit_pending_rows();
    }
    written
}

/// Restore the terminal unless the renderer was built unmanaged.
///
/// The render thread's terminal carries that choice as its restore-on-drop
/// flag, so the explicit cleanup paths here and the terminal's own `Drop`
/// agree: an unmanaged renderer writes no restore sequence on either path.
fn restore_if_managed<W: Write>(
    terminal: &mut Terminal<W>,
    split: &mut Option<SplitFooter>,
    scratch: &mut Vec<u8>,
) -> io::Result<()> {
    if !terminal.restore_on_drop() {
        return Ok(());
    }
    let mut failure: Option<io::Error> = None;
    if let Some(split_footer) = split.as_mut() {
        split_footer.cancel_replay_reset();
    }
    seed_split_footer(terminal, split.as_mut());
    keep_first_error(
        &mut failure,
        flush_split_footer_rows(terminal, split, scratch),
    );
    let footer_exit = split.as_mut().map_or_default(SplitFooter::exit_bytes);
    if !footer_exit.is_empty() {
        keep_first_error(&mut failure, terminal.write_output(&footer_exit));
    }
    keep_first_error(&mut failure, terminal.cleanup());
    failure.map_or(Ok(()), Err)
}

/// Answer a `Shutdown` command with the terminal-restore result.
///
/// A renderer dropped without `shutdown()` sends an unattended `Shutdown`, and
/// nobody reads its reply, so a failed restore is logged here rather than
/// lost. `shutdown()` sends an attended one and returns the error itself, so
/// that path logs nothing.
pub fn finish_shutdown(tx: &SyncSender<RenderReply>, attended: bool, cleanup: io::Result<()>) {
    if !attended && let Err(error) = &cleanup {
        tracing::error!(
            %error,
            "render thread terminal restore failed after the renderer was dropped without shutdown"
        );
    }
    if tx.send(RenderReply::ShutdownComplete(cleanup)).is_err() {
        // An unattended shutdown has no caller left to receive the result.
        tracing::debug!("shutdown reply dropped: the caller is gone");
    }
}

fn panic_message(payload: &dyn std::any::Any) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "render thread panicked".to_string())
}

fn reply(tx: &SyncSender<RenderReply>, reply: RenderReply, what: &'static str) -> bool {
    if tx.send(reply).is_ok() {
        true
    } else {
        tracing::debug!("{what} reply dropped: the caller is gone");
        false
    }
}

struct WorkerState {
    terminal: Terminal<ConsoleWriter<Stdout>>,
    options: RendererOptions,
    custom_writer: bool,
    capability_probe_pending: bool,
    front_buffer: OptimizedBuffer,
    force_redraw: bool,
    sync_output_override: Option<bool>,
    remote_override: Option<bool>,
    scratch_buffer: Vec<u8>,
    stage_buffer: Vec<u8>,
    cached_diff: BufferDiff,
    current_width: u32,
    current_height: u32,
    split: Option<SplitFooter>,
    held_sideband: Option<FrameSideband>,
    deferred_write_error: Option<io::Error>,
}

impl WorkerState {
    fn resize_buffers(&mut self, buf_width: u32, buf_height: u32) {
        self.current_width = buf_width;
        self.current_height = buf_height;
        self.front_buffer = OptimizedBuffer::new(buf_width, buf_height);
        let total = (buf_width as usize).saturating_mul(buf_height as usize);
        self.scratch_buffer = Vec::with_capacity(total.saturating_mul(20).min(256 * 1024));
        self.cached_diff = BufferDiff::with_capacity(total / 8);
        self.force_redraw = true;
    }

    fn trim_scratch_buffers(&mut self) {
        const MAX_SCRATCH: usize = 256 * 1024;
        if self.scratch_buffer.capacity() > MAX_SCRATCH {
            self.scratch_buffer.clear();
            self.scratch_buffer.shrink_to(MAX_SCRATCH);
        }
        if self.stage_buffer.capacity() > MAX_SCRATCH {
            self.stage_buffer.clear();
            self.stage_buffer.shrink_to(MAX_SCRATCH);
        }
    }
}

fn render_thread_inner(
    rx: Receiver<RenderCommand>,
    tx: SyncSender<RenderReply>,
    config: WorkerConfig,
) {
    let Some(mut state) = start_worker(config, &tx) else {
        return;
    };

    // Message loop
    loop {
        if let Ok(command) = rx.recv() {
            if !state.handle_command(&tx, command) {
                break;
            }
        } else {
            state.restore_after_channel_close();
            break;
        }
    }
}

/// Run one terminal lifecycle request against the render thread's terminal.
///
/// The raw-mode guard and the settings the restore handlers save are owned by
/// this terminal, so the work has to happen here rather than on the main
/// thread, which has no terminal of its own.
pub fn arm_terminal<W: Write>(terminal: &mut Terminal<W>, request: TerminalArm) -> io::Result<()> {
    match request {
        TerminalArm::RawMode => terminal.enter_raw_mode(),
        TerminalArm::AutoRestore(enabled) => {
            terminal.set_auto_restore(enabled);
            Ok(())
        }
        TerminalArm::SuspendHandler => terminal.install_suspend_handler(),
        TerminalArm::RemoveSuspendHandler => {
            terminal.remove_suspend_handler();
            Ok(())
        }
        TerminalArm::TerminateHandler => terminal.install_terminate_handler(),
        TerminalArm::RemoveTerminateHandler => {
            terminal.remove_terminate_handler();
            Ok(())
        }
        TerminalArm::PanicHook => terminal.install_panic_hook(),
        TerminalArm::Suspend => terminal.suspend(),
        TerminalArm::Resume => terminal.resume(),
    }
}

fn send_pending_capability_probe<W: Write>(
    terminal: &mut Terminal<W>,
    capability_probe_pending: &mut bool,
) -> io::Result<()> {
    if *capability_probe_pending {
        terminal.query_capabilities()?;
        *capability_probe_pending = false;
    }
    Ok(())
}

fn send_pending_capability_probe_if_raw<W: Write>(
    terminal: &mut Terminal<W>,
    capability_probe_pending: &mut bool,
) -> io::Result<()> {
    if *capability_probe_pending && stdin_is_non_canonical() {
        send_pending_capability_probe(terminal, capability_probe_pending)?;
    }
    Ok(())
}

/// Take probe replies out of an input chunk and return the application bytes.
///
/// `release_pending` is set when the caller's read timed out, so bytes held
/// mid-sequence (a lone `ESC`) are handed back instead of waiting for a
/// terminator that is not coming. The caller sends no new bytes in that case,
/// so the released bytes stay in stream order.
pub fn filter_terminal_input<W: Write>(
    terminal: &mut Terminal<W>,
    bytes: &[u8],
    release_pending: bool,
) -> ScannedInput {
    let mut scanned = terminal.scan_capability_input(bytes);
    if release_pending {
        scanned.passthrough.extend(terminal.take_pending_input());
    }
    scanned
}
