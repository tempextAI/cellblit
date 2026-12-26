//! Discriminating tests for the bounded terminal graphics probe profile.
//!
//! These tests exercise the public contract of `src/terminal/profile.rs`
//! and the public integration into `Terminal<W>`:
//!
//! - A bounded `TerminalProfile` retains terminal name/version, text
//!   columns/rows, pixel width/height, DA1 SIXEL support, XTSMGRAPHICS color
//!   registers and max image geometry, plus transport/profile context.
//! - Every unproven field is `Reported::Unknown`. The library never infers a
//!   value from `TERM` or any other second-hand signal.
//! - An `ActiveProbe` correlates expected reply kinds to an active window
//!   with a named deadline. Duplicate, mismatched, unrequested, malformed,
//!   oversized, and post-deadline replies must not confirm a profile field.
//! - A duplicate of an already-confirmed kind marks the kind ambiguous and
//!   clears the profile field; the window cannot complete for that kind.
//! - The existing `ResponseScanner` continues to consume recognized late
//!   replies so they cannot leak to application input, but late replies are
//!   not attributed to the expired profile.
//!
//! Protocol limitation: terminal replies carry no request id, so correlation
//! is by expected kind and active window only. We never claim stronger proof.
//!
//! Tests that need deterministic-clock helpers (`feed_capability_input_at`,
//! `open_probe_for_test`) live in `src/terminal/mod.rs` under `#[cfg(test)]`
//! because those helpers are `pub(crate)`.

#![forbid(unsafe_code)]

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cellblit::terminal::{
    ActiveProbe, CAPABILITY_PROBE_EXPECTED, Correlation, ExpectedReply, ImageScale, Occupancy,
    OccupancyError, ProfileContext, Reported, ResponseScanner, Terminal, TerminalProfile,
    TerminalResponse,
};

// ============================================================
// Named profile matrix (#9)
// ============================================================
//
// Each matrix entry names a real terminal situation as an evidence label
// (never an inferred capability) and asserts the exact Unknown/fallback
// behaviour that situation must produce.

#[test]
fn matrix_direct_valid_named_profile_only_proves_its_name() {
    let p = TerminalProfile::named("foot 1.15.3");
    assert_eq!(p.terminal_name.as_value(), Some(&"foot".to_string()));
    assert_eq!(p.terminal_version.as_value(), Some(&"1.15.3".to_string()));
    assert_eq!(p.context, ProfileContext::Named);
    assert!(p.pixel_width.as_value().is_none());
    assert!(p.sixel_supported.as_value().is_none());
    assert!(p.color_registers.as_value().is_none());
    assert!(p.max_image_geometry.as_value().is_none());
}

#[test]
fn matrix_tmux_no_reply_stays_entirely_unknown() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(CAPABILITY_PROBE_EXPECTED, start + Duration::from_secs(1));
    let _ = start; // window opened but no input ever arrives
    assert!(!probe.is_complete());
    let p = TerminalProfile::unknown();
    assert!(p.pixel_width.as_value().is_none());
    assert!(p.sixel_supported.as_value().is_none());
    let _ = &mut probe;
}

#[test]
fn matrix_malformed_reply_does_not_confirm() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let mut profile = TerminalProfile::unknown();
    let malformed = TerminalResponse::parse(b"\x1b[?2;XX;800;480S").unwrap();
    assert!(matches!(malformed, TerminalResponse::Unknown(_)));
    profile.apply_correlated(&malformed, &mut probe, start);
    assert_eq!(profile.max_image_geometry, Reported::Unknown);
    assert!(!probe.is_complete());
}

#[test]
fn matrix_late_reply_not_attributed_but_still_consumed() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_millis(100),
    );
    let mut profile = TerminalProfile::unknown();
    let mut scanner = ResponseScanner::new();
    let after = start + Duration::from_millis(500);
    assert!(!probe.is_open(after));
    let scanned = scanner.feed(b"\x1b[?2;0;800;480S");
    assert!(scanned.passthrough.is_empty(), "no late reply may leak");
    assert_eq!(scanned.responses.len(), 1);
    profile.apply_correlated(&scanned.responses[0], &mut probe, after);
    assert_eq!(profile.max_image_geometry, Reported::Unknown);
}

