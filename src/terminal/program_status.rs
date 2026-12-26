//! Program status output: which form a terminal gets, sent only on change,
//! at most ten reports a second per record.
//!
//! The byte builders live in [`crate::ansi::status`]. This module holds the
//! per-terminal state that decides what to write and when.

use super::{Terminal, suspend};
use crate::ansi::notify::{
    notify_support, write_notify_osc9, write_notify_osc99, write_notify_osc777,
};
use crate::ansi::status::{
    ProgramState, ProgressOsc94, StatusId, StatusReport, osc94_for_report, program_status_clear,
    program_status_report, progress_osc94,
};
use std::io::{self, Write};
use std::time::{Duration, Instant};

/// Shortest gap between two reports for one record: ten a second.
pub const STATUS_MIN_INTERVAL: Duration = Duration::from_millis(100);

/// Most records one terminal tracks. Past it, the record written least
/// recently with nothing pending is forgotten; a later report for it is sent
/// as a change.
pub const STATUS_MAX_RECORDS: usize = 16;

/// What was last written for one record.
#[derive(Clone, Debug)]
struct SentRecord {
    id: Option<StatusId>,
    /// The last report written for this record.
    sent: StatusReport,
    /// When it was written.
    at: Instant,
    /// A newer report held back by the rate limit. A later one replaces it.
    pending: Option<StatusReport>,
    /// `sent` went out in a form the terminal no longer gets, so an equal
    /// report is still a change.
    stale: bool,
}

/// The OSC 7501 bytes a signal or panic exit writes, chosen ahead of time
/// because a signal handler cannot look at the records.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum StatusExitReport {
    /// Nothing to write: no live record, or a live child record beside a
    /// final root record, which only a clear by id could remove.
    #[default]
    None,
    /// `state=clear` with no id: every record is live, none is final.
    ClearAll,
    /// `state=idle` for the root: the root is live and a `done` or `error`
    /// record must stay, as [`Terminal::cleanup`] keeps it.
    RootIdle,
}

/// What a signal or panic exit writes for program status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct StatusExit {
    /// An OSC 9;4 mark other than "removed" is on the terminal.
    pub(super) osc94_mark: bool,
    /// The OSC 7501 bytes to write.
    pub(super) report: StatusExitReport,
}

/// Per-terminal program status state.
#[derive(Clone, Debug, Default)]
pub struct StatusOutput {
    records: Vec<SentRecord>,
    /// The last OSC 9;4 state written, so a fallback write is skipped when
    /// the mark would not change.
    osc94: Option<ProgressOsc94>,
}

impl StatusOutput {
    fn find(&self, id: Option<&StatusId>) -> Option<usize> {
        self.records
            .iter()
            .position(|record| record.id.as_ref() == id)
    }

    /// The newest report for a record: pending if one waits, else sent.
    fn latest(&self, id: Option<&StatusId>) -> Option<&StatusReport> {
        self.find(id).map(|index| {
            let record = &self.records[index];
            record.pending.as_ref().unwrap_or(&record.sent)
        })
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.records.iter().any(|record| record.pending.is_some())
    }

    pub(crate) fn next_due(&self) -> Option<Instant> {
        self.records
            .iter()
            .filter(|record| record.pending.is_some())
            .map(|record| record.at + STATUS_MIN_INTERVAL)
            .min()
    }

    /// Queue every record to be written again at the next flush. Used when
    /// the terminal turns out to read OSC 7501 after reports already went
    /// out in the fallback form.
    pub(crate) fn resend_all(&mut self, now: Instant) {
        let due = now.checked_sub(STATUS_MIN_INTERVAL).unwrap_or(now);
        for record in &mut self.records {
            if record.pending.is_none() {
                record.pending = Some(record.sent.clone());
            }
            record.stale = true;
            record.at = record.at.min(due);
        }
    }

