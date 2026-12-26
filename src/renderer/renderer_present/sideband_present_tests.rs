use super::{FrameSideband, Rect, Renderer, io};
use crate::cell::Cell;
use crate::style::Style;
use std::io::Write;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct SharedOutput(Arc<Mutex<Vec<u8>>>);

impl SharedOutput {
    fn take(&self) -> Vec<u8> {
        std::mem::take(
            &mut *self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

impl Write for SharedOutput {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// U2: full repaint writes `on_full_repaint`, an unrelated diff omits it,
/// an unchanged frame writes zero bytes, and an overlapping diff restores it.
#[test]
fn full_repaint_writes_the_repaint_part_and_a_diff_does_not() -> io::Result<()> {
    let output = SharedOutput::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(10, 4, Box::new(output.clone()))?;
    renderer.set_synchronized_output(Some(false));
    let reserved = Rect::new(2, 1, 4, 2);

    // Frame 1: forced full repaint emits `R1`.
    renderer.clear();
    renderer.invalidate();
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_full_repaint(b"R1".to_vec())
            .with_reserved_region(reserved),
    )?;
    let frame1 = output.take();
    assert!(
        find_bytes(&frame1, b"R1").is_some(),
        "full repaint must emit on_full_repaint bytes"
    );

    // Frame 2: incremental diff outside the reserved region omits `R2` and `R1`.
    renderer.buffer().set(0, 0, Cell::new('X', Style::NONE));
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_full_repaint(b"R2".to_vec())
            .with_reserved_region(reserved),
    )?;
    let frame2 = output.take();
    assert!(
        find_bytes(&frame2, b"X").is_some(),
        "unrelated cell diff must still be emitted"
    );
    assert!(
        find_bytes(&frame2, b"R2").is_none(),
        "unrelated incremental diff must not emit on_full_repaint bytes"
    );
    assert!(
        find_bytes(&frame2, b"R1").is_none(),
        "previous full-repaint payload must not replay"
    );

    // Frame 3: completely unchanged frame writes zero bytes.
    renderer.buffer().set(0, 0, Cell::new('X', Style::NONE));
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_full_repaint(b"R3".to_vec())
            .with_reserved_region(reserved),
    )?;
    let frame3 = output.take();
    assert_eq!(
        frame3, b"",
        "unchanged frame with cached image writes zero bytes"
    );

    // Negative control / overlap: changing a cell inside the reserved region
    // restores `R4` after the cell update in the same frame.
    renderer.buffer().set(0, 0, Cell::new('X', Style::NONE));
    renderer.buffer().set(3, 1, Cell::new('Y', Style::NONE));
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_full_repaint(b"R4".to_vec())
            .with_reserved_region(reserved),
    )?;
    let frame4 = output.take();
    let cell_pos = find_bytes(&frame4, b"Y")
        .ok_or_else(|| io::Error::other("overlapping cell must be written"))?;
    let repaint_pos = find_bytes(&frame4, b"R4")
        .ok_or_else(|| io::Error::other("overlapping diff must emit on_full_repaint"))?;
    assert!(
        cell_pos < repaint_pos,
        "restoration bytes must follow cell output"
    );

    // Full repaint via `invalidate()` restores `R5` even with identical cells.
    renderer.invalidate();
    renderer.buffer().set(0, 0, Cell::new('X', Style::NONE));
    renderer.buffer().set(3, 1, Cell::new('Y', Style::NONE));
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_full_repaint(b"R5".to_vec())
            .with_reserved_region(reserved),
    )?;
    let frame5 = output.take();
    assert!(
        find_bytes(&frame5, b"R5").is_some(),
        "invalidate() full repaint must emit on_full_repaint bytes"
    );
    Ok(())
}

