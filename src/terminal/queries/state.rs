use super::{REQUERY_COOLDOWN, ResponseScanner, ScannedInput};
use std::time::{Duration, Instant};

/// Capability query lifecycle: what was asked, what came back, and when a
/// re-query is allowed.
///
/// Upstream evidence: #1034 (replies must never leak), PR #1213 (a reply that
/// arrives after the query window must still be honored), PR #1228 (bound the
/// re-query with a cooldown so a terminal that answers with a notification
/// cannot drive a query loop).
#[derive(Clone, Debug)]
pub struct CapabilityQueryState {
    scanner: ResponseScanner,
    last_query: Option<Instant>,
    cooldown: Duration,
    cursor_reports_remaining: u8,
    cursor_report_deadline: Option<Instant>,
}

impl Default for CapabilityQueryState {
    fn default() -> Self {
        Self {
            scanner: ResponseScanner::new(),
            last_query: None,
            cooldown: REQUERY_COOLDOWN,
            cursor_reports_remaining: 0,
            cursor_report_deadline: None,
        }
    }
}

impl CapabilityQueryState {
    /// Create a lifecycle with the default cooldown.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Note that queries were just sent.
    pub fn record_query(&mut self) {
        self.record_query_at(Instant::now());
    }

    pub(super) fn record_query_at(&mut self, now: Instant) {
        self.last_query = Some(now);
    }

    /// Arm a bounded number of cursor-position reports for the startup probe.
    pub(crate) fn expect_cursor_reports(&mut self, count: u8, deadline: Instant) {
        self.cursor_reports_remaining = count;
        self.cursor_report_deadline = (count > 0).then_some(deadline);
    }

    /// Whether a re-query is allowed yet.
    ///
    /// The first query is always allowed; later ones wait out the cooldown.
    #[must_use]
    pub fn may_query(&self) -> bool {
        self.may_query_at(Instant::now())
    }

    pub(super) fn may_query_at(&self, now: Instant) -> bool {
        self.last_query
            .is_none_or(|last| now.duration_since(last) >= self.cooldown)
    }

    /// Consume probe replies from an input chunk and return the rest.
    ///
    /// Replies are accepted no matter how long ago the query went out: a
    /// terminal that answers OSC 11 a second late still gets its answer
    /// honored (PR #1213).
    pub fn feed(&mut self, bytes: &[u8]) -> ScannedInput {
        self.feed_at(bytes, Instant::now())
    }

    fn feed_at(&mut self, bytes: &[u8], now: Instant) -> ScannedInput {
        if self
            .cursor_report_deadline
            .is_some_and(|deadline| now >= deadline)
        {
            self.cursor_reports_remaining = 0;
            self.cursor_report_deadline = None;
        }
        let scanned = self
            .scanner
            .feed_with_cursor_reports(bytes, &mut self.cursor_reports_remaining);
        if self.cursor_reports_remaining == 0 {
            self.cursor_report_deadline = None;
        }
        scanned
    }

    /// Hand back bytes held mid-sequence (call on read timeout).
    pub fn take_pending(&mut self) -> Vec<u8> {
        self.scanner.take_pending()
    }
}