    fn remember(&mut self, report: &StatusReport, now: Instant) {
        if let Some(index) = self.find(report.id()) {
            let record = &mut self.records[index];
            record.sent = report.clone();
            record.at = now;
            record.pending = None;
            record.stale = false;
            return;
        }
        if self.records.len() >= STATUS_MAX_RECORDS {
            let oldest = self
                .records
                .iter()
                .enumerate()
                .filter(|(_, record)| record.pending.is_none())
                .min_by_key(|(_, record)| record.at)
                .map(|(index, _)| index);
            match oldest {
                Some(index) => {
                    self.records.remove(index);
                }
                // Every tracked record has a report waiting. Writing this one
                // now without tracking it keeps the bound and loses nothing.
                None => return,
            }
        }
        self.records.push(SentRecord {
            id: report.id().cloned(),
            sent: report.clone(),
            at: now,
            pending: None,
            stale: false,
        });
    }
}

impl<W: Write> Terminal<W> {
    /// Report what the program is doing, for this record.
    ///
    /// The form follows the terminal:
    ///
    /// - [`Capabilities::program_status`](super::Capabilities::program_status):
    ///   one OSC 7501 report, and nothing else.
    /// - Otherwise, for the root record, OSC 9;4 progress when
    ///   [`Capabilities::progress_osc94`](super::Capabilities::progress_osc94)
    ///   is set (see [`osc94_for_report`]), and a desktop notification for
    ///   `blocked` and `error` when
    ///   [`Capabilities::notifications`](super::Capabilities::notifications)
    ///   is set.
    /// - Otherwise nothing.
    ///
    /// A report equal to the last one for its record writes nothing; the
    /// terminal keeps the record. A report that comes less than 100 ms after
    /// the last write for its record is held, and a newer one replaces it.
    /// [`flush_status`](Self::flush_status) writes held reports once they
    /// are due; [`Renderer`](crate::renderer::Renderer) calls it on every
    /// frame.
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error.
    pub fn set_status(&mut self, report: &StatusReport) -> io::Result<()> {
        self.set_status_at(report, Instant::now())
    }

    fn set_status_at(&mut self, report: &StatusReport, now: Instant) -> io::Result<()> {
        if let Some(index) = self.status.find(report.id()) {
            let record = &mut self.status.records[index];
            if record.sent == *report && !record.stale {
                record.pending = None;
                return Ok(());
            }
            if now < record.at + STATUS_MIN_INTERVAL {
                record.pending = Some(report.clone());
                return Ok(());
            }
        }
        self.write_status(report)?;
        self.status.remember(report, now);
        self.publish_status_exit();
        self.writer.flush()
    }

    /// What a signal or panic exit must write so that no live status
    /// outlives the program, from what was written (held reports never
    /// reached the terminal).
    fn status_exit(&self) -> StatusExit {
        let osc94_mark = self.capabilities.progress_osc94
            && self
                .status
                .osc94
                .is_some_and(|mark| mark != ProgressOsc94::Remove);
        let report = if self.capabilities.program_status {
            let records = &self.status.records;
            let any_live = records.iter().any(|record| !record.sent.state().is_final());
            let finals = records.iter().any(|record| record.sent.state().is_final());
            let root_live = self
                .status
                .find(None)
                .is_some_and(|index| !records[index].sent.state().is_final());
            if !any_live {
                StatusExitReport::None
            } else if !finals {
                StatusExitReport::ClearAll
            } else if root_live {
                StatusExitReport::RootIdle
            } else {
                StatusExitReport::None
            }
        } else {
            StatusExitReport::None
        };
        StatusExit { osc94_mark, report }
    }

    /// Keep the signal and panic restore paths in step with the status on
    /// the terminal.
    pub(super) fn publish_status_exit(&self) {
        if self.restore_armed {
            suspend::publish_status_exit(self.status_exit());
        }
    }