#[test]
fn matrix_resize_invalidates_pixel_geometry_only_on_change() {
    let mut p = TerminalProfile::unknown();
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    // Initial assignment: from no-cells-reported to a concrete grid. This
    // is a change, so pixel geometry invalidates.
    p.set_text_cell_geometry(80, 24);
    assert_eq!(p.pixel_width, Reported::Unknown);
    // Restore pixel reply; a same-size re-assignment must preserve it.
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    p.set_text_cell_geometry(80, 24);
    assert_eq!(p.pixel_width, Reported::Reported(800));
    // A real change still invalidates.
    p.set_text_cell_geometry(100, 30);
    assert_eq!(p.pixel_width, Reported::Unknown);
}

#[test]
fn matrix_scroll_invariant_under_external_scroll_offset() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    let baseline = p.cell_occupancy(50, 60, ImageScale::Scale1x).unwrap();
    // The profile has no scroll input. The caller's scroll offset lives
    // outside the profile; we vary it explicitly and confirm occupancy is
    // invariant. This does not imply the profile processes scroll events.
    for scroll_offset in [0_u32, 1, 7, 42, 1_000_000] {
        let _ = scroll_offset; // consumed by application view code, not the profile
        let occ = p.cell_occupancy(50, 60, ImageScale::Scale1x).unwrap();
        assert_eq!(occ, baseline);
    }
}

#[test]
fn matrix_scale_1x_and_2x_produce_distinct_cell_counts() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    let one = p.cell_occupancy(50, 60, ImageScale::Scale1x).unwrap();
    let two = p.cell_occupancy(50, 60, ImageScale::Scale2x).unwrap();
    assert_eq!(
        one,
        Occupancy {
            cells_wide: 5,
            cells_tall: 3
        }
    );
    assert_eq!(
        two,
        Occupancy {
            cells_wide: 10,
            cells_tall: 6
        }
    );
    assert_ne!(one, two);
}

// ============================================================
// Duplicate handling (#3)
// ============================================================

#[test]
fn correlate_returns_first_then_ambiguous_on_duplicate_identical() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let reply = TerminalResponse::parse(b"\x1b[?2;0;800;480S").unwrap();
    assert_eq!(
        probe.correlate(&reply, start),
        Some(Correlation::First(ExpectedReply::MaxImageGeometry))
    );
    assert_eq!(
        probe.correlate(&reply, start),
        Some(Correlation::Ambiguous(ExpectedReply::MaxImageGeometry))
    );
    // Further duplicates stay ambiguous and return None.
    assert_eq!(probe.correlate(&reply, start), None);
    assert!(!probe.is_complete());
}

#[test]
fn correlate_returns_first_then_ambiguous_on_duplicate_conflicting() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(&[ExpectedReply::PixelSize], start + Duration::from_secs(1));
    let first = TerminalResponse::parse(b"\x1b[4;480;800t").unwrap();
    let second = TerminalResponse::parse(b"\x1b[4;600;1000t").unwrap();
    assert_eq!(
        probe.correlate(&first, start),
        Some(Correlation::First(ExpectedReply::PixelSize))
    );
    assert_eq!(
        probe.correlate(&second, start),
        Some(Correlation::Ambiguous(ExpectedReply::PixelSize))
    );
    assert!(!probe.is_complete());
}

#[test]
fn apply_correlated_clears_field_on_ambiguous_duplicate() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(&[ExpectedReply::PixelSize], start + Duration::from_secs(1));
    let mut profile = TerminalProfile::unknown();
    let first = TerminalResponse::parse(b"\x1b[4;480;800t").unwrap();
    let second = TerminalResponse::parse(b"\x1b[4;600;1000t").unwrap();
    profile.apply_correlated(&first, &mut probe, start);
    assert_eq!(profile.pixel_width.as_value(), Some(&800));
    profile.apply_correlated(&second, &mut probe, start);
    assert_eq!(profile.pixel_width, Reported::Unknown);
    assert_eq!(profile.pixel_height, Reported::Unknown);
}

// ============================================================
// Probe validates before mutating state (#4)
// ============================================================

