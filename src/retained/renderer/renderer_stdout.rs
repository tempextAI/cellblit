use super::{
    CliRenderer, ExternalOutputMode, ListenerId, ScrollbackCommit, ScrollbackError,
    ScrollbackQueue, StdoutRowChunk, captured_stdout_row_bytes, dropped_lines_marker_commit,
    stdout_row_chunks_at_with_width_method, tail_column_after_commit,
    tail_column_after_stdout_line,
};

impl CliRenderer {
    /// Queue captured host stdout as scrollback appends.
    ///
    /// The text is split into rows, ANSI escape sequences are stripped
    /// (upstream PR #1902), rows are chunked to the terminal width, and queued
    /// under the captured-stdout memory bound (default 64 MiB, upstream PR
    /// #1856). One queue for both sources keeps interleaving deterministic.
    ///
    /// Use [`capture_stdout_to_scrollback_checked`](Self::capture_stdout_to_scrollback_checked)
    /// to observe backpressure (`false` from half the bound), or
    /// [`capture_stdout_bytes_to_scrollback`](Self::capture_stdout_bytes_to_scrollback)
    /// for raw byte streams that may split multi-byte UTF-8 characters across
    /// calls.
    ///
    /// # Errors
    ///
    /// The same conditions as [`write_to_scrollback`](Self::write_to_scrollback).
    pub fn capture_stdout_to_scrollback(&mut self, text: &str) -> Result<(), ScrollbackError> {
        self.capture_stdout_to_scrollback_checked(text).map(|_| ())
    }

    /// Queue captured host stdout and report whether the caller may keep writing
    /// without backpressure (GH #47 / upstream PR #1856).
    ///
    /// Returns `Ok(true)` while queued captured bytes stay strictly below half
    /// of [`captured_stdout_max_bytes`](Self::captured_stdout_max_bytes), and
    /// `Ok(false)` once queued captured bytes reach half the bound or when
    /// overflow drops older captured rows. Register [`on_stdout_drain`](Self::on_stdout_drain)
    /// to be notified when frames drain the queue back below half.
    ///
    /// # Errors
    ///
    /// The same conditions as [`write_to_scrollback`](Self::write_to_scrollback).
    pub fn capture_stdout_to_scrollback_checked(
        &mut self,
        text: &str,
    ) -> Result<bool, ScrollbackError> {
        self.check_scrollback_ready()?;
        if text.is_empty() {
            return Ok(!self.stdout_backpressure
                && self.scrollback_queue.captured_stdout_bytes() < self.stdout_max_bytes / 2);
        }

        let width_method = self.capabilities().width_method;
        let mut completed = String::new();
        for ch in text.chars() {
            match ch {
                '\r' => self.pending_stdout_row.clear(),
                '\n' => {
                    completed.push_str(&self.pending_stdout_row);
                    completed.push('\n');
                    self.pending_stdout_row.clear();
                }
                _ => self.pending_stdout_row.push(ch),
            }
        }
        let mut can_continue = if completed.is_empty() {
            true
        } else {
            let tail_column = self.queued_commits_tail_column();
            let chunks = stdout_row_chunks_at_with_width_method(
                &completed,
                self.config.width,
                tail_column,
                width_method,
            );
            self.push_captured_stdout_chunks(chunks)
        };
        // Guard against an unbounded newline-less flood in `pending_stdout_row`:
        // once it grows past half the bound, flush everything before any trailing
        // incomplete escape sequence (capped at 4 KiB) through the bounded queue.
        let pending_limit = (self.stdout_max_bytes / 2).max(4096);
        if self.pending_stdout_row.len() > pending_limit {
            let tail_start = incomplete_ansi_escape_start(&self.pending_stdout_row)
                .filter(|&pos| self.pending_stdout_row.len() - pos <= 4096);
            let flush_part = if let Some(pos) = tail_start {
                if pos == 0 {
                    String::new()
                } else {
                    let remainder = self.pending_stdout_row.split_off(pos);
                    std::mem::replace(&mut self.pending_stdout_row, remainder)
                }
            } else {
                std::mem::take(&mut self.pending_stdout_row)
            };
            if !flush_part.is_empty() {
                let tail_column = self.queued_commits_tail_column();
                let chunks = stdout_row_chunks_at_with_width_method(
                    &flush_part,
                    self.config.width,
                    tail_column,
                    width_method,
                );
                can_continue &= self.push_captured_stdout_chunks(chunks);
            }
        }

        if !can_continue
            || self.scrollback_queue.captured_stdout_bytes() >= self.stdout_max_bytes / 2
        {
            self.stdout_backpressure = true;
            Ok(false)
        } else {
            Ok(true)
        }
    }