#[test]
fn reserved_region_suppresses_overlapping_scroll_and_row_transforms() -> io::Result<()> {
    let output = SharedOutput::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 12, Box::new(output.clone()))?;
    renderer.set_synchronized_output(Some(false));
    renderer.scroll_optimization = true;
    renderer.capabilities_mut().supports_line_edit = true;

    // Twelve 20-column unique rows so a 4-row scroll hunk changes 5 rows
    // (100 cells <= 120 = half of 240), staying in incremental diff mode.
    let rows = [
        "0123456789abcdefghij",
        "1234567890bcdefghija",
        "2345678901cdefghijab",
        "3456789012defghijabc",
        "4567890123efghijabcd",
        "5678901234fghijabcde",
        "6789012345ghijabcdef",
        "7890123456hijabcdefg",
        "8901234567ijabcdefgh",
        "9012345678jabcdefghi",
        "ABCDEFGHIJ0123456789",
        "KLMNOPQRST9876543210",
    ];
    for (y, line) in rows.iter().enumerate() {
        renderer.buffer().draw_text(0, y as u32, line, Style::NONE);
    }
    renderer.present()?;
    let _ = output.take();

    // Scroll rows 1..=5 up by 1 (hunk 2..6 -> 1..5, DECSTBM `\x1b[2;6r`)
    // while reserving rows 2..4 inside the scroll region.
    let draw_scrolled_1 = |r: &mut Renderer| {
        r.buffer().draw_text(0, 0, rows[0], Style::NONE);
        r.buffer().draw_text(0, 1, rows[2], Style::NONE);
        r.buffer().draw_text(0, 2, rows[3], Style::NONE);
        r.buffer().draw_text(0, 3, rows[4], Style::NONE);
        r.buffer().draw_text(0, 4, rows[5], Style::NONE);
        r.buffer()
            .draw_text(0, 5, "NEW-ROW-05-UVWXYZ012", Style::NONE);
        for (y, line) in rows.iter().enumerate().skip(6) {
            r.buffer().draw_text(0, y as u32, line, Style::NONE);
        }
    };
    draw_scrolled_1(&mut renderer);
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_reserved_region(Rect::new(0, 2, 8, 2))
            .with_full_repaint(b"RESTORE_SCROLL".to_vec()),
    )?;
    let guarded = output.take();
    assert!(
        find_bytes(&guarded, b"\x1b[2;6r").is_none(),
        "overlapping scroll region must not emit DECSTBM"
    );
    assert!(
        find_bytes(&guarded, b"RESTORE_SCROLL").is_some(),
        "diff rewriting rows inside the reserved region must emit restoration bytes"
    );

    // Negative control: the same 4-row scroll with no reserved region emits DECSTBM.
    renderer.buffer().draw_text(0, 0, rows[0], Style::NONE);
    renderer.buffer().draw_text(0, 1, rows[3], Style::NONE);
    renderer.buffer().draw_text(0, 2, rows[4], Style::NONE);
    renderer.buffer().draw_text(0, 3, rows[5], Style::NONE);
    renderer
        .buffer()
        .draw_text(0, 4, "NEW-ROW-05-UVWXYZ012", Style::NONE);
    renderer
        .buffer()
        .draw_text(0, 5, "NEW-ROW-06-UVWXYZ345", Style::NONE);
    for (y, line) in rows.iter().enumerate().skip(6) {
        renderer.buffer().draw_text(0, y as u32, line, Style::NONE);
    }
    renderer.present_with_sideband(FrameSideband::default())?;
    let unguarded = output.take();
    assert!(
        find_bytes(&unguarded, b"\x1b[2;6r").is_some(),
        "negative control: scroll optimization must emit DECSTBM when unguarded"
    );

    // Row transform suppression: inserting one character at column 0 of row 2
    // while reserving columns 10..14 on row 2 suppresses ICH (`@`), while
    // the identical insertion on row 0 (outside the reserved region) emits ICH.
    for (y, line) in rows.iter().enumerate() {
        renderer.buffer().draw_text(0, y as u32, line, Style::NONE);
    }
    renderer.invalidate();
    renderer.present()?;
    let _ = output.take();

    for (y, line) in rows.iter().enumerate() {
        if y == 2 {
            renderer
                .buffer()
                .draw_text(0, 2, "Z2345678901cdefghija", Style::NONE);
        } else {
            renderer.buffer().draw_text(0, y as u32, line, Style::NONE);
        }
    }
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_reserved_region(Rect::new(10, 2, 4, 1))
            .with_full_repaint(b"RESTORE_ROW".to_vec()),
    )?;
    let row_guarded = output.take();
    assert!(
        find_bytes(&row_guarded, b"@").is_none(),
        "row transform ICH must be suppressed on rows overlapping a reserved region"
    );
    assert!(
        find_bytes(&row_guarded, b"RESTORE_ROW").is_some(),
        "changed cells overlapping reserved region on row 2 must restore image"
    );

    // Negative control: same single-char insert on row 0 without overlap emits ICH (`@`).
    for (y, line) in rows.iter().enumerate() {
        if y == 0 {
            renderer
                .buffer()
                .draw_text(0, 0, "Z0123456789abcdefghi", Style::NONE);
        } else if y == 2 {
            renderer
                .buffer()
                .draw_text(0, 2, "Z2345678901cdefghija", Style::NONE);
        } else {
            renderer.buffer().draw_text(0, y as u32, line, Style::NONE);
        }
    }
    renderer.present_with_sideband(
        FrameSideband::default()
            .with_reserved_region(Rect::new(10, 2, 4, 1))
            .with_full_repaint(b"NO_RESTORE".to_vec()),
    )?;
    let row_outside = output.take();
    assert!(
        find_bytes(&row_outside, b"@").is_some(),
        "negative control: row outside reserved region must still use ICH"
    );
    assert!(
        find_bytes(&row_outside, b"NO_RESTORE").is_none(),
        "row 0 change outside row 2 reserved region must not trigger restoration"
    );
    Ok(())
}