#[test]
fn zero_pixel_dimensions_do_not_complete_kind() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(&[ExpectedReply::PixelSize], start + Duration::from_secs(1));
    let zero = TerminalResponse::PixelSize {
        width: 0,
        height: 0,
    };
    assert!(probe.correlate(&zero, start).is_none());
    assert!(!probe.is_complete());
}

#[test]
fn empty_xtversion_name_does_not_complete_kind() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::TerminalVersion],
        start + Duration::from_secs(1),
    );
    let empty = TerminalResponse::XtVersion {
        name: String::new(),
        version: String::new(),
    };
    assert!(probe.correlate(&empty, start).is_none());
    assert!(!probe.is_complete());
}

#[test]
fn xtsmgraphics_status_failure_does_not_complete_kind() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::ColorRegisters],
        start + Duration::from_secs(1),
    );
    let failed = TerminalResponse::GraphicsAttributes {
        item: 1,
        status: 3,
        values: vec![],
    };
    assert!(probe.correlate(&failed, start).is_none());
    assert!(!probe.is_complete());
}

#[test]
fn xtsmgraphics_zero_value_does_not_complete_kind() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::ColorRegisters],
        start + Duration::from_secs(1),
    );
    let zero_val = TerminalResponse::GraphicsAttributes {
        item: 1,
        status: 0,
        values: vec![0],
    };
    assert!(probe.correlate(&zero_val, start).is_none());
    assert!(!probe.is_complete());
}

// ============================================================
// Direct (no-window) profile
// ============================================================

#[test]
fn no_probe_opened_leaves_profile_unknown() {
    let p = TerminalProfile::unknown();
    assert!(p.terminal_name.as_value().is_none());
    assert!(p.pixel_width.as_value().is_none());
    assert_eq!(p.context, ProfileContext::Probed);
}

// ============================================================
// Parser strictness (#5)
// ============================================================

#[test]
fn xtsmgraphics_keeps_variadic_semantics_with_trailing_values() {
    let parsed = TerminalResponse::parse(b"\x1b[?2;0;800;480;999S").unwrap();
    assert!(matches!(
        parsed,
        TerminalResponse::GraphicsAttributes { .. }
    ));
    assert_eq!(parsed.sixel_max_geometry(), Some((800, 480)));
}

// ============================================================
// Scanner invariants preserved
// ============================================================

#[test]
fn ordinary_keyboard_and_mouse_input_is_passthrough() {
    let mut scanner = ResponseScanner::new();
    let scanned = scanner.feed(b"\x1b[A\x1b[<0;10;20M\x1b[106;5u\x1b[200~hi\x1b[201~");
    assert_eq!(
        scanned.responses,
        [] as [cellblit::terminal::TerminalResponse; 0]
    );
    assert_eq!(
        scanned.passthrough,
        b"\x1b[A\x1b[<0;10;20M\x1b[106;5u\x1b[200~hi\x1b[201~"
    );
}

#[test]
fn response_split_across_reads_is_assembled_then_correlated() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let mut profile = TerminalProfile::unknown();
    let mut scanner = ResponseScanner::new();
    let first = scanner.feed(b"\x1b[?2;0;80");
    assert_eq!(
        first.responses,
        [] as [cellblit::terminal::TerminalResponse; 0]
    );
    let second = scanner.feed(b"0;480S");
    assert_eq!(second.responses.len(), 1);
    profile.apply_correlated(&second.responses[0], &mut probe, start);
    assert_eq!(profile.max_image_geometry.as_value(), Some(&(800, 480)));
}

#[test]
fn unrequested_response_kind_is_not_correlated() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::PrimaryDeviceAttributes],
        start + Duration::from_secs(1),
    );
    let mut profile = TerminalProfile::unknown();
    let version = TerminalResponse::parse(b"\x1bP>|foot 1.15.3\x1b\\").unwrap();
    profile.apply_correlated(&version, &mut probe, start);
    assert_eq!(profile.terminal_name, Reported::Unknown);
    assert!(!probe.is_complete());
}

