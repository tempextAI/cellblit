//! Behaviour test for the root path of `render_qrcode_quarterblock`
//!.
//!
//! The quarter-block code packs 2x2 modules into a cell, so its side is half
//! the full-block side, rounded up. Run with `--features qrcode`.

#![cfg(feature = "qrcode")]

use cellblit::{Rgba, render_qrcode_fullblock, render_qrcode_quarterblock};
use std::error::Error;

#[test]
fn root_quarterblock_qr_code_has_half_the_fullblock_side() -> Result<(), Box<dyn Error>> {
    let dark = Rgba::BLACK;
    let light = Rgba::WHITE;
    let (quarter_cells, quarter_width, quarter_height) =
        render_qrcode_quarterblock("A", dark, light)?;
    let (_, full_width, full_height) = render_qrcode_fullblock("A", dark, light)?;

    assert_eq!((full_width, full_height), (29, 29));
    assert_eq!(quarter_width, quarter_height);
    assert_eq!(quarter_width, full_width.div_ceil(2));
    assert_eq!((quarter_width, quarter_height), (15, 15));
    assert_eq!(
        quarter_cells.len(),
        (quarter_width * quarter_height) as usize
    );
    // Cell (0, 0) is in the quiet zone.
    assert_eq!(quarter_cells[0].bg, light);
    assert!(
        quarter_cells.iter().any(|cell| cell.fg == dark),
        "quarter-block QR code should paint dark foreground quadrants"
    );
    Ok(())
}
