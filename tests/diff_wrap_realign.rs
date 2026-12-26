//! A wrapped split diff realigns when its drawn width changes
//!.
//!
//! Each test draws a `DiffRenderable`, runs one lifecycle pass as the
//! retained renderer does before a frame, draws again, and reads the cells of
//! the two panes.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{
    DiffRenderable, DiffView, LifecyclePass, Renderable, RenderableOptions,
};
use cellblit::text::WrapMode;

const HEIGHT: u32 = 10;

/// The removed line is three ten-letter words. In a 20-cell pane it wraps to
/// three rows; in a 40-cell pane it fits on one. The added line takes one.
const PATCH: &str = "\
--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,2 @@
-aaaaaaaaaa bbbbbbbbbb cccccccccc
+short
 tail
";

const PASS: LifecyclePass = LifecyclePass {
    frame_id: 1,
    delta_time: 0.0,
};

/// The text of row `y` between columns `from` and `to`, trailing blanks cut.
fn pane_text(buffer: &OptimizedBuffer, y: u32, from: u32, to: u32) -> String {
    (from..to)
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(ch)) => ch,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// A split diff of the patch with `mode` set and the given box width.
fn split_diff(mode: WrapMode, width: Option<u32>) -> DiffRenderable {
    let mut diff = DiffRenderable::from_diff("diff", PATCH, RenderableOptions::default());
    diff.set_view(DiffView::Split);
    diff.state.width = width;
    diff.state.height = Some(HEIGHT);
    diff.set_wrap_mode(mode);
    diff
}

/// Draw `diff` into a fresh buffer `width` cells wide and return each row as
/// (left pane text, right pane text).
fn draw_rows(diff: &DiffRenderable, width: u32) -> Vec<(String, String)> {
    let mut buffer = OptimizedBuffer::new(width, HEIGHT);
    diff.render(&mut buffer, 0.0);
    let pane = width / 2;
    (0..HEIGHT)
        .map(|y| {
            (
                pane_text(&buffer, y, 0, pane),
                pane_text(&buffer, y, pane, width),
            )
        })
        .collect()
}

#[test]
fn a_pass_after_the_first_draw_aligns_a_diff_without_a_set_width()
-> Result<(), Box<dyn std::error::Error>> {
    let mut diff = split_diff(WrapMode::Word, None);

    let before = draw_rows(&diff, 40);
    let (_, before_right1) = before.get(1).cloned().ok_or("row out of range")?;
    assert!(
        before_right1.contains("tail"),
        "no width was known at the build, so the sides start unaligned: {before:?}"
    );

    diff.on_lifecycle_pass(PASS);
    let rows = draw_rows(&diff, 40);
    let row = |y: usize| rows.get(y).cloned().ok_or("row out of range");

    let (left0, right0) = row(0)?;
    assert!(left0.contains("aaaaaaaaaa"), "{rows:?}");
    assert!(right0.contains("short"), "{rows:?}");
    let (left1, right1) = row(1)?;
    assert!(left1.contains("bbbbbbbbbb"), "{rows:?}");
    assert_eq!(right1, "", "right row 1 must be padding: {rows:?}");
    let (left2, right2) = row(2)?;
    assert!(left2.contains("cccccccccc"), "{rows:?}");
    assert_eq!(right2, "", "right row 2 must be padding: {rows:?}");
    let (left3, right3) = row(3)?;
    assert!(left3.contains("tail"), "{rows:?}");
    assert!(right3.contains("tail"), "{rows:?}");
    Ok(())
}

#[test]
fn a_pass_after_a_width_change_drops_padding_the_new_width_does_not_need()
-> Result<(), Box<dyn std::error::Error>> {
    let mut diff = split_diff(WrapMode::Word, Some(40));
    let narrow = draw_rows(&diff, 40);
    let (_, narrow_right1) = narrow.get(1).cloned().ok_or("row out of range")?;
    assert_eq!(
        narrow_right1, "",
        "at 40 cells the right side is padded: {narrow:?}"
    );

    diff.state.width = Some(80);
    diff.on_lifecycle_pass(PASS);
    let rows = draw_rows(&diff, 80);
    let row = |y: usize| rows.get(y).cloned().ok_or("row out of range");

    let (left0, right0) = row(0)?;
    assert!(
        left0.contains("aaaaaaaaaa") && left0.contains("cccccccccc"),
        "the long line fits on one row at 40 cells a pane: {rows:?}"
    );
    assert!(right0.contains("short"), "{rows:?}");
    let (left1, right1) = row(1)?;
    assert!(left1.contains("tail"), "{rows:?}");
    assert!(right1.contains("tail"), "no padding row remains: {rows:?}");
    let (left2, right2) = row(2)?;
    assert_eq!((left2, right2), (String::new(), String::new()), "{rows:?}");
    Ok(())
}

#[test]
fn without_wrapping_a_pass_changes_nothing_drawn() -> Result<(), Box<dyn std::error::Error>> {
    let mut diff = split_diff(WrapMode::None, None);

    let before = draw_rows(&diff, 40);
    diff.on_lifecycle_pass(PASS);
    let after = draw_rows(&diff, 40);

    assert_eq!(after, before);
    let (left1, right1) = after.get(1).cloned().ok_or("row out of range")?;
    assert!(left1.contains("tail"), "{after:?}");
    assert!(right1.contains("tail"), "{after:?}");
    let (left0, _) = after.first().cloned().ok_or("row out of range")?;
    assert!(
        !left0.contains("cccccccccc"),
        "without wrapping the long line is cut: {after:?}"
    );
    Ok(())
}

/// Two hunks. In a 20-cell unified box the first removed line wraps to three
/// rows, so the second hunk starts below its logical index.
const TWO_HUNKS: &str = "\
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

#[test]
fn a_pass_after_the_first_draw_moves_unified_hunk_offsets_to_the_drawn_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let width = 20;
    let mut diff = DiffRenderable::from_diff("diff", TWO_HUNKS, RenderableOptions::default());
    diff.state.height = Some(HEIGHT);
    diff.set_wrap_mode(WrapMode::Word);
    let logical = diff.hunk_row_offsets().to_vec();

    let mut buffer = OptimizedBuffer::new(width, HEIGHT);
    diff.render(&mut buffer, 0.0);
    diff.on_lifecycle_pass(PASS);
    let mut buffer = OptimizedBuffer::new(width, HEIGHT);
    diff.render(&mut buffer, 0.0);
    let rows: Vec<String> = (0..HEIGHT)
        .map(|y| pane_text(&buffer, y, 0, width))
        .collect();

    let second_hunk_row = rows
        .iter()
        .position(|row| row.contains("gone"))
        .ok_or("the second hunk is not drawn")?;
    let second = diff
        .hunk_row_offsets()
        .get(1)
        .copied()
        .ok_or("no second hunk offset")?;
    assert_eq!(logical.get(1).copied(), Some(3), "{logical:?}");
    assert_eq!(usize::try_from(second)?, second_hunk_row, "{rows:?}");
    assert!(second > 3, "{rows:?}");
    Ok(())
}