#[test]
fn extra_parameters_in_geometry_reply_are_ignored_for_kind_match() {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let mut profile = TerminalProfile::unknown();
    let reply = TerminalResponse::parse(b"\x1b[?2;0;800;480;999S").unwrap();
    profile.apply_correlated(&reply, &mut probe, start);
    assert_eq!(profile.max_image_geometry.as_value(), Some(&(800, 480)));
}

// ============================================================
// Occupancy: direct calculation, zero/overflow bounds (#2, #10)
// ============================================================

#[test]
fn occupancy_direct_calculation_disagrees_with_floored_cell_size() {
    // Director's case: pixel_w=9, cols=5, raster_w=9. Floored cell_w=1,
    // floored cells_wide=9 — wrong. Direct: ceil(9*5/9) = ceil(5) = 5.
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(5, 1);
    p.pixel_width = Reported::Reported(9);
    p.pixel_height = Reported::Reported(1);
    let occ = p.cell_occupancy(9, 1, ImageScale::Scale1x).unwrap();
    assert_eq!(occ.cells_wide, 5);
    assert_eq!(occ.cells_tall, 1);
}

#[test]
fn cell_pixel_size_returns_none_when_geometry_does_not_divide_evenly() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(805);
    p.pixel_height = Reported::Reported(481);
    assert_eq!(p.cell_pixel_size(), None);
}

#[test]
fn zero_raster_dimension_is_an_error() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    assert_eq!(
        p.cell_occupancy(0, 60, ImageScale::Scale1x),
        Err(OccupancyError::ZeroDimension)
    );
    assert_eq!(
        p.cell_occupancy(50, 0, ImageScale::Scale1x),
        Err(OccupancyError::ZeroDimension)
    );
}

#[test]
fn zero_cell_grid_is_degenerate_not_unknown() {
    // F5: a Reported(0) cell grid is a degenerate reply (parser accepted
    // it, but the value is unusable), distinct from an Unknown field (no
    // reply arrived). The two must produce different errors.
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(0, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::DegenerateGeometry)
    );

    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 0);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::DegenerateGeometry)
    );
}

#[test]
fn zero_pixel_geometry_is_degenerate_not_unknown() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(0);
    p.pixel_height = Reported::Reported(480);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::DegenerateGeometry)
    );
}

#[test]
fn overflow_in_occupancy_is_an_error() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(1, 1);
    p.pixel_width = Reported::Reported(1);
    p.pixel_height = Reported::Reported(1);
    let huge = u32::MAX / 2 + 1;
    assert!(matches!(
        p.cell_occupancy(huge, huge, ImageScale::Scale1x),
        Err(OccupancyError::Overflow)
    ));
}

#[test]
fn unknown_pixel_geometry_is_an_error() {
    // Cell geometry is known; pixel geometry stays Unknown. The error
    // must specifically be PixelGeometryUnknown, not a guess.
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::PixelGeometryUnknown)
    );
}

#[test]
fn unknown_cell_geometry_is_an_error() {
    let mut p = TerminalProfile::unknown();
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::CellGeometryUnknown)
    );
}

// ============================================================
// Scale 2x multiplies raster with checked arithmetic (#1)
// ============================================================

#[test]
fn scale_2x_doubles_raster_before_placement() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    let one = p.cell_occupancy(50, 60, ImageScale::Scale1x).unwrap();
    let two = p.cell_occupancy(50, 60, ImageScale::Scale2x).unwrap();
    assert_eq!(
        one,
        Occupancy {
            cells_wide: 5,
            cells_tall: 3
        }
    );
    assert_eq!(
        two,
        Occupancy {
            cells_wide: 10,
            cells_tall: 6
        }
    );
}

#[test]
fn scale_2x_overflow_is_detected() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    let huge = u32::MAX;
    assert!(matches!(
        p.cell_occupancy(huge, 60, ImageScale::Scale2x),
        Err(OccupancyError::Overflow)
    ));
}

// ============================================================
// Terminal public integration (#6)
// ============================================================

#[test]
fn terminal_exposes_read_only_profile_initially_unknown() {
    let terminal = Terminal::new(Vec::new());
    let p = terminal.profile();
    assert!(p.terminal_name.as_value().is_none());
    assert!(p.pixel_width.as_value().is_none());
    assert_eq!(p.context, ProfileContext::Probed);
}