    /// Decode a raw captured stdout byte slice with stateful UTF-8 decoding
    /// across chunk boundaries and queue it under the captured-stdout bound
    /// (GH #47 / upstream PRs #1735, #1856, #1902).
    ///
    /// Trailing incomplete multi-byte UTF-8 sequences (1–3 bytes) are held
    /// until the next write so split characters decode intact without U+FFFD,
    /// while malformed bytes map to U+FFFD and never stall subsequent output.
    /// Returns the same backpressure boolean as
    /// [`capture_stdout_to_scrollback_checked`](Self::capture_stdout_to_scrollback_checked).
    ///
    /// # Errors
    ///
    /// The same conditions as [`write_to_scrollback`](Self::write_to_scrollback).
    pub fn capture_stdout_bytes_to_scrollback(
        &mut self,
        bytes: &[u8],
    ) -> Result<bool, ScrollbackError> {
        self.check_scrollback_ready()?;
        if bytes.is_empty() {
            return Ok(!self.stdout_backpressure
                && self.scrollback_queue.captured_stdout_bytes() < self.stdout_max_bytes / 2);
        }
        let decoded = decode_streaming_utf8(&mut self.pending_stdout_utf8, bytes);
        if decoded.is_empty() {
            return Ok(!self.stdout_backpressure
                && self.scrollback_queue.captured_stdout_bytes() < self.stdout_max_bytes / 2);
        }
        self.capture_stdout_to_scrollback_checked(&decoded)
    }

    /// Maximum accounted bytes held for queued captured stdout rows
    /// (default [`DEFAULT_CAPTURED_STDOUT_MAX_BYTES`](super::DEFAULT_CAPTURED_STDOUT_MAX_BYTES) = 64 MiB).
    #[must_use]
    pub const fn captured_stdout_max_bytes(&self) -> usize {
        self.stdout_max_bytes
    }

    /// Configure the captured-stdout queue byte bound (GH #47 / upstream PR #1856).
    ///
    /// Application commits from [`write_to_scrollback`](Self::write_to_scrollback)
    /// and [`ScrollbackSurface::commit_rows`](crate::retained::ScrollbackSurface::commit_rows) are excluded from this bound.
    pub fn set_captured_stdout_max_bytes(&mut self, max_bytes: usize) {
        self.stdout_max_bytes = max_bytes.max(1);
        if self.scrollback_queue.captured_stdout_bytes() > self.stdout_max_bytes {
            let width = self.config.width.max(1);
            let width_method = self.capabilities().width_method;
            let est_marker = captured_stdout_row_bytes(24_u32.min(width));
            let mut target = (self.stdout_max_bytes / 2).saturating_sub(est_marker);
            let (mut marker_lines, mut newly_dropped_real, mut first_idx) =
                self.scrollback_queue.drop_oldest_captured_to(target);
            if marker_lines > 0 {
                let (mut marker_commit, mut marker_bytes) =
                    dropped_lines_marker_commit(marker_lines, width, width_method);
                while self
                    .scrollback_queue
                    .captured_stdout_bytes()
                    .saturating_add(marker_bytes)
                    > self.stdout_max_bytes
                {
                    let next_target = self
                        .stdout_max_bytes
                        .saturating_sub(marker_bytes)
                        .min(target.saturating_sub(1));
                    let (extra_marker, extra_real, extra_idx) =
                        self.scrollback_queue.drop_oldest_captured_to(next_target);
                    if extra_marker == 0 {
                        break;
                    }
                    target = next_target;
                    if first_idx.is_none() {
                        first_idx = extra_idx;
                    }
                    marker_lines = marker_lines.saturating_add(extra_marker);
                    newly_dropped_real = newly_dropped_real.saturating_add(extra_real);
                    let rebuilt = dropped_lines_marker_commit(marker_lines, width, width_method);
                    marker_commit = rebuilt.0;
                    marker_bytes = rebuilt.1;
                }
                self.stdout_dropped_lines =
                    self.stdout_dropped_lines.saturating_add(newly_dropped_real);
                if self
                    .scrollback_queue
                    .captured_stdout_bytes()
                    .saturating_add(marker_bytes)
                    <= self.stdout_max_bytes
                {
                    let pos = first_idx.unwrap_or(self.scrollback_queue.len());
                    self.scrollback_queue.insert_dropped_marker(
                        pos,
                        marker_commit,
                        marker_bytes,
                        marker_lines,
                    );
                }
                self.queued_scrollback_tail = None;
            }
        }
        self.notify_stdout_drain_if_ready();
    }

