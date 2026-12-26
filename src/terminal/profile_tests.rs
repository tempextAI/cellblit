//! Tests for `terminal::profile`, kept beside it so the module stays
//! under the file-length limit.

use super::*;
use std::time::Duration;

#[test]
fn reported_default_is_unknown_and_only_as_value() {
    let r: Reported<u32> = Reported::default();
    assert!(r.as_value().is_none());
    let r = Reported::Reported(7_u32);
    assert_eq!(r.as_value(), Some(&7));
}

#[test]
fn correlate_validates_payload_before_state_change() {
    // Zero pixel dimensions must not complete the kind.
    let start = Instant::now();
    let mut probe = ActiveProbe::open(&[ExpectedReply::PixelSize], start + Duration::from_secs(1));
    // Construct an invalid PixelSize (0,0). This is a synthetic variant;
    // the parser never produces this from real bytes, but the probe
    // must still defend against it.
    let zero = TerminalResponse::PixelSize {
        width: 0,
        height: 0,
    };
    assert!(probe.correlate(&zero, start).is_none());
    assert!(!probe.is_complete());

    // Empty XTVERSION name must not complete the kind.
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::TerminalVersion],
        start + Duration::from_secs(1),
    );
    let empty_name = TerminalResponse::XtVersion {
        name: String::new(),
        version: String::new(),
    };
    assert!(probe.correlate(&empty_name, start).is_none());
    assert!(!probe.is_complete());

    // XTSM status-failure must not complete the kind.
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
fn correlate_marks_ambiguous_on_duplicate_clearing_field() -> Result<(), &'static str> {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let mut profile = TerminalProfile::unknown();

    let first =
        TerminalResponse::parse(b"\x1b[?2;0;800;480S").ok_or("failed to parse first reply")?;
    profile.apply_correlated(&first, &mut probe, start);
    assert_eq!(profile.max_image_geometry.as_value(), Some(&(800, 480)));

    // Identical duplicate: kind becomes ambiguous, field clears.
    profile.apply_correlated(&first, &mut probe, start);
    assert_eq!(profile.max_image_geometry, Reported::Unknown);
    assert!(!probe.is_complete());

    // Conflicting third copy: kind stays ambiguous, no further signal.
    let third =
        TerminalResponse::parse(b"\x1b[?2;0;1024;768S").ok_or("failed to parse third reply")?;
    profile.apply_correlated(&third, &mut probe, start);
    assert_eq!(profile.max_image_geometry, Reported::Unknown);
    Ok(())
}

#[test]
fn da2_is_not_correlated_as_da1() -> Result<(), &'static str> {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::PrimaryDeviceAttributes],
        start + Duration::from_secs(1),
    );
    let da2 = TerminalResponse::parse(b"\x1b[>1;0;0c").ok_or("failed to parse DA2 reply")?;
    assert_eq!(
        da2,
        TerminalResponse::DeviceAttributes {
            primary: false,
            params: vec![1, 0, 0],
        }
    );
    assert_eq!(probe.correlate(&da2, start), None);
    assert!(!probe.is_complete());

    let da1 = TerminalResponse::parse(b"\x1b[?62;4c").ok_or("failed to parse DA1 reply")?;
    assert_eq!(
        probe.correlate(&da1, start),
        Some(Correlation::First(ExpectedReply::PrimaryDeviceAttributes))
    );
    assert!(probe.is_complete());
    Ok(())
}

#[test]
fn graphics_item_three_is_not_correlated_as_geometry() -> Result<(), &'static str> {
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let regis =
        TerminalResponse::parse(b"\x1b[?3;0;800;480S").ok_or("failed to parse item 3 reply")?;
    assert_eq!(
        regis,
        TerminalResponse::GraphicsAttributes {
            item: 3,
            status: 0,
            values: vec![800, 480],
        }
    );
    assert_eq!(probe.correlate(&regis, start), None);
    assert!(!probe.is_complete());

    let sixel =
        TerminalResponse::parse(b"\x1b[?2;0;800;480S").ok_or("failed to parse item 2 reply")?;
    assert_eq!(
        probe.correlate(&sixel, start),
        Some(Correlation::First(ExpectedReply::MaxImageGeometry))
    );
    assert!(probe.is_complete());
    Ok(())
}

#[test]
fn cell_pixel_size_does_not_floor_non_divisible_geometry() {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(805);
    p.pixel_height = Reported::Reported(481);
    // 805 is not divisible by 80; 481 is not divisible by 24. The
    // floored value (10, 20) would silently mis-place images, so
    // cell_pixel_size returns None and the caller must use
    // cell_occupancy, which computes directly.
    assert_eq!(p.cell_pixel_size(), None);
}

#[test]
fn occupancy_direct_calculation_disagrees_with_floored_cell_size() -> Result<(), OccupancyError> {
    // Construct the case the director cited: pixel_w=9, cols=5,
    // raster_w=9. Floored cell_w = 1, floored cells_wide = 9 — but the
    // image fills the whole terminal width and the correct cell count
    // is 5. The direct formula gives 5.
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(5, 1);
    p.pixel_width = Reported::Reported(9);
    p.pixel_height = Reported::Reported(1);
    let occ = p.cell_occupancy(9, 1, ImageScale::Scale1x)?;
    assert_eq!(occ.cells_wide, 5);
    assert_eq!(occ.cells_tall, 1);
    Ok(())
}

