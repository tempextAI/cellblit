//! Bracketed paste in the stdin parser (`stdin-parser.ts` in `src/lib/` of
//! `anomalyco/opentui`, core): the paste collector, `consumePasteBytes`,
//! `pushPasteBytes` and the byte search, plus the paste cap (Rust only).

use std::borrow::Cow;

use super::paste_helpers::MAX_PASTE_BUFFER_SIZE;
use super::stdin_parser::StdinParser;
use super::stdin_types::StdinEvent;

/// The bracketed paste start marker, `ESC [ 200 ~`.
pub(super) const PASTE_START: &[u8] = b"\x1b[200~";

/// The bracketed paste end marker, `ESC [ 201 ~`.
const PASTE_END: &[u8] = b"\x1b[201~";

/// The paste being read: upstream `PasteCollector`.
///
/// The body goes here, not into the pending bytes, so a large paste does not
/// grow the scanner's buffer. `tail` holds the last bytes, which may be the
/// start of an end marker split over pushes.
#[derive(Debug, Default)]
pub(super) struct PasteCollector {
    tail: Vec<u8>,
    body: Vec<u8>,
    /// Set when the body passed [`MAX_PASTE_BUFFER_SIZE`]; the rest of the
    /// paste up to the end marker is dropped.
    overflowed: bool,
}

impl PasteCollector {
    /// Adds `bytes` to the body: upstream `pushPasteBytes`, with the cap of
    /// [`MAX_PASTE_BUFFER_SIZE`] bytes (Rust only). `held` counts the body
    /// bytes kept back in the tail, which also count toward the cap.
    ///
    /// Returns true on the call that passes the cap. That call frees the
    /// body; later calls drop their bytes.
    fn push_bytes(&mut self, bytes: &[u8], held: usize) -> bool {
        if self.overflowed {
            return false;
        }
        if self.body.len() + bytes.len() + held > MAX_PASTE_BUFFER_SIZE {
            self.overflowed = true;
            self.body = Vec::new();
            return true;
        }
        self.body.extend_from_slice(bytes);
        false
    }
}

/// Length of the longest end of `bytes` that is the start of an end marker,
/// so may still become one.
fn partial_end_marker_len(bytes: &[u8]) -> usize {
    (1..PASTE_END.len())
        .rev()
        .find(|&n| {
            PASTE_END
                .get(..n)
                .is_some_and(|start| bytes.ends_with(start))
        })
        .unwrap_or(0)
}

/// Index of the first `needle` in `haystack`: upstream `indexOfBytes`.
pub(super) fn index_of_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// `bytes` without its first `n` bytes.
pub(super) fn skip_front(bytes: Cow<'_, [u8]>, n: usize) -> Cow<'_, [u8]> {
    match bytes {
        Cow::Borrowed(bytes) => Cow::Borrowed(bytes.get(n..).unwrap_or_default()),
        Cow::Owned(mut bytes) => {
            bytes.drain(..n.min(bytes.len()));
            Cow::Owned(bytes)
        }
    }
}

impl StdinParser {
    /// Reads `chunk` as paste body up to the end marker: upstream
    /// `consumePasteBytes`. Returns how many bytes of `chunk` it took.
    ///
    /// At the end marker it queues the paste and leaves paste mode; the
    /// bytes of `chunk` after the marker are input again. Without the marker
    /// it takes all of `chunk` and holds back the last five bytes, so a
    /// marker split over pushes is still found.
    ///
    /// The push whose bytes take the body past [`MAX_PASTE_BUFFER_SIZE`]
    /// queues [`StdinEvent::PasteOverflow`] once; the paste then ends at its
    /// end marker without a [`StdinEvent::Paste`].
    pub(super) fn consume_paste_bytes(&mut self, chunk: &[u8]) -> usize {
        let Some(mut paste) = self.paste.take() else {
            return 0;
        };
        let mut combined = std::mem::take(&mut paste.tail);
        let tail_len = combined.len();
        combined.extend_from_slice(chunk);

        if let Some(end) = index_of_bytes(&combined, PASTE_END) {
            if paste.push_bytes(combined.get(..end).unwrap_or_default(), 0) {
                self.events.push_back(StdinEvent::PasteOverflow);
            } else if !paste.overflowed {
                self.events.push_back(StdinEvent::Paste {
                    bytes: paste.body,
                    metadata: None,
                });
            }
            // The tail is shorter than the marker, so the marker ends inside
            // `chunk`.
            let after = end + PASTE_END.len();
            debug_assert!(after > tail_len, "the end marker ends in the tail");
            return after.saturating_sub(tail_len);
        }

        let keep = (PASTE_END.len() - 1).min(combined.len());
        let stable = combined.len() - keep;
        // Tail bytes before a possible start of the end marker are body.
        let held = keep - partial_end_marker_len(&combined).min(keep);
        if paste.push_bytes(combined.get(..stable).unwrap_or_default(), held) {
            self.events.push_back(StdinEvent::PasteOverflow);
        }
        paste.tail = combined.split_off(stable);
        self.paste = Some(paste);
        chunk.len()
    }
}

#[cfg(test)]
#[path = "stdin_parser_bounds_tests.rs"]
mod tests;