    /// Current accounted bytes held by queued captured stdout rows.
    #[must_use]
    pub fn captured_stdout_queued_bytes(&self) -> usize {
        self.scrollback_queue.captured_stdout_bytes()
    }

    /// Cumulative number of captured stdout rows dropped due to overflow.
    #[must_use]
    pub const fn captured_stdout_dropped_lines(&self) -> u64 {
        self.stdout_dropped_lines
    }

    /// Register a callback invoked when frames drain queued captured stdout
    /// strictly below half of [`captured_stdout_max_bytes`](Self::captured_stdout_max_bytes)
    /// after backpressure was signaled (GH #47 / upstream PR #1856).
    pub fn on_stdout_drain(&mut self, listener: impl FnMut() + 'static) -> ListenerId {
        let id = ListenerId::next();
        self.stdout_drain_listeners.push((id, Box::new(listener)));
        id
    }

    /// Remove a listener registered with [`on_stdout_drain`](Self::on_stdout_drain).
    pub fn off_stdout_drain(&mut self, id: ListenerId) -> bool {
        let before = self.stdout_drain_listeners.len();
        self.stdout_drain_listeners
            .retain(|(listener_id, _)| *listener_id != id);
        self.stdout_drain_listeners.len() != before
    }

    /// Fire `on_stdout_drain` listeners once when backpressure clears.
    pub(crate) fn notify_stdout_drain_if_ready(&mut self) {
        if self.stdout_backpressure
            && self.scrollback_queue.captured_stdout_bytes() < self.stdout_max_bytes / 2
        {
            self.stdout_backpressure = false;
            for (_, listener) in &mut self.stdout_drain_listeners {
                listener();
            }
        }
    }