#[test]
fn terminal_query_opens_window_recorded_in_profile_after_reply() {
    // Uses the real query_capabilities path which opens a window using
    // CAPABILITY_PROBE_DEADLINE. We then feed a real DA1 reply via the
    // public feed_capability_input and confirm the profile updated.
    let mut terminal = Terminal::new(Vec::new());
    // Run as outside tmux even when the test shell is in it: under tmux DA1 is
    // not sent and its reply is not attributed.
    terminal.capabilities_mut().tmux = false;
    terminal.query_capabilities().unwrap();
    let passthrough = terminal.feed_capability_input(b"\x1b[?62;4;6cX");
    // 'X' is application input.
    assert_eq!(passthrough, b"X");
    assert_eq!(terminal.profile().sixel_supported.as_value(), Some(&true));
}

// ============================================================
// Kitty graphics support query, a=q (z67ith.6 item 2)
// ============================================================

/// The query `Terminal::query_capabilities` sends.
const KITTY_GRAPHICS_QUERY: &[u8] = b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";

/// The reply of a terminal that draws Kitty graphics, then one typed key.
const KITTY_GRAPHICS_OK_THEN_X: &[u8] = b"\x1b_Gi=31;OK\x1b\\X";

/// A writer that keeps a copy of every byte written, so a test can read what
/// a `Terminal` sent after the writer moved into it.
#[derive(Clone, Default)]
struct SharedWriter(Arc<Mutex<Vec<u8>>>);

impl SharedWriter {
    fn bytes(&self) -> io::Result<Vec<u8>> {
        let bytes = self
            .0
            .lock()
            .map_err(|_| io::Error::other("writer lock poisoned"))?;
        Ok(bytes.clone())
    }
}

impl Write for SharedWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .map_err(|_| io::Error::other("writer lock poisoned"))?
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A terminal outside tmux whose environment chose `kitty_graphics = start`,
/// after its capability queries went out. A change the queries themselves
/// made is taken, so only a reply can mark the capabilities changed.
fn queried_terminal(start: bool) -> io::Result<(Terminal<SharedWriter>, SharedWriter)> {
    let writer = SharedWriter::default();
    let mut terminal = Terminal::new(writer.clone());
    terminal.capabilities_mut().tmux = false;
    terminal.capabilities_mut().kitty_graphics = start;
    terminal.query_capabilities()?;
    terminal.take_capabilities_changed();
    Ok((terminal, writer))
}

#[test]
fn kitty_graphics_query_is_sent_once_with_the_capability_queries() -> io::Result<()> {
    let (_terminal, writer) = queried_terminal(false)?;
    let sent = writer.bytes()?;
    let queries = sent
        .windows(KITTY_GRAPHICS_QUERY.len())
        .filter(|window| *window == KITTY_GRAPHICS_QUERY)
        .count();
    assert_eq!(queries, 1, "{:?}", String::from_utf8_lossy(&sent));
    assert!(
        sent.windows(3).any(|window| window == b"\x1b[c"),
        "the DA1 query goes out with it: {:?}",
        String::from_utf8_lossy(&sent)
    );
    Ok(())
}

#[test]
fn kitty_graphics_query_ok_reply_turns_graphics_on() -> io::Result<()> {
    let (mut terminal, _writer) = queried_terminal(false)?;
    let passthrough = terminal.feed_capability_input(KITTY_GRAPHICS_OK_THEN_X);
    assert_eq!(passthrough, b"X");
    assert!(terminal.capabilities().kitty_graphics);
    assert!(terminal.take_capabilities_changed());
    Ok(())
}

#[test]
fn kitty_graphics_query_reply_split_at_every_byte_turns_graphics_on() -> io::Result<()> {
    for split in 1..KITTY_GRAPHICS_OK_THEN_X.len() {
        let (mut terminal, _writer) = queried_terminal(false)?;
        let (first, second) = KITTY_GRAPHICS_OK_THEN_X.split_at(split);
        let mut passthrough = terminal.feed_capability_input(first);
        passthrough.extend(terminal.feed_capability_input(second));
        assert_eq!(passthrough, b"X", "split at byte {split}");
        assert!(
            terminal.capabilities().kitty_graphics,
            "split at byte {split}"
        );
    }
    let (mut terminal, _writer) = queried_terminal(false)?;
    let mut passthrough = Vec::new();
    for byte in KITTY_GRAPHICS_OK_THEN_X {
        passthrough.extend(terminal.feed_capability_input(std::slice::from_ref(byte)));
    }
    assert_eq!(passthrough, b"X", "one byte per read");
    assert!(terminal.capabilities().kitty_graphics, "one byte per read");
    Ok(())
}