    /// Remove a record and every record beneath it. `None` removes every
    /// record this program reported.
    ///
    /// Written at once, with no rate limit, and any report held for those
    /// records is dropped. Without OSC 7501, removing the root record (or
    /// all of them) removes the OSC 9;4 mark.
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error.
    pub fn clear_status(&mut self, id: Option<&StatusId>) -> io::Result<()> {
        if self.capabilities.program_status {
            self.writer.write_all(program_status_clear(id).as_bytes())?;
        } else if id.is_none() {
            self.write_osc94(ProgressOsc94::Remove)?;
        }
        match id {
            Some(id) => self.status.records.retain(|record| {
                !record
                    .id
                    .as_ref()
                    .is_some_and(|record_id| record_id.is_within(id))
            }),
            None => self.status.records.clear(),
        }
        self.publish_status_exit();
        self.writer.flush()
    }

    /// Set the root record's progress: `Some(0..=100)` or `None` for
    /// indeterminate. Values above 100 are written as 100.
    ///
    /// When the root record's newest report is `working` or `blocked`, that
    /// report is sent again with the new progress, so its `app`, `kind` and
    /// `msg` stay. Otherwise the root record becomes `working`.
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error.
    pub fn set_progress(&mut self, percent: Option<u8>) -> io::Result<()> {
        let percent = percent.map(|value| value.min(100));
        let base = self
            .status
            .latest(None)
            .filter(|report| report.state().takes_progress())
            .cloned()
            .unwrap_or_else(|| StatusReport::new(ProgramState::Working));
        let report = base
            .with_progress_value(percent)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
        self.set_status(&report)
    }

    /// Write every held report whose 100 ms gap has passed.
    ///
    /// # Errors
    ///
    /// Returns the terminal's write error.
    pub fn flush_status(&mut self) -> io::Result<()> {
        self.flush_status_at(Instant::now())
    }

    fn flush_status_at(&mut self, now: Instant) -> io::Result<()> {
        if !self.status.has_pending() {
            return Ok(());
        }
        let due: Vec<StatusReport> = self
            .status
            .records
            .iter()
            .filter(|record| now >= record.at + STATUS_MIN_INTERVAL)
            .filter_map(|record| record.pending.clone())
            .collect();
        for report in &due {
            self.write_status(report)?;
            self.status.remember(report, now);
        }
        self.publish_status_exit();
        if due.is_empty() {
            Ok(())
        } else {
            self.writer.flush()
        }
    }

    /// True while a report waits for its record's 100 ms gap.
    #[must_use]
    pub fn has_pending_status(&self) -> bool {
        self.status.has_pending()
    }

    /// When the next held report is due, for an application that sleeps
    /// between frames and wants to wake for it.
    #[must_use]
    pub fn next_status_due(&self) -> Option<Instant> {
        self.status.next_due()
    }

    /// Leave no live record behind at exit.
    ///
    /// Held reports are written first. Each child record whose last report
    /// is `idle`, `working` or `blocked` is then cleared. A live root record
    /// is cleared too, unless a `done` or `error` record remains: a `clear`
    /// without an id would remove those, so the root reports `idle` instead,
    /// which a terminal may drop at exit. `done` and `error` records stay for
    /// the user to find, as the protocol asks. The OSC 9;4 mark is removed.
    /// Called from [`cleanup`](Self::cleanup).
    pub(crate) fn finish_status(&mut self) -> io::Result<()> {
        let now = Instant::now();
        let held: Vec<StatusReport> = self
            .status
            .records
            .iter()
            .filter_map(|record| record.pending.clone())
            .collect();
        for report in &held {
            self.write_status(report)?;
            self.status.remember(report, now);
        }
        let live_children: Vec<StatusId> = self
            .status
            .records
            .iter()
            .filter(|record| !record.sent.state().is_final())
            .filter_map(|record| record.id.clone())
            .collect();
        for id in &live_children {
            if self.status.find(Some(id)).is_some() {
                self.clear_status(Some(id))?;
            }
        }
        let root_live = self
            .status
            .latest(None)
            .is_some_and(|report| !report.state().is_final());
        if root_live {
            let finals_remain = self
                .status
                .records
                .iter()
                .any(|record| record.sent.state().is_final());
            if finals_remain {
                let idle = StatusReport::new(ProgramState::Idle);
                self.write_status(&idle)?;
            } else {
                self.clear_status(None)?;
            }
        }
        if self.status.osc94.is_some() {
            self.write_osc94(ProgressOsc94::Remove)?;
        }
        // The OSC 9;4 mark stays recorded, so a second cleanup writes nothing.
        self.status.records.clear();
        self.publish_status_exit();
        Ok(())
    }

