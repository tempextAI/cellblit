//! Worker startup: terminal creation, startup options, and initial state.

use super::{WorkerState, restore_if_managed};
use crate::buffer::OptimizedBuffer;
use crate::renderer::threaded::commands::WorkerConfig;
use crate::renderer::threaded::{RenderReply, bound_dims};
use crate::renderer::{BufferDiff, RendererOptions, SplitFooter};
use crate::terminal::{ConsoleWriter, Terminal, is_tty, stdin_is_non_canonical};
use std::io::{self, Stdout, Write};
use std::sync::mpsc::SyncSender;
use std::time::Instant;

fn create_terminal(writer: Option<Box<dyn Write + Send>>) -> Terminal<ConsoleWriter<Stdout>> {
    Terminal::new(writer.map_or_else(ConsoleWriter::stdout, ConsoleWriter::from_boxed_writer))
}

fn apply_startup_options(
    terminal: &mut Terminal<ConsoleWriter<Stdout>>,
    options: RendererOptions,
    custom_writer: bool,
) -> io::Result<bool> {
    if options.use_alt_screen {
        terminal.enter_alt_screen()?;
    }
    if options.hide_cursor {
        terminal.hide_cursor()?;
    }
    if options.enable_mouse {
        terminal.enable_mouse()?;
    }
    let capability_probe_pending = !custom_writer
        && options.query_capabilities
        && is_tty(&io::stdin())
        && !stdin_is_non_canonical();
    if options.query_capabilities && !capability_probe_pending {
        terminal.query_capabilities()?;
    }
    if options.query_capabilities {
        crate::unicode::apply_detected_width_method(terminal.capabilities().width_method);
    }
    Ok(capability_probe_pending)
}

pub(super) fn start_worker(
    config: WorkerConfig,
    tx: &SyncSender<RenderReply>,
) -> Option<WorkerState> {
    let WorkerConfig {
        width,
        height,
        options,
        managed,
        split_footer_height,
        writer,
    } = config;
    let options = if split_footer_height.is_some() {
        RendererOptions {
            use_alt_screen: false,
            ..options
        }
    } else {
        options
    };
    let custom_writer = writer.is_some();
    // Initialize terminal. An unmanaged renderer's terminal writes no restore
    // sequence when it drops; `restore_if_managed` and the resize clear read
    // the same flag, so it is the one record of that choice.
    let mut terminal = create_terminal(writer);
    terminal.set_custom_writer(custom_writer);
    terminal.set_restore_on_drop(managed);

    // Apply options before acknowledging construction. A partly configured
    // terminal must be restored here because no renderer handle exists yet to
    // perform cleanup for the caller.
    let capability_probe_pending =
        match apply_startup_options(&mut terminal, options, custom_writer) {
            Ok(pending) => pending,
            Err(error) => {
                let mut no_split = None;
                let mut empty_scratch = Vec::new();
                let error =
                    match restore_if_managed(&mut terminal, &mut no_split, &mut empty_scratch) {
                        Ok(()) => error,
                        Err(cleanup_error) => {
                            let kind = error.kind();
                            io::Error::new(
                                kind,
                                format!("{error}; terminal cleanup failed: {cleanup_error}"),
                            )
                        }
                    };
                if tx.send(RenderReply::StartupComplete(Err(error))).is_err() {
                    tracing::debug!("startup error reply dropped: the caller is gone");
                }
                return None;
            }
        };

    // Initialize front buffer. The caller already bounded these dimensions;
    // bound them again because the reservations below multiply the cell count
    // by 20, and that multiplier must never see a raw dimension product.
    let (terminal_width, terminal_height) = bound_dims(width, height);
    let (split, buf_width, buf_height) = split_footer_height.map_or_else(
        || (None, terminal_width, terminal_height),
        |footer_height| {
            terminal.set_scroll_region_in_use(true);
            let mut split_footer = SplitFooter::new(footer_height, terminal_width, terminal_height);
            if options.query_capabilities && !capability_probe_pending {
                split_footer.wait_for_seed(Instant::now());
            }
            let (bw, bh) = bound_dims(terminal_width, split_footer.height());
            (Some(split_footer), bw, bh)
        },
    );
    // Record the cell grid on the profile (initial assignment; a fresh
    // pixel-size reply from the active probe will fill in pixel dims).
    terminal.profile_set_text_cell_geometry(
        terminal_width.try_into().unwrap_or(u16::MAX),
        terminal_height.try_into().unwrap_or(u16::MAX),
    );
    let initial_cells = (buf_width as usize).saturating_mul(buf_height as usize);
    let mut state = WorkerState {
        terminal,
        options,
        custom_writer,
        capability_probe_pending,
        front_buffer: OptimizedBuffer::new(buf_width, buf_height),
        force_redraw: true,
        sync_output_override: None,
        remote_override: None,
        scratch_buffer: Vec::with_capacity(initial_cells.saturating_mul(20).min(256 * 1024)),
        stage_buffer: Vec::new(),
        cached_diff: BufferDiff::with_capacity(initial_cells / 8),
        current_width: buf_width,
        current_height: buf_height,
        split,
        held_sideband: None,
        deferred_write_error: None,
    };

    // The constructor waits for this acknowledgement, so it cannot return a
    // usable handle before terminal setup and worker initialization succeed.
    if tx.send(RenderReply::StartupComplete(Ok(()))).is_err() {
        if let Err(error) = restore_if_managed(
            &mut state.terminal,
            &mut state.split,
            &mut state.scratch_buffer,
        ) {
            tracing::error!(
                %error,
                "render thread terminal restore failed after startup receiver closed"
            );
        }
        return None;
    }

    Some(state)
}
