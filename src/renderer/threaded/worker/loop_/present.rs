//! Frame presentation pipeline for the render worker thread.

use super::super::frame::{encode_diff, encode_full, encode_scrolled_diff, plan_scroll};
use super::{WorkerState, reply, seed_split_footer, send_pending_capability_probe_if_raw};
use crate::buffer::OptimizedBuffer;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::renderer::split_footer::SplitPrefixRollback;
use crate::renderer::threaded::RenderReply;
use crate::renderer::{
    DEFAULT_MAX_FRAME_BYTES, FrameSideband, SplitFooter, write_frame_output_with_stage,
};
use std::io;
use std::mem;
use std::sync::mpsc::SyncSender;
use std::time::Instant;

fn compute_bytes_written(
    wrote_frame: bool,
    synchronized: bool,
    scratch_len: usize,
    sideband: Option<&FrameSideband>,
) -> usize {
    if !wrote_frame {
        return 0;
    }
    let brackets = if synchronized {
        crate::ansi::sequences::sync::BEGIN.len() + crate::ansi::sequences::sync::END.len()
    } else {
        0
    };
    let sideband_bytes = sideband.map_or(0, FrameSideband::byte_len);
    brackets
        .saturating_add(scratch_len)
        .saturating_add(sideband_bytes)
}

pub(super) struct PresentRequest {
    pub(super) buffer: OptimizedBuffer,
    pub(super) grapheme_pool: GraphemePool,
    pub(super) link_pool: LinkPool,
    pub(super) sideband: Option<FrameSideband>,
    pub(super) scroll_optimization: bool,
    pub(super) nonblocking: bool,
}

struct PresentBuffers {
    buffer: OptimizedBuffer,
    grapheme_pool: GraphemePool,
    link_pool: LinkPool,
    sideband: Option<FrameSideband>,
}

struct EncodedFrame {
    cells_updated: usize,
    wrote_frame: bool,
}

struct FrameEncodeOutcome {
    result: io::Result<EncodedFrame>,
    front_shifted: bool,
}

struct PresentCommitContext {
    synchronized: bool,
    split_rollback: Option<SplitPrefixRollback>,
    outcome: FrameEncodeOutcome,
}

impl WorkerState {
    pub(super) fn effective_synchronized(&self) -> bool {
        self.sync_output_override.unwrap_or_else(|| {
            let caps = self.terminal.capabilities();
            if caps.tmux || caps.screen || caps.zellij {
                false
            } else if self.remote_override.unwrap_or(caps.remote) {
                caps.sync_output_confirmed
            } else {
                caps.sync_output
            }
        })
    }

    fn merge_held_sideband(&mut self, sideband: Option<FrameSideband>) -> Option<FrameSideband> {
        match (self.held_sideband.take(), sideband) {
            (Some(mut held), Some(current)) => {
                held.append(current);
                Some(held)
            }
            (Some(held), None) => Some(held),
            (None, current) => current,
        }
    }

    fn refresh_redraw_flags(&mut self) {
        // The resume flag is consumed once per frame; a resume that lands
        // mid-frame stays set for the next one, and a failed frame keeps
        // `force_redraw` (H2).
        if crate::renderer::take_resume_pending() {
            self.force_redraw = true;
        }
        // Upstream parity PR #877: a probe reply that changed capabilities
        // arrives after earlier frames were already drawn without those
        // features, and the diff will not redraw unchanged cells.
        if self.terminal.take_capabilities_changed() {
            self.force_redraw = true;
            if self.options.query_capabilities {
                crate::unicode::apply_detected_width_method(
                    self.terminal.capabilities().width_method,
                );
            }
        }
    }