    fn write_status(&mut self, report: &StatusReport) -> io::Result<()> {
        if self.capabilities.program_status {
            return self
                .writer
                .write_all(program_status_report(report).as_bytes());
        }
        if report.id().is_none() {
            self.write_osc94(osc94_for_report(report))?;
        }
        // One notification per entry into `blocked` or `error`, compared
        // with what was last written for the record, not with a held report.
        let previous = self
            .status
            .find(report.id())
            .map(|index| self.status.records[index].sent.state());
        let alert = matches!(report.state(), ProgramState::Blocked | ProgramState::Error);
        if alert && previous != Some(report.state()) {
            let fallback = if report.state() == ProgramState::Blocked {
                "Waiting for you"
            } else {
                "Failed"
            };
            let title = report
                .title()
                .or_else(|| report.app())
                .unwrap_or(fallback)
                .to_owned();
            match report.msg() {
                Some(body) if !body.is_empty() => self.notify_with_title(&title, body)?,
                _ => self.notify_with_title("", &title)?,
            }
        }
        Ok(())
    }

    fn write_osc94(&mut self, mark: ProgressOsc94) -> io::Result<()> {
        if !self.capabilities.progress_osc94 || self.status.osc94 == Some(mark) {
            return Ok(());
        }
        self.writer.write_all(progress_osc94(mark).as_bytes())?;
        self.status.osc94 = Some(mark);
        Ok(())
    }

    /// The notification forms [`notify`](Self::notify) picks from, without
    /// the flush.
    pub(crate) fn notify_with_title(&mut self, title: &str, body: &str) -> io::Result<()> {
        let support = notify_support(&self.capabilities);
        if !support.is_supported() {
            return Ok(());
        }
        // GNU screen forwards only the low byte of non-ASCII code points
        // (e.g. U+4E07 becomes BEL 0x07), terminates its DCS at the first ST,
        // and caps each DCS payload at 252 bytes (upstream PR #2021).
        if self.capabilities.screen && !self.capabilities.tmux {
            let sanitize_ascii = |text: &str, replace_semicolon: bool| -> String {
                text.chars()
                    .map(|ch| {
                        if ch.is_control() || !ch.is_ascii() || (replace_semicolon && ch == ';') {
                            ' '
                        } else {
                            ch
                        }
                    })
                    .collect()
            };
            let sequence = if title.is_empty() {
                let body = sanitize_ascii(body, false);
                if body.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                    format!("\x1b]9; {body}\x07")
                } else {
                    format!("\x1b]9;{body}\x07")
                }
            } else {
                let title = sanitize_ascii(title, true);
                let body = sanitize_ascii(body, true);
                format!("\x1b]777;notify;{title};{body}\x07")
            };
            return super::clipboard::write_passthrough(
                &mut self.writer,
                sequence.as_bytes(),
                false,
                true,
            );
        }
        if self.capabilities.kitty && !self.capabilities.tmux {
            write_notify_osc99(&mut self.writer, support, title, body)
        } else if title.is_empty() {
            write_notify_osc9(&mut self.writer, support, body)
        } else {
            write_notify_osc777(&mut self.writer, support, title, body)
        }
    }
}