    /// Push pre-chunked captured stdout rows under `self.stdout_max_bytes`,
    /// cutting excess of oversized writes BEFORE painting cell buffers and
    /// coalescing dropped rows into one `[N lines dropped]` marker row.
    fn push_captured_stdout_chunks(&mut self, chunks: Vec<StdoutRowChunk>) -> bool {
        if chunks.is_empty() {
            return self.scrollback_queue.captured_stdout_bytes() < self.stdout_max_bytes / 2;
        }
        let width = self.config.width.max(1);
        let width_method = self.capabilities().width_method;
        let limit = self.stdout_max_bytes;
        let half = limit / 2;
        let incoming_bytes: usize = chunks.iter().map(StdoutRowChunk::accounted_bytes).sum();
        let queued_bytes = self.scrollback_queue.captured_stdout_bytes();
        let mut overflowed = false;

        if queued_bytes.saturating_add(incoming_bytes) > limit {
            overflowed = true;
            let est_marker_bytes = captured_stdout_row_bytes(24_u32.min(width));
            if incoming_bytes.saturating_add(est_marker_bytes) > limit {
                // Single giant write exceeds the cap on its own: drop all older
                // captured rows first, then cut excess from the front of `chunks`
                // BEFORE painting any cell buffers.
                let (mut marker_lines, newly_dropped_existing, first_idx) =
                    self.scrollback_queue.drop_oldest_captured_to(0);
                let mut kept_tail_bytes = 0_usize;
                let mut keep_start = chunks.len();
                let tail_budget = limit.saturating_sub(est_marker_bytes);
                for (idx, chunk) in chunks.iter().enumerate().rev() {
                    let row_bytes = chunk.accounted_bytes();
                    if kept_tail_bytes.saturating_add(row_bytes) > tail_budget {
                        break;
                    }
                    kept_tail_bytes = kept_tail_bytes.saturating_add(row_bytes);
                    keep_start = idx;
                }
                let mut dropped_incoming = keep_start as u64;
                marker_lines = marker_lines.saturating_add(dropped_incoming);
                let (mut marker_commit, mut marker_bytes) =
                    dropped_lines_marker_commit(marker_lines, width, width_method);
                while keep_start < chunks.len()
                    && marker_bytes.saturating_add(kept_tail_bytes) > limit
                {
                    kept_tail_bytes =
                        kept_tail_bytes.saturating_sub(chunks[keep_start].accounted_bytes());
                    keep_start += 1;
                    dropped_incoming = dropped_incoming.saturating_add(1);
                    marker_lines = marker_lines.saturating_add(1);
                    let rebuilt = dropped_lines_marker_commit(marker_lines, width, width_method);
                    marker_commit = rebuilt.0;
                    marker_bytes = rebuilt.1;
                }
                self.stdout_dropped_lines = self
                    .stdout_dropped_lines
                    .saturating_add(newly_dropped_existing)
                    .saturating_add(dropped_incoming);
                if marker_lines > 0 && marker_bytes <= limit {
                    let pos = first_idx.unwrap_or(self.scrollback_queue.len());
                    self.scrollback_queue.insert_dropped_marker(
                        pos,
                        marker_commit,
                        marker_bytes,
                        marker_lines,
                    );
                }
                for chunk in chunks.into_iter().skip(keep_start) {
                    let (commit, bytes) = chunk.paint(width, width_method);
                    self.scrollback_queue.push_captured(commit, bytes);
                }
                self.queued_scrollback_tail = None;
                self.stdout_backpressure = true;
                return false;
            }

            // Existing queue + incoming exceeds cap, while incoming alone fits:
            // drop oldest captured rows down to half (or lower if needed to fit
            // the marker + incoming within `limit`).
            let mut target = half.saturating_sub(incoming_bytes.saturating_add(est_marker_bytes));
            let (mut marker_lines, mut newly_dropped_real, mut first_idx) =
                self.scrollback_queue.drop_oldest_captured_to(target);
            let (mut marker_commit, mut marker_bytes) =
                dropped_lines_marker_commit(marker_lines.max(1), width, width_method);
            while self
                .scrollback_queue
                .captured_stdout_bytes()
                .saturating_add(marker_bytes)
                .saturating_add(incoming_bytes)
                > limit
            {
                let next_target = limit
                    .saturating_sub(incoming_bytes.saturating_add(marker_bytes))
                    .min(target.saturating_sub(1));
                let (extra_marker, extra_real, extra_idx) =
                    self.scrollback_queue.drop_oldest_captured_to(next_target);
                if extra_marker == 0 {
                    break;
                }
                target = next_target;
                if first_idx.is_none() {
                    first_idx = extra_idx;
                }
                marker_lines = marker_lines.saturating_add(extra_marker);
                newly_dropped_real = newly_dropped_real.saturating_add(extra_real);
                let rebuilt = dropped_lines_marker_commit(marker_lines, width, width_method);
                marker_commit = rebuilt.0;
                marker_bytes = rebuilt.1;
            }
            if marker_lines > 0 {
                self.stdout_dropped_lines =
                    self.stdout_dropped_lines.saturating_add(newly_dropped_real);
                let pos = first_idx.unwrap_or(self.scrollback_queue.len());
                self.scrollback_queue.insert_dropped_marker(
                    pos,
                    marker_commit,
                    marker_bytes,
                    marker_lines,
                );
            }
            self.queued_scrollback_tail = None;
        }

        let mut column = self.queued_commits_tail_column();
        for chunk in chunks {
            let (commit, bytes) = chunk.paint(width, width_method);
            column = tail_column_after_commit(&commit, column, width);
            self.scrollback_queue.push_captured(commit, bytes);
        }
        self.queued_scrollback_tail = Some((column, width));

        if overflowed || self.scrollback_queue.captured_stdout_bytes() >= half {
            self.stdout_backpressure = true;
            false
        } else {
            true
        }
    }

    /// Commit any unfinished trailing stdout line held across writes into the
    /// scrollback queue (upstream PR #2067), keeping any trailing incomplete
    /// ANSI escape sequence (up to 4 KiB) intact for the next write so split
    /// SGR/OSC sequences never leak parameter bytes across `render_frame()`.
    pub(crate) fn flush_pending_stdout_row(&mut self) {
        if self.pending_stdout_row.is_empty() {
            return;
        }
        let tail_start = incomplete_ansi_escape_start(&self.pending_stdout_row)
            .filter(|&pos| self.pending_stdout_row.len() - pos <= 4096);
        let held = if let Some(pos) = tail_start {
            if pos == 0 {
                return;
            }
            let remainder = self.pending_stdout_row.split_off(pos);
            std::mem::replace(&mut self.pending_stdout_row, remainder)
        } else {
            std::mem::take(&mut self.pending_stdout_row)
        };
        let tail_column = self.queued_commits_tail_column();
        let width_method = self.capabilities().width_method;
        let chunks = stdout_row_chunks_at_with_width_method(
            &held,
            self.config.width,
            tail_column,
            width_method,
        );
        self.push_captured_stdout_chunks(chunks);
    }

