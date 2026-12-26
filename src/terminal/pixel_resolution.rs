//! The terminal's text-area size in pixels, read from the replies to
//! `CSI 14 t` with upstream's rules.
//!
//! Upstream parity: the `resolution` getter of `CliRenderer` and its
//! `processResize` (`@opentui/core`). A reply
//! counts only while a query waits for it, and the first reply wins; a reply
//! of 0 by 0 pixels is stored. A resize to a new size clears the value and
//! asks again. A resize while a query waits, or while the terminal is
//! suspended, owes a new query: the reply to the old query is then dropped
//! and the new query sent, or the query goes out on resume.
//!
//! The bounded probe profile, `TerminalProfile`, reads the
//! same replies with its own fail-closed rules, which image placement uses.
//! This reading decides first whether a reply is stale; a stale reply never
//! reaches the profile, so the profile never takes the old size over a new
//! grid.

/// Upstream's reading of the pixel-size replies, kept by
/// `Terminal` next to the probe profile.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelResolutionReading {
    /// The stored reply: width, then height, in pixels.
    value: Option<(u32, u32)>,
    /// A `CSI 14 t` query went out and its reply has not arrived.
    waiting: bool,
    /// A resize made the waiting query stale, or came while suspended, so a
    /// new query is owed.
    owed: bool,
}

impl PixelResolutionReading {
    /// The stored reply, width then height in pixels.
    pub(crate) const fn value(self) -> Option<(u32, u32)> {
        self.value
    }

    /// Record that a `CSI 14 t` query went out.
    pub(crate) const fn query_sent(&mut self) {
        self.waiting = true;
    }

    /// Whether a `CSI 14 t` query waits for its reply.
    pub(crate) const fn waiting(self) -> bool {
        self.waiting
    }

    /// Read a pixel-size reply. Returns true when the reply answered a stale
    /// query: it is dropped, and the caller sends a new query now.
    pub(crate) fn reply(&mut self, width: u16, height: u16) -> bool {
        if !self.waiting {
            return false;
        }
        if self.owed {
            self.owed = false;
            return true;
        }
        self.value = Some((u32::from(width), u32::from(height)));
        self.waiting = false;
        false
    }

    /// Read a resize to a new size. Returns true when the caller sends a new
    /// query now; while a query waits or the terminal is `suspended`, the
    /// query is owed instead.
    pub(crate) const fn resized(&mut self, suspended: bool) -> bool {
        self.value = None;
        if suspended || self.waiting {
            self.owed = true;
            false
        } else {
            true
        }
    }

    /// Read a resume. Returns true when a query is owed and none waits, so
    /// the caller sends it now.
    pub(crate) const fn resumed(&mut self) -> bool {
        if self.owed && !self.waiting {
            self.owed = false;
            true
        } else {
            false
        }
    }
}
