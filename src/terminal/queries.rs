//! Terminal capability query response parsing.
//!
//! Parses responses from terminal capability queries:
//! - DA1 (Primary Device Attributes): `ESC[c`
//! - DA2 (Secondary Device Attributes): `ESC[>c`
//! - XTVERSION: `ESC[>0q`
//! - Pixel resolution: `ESC[14t`
//! - Kitty keyboard protocol: `ESC[?u`
//! - XTSMGRAPHICS graphics limits: `ESC[?1;1S` and `ESC[?2;1S`
//! - Cursor position: `ESC[row;columnR`
//! - XTGETTCAP `Ms`: `ESC P 1+r4d73=... ST`
//! - Program Status Protocol: `ESC ] 7501 ; ? ST`

use std::time::Duration;

/// Maximum length of a terminal reply, in bytes.
///
/// One limit serves both [`TerminalResponse::parse`] and the bytes
/// [`ResponseScanner`] will hold while waiting for a terminator. The two must
/// agree. They did not: the scanner gave up at 4 KB while the parser accepted
/// 64 KB, so a reply between those sizes was released to the application as
/// keystrokes instead of being recognized — the leak this module exists to
/// prevent, at a different length.
///
/// 64 KB is the limit the input parser applies to a DCS string
/// (`input::parser::MAX_DCS_LENGTH`), and it is the one to keep. The smaller
/// limit was arbitrary and cut real replies short: an OSC 52 clipboard report
/// carries a base64 copy of the selection and routinely runs past 4 KB.
const MAX_RESPONSE_LENGTH: usize = 64 * 1024;

/// Minimum gap between capability re-queries.
///
/// Upstream parity: anomalyco/opentui PR #1228 (`FOLLOW_UP_COOLDOWN_MS`).
/// A terminal that answers a query by emitting the very notification that
/// triggered it would otherwise drive an unbounded query loop.
pub const REQUERY_COOLDOWN: Duration = Duration::from_secs(5);

/// Query sequence constants for terminal capability detection.
pub mod query_constants;

mod probe;
mod response;
mod scanner;
mod state;

pub use probe::{ProbeTarget, all_queries};
pub use response::TerminalResponse;
pub use scanner::{ResponseScanner, ScannedInput};
pub use state::CapabilityQueryState;

#[cfg(test)]
mod tests;