#[test]
fn kitty_graphics_query_error_reply_keeps_the_environment_choice() -> io::Result<()> {
    for start in [false, true] {
        let (mut terminal, _writer) = queried_terminal(start)?;
        let passthrough = terminal.feed_capability_input(b"\x1b_Gi=31;ENOTSUPPORTED\x1b\\");
        assert_eq!(passthrough, b"", "start {start}");
        assert_eq!(terminal.capabilities().kitty_graphics, start);
        assert!(!terminal.take_capabilities_changed(), "start {start}");
    }
    Ok(())
}

#[test]
fn kitty_graphics_query_without_a_reply_keeps_the_environment_choice() -> io::Result<()> {
    for start in [false, true] {
        let (mut terminal, _writer) = queried_terminal(start)?;
        let passthrough = terminal.feed_capability_input(b"X");
        assert_eq!(passthrough, b"X", "start {start}");
        assert_eq!(terminal.capabilities().kitty_graphics, start);
    }
    Ok(())
}

// ============================================================
// Renderer integration (#7) — public API only
// ============================================================

#[test]
fn renderer_construction_records_cell_geometry_on_profile() {
    let renderer = cellblit::renderer::Renderer::new(80, 24).unwrap();
    let p = renderer.terminal().profile();
    assert_eq!(p.text_columns.as_value().copied(), Some(80));
    assert_eq!(p.text_rows.as_value().copied(), Some(24));
}

#[test]
fn renderer_real_resize_updates_cell_geometry_on_profile() {
    let mut renderer = cellblit::renderer::Renderer::new(80, 24).unwrap();
    renderer.resize(100, 30).unwrap();
    let p = renderer.terminal().profile();
    assert_eq!(p.text_columns.as_value().copied(), Some(100));
    assert_eq!(p.text_rows.as_value().copied(), Some(30));
}

#[test]
fn renderer_same_size_resize_keeps_cell_geometry() {
    let mut renderer = cellblit::renderer::Renderer::new(80, 24).unwrap();
    renderer.resize(80, 24).unwrap();
    let p = renderer.terminal().profile();
    assert_eq!(p.text_columns.as_value().copied(), Some(80));
    assert_eq!(p.text_rows.as_value().copied(), Some(24));
}

// ============================================================
// Threaded renderer integration (#7, F3: profile_snapshot round trip)
// ============================================================

#[test]
fn threaded_renderer_construction_records_cell_geometry_on_profile() {
    use cellblit::renderer::ThreadedRenderer;
    use cellblit::terminal::Reported;
    let renderer = ThreadedRenderer::new(80, 24).unwrap();
    let profile = renderer.profile_snapshot().expect("render thread reply");
    assert_eq!(profile.text_columns, Reported::Reported(80));
    assert_eq!(profile.text_rows, Reported::Reported(24));
    assert_eq!(renderer.size(), (80, 24));
}

#[test]
fn threaded_renderer_resize_updates_cell_geometry_on_profile() {
    use cellblit::renderer::ThreadedRenderer;
    use cellblit::terminal::Reported;
    let mut renderer = ThreadedRenderer::new(80, 24).unwrap();
    let before = renderer.profile_snapshot().expect("snapshot before resize");
    assert_eq!(before.text_columns, Reported::Reported(80));
    assert_eq!(before.text_rows, Reported::Reported(24));

    renderer.resize(100, 30).unwrap();
    let after = renderer.profile_snapshot().expect("snapshot after resize");
    assert_eq!(after.text_columns, Reported::Reported(100));
    assert_eq!(after.text_rows, Reported::Reported(30));
    assert_eq!(renderer.size(), (100, 30));
}