    fn encode_present_frame(
        &mut self,
        buffers: &PresentBuffers,
        scroll_optimization: bool,
        total_cells: usize,
    ) -> FrameEncodeOutcome {
        if self.force_redraw
            || self
                .split
                .as_ref()
                .is_some_and(SplitFooter::next_frame_repaints)
        {
            if self.front_buffer.size() != buffers.buffer.size() {
                return FrameEncodeOutcome {
                    result: Err(io::Error::from(crate::error::Error::BufferSizeMismatch {
                        old_size: self.front_buffer.size(),
                        new_size: buffers.buffer.size(),
                    })),
                    front_shifted: false,
                };
            }
            encode_full(
                &self.terminal,
                &mut self.scratch_buffer,
                &buffers.buffer,
                &buffers.grapheme_pool,
                &buffers.link_pool,
                self.split.as_mut(),
            );
            return FrameEncodeOutcome {
                result: Ok(EncodedFrame {
                    cells_updated: total_cells,
                    wrote_frame: true,
                }),
                front_shifted: false,
            };
        }

        if let Err(error) = self
            .cached_diff
            .compute_into(&self.front_buffer, &buffers.buffer)
            .map_err(io::Error::from)
        {
            return FrameEncodeOutcome {
                result: Err(error),
                front_shifted: false,
            };
        }

        let scroll_plan = if scroll_optimization && self.split.is_none() {
            plan_scroll(
                &mut self.front_buffer,
                &buffers.buffer,
                self.cached_diff.change_count,
            )
        } else {
            None
        };
        let front_shifted = scroll_plan.is_some();
        if front_shifted
            && let Err(error) = self
                .cached_diff
                .compute_into(&self.front_buffer, &buffers.buffer)
                .map_err(io::Error::from)
        {
            return FrameEncodeOutcome {
                result: Err(error),
                front_shifted,
            };
        }

        let encoded = if self.cached_diff.should_full_redraw(total_cells) {
            encode_full(
                &self.terminal,
                &mut self.scratch_buffer,
                &buffers.buffer,
                &buffers.grapheme_pool,
                &buffers.link_pool,
                self.split.as_mut(),
            );
            EncodedFrame {
                cells_updated: total_cells,
                wrote_frame: true,
            }
        } else if let Some(plan) = scroll_plan {
            encode_scrolled_diff(
                &self.terminal,
                &mut self.scratch_buffer,
                &buffers.buffer,
                &buffers.grapheme_pool,
                &buffers.link_pool,
                &mut self.cached_diff.dirty_regions,
                plan,
            );
            EncodedFrame {
                cells_updated: self.cached_diff.change_count,
                wrote_frame: true,
            }
        } else {
            let wrote_frame = encode_diff(
                &self.terminal,
                &mut self.scratch_buffer,
                &buffers.buffer,
                &buffers.grapheme_pool,
                &buffers.link_pool,
                &self.cached_diff,
                buffers.sideband.as_ref(),
                self.split.as_mut(),
            );
            EncodedFrame {
                cells_updated: self.cached_diff.change_count,
                wrote_frame,
            }
        };

        FrameEncodeOutcome {
            result: Ok(encoded),
            front_shifted,
        }
    }

    fn write_encoded_frame(
        &mut self,
        wrote_frame: bool,
        sideband: Option<&FrameSideband>,
        synchronized: bool,
    ) -> io::Result<()> {
        send_pending_capability_probe_if_raw(
            &mut self.terminal,
            &mut self.capability_probe_pending,
        )?;
        self.terminal.flush_status()?;
        if wrote_frame {
            write_frame_output_with_stage(
                &mut self.terminal,
                &self.scratch_buffer,
                sideband,
                synchronized,
                &mut self.stage_buffer,
            )?;
        }
        Ok(())
    }

    fn commit_split_rows(&mut self) {
        if let Some(split_footer) = self.split.as_mut() {
            split_footer.commit_pending_rows();
        }
    }

    fn restore_split_prefix(&mut self, rollback: Option<SplitPrefixRollback>) {
        if let (Some(split_footer), Some(rollback)) = (self.split.as_mut(), rollback) {
            split_footer.restore_prefix_state(rollback);
        }
    }

    fn finish_nonblocking_present(
        &mut self,
        tx: &SyncSender<RenderReply>,
        mut buffers: PresentBuffers,
        ctx: PresentCommitContext,
    ) -> bool {
        let encoded = match ctx.outcome.result {
            Err(error) => {
                if ctx.outcome.front_shifted {
                    self.force_redraw = true;
                }
                self.restore_split_prefix(ctx.split_rollback);
                self.trim_scratch_buffers();
                return reply(
                    tx,
                    RenderReply::FrameComplete {
                        buffer: buffers.buffer,
                        grapheme_pool: buffers.grapheme_pool,
                        link_pool: buffers.link_pool,
                        bytes_written: 0,
                        result: Err(error),
                    },
                    "nonblocking frame encode error",
                );
            }
            Ok(encoded) => encoded,
        };

        let bytes_written = compute_bytes_written(
            encoded.wrote_frame,
            ctx.synchronized,
            self.scratch_buffer.len(),
            buffers.sideband.as_ref(),
        );
        // Swap buffers and reply before touching the terminal writer
        // so the caller can immediately render the next frame while
        // the terminal write completes on this thread.
        self.force_redraw = false;
        mem::swap(&mut self.front_buffer, &mut buffers.buffer);
        let caller_alive = reply(
            tx,
            RenderReply::FrameComplete {
                buffer: buffers.buffer,
                grapheme_pool: buffers.grapheme_pool,
                link_pool: buffers.link_pool,
                bytes_written,
                result: Ok(encoded.cells_updated),
            },
            "nonblocking frame",
        );

        let write_result = self.write_encoded_frame(
            encoded.wrote_frame,
            buffers.sideband.as_ref(),
            ctx.synchronized,
        );
        match write_result {
            Ok(()) => self.commit_split_rows(),
            Err(error) => {
                self.force_redraw = true;
                self.restore_split_prefix(ctx.split_rollback);
                if self.deferred_write_error.is_none() {
                    self.deferred_write_error = Some(error);
                }
            }
        }

        self.trim_scratch_buffers();
        caller_alive
    }