    /// Flush every byte in `pending_stdout_row` unconditionally (including
    /// stripping any dangling incomplete escape sequence) when leaving
    /// split-footer mode or resetting for replay.
    pub(crate) fn flush_pending_stdout_row_all(&mut self) {
        if self.pending_stdout_row.is_empty() {
            return;
        }
        let held = std::mem::take(&mut self.pending_stdout_row);
        let tail_column = self.queued_commits_tail_column();
        let width_method = self.capabilities().width_method;
        let chunks = stdout_row_chunks_at_with_width_method(
            &held,
            self.config.width,
            tail_column,
            width_method,
        );
        self.push_captured_stdout_chunks(chunks);
    }

    /// Flush any trailing incomplete UTF-8 bytes as U+FFFD when tearing down or
    /// switching away from split-footer capture.
    pub(crate) fn flush_pending_stdout_utf8(&mut self) {
        if !self.pending_stdout_utf8.is_empty() {
            self.pending_stdout_utf8.clear();
            self.pending_stdout_row.push('\u{FFFD}');
        }
    }

    /// Queue commits (flushing any held partial stdout row first to preserve
    /// stream order) and cache the tail column after the last of them.
    pub(crate) fn queue_scrollback_commits(
        &mut self,
        commits: impl IntoIterator<Item = ScrollbackCommit>,
    ) {
        self.flush_pending_stdout_row();
        self.push_scrollback_commits(commits);
    }

    fn push_scrollback_commits(&mut self, commits: impl IntoIterator<Item = ScrollbackCommit>) {
        let width = self.config.width.max(1);
        let mut column = self.queued_commits_tail_column();
        for commit in commits {
            column = tail_column_after_commit(&commit, column, width);
            self.scrollback_queue.push(commit);
        }
        self.queued_scrollback_tail = Some((column, width));
    }

    pub(super) fn queued_commits_tail_column(&self) -> u32 {
        let width = self.config.width.max(1);
        if !self.scrollback_queue.is_empty()
            && let Some((column, cached_width)) = self.queued_scrollback_tail
            && cached_width == width
        {
            return column;
        }
        self.scrollback_queue
            .peek()
            .fold(self.scrollback_tail_column, |tail, commit| {
                tail_column_after_commit(commit, tail, width)
            })
    }

    /// The queued scrollback commits, oldest first.
    #[must_use]
    pub const fn scrollback_queue(&self) -> &ScrollbackQueue {
        &self.scrollback_queue
    }

    /// How far into the current terminal row the last *emitted* append reached.
    #[must_use]
    pub const fn scrollback_tail_column(&self) -> u32 {
        self.scrollback_tail_column
    }

    /// The tail column that will hold once every queued commit (and any held
    /// unfinished stdout row) has been emitted.
    ///
    /// This is what a writer needs, not the emitted tail: by the time its
    /// commit reaches the terminal, everything already queued will have been
    /// written.
    #[must_use]
    pub fn pending_scrollback_tail_column(&self) -> u32 {
        let width = self.config.width.max(1);
        let queued = self.queued_commits_tail_column();
        if self.pending_stdout_row.is_empty() {
            queued
        } else {
            tail_column_after_stdout_line(
                &self.pending_stdout_row,
                queued,
                width,
                self.capabilities().width_method,
            )
        }
    }

    /// Take every queued commit, oldest first, and advance the tail column
    /// past them.
    ///
    /// Draining also invalidates the primitive renderer's damage tracking. It
    /// has to: emitting the commits scrolls the terminal, so the previous
    /// frame no longer describes what is on screen, and a diff against it
    /// would leave the footer half-painted.
    ///
    /// In split-footer mode [`render_frame`](Self::render_frame) drains the
    /// queue itself; commits taken here never reach the footer's output.
    pub fn take_scrollback_commits(&mut self) -> Vec<ScrollbackCommit> {
        self.flush_pending_stdout_row();
        let commits = self.scrollback_queue.drain();
        if commits.is_empty() {
            return commits;
        }

        let width = self.config.width.max(1);
        for commit in &commits {
            self.scrollback_tail_column =
                tail_column_after_commit(commit, self.scrollback_tail_column, width);
        }

        if let Some(ref mut renderer) = self.primitive {
            renderer.invalidate();
        }
        self.notify_stdout_drain_if_ready();

        commits
    }