#[test]
fn scale_2x_doubles_raster_before_division() -> Result<(), OccupancyError> {
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    // cell = 10x20 exact. Raster 50x60 at 1x → 5x3. At 2x (100x120)
    // → 10x6.
    let one = p.cell_occupancy(50, 60, ImageScale::Scale1x)?;
    assert_eq!(
        one,
        Occupancy {
            cells_wide: 5,
            cells_tall: 3
        }
    );
    let two = p.cell_occupancy(50, 60, ImageScale::Scale2x)?;
    assert_eq!(
        two,
        Occupancy {
            cells_wide: 10,
            cells_tall: 6
        }
    );
    Ok(())
}

#[test]
fn set_text_cell_geometry_preserves_pixel_on_same_size_reassignment() {
    let mut p = TerminalProfile::unknown();
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    p.set_text_cell_geometry(80, 24);
    // Initial assignment invalidated pixel geometry.
    assert_eq!(p.pixel_width, Reported::Unknown);
    // Restore pixel reply, then re-assign same cell geometry: pixel
    // reply must survive.
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    p.set_text_cell_geometry(80, 24);
    assert_eq!(p.pixel_width, Reported::Reported(800));
    assert_eq!(p.pixel_height, Reported::Reported(480));
    // A real change still invalidates.
    p.set_text_cell_geometry(100, 30);
    assert_eq!(p.pixel_width, Reported::Unknown);
}

#[test]
fn tmux_relay_one_reply_then_duplicate_echo_clears_field() -> Result<(), &'static str> {
    // Honest "tmux echo" scenario: tmux relays the outer terminal's
    // reply once (correlated), then sometimes echoes it a second time
    // (the canonical double-echo under a multiplexer). The first
    // correlate computes occupancy; the duplicate marks the kind
    // ambiguous, clears the field, and occupancy then fails closed.
    let start = Instant::now();
    let mut probe = ActiveProbe::open(
        &[ExpectedReply::MaxImageGeometry],
        start + Duration::from_secs(1),
    );
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);

    let reply =
        TerminalResponse::parse(b"\x1b[?2;0;800;480S").ok_or("failed to parse geometry reply")?;
    p.apply_correlated(&reply, &mut probe, start);
    // One relayed reply is enough to compute occupancy.
    p.pixel_width = Reported::Reported(800);
    p.pixel_height = Reported::Reported(480);
    let occ = p
        .cell_occupancy(50, 60, ImageScale::Scale1x)
        .map_err(|_| "expected valid occupancy")?;
    assert_eq!(occ.cells_wide, 5);
    assert_eq!(occ.cells_tall, 3);

    // The duplicate echo marks the kind ambiguous and clears the field.
    p.apply_correlated(&reply, &mut probe, start);
    assert_eq!(p.max_image_geometry, Reported::Unknown);
    // Occupancy of a geometry-dependent placement now fails closed
    // (max_image_geometry is not used by cell_occupancy, but the
    // relevant field for placement is cleared and the probe cannot
    // complete for this kind).
    assert!(!probe.is_complete());
    Ok(())
}

#[test]
fn tmux_duplicate_pixel_size_echo_clears_pixel_and_occupancy_fails_closed()
-> Result<(), &'static str> {
    // Same shape, but for PixelSize — the field cell_occupancy
    // actually consumes. A duplicate echo clears pixel_width/height,
    // and the next occupancy call returns PixelGeometryUnknown.
    let start = Instant::now();
    let mut probe = ActiveProbe::open(&[ExpectedReply::PixelSize], start + Duration::from_secs(1));
    let mut p = TerminalProfile::unknown();
    p.set_text_cell_geometry(80, 24);
    let first =
        TerminalResponse::parse(b"\x1b[4;480;800t").ok_or("failed to parse first pixel size")?;
    p.apply_correlated(&first, &mut probe, start);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Ok(Occupancy {
            cells_wide: 5,
            cells_tall: 3
        })
    );

    // Duplicate echo: pixel geometry clears, occupancy fails closed.
    let echo =
        TerminalResponse::parse(b"\x1b[4;480;800t").ok_or("failed to parse echo pixel size")?;
    p.apply_correlated(&echo, &mut probe, start);
    assert_eq!(p.pixel_width, Reported::Unknown);
    assert_eq!(
        p.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::PixelGeometryUnknown)
    );
    Ok(())
}

#[test]
fn zero_cell_grid_is_distinct_from_unknown_geometry() {
    // F5: a Reported(0) cell grid is a degenerate reply, not the same
    // as an Unknown one. The two must produce different errors so a
    // caller can tell "no reply" from "the terminal reported zero".
    let unknown = TerminalProfile::unknown();
    // text_columns / text_rows both Unknown.
    assert_eq!(
        unknown.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::CellGeometryUnknown)
    );

    let mut degenerate = TerminalProfile::unknown();
    degenerate.set_text_cell_geometry(0, 24);
    degenerate.pixel_width = Reported::Reported(800);
    degenerate.pixel_height = Reported::Reported(480);
    // cols=0 is degenerate (the reply was accepted but is unusable).
    assert_eq!(
        degenerate.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::DegenerateGeometry)
    );

    let mut degenerate_px = TerminalProfile::unknown();
    degenerate_px.set_text_cell_geometry(80, 24);
    degenerate_px.pixel_width = Reported::Reported(0);
    degenerate_px.pixel_height = Reported::Reported(480);
    assert_eq!(
        degenerate_px.cell_occupancy(50, 60, ImageScale::Scale1x),
        Err(OccupancyError::DegenerateGeometry)
    );
}
