//! Per-terminal OSC 7577 Program Resume Protocol state (upstream PRs #2266,
//! #2267, #2283).

use super::Terminal;
use crate::ansi::{ProgramResume, program_resume_clear, program_resume_report};
use std::fmt;
use std::io::{self, Write};
use std::time::{SystemTime, UNIX_EPOCH};

/// Per-terminal program resume state kept across suspend/resume cycles.
#[derive(Clone, Default)]
pub struct ProgramResumeOutput {
    token: Option<String>,
    report: Option<(Vec<String>, String)>,
}

impl fmt::Debug for ProgramResumeOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProgramResumeOutput")
            .field("has_token", &self.token.is_some())
            .field("has_report", &self.report.is_some())
            .finish()
    }
}

fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

impl<W: Write> Terminal<W> {
    /// Store the terminal's `OSC7577_TOKEN` for subsequent OSC 7577 reports.
    ///
    /// Empty tokens are ignored.
    pub fn set_program_resume_token(&mut self, token: impl Into<String>) {
        let token = token.into();
        if !token.is_empty() {
            self.resume.token = Some(token);
        }
    }

    /// Report an OSC 7577 resume command with the current process ID and Unix
    /// timestamp.
    ///
    /// Returns `Ok(false)` when no token has been registered. If the report
    /// violates OSC 7577 validation, clears the terminal's stored record and
    /// any kept report before returning [`io::ErrorKind::InvalidInput`].
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] on protocol validation errors or
    /// propagates writer I/O failures.
    pub fn set_program_resume(&mut self, argv: &[&str], cwd: Option<&str>) -> io::Result<bool> {
        self.set_program_resume_at(argv, cwd, std::process::id(), current_unix_seconds())
    }

    /// Report an OSC 7577 resume command with explicit `pid` and Unix `time`.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] on protocol validation errors or
    /// propagates writer I/O failures.
    pub fn set_program_resume_at(
        &mut self,
        argv: &[&str],
        cwd: Option<&str>,
        pid: u32,
        time: u64,
    ) -> io::Result<bool> {
        let Some(token) = self.resume.token.as_deref() else {
            return Ok(false);
        };
        let cwd_str = cwd.unwrap_or_default();
        let report = ProgramResume {
            token,
            pid,
            time,
            argv,
            cwd: cwd_str,
            clear: false,
        };
        match program_resume_report(&report) {
            Ok(sequence) => {
                self.writer.write_all(sequence.as_bytes())?;
                self.writer.flush()?;
                self.resume.report = Some((
                    argv.iter().map(|&element| element.to_owned()).collect(),
                    cwd_str.to_owned(),
                ));
                Ok(true)
            }
            Err(validation_error) => {
                if let Err(clear_error) = self.clear_program_resume_at(pid, time) {
                    tracing::debug!(
                        %clear_error,
                        "failed to emit OSC 7577 clear after invalid program resume report"
                    );
                }
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    validation_error,
                ))
            }
        }
    }

    /// Clear the terminal's stored OSC 7577 resume record and forget any kept
    /// report.
    ///
    /// Never called automatically during cleanup or drop so the terminal's
    /// resume record survives signals, Ctrl-C, and unexpected exits.
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn clear_program_resume(&mut self) -> io::Result<bool> {
        self.clear_program_resume_at(std::process::id(), current_unix_seconds())
    }

    /// Clear the terminal's stored OSC 7577 resume record with explicit `pid`
    /// and Unix `time`.
    ///
    /// # Errors
    ///
    /// Propagates writer I/O failures.
    pub fn clear_program_resume_at(&mut self, pid: u32, time: u64) -> io::Result<bool> {
        self.resume.report = None;
        let Some(token) = self.resume.token.as_deref() else {
            return Ok(false);
        };
        let sequence = program_resume_clear(token, pid, time)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidInput, err))?;
        self.writer.write_all(sequence.as_bytes())?;
        self.writer.flush()?;
        Ok(true)
    }

    /// Re-emit the kept OSC 7577 report with a fresh timestamp when the
    /// terminal becomes active again after suspend/resume.
    #[cfg(unix)]
    pub(super) fn resend_program_resume(&mut self) -> io::Result<()> {
        let Some(token) = self.resume.token.as_deref() else {
            return Ok(());
        };
        let Some((argv, cwd)) = self.resume.report.as_ref() else {
            return Ok(());
        };
        let argv_refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let report = ProgramResume {
            token,
            pid: std::process::id(),
            time: current_unix_seconds(),
            argv: &argv_refs,
            cwd: cwd.as_str(),
            clear: false,
        };
        if let Ok(sequence) = program_resume_report(&report) {
            self.writer.write_all(sequence.as_bytes())?;
            self.writer.flush()?;
        }
        Ok(())
    }
}
