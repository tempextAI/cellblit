#![allow(clippy::uninlined_format_args)]

use super::*;

#[test]
fn view_render_into_clipped_or_short_output_leaves_no_grapheme_reference() {
    // Woman astronaut. No other test uses this cluster, so its count in
    // the shared default pool belongs to this test alone.
    let cluster = "\u{1F469}\u{200D}\u{1F680}";
    let probe = crate::grapheme_pool::GraphemePool::new();
    let mut seed = OptimizedBuffer::new(4, 1);
    seed.draw_text(0, 0, cluster, Style::NONE);
    let id = seed
        .get(0, 0)
        .and_then(|cell| cell.content.grapheme_id())
        .expect("draw_text should pool the cluster");
    let count = || crate::grapheme_pool::managed_refcount(&probe, id);
    assert_eq!(count(), 1);

    let mut buffer = TextBuffer::new();
    buffer.set_text(&format!("ab\n{cluster}"));
    let view = TextBufferView::new(&buffer).viewport(0, 0, 4, 2);

    // The scissor keeps row 0 and drops row 1, where the cluster is.
    let mut clipped = OptimizedBuffer::new(4, 2);
    clipped.push_scissor(crate::buffer::ClipRect::new(0, 0, 4, 1));
    for pass in 1..=3 {
        view.render_to(&mut clipped, 0, 0);
        assert_eq!(count(), 1, "clipped pass {pass} left a reference behind");
        assert_eq!(clipped.get(0, 0).unwrap().content, CellContent::Char('a'));
        assert_eq!(clipped.get(1, 0).unwrap().content, CellContent::Char('b'));
        assert_eq!(clipped.get(0, 1).unwrap().content.grapheme_id(), None);
    }

    // One row tall: the cluster's row falls below the buffer.
    let mut short = OptimizedBuffer::new(4, 1);
    for pass in 1..=3 {
        view.render_to(&mut short, 0, 0);
        assert_eq!(count(), 1, "short pass {pass} left a reference behind");
        assert_eq!(short.get(0, 0).unwrap().content, CellContent::Char('a'));
        assert_eq!(short.get(1, 0).unwrap().content, CellContent::Char('b'));
    }

    // Control: a visible render stores the same id and holds a second
    // reference, so a leaked reference above would also read as 2.
    let mut visible = OptimizedBuffer::new(4, 2);
    view.render_to(&mut visible, 0, 0);
    assert_eq!(visible.get(0, 1).unwrap().content.grapheme_id(), Some(id));
    assert_eq!(count(), 2);

    for buf in [&mut seed, &mut clipped, &mut short, &mut visible] {
        buf.clear_with_pool(&mut crate::grapheme_pool::GraphemePool::new(), Rgba::BLACK);
    }
}

mod view_layout_tests;
mod view_rendering_tests;
mod view_unicode_tests;

#[test]
fn text_buffer_view_mutable_viewport_wrap_truncate_and_tab_indicator() -> Result<(), &'static str> {
    let buffer = TextBuffer::with_text("a\tbcdefgh");
    let mut view = TextBufferView::new(&buffer).viewport(2, 3, 10, 4);
    assert_eq!(view.plain_text(), "a\tbcdefgh");
    assert_eq!(view.viewport_bounds(), Viewport::new(2, 3, 10, 4));
    assert!(!view.is_truncated());

    // set_viewport_size keeps (x, y) offsets while updating width/height.
    view.set_viewport_size(4, 2);
    assert_eq!(view.viewport_bounds(), Viewport::new(2, 3, 4, 2));

    // set_wrap_mode + set_wrap_width(Some) vs clearing back to None.
    // With tab width 4 and wrap width 3: "a", "\t", "bcd", "efg", "h" (5 lines).
    view.set_wrap_mode(WrapMode::Char);
    view.set_wrap_width(Some(3));
    assert_eq!(view.virtual_line_count(), 5);
    view.set_wrap_width(None);
    // Negative control: clearing wrap width falls back to viewport width 4 ("a\t", "bcde", "fgh").
    assert_eq!(view.virtual_line_count(), 3);

    // Truncation renders an ellipsis when wrap mode is None.
    view.set_wrap_mode(WrapMode::None);
    view.set_truncate(true);
    assert!(view.is_truncated());
    view.set_tab_indicator(Some('→'));
    view.set_tab_indicator_color(Rgba::RED);

    let mut out = OptimizedBuffer::new(4, 1);
    view.render_to(&mut out, 0, 0);
    let tab_cell = out.get(1, 0).ok_or("missing tab indicator cell")?;
    assert_eq!(tab_cell.content, CellContent::Char('→'));
    assert_eq!(tab_cell.fg, Rgba::RED);
    let ellipsis = out.get(3, 0).ok_or("missing ellipsis cell")?;
    assert_eq!(ellipsis.content, CellContent::Char('…'));

    // Negative control: disabling truncation and tab indicator restores plain rendering.
    view.set_truncate(false);
    view.set_tab_indicator(None);
    let mut plain = OptimizedBuffer::new(4, 1);
    view.render_to(&mut plain, 0, 0);
    assert_eq!(
        plain.get(1, 0).ok_or("missing plain tab cell")?.content,
        CellContent::Char(' ')
    );
    assert_ne!(
        plain.get(3, 0).ok_or("missing last cell")?.content,
        CellContent::Char('…')
    );
    Ok(())
}

#[test]
fn measure_result_converts_from_text_measure_and_line_info() {
    let buffer = TextBuffer::with_text("abcdefgh");
    let view = TextBufferView::new(&buffer)
        .viewport(0, 0, 3, 10)
        .wrap_mode(WrapMode::Char);
    let measure = view.measure_for_dimensions(3, 10);
    let from_measure = MeasureResult::from_text_measure(measure);
    let from_info = MeasureResult::from_line_info(&view.line_info());
    assert_eq!(from_measure, MeasureResult::new(3, 3));
    assert_eq!(from_info, from_measure);
    assert_eq!(TextMeasure::from(from_measure), measure);

    // Negative control: counts beyond u32::MAX saturate cleanly.
    if usize::BITS > 32 {
        let huge = TextMeasure {
            line_count: usize::MAX,
            max_width: usize::MAX,
        };
        assert_eq!(
            MeasureResult::from_text_measure(huge),
            MeasureResult::new(u32::MAX, u32::MAX)
        );
    }
}
