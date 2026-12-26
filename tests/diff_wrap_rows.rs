//! Wrapped diff rows: hunk offsets, row count and size.
//!
//! Each test draws a `DiffRenderable` into a buffer and reads the cells, then
//! checks that the public row results match the rows on screen. The split box
//! is 40 cells wide, so each pane is 20 cells.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{DiffRenderable, DiffView, Renderable, RenderableOptions};
use cellblit::text::WrapMode;

const WIDTH: u32 = 40;
const PANE: u32 = WIDTH / 2;
const HEIGHT: u32 = 12;

/// Two hunks. The first removed line is three ten-letter words, which wrap to
/// three rows in a 20-cell pane and fit on one row in a 40-cell pane. The
/// second hunk starts with the removed line `gone`.
const PATCH: &str = "\
--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,2 @@
-aaaaaaaaaa bbbbbbbbbb cccccccccc
+short
 tail
@@ -5,2 +5,2 @@
-gone
+second
 end
";

/// The text of row `y` between columns `from` and `to`, trailing blanks cut.
fn row_text(buffer: &OptimizedBuffer, y: u32, from: u32, to: u32) -> String {
    (from..to)
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The text of every row of a `width`-wide buffer.
fn screen(buffer: &OptimizedBuffer, width: u32) -> Vec<String> {
    (0..HEIGHT).map(|y| row_text(buffer, y, 0, width)).collect()
}

/// The number of rows up to and including the last row with text.
fn drawn_rows(rows: &[String]) -> usize {
    rows.iter()
        .rposition(|row| !row.is_empty())
        .map_or(0, |last| last + 1)
}

/// A diff of `text` in `view`, `width` cells wide, with `mode` set.
fn diff_at(text: &str, view: DiffView, width: u32, mode: WrapMode) -> DiffRenderable {
    let mut diff = DiffRenderable::from_diff("diff", text, RenderableOptions::default());
    diff.set_view(view);
    diff.state.width = Some(width);
    diff.state.height = Some(HEIGHT);
    diff.set_wrap_mode(mode);
    diff
}

fn draw(diff: &DiffRenderable, width: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, HEIGHT);
    diff.render(&mut buffer, 0.0);
    buffer
}

#[test]
fn split_hunk_offsets_and_row_count_follow_the_wrapped_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let diff = diff_at(PATCH, DiffView::Split, WIDTH, WrapMode::Word);
    let buffer = draw(&diff, WIDTH);
    let rows = screen(&buffer, WIDTH);

    let second_hunk_row = (0..HEIGHT)
        .find(|y| row_text(&buffer, *y, 0, PANE).contains("gone"))
        .ok_or("the second hunk is not drawn")?;
    let offsets = diff.hunk_row_offsets();
    assert_eq!(offsets.len(), 2, "{offsets:?}");
    let second = offsets.get(1).copied().ok_or("no second hunk offset")?;
    assert_eq!(second, second_hunk_row, "{offsets:?} {rows:?}");
    // The second hunk's first line is logical row 2 of the left side.
    assert!(second > 2, "{offsets:?}");
    assert_eq!(diff.row_count(), drawn_rows(&rows), "{rows:?}");
    Ok(())
}

#[test]
fn split_measure_counts_the_wrapped_rows_at_the_asked_width()
-> Result<(), Box<dyn std::error::Error>> {
    let diff = diff_at(PATCH, DiffView::Split, WIDTH, WrapMode::Word);

    let narrow = diff.measure(WIDTH);
    let wide = diff.measure(WIDTH * 2);
    assert!(
        wide < narrow,
        "measure(80) = {wide}, measure(40) = {narrow}"
    );
    assert_eq!(usize::try_from(narrow)?, diff.row_count());
    // At 80 cells nothing wraps, so the diff needs one row per logical row.
    assert_eq!(usize::try_from(wide)?, diff.left().line_count());
    Ok(())
}

#[test]
fn unified_view_wraps_and_hunk_offsets_follow_the_drawn_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let diff = diff_at(PATCH, DiffView::Unified, PANE, WrapMode::Word);
    let buffer = draw(&diff, PANE);
    let rows = screen(&buffer, PANE);

    let long_rows = rows
        .iter()
        .filter(|row| {
            row.contains("aaaaaaaaaa") || row.contains("bbbbbbbbbb") || row.contains("cccccccccc")
        })
        .count();
    assert!(long_rows >= 2, "{rows:?}");
    let second_hunk_row = rows
        .iter()
        .position(|row| row.contains("gone"))
        .ok_or("the second hunk is not drawn")?;
    let offsets = diff.hunk_row_offsets();
    assert_eq!(offsets.first().copied(), Some(0), "{offsets:?}");
    let second = offsets.get(1).copied().ok_or("no second hunk offset")?;
    assert_eq!(usize::try_from(second)?, second_hunk_row, "{rows:?}");
    assert_eq!(diff.row_count(), drawn_rows(&rows), "{rows:?}");
    Ok(())
}

#[test]
fn the_parse_error_view_wraps_the_raw_text() -> Result<(), Box<dyn std::error::Error>> {
    let raw = "this patch arrived truncated so the raw text shows and wraps onto rows";
    let plain = diff_at(raw, DiffView::Unified, WIDTH, WrapMode::None);
    let wrapped = diff_at(raw, DiffView::Unified, WIDTH, WrapMode::Word);
    let plain_rows = screen(&draw(&plain, WIDTH), WIDTH);
    let wrapped_rows = screen(&draw(&wrapped, WIDTH), WIDTH);

    assert!(wrapped.parse_error().is_some());
    assert_eq!(drawn_rows(&plain_rows), 1, "{plain_rows:?}");
    let second = wrapped_rows.get(1).ok_or("no second row")?;
    assert!(second.contains("rows"), "{wrapped_rows:?}");
    let first = wrapped_rows.first().ok_or("no first row")?;
    assert!(
        first.contains("this patch") && !first.contains("rows"),
        "{wrapped_rows:?}"
    );
    Ok(())
}