    /// Discard every queued commit and forget the tail column.
    ///
    /// For a host that has reset the screen underneath the renderer and is
    /// starting its output over.
    pub fn reset_scrollback(&mut self) {
        self.scrollback_queue.clear();
        self.pending_stdout_row.clear();
        self.pending_stdout_utf8.clear();
        self.scrollback_tail_column = 0;
        self.queued_scrollback_tail = None;
        self.notify_stdout_drain_if_ready();
    }

    pub(crate) fn check_scrollback_ready(&self) -> Result<(), ScrollbackError> {
        if self.destroyed {
            return Err(ScrollbackError::Destroyed);
        }
        if self.config.external_output_mode != ExternalOutputMode::CaptureStdout {
            return Err(ScrollbackError::NotCapturingStdout);
        }
        Ok(())
    }

    /// Get terminal width.
    #[must_use]
    pub fn terminal_width(&self) -> u32 {
        self.config.width
    }

    /// Get terminal height.
    #[must_use]
    pub fn terminal_height(&self) -> u32 {
        self.config.height
    }
}

/// If `text` ends inside an unterminated ANSI escape sequence (CSI, OSC, DCS,
/// SOS, PM, APC, or nF escape), return the byte offset of its leading `ESC`.
///
/// Completed escape sequences earlier in `text` return `None`, so completed
/// SGR/OSC codes never block flushing a newline-less flood.
fn incomplete_ansi_escape_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let esc_pos = bytes.iter().rposition(|&b| b == 0x1b)?;
    let tail = &bytes[esc_pos..];
    if tail.len() == 1 {
        return Some(esc_pos);
    }
    match tail[1] {
        // CSI: ESC [ params intermediates final(0x40..=0x7E)
        b'[' => {
            if tail[2..].iter().any(|&b| (0x40..=0x7E).contains(&b)) {
                None
            } else {
                Some(esc_pos)
            }
        }
        // OSC / DCS / SOS / PM / APC: terminated by BEL (0x07), ST (ESC \), or U+009C (C2 9C).
        // Note: if ESC \ terminated the sequence, `esc_pos` points at the ST's ESC and `tail[1] == b'\\'`,
        // which hits the catch-all arm below and returns `None`!
        b']' | b'P' | b'X' | b'^' | b'_' => {
            let terminated =
                tail[2..].contains(&0x07) || tail[2..].windows(2).any(|w| w == [0xC2, 0x9C]);
            if terminated { None } else { Some(esc_pos) }
        }
        // nF sequence: ESC (0x20..=0x2F)+ final(0x30..=0x7E)
        0x20..=0x2F => {
            if tail[2..].iter().any(|&b| (0x30..=0x7E).contains(&b)) {
                None
            } else {
                Some(esc_pos)
            }
        }
        // Any 2-byte escape (including ST `ESC \`) is already complete.
        _ => None,
    }
}

/// Decode a UTF-8 byte chunk while carrying trailing incomplete multi-byte
/// sequences (1–3 bytes) in `pending` across adjacent calls (GH #47 / PR #1735).
fn decode_streaming_utf8(pending: &mut Vec<u8>, bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let combined;
    let mut slice = if pending.is_empty() {
        bytes
    } else {
        combined = {
            let mut buf = std::mem::take(pending);
            buf.extend_from_slice(bytes);
            buf
        };
        combined.as_slice()
    };
    let mut out = String::new();
    loop {
        match std::str::from_utf8(slice) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                if valid_up_to > 0
                    && let Ok(valid) = std::str::from_utf8(&slice[..valid_up_to])
                {
                    out.push_str(valid);
                }
                if let Some(invalid_len) = error.error_len() {
                    out.push('\u{FFFD}');
                    slice = &slice[valid_up_to + invalid_len..];
                } else {
                    pending.extend_from_slice(&slice[valid_up_to..]);
                    break;
                }
            }
        }
    }
    out
}
