use super::query_constants;
use crate::ansi::sequences;

/// Get all capability query sequences as a single string.
///
/// The XTSMGRAPHICS reads are included: a terminal with no graphics extension
/// ignores them silently, and one that has them answers with the limits an
/// image encoder needs before it sizes anything.
///
/// This is the full set, the one
/// [`Terminal::query_capabilities`](crate::terminal::Terminal::query_capabilities)
/// sends outside tmux to a terminal the environment does not name as kitty.
/// Under tmux it omits the graphics and device-attribute queries, and to
/// kitty it omits the XTSMGRAPHICS reads.
#[must_use]
pub fn all_queries() -> String {
    ProbeTarget::Direct.queries()
}

/// The terminal the startup capability queries reach, as far as the
/// environment tells. It decides which queries are worth sending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProbeTarget {
    /// No multiplexer, and no terminal known to reject a query: send every
    /// query in [`all_queries`].
    Direct,
    /// kitty, as [`Capabilities::kitty`](crate::terminal::Capabilities::kitty) records
    /// it (`KITTY_WINDOW_ID` set or `TERM=xterm-kitty`), outside tmux.
    ///
    /// kitty implements no sixel, so it has no answer to the two
    /// XTSMGRAPHICS reads, and kitty 0.48.2 logs a parse error for each one.
    /// The reads are skipped; the sixel limits they would report are
    /// meaningless on a terminal that draws no sixel.
    Kitty,
    /// Inside tmux (`TMUX` set, or a `TERM` that starts with `tmux`).
    ///
    /// tmux answers the queries it implements for the pane that asked. The
    /// Kitty graphics query and the DA1 and DA2 queries are skipped, as are
    /// the XTSMGRAPHICS reads: tmux either drops them or answers for itself,
    /// so no reply can describe the terminal outside tmux, which is the one
    /// that would draw an image. Upstream parity: anomalyco/opentui 0450fadc
    /// (#1460).
    Tmux,
}

impl ProbeTarget {
    /// The capability query sequences to send to this target, in the order
    /// [`all_queries`] uses.
    ///
    /// Outside tmux the Program Status Protocol query goes first, ahead of
    /// DA1: a terminal that answers DA1 before it means "unsupported", and
    /// one that answers the query at all means "supported".
    #[must_use]
    pub fn queries(self) -> String {
        self.queries_with(true)
    }

    /// [`queries`](Self::queries), with or without the Program Status
    /// Protocol query.
    pub(crate) fn queries_with(self, program_status: bool) -> String {
        self.queries_with_options(program_status, true, false)
    }

    /// [`queries`](Self::queries) with explicit toggles for Program Status,
    /// XTGETTCAP `Ms` (skipped in GNU screen, GH #65 / #1945), and separate
    /// XTGETTCAP `RGB`/`Tc` truecolor queries (sent when `COLORTERM` has not
    /// already settled 24-bit color, GH #65 / #1941).
    pub(crate) fn queries_with_options(
        self,
        program_status: bool,
        include_osc52: bool,
        include_truecolor: bool,
    ) -> String {
        let mut queries = String::with_capacity(200);
        if self != Self::Tmux {
            if program_status {
                queries.push_str(crate::ansi::status::PROGRAM_STATUS_QUERY);
            }
            queries.push_str(query_constants::KITTY_GRAPHICS);
            queries.push_str(sequences::query::DEVICE_ATTRIBUTES);
            queries.push_str(sequences::query::DEVICE_ATTRIBUTES_SECONDARY);
        }
        queries.push_str(sequences::query::XTVERSION);
        queries.push_str(sequences::query::DECRPM_SYNCHRONIZED_OUTPUT);
        queries.push_str(sequences::query::DECRPM_UNICODE_GRAPHEME);
        queries.push_str(sequences::query::PIXEL_RESOLUTION);
        if include_osc52 {
            queries.push_str(query_constants::OSC52);
        }
        if self == Self::Direct {
            queries.push_str(query_constants::XTSMGRAPHICS_COLOR_REGISTERS);
            queries.push_str(query_constants::XTSMGRAPHICS_SIXEL_GEOMETRY);
        }
        if include_truecolor {
            // Send RGB and Tc as two separate XTGETTCAP requests: xterm
            // answers a combined request with a single `0+r` (GH #65).
            queries.push_str(query_constants::TRUECOLOR_RGB);
            queries.push_str(query_constants::TRUECOLOR_TC);
        }
        // End the batch with a CSI sequence rather than APC/DCS ST (`ESC \`):
        // ConEmu holds a trailing ST and drops two bytes (`ESC [`) from the
        // following write (upstream PR #2200).
        queries.push_str(sequences::query::KITTY_KEYBOARD);
        queries
    }
}
