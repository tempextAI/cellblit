//! Split diff rows stay level when long lines wrap.
//!
//! Each test draws a `DiffRenderable` into a buffer and reads the cells of
//! the two panes. The box is 40 cells wide, so each pane is 20 cells.

use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::CellContent;
use cellblit::retained::{DiffRenderable, DiffView, Renderable, RenderableOptions};
use cellblit::text::WrapMode;

const WIDTH: u32 = 40;
const PANE: u32 = WIDTH / 2;
const HEIGHT: u32 = 10;

/// The removed line is three ten-letter words. A pane content width from 10
/// to 20 cells wraps it to exactly three rows; the added line takes one.
const PATCH: &str = "\
--- a/file.txt
+++ b/file.txt
@@ -1,2 +1,2 @@
-aaaaaaaaaa bbbbbbbbbb cccccccccc
+short
 tail
";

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

/// Draw the patch in split view, after `mode` is set when it is `Some`.
fn draw(mode: Option<WrapMode>) -> OptimizedBuffer {
    let mut diff = DiffRenderable::from_diff("diff", PATCH, RenderableOptions::default());
    diff.set_view(DiffView::Split);
    diff.state.width = Some(WIDTH);
    diff.state.height = Some(HEIGHT);
    if let Some(mode) = mode {
        diff.set_wrap_mode(mode);
    }
    let mut buffer = OptimizedBuffer::new(WIDTH, HEIGHT);
    diff.render(&mut buffer, 0.0);
    buffer
}

#[test]
fn a_line_wrapped_to_three_rows_pads_the_other_side_with_two_rows()
-> Result<(), Box<dyn std::error::Error>> {
    let buffer = draw(Some(WrapMode::Word));

    let rows: Vec<(String, String)> = (0..HEIGHT)
        .map(|y| {
            (
                pane_text(&buffer, y, 0, PANE),
                pane_text(&buffer, y, PANE, WIDTH),
            )
        })
        .collect();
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
    assert!(left3.contains("tail") && left3.contains('2'), "{rows:?}");
    assert!(right3.contains("tail") && right3.contains('2'), "{rows:?}");
    Ok(())
}

#[test]
fn without_wrapping_the_split_view_draws_as_before() -> Result<(), Box<dyn std::error::Error>> {
    let before = draw(None);
    let unwrapped = draw(Some(WrapMode::None));
    let wrapped = draw(Some(WrapMode::Word));

    let text = |buffer: &OptimizedBuffer| -> Vec<String> {
        (0..HEIGHT)
            .map(|y| pane_text(buffer, y, 0, WIDTH))
            .collect()
    };
    assert_eq!(text(&unwrapped), text(&before));
    assert_ne!(text(&wrapped), text(&before));
    let right1 = pane_text(&unwrapped, 1, PANE, WIDTH);
    assert!(right1.contains("tail"), "{right1:?}");
    let left1 = pane_text(&unwrapped, 1, 0, PANE);
    assert!(left1.contains("tail"), "{left1:?}");
    Ok(())
}

#[test]
fn wrap_mode_defaults_to_none_and_reports_what_was_set() -> Result<(), Box<dyn std::error::Error>> {
    let mut diff = DiffRenderable::from_diff("diff", PATCH, RenderableOptions::default());
    assert_eq!(diff.wrap_mode(), WrapMode::None);

    diff.set_wrap_mode(WrapMode::Word);
    assert_eq!(diff.wrap_mode(), WrapMode::Word);
    assert_eq!(diff.left().wrap_mode(), WrapMode::Word);

    diff.set_wrap_mode(WrapMode::Char);
    diff.set_view(DiffView::Split);
    assert_eq!(diff.wrap_mode(), WrapMode::Char);
    let right = diff.right().ok_or("split view has no right side")?;
    assert_eq!(right.wrap_mode(), WrapMode::Char);
    Ok(())
}