    fn finish_blocking_present(
        &mut self,
        tx: &SyncSender<RenderReply>,
        mut buffers: PresentBuffers,
        ctx: PresentCommitContext,
    ) -> bool {
        // Synchronous present: perform terminal write before replying so any
        // write error is returned by this call.
        let mut wrote_frame = false;
        let frame_result = ctx.outcome.result.and_then(|encoded| {
            wrote_frame = encoded.wrote_frame;
            self.write_encoded_frame(wrote_frame, buffers.sideband.as_ref(), ctx.synchronized)
                .map(|()| encoded.cells_updated)
        });

        let bytes_written = compute_bytes_written(
            frame_result.is_ok() && wrote_frame,
            ctx.synchronized,
            self.scratch_buffer.len(),
            buffers.sideband.as_ref(),
        );

        if frame_result.is_ok() {
            self.force_redraw = false;
            self.commit_split_rows();
            mem::swap(&mut self.front_buffer, &mut buffers.buffer);
        } else {
            if ctx.outcome.front_shifted {
                self.force_redraw = true;
            }
            self.restore_split_prefix(ctx.split_rollback);
        }

        self.trim_scratch_buffers();

        reply(
            tx,
            RenderReply::FrameComplete {
                buffer: buffers.buffer,
                grapheme_pool: buffers.grapheme_pool,
                link_pool: buffers.link_pool,
                bytes_written,
                result: frame_result,
            },
            "frame",
        )
    }

    pub(super) fn handle_present(
        &mut self,
        tx: &SyncSender<RenderReply>,
        request: PresentRequest,
    ) -> bool {
        let PresentRequest {
            buffer,
            grapheme_pool,
            mut link_pool,
            sideband,
            scroll_optimization,
            nonblocking,
        } = request;

        // Surface any deferred write error from an earlier non-blocking frame first.
        if let Some(deferred_error) = self.deferred_write_error.take() {
            return reply(
                tx,
                RenderReply::FrameComplete {
                    buffer,
                    grapheme_pool,
                    link_pool,
                    bytes_written: 0,
                    result: Err(deferred_error),
                },
                "deferred frame error",
            );
        }

        // A suspended terminal belongs to another program: write nothing and
        // hand the caller's back buffer straight back intact.
        if self.terminal.is_suspended() {
            return reply(
                tx,
                RenderReply::FrameSuspended {
                    buffer,
                    grapheme_pool,
                    link_pool,
                },
                "suspended frame",
            );
        }

        // In split-footer mode, wait briefly for a startup or resize cursor
        // report before placing the footer on screen.
        seed_split_footer(&self.terminal, self.split.as_mut());
        if self
            .split
            .as_ref()
            .is_some_and(|split_footer| split_footer.waiting_for_seed(Instant::now()))
        {
            if let Some(current) = sideband {
                self.held_sideband
                    .get_or_insert_with(FrameSideband::default)
                    .append(current);
            }
            return reply(
                tx,
                RenderReply::FrameSuspended {
                    buffer,
                    grapheme_pool,
                    link_pool,
                },
                "waiting split-footer frame",
            );
        }

        let sideband = self.merge_held_sideband(sideband);
        self.refresh_redraw_flags();

        let total_cells =
            (self.current_width as usize).saturating_mul(self.current_height as usize);
        link_pool
            .policy_mut()
            .set_enabled(self.terminal.capabilities().hyperlinks);
        let synchronized = self.effective_synchronized();
        let split_rollback = self.split.as_ref().map(SplitFooter::snapshot_prefix_state);

        let buffers = PresentBuffers {
            buffer,
            grapheme_pool,
            link_pool,
            sideband,
        };
        let outcome = loop {
            let mut outcome = self.encode_present_frame(&buffers, scroll_optimization, total_cells);
            let (Some(split), Some(state), Ok(encoded)) =
                (self.split.as_mut(), split_rollback, &outcome.result)
            else {
                break outcome;
            };
            // A split-footer frame has the same limit when only the
            // sideband changed, including after the last row drained.
            let bytes = compute_bytes_written(
                encoded.wrote_frame,
                synchronized,
                self.scratch_buffer.len(),
                buffers.sideband.as_ref(),
            );
            if bytes <= DEFAULT_MAX_FRAME_BYTES {
                break outcome;
            }
            // A rejected sideband must not consume fitting rows. Preserve
            // them for the caller's next present without that payload.
            let cells = compute_bytes_written(
                encoded.wrote_frame,
                synchronized,
                self.scratch_buffer.len(),
                None,
            );
            if cells > DEFAULT_MAX_FRAME_BYTES {
                if split.retry_smaller_batch(state) {
                    continue;
                }
                split.discard_encoded_rows();
            }
            self.terminal.bump_kitty_image_epoch();
            outcome.result = Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "split-footer frame needs {bytes} bytes; limit is {DEFAULT_MAX_FRAME_BYTES}"
                ),
            ));
            break outcome;
        };
        let ctx = PresentCommitContext {
            synchronized,
            split_rollback,
            outcome,
        };

        if nonblocking {
            self.finish_nonblocking_present(tx, buffers, ctx)
        } else {
            self.finish_blocking_present(tx, buffers, ctx)
        }
    }
}
