//! Cycle 19 upstream parity tests for `anomalyco/opentui` (`6fba984e..c9774b5d`:
//! `#2238` stepping Right over one touching atomic mark at a time and `#2244`
//! preserving zero-width text at range edges).

use cellblit::retained::{
    EditBufferRenderable, RenderableOptions, TextareaOptions, TextareaRenderable,
};
use cellblit::text::{EditBuffer, EditorView, ExtmarkOptions, create_extmarks_controller};

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn t1_right_from_start_of_one_cell_atomic_mark_steps_over_only_first_touching_chip() -> TestResult {
    // Upstream #2238: "abab" with touching atomic marks [1, 2) and [2, 4).
    // Right from 1 must land on 2 (end of the first chip), not 4 (end of the second).
    let mut eb = EditBuffer::with_text("abab");
    eb.set_cursor_by_offset(1);
    let mut marks = create_extmarks_controller(EditorView::new(eb));
    marks.create(ExtmarkOptions::new(1, 2).virtual_mark(true));
    marks.create(ExtmarkOptions::new(2, 4).virtual_mark(true));

    marks.move_cursor_right();
    assert_eq!(
        marks.view().edit_buffer().cursor().offset,
        2,
        "Right from start of 1-cell atomic mark [1,2) touching [2,4) must land on 2"
    );

    marks.move_cursor_right();
    assert_eq!(
        marks.view().edit_buffer().cursor().offset,
        4,
        "Second Right from 2 must step over touching atomic mark [2,4) to 4"
    );

    // Adjacent 2-cell chips "xx @a@b@c yy" on [3,5), [5,7), [7,9) step one chip at a time.
    let mut chain_eb = EditBuffer::with_text("xx @a@b@c yy");
    chain_eb.set_cursor_by_offset(2);
    let mut chain = create_extmarks_controller(EditorView::new(chain_eb));
    chain.create(ExtmarkOptions::new(3, 5).virtual_mark(true));
    chain.create(ExtmarkOptions::new(5, 7).virtual_mark(true));
    chain.create(ExtmarkOptions::new(7, 9).virtual_mark(true));

    chain.move_cursor_right();
    assert_eq!(chain.view().edit_buffer().cursor().offset, 5);
    chain.move_cursor_right();
    assert_eq!(chain.view().edit_buffer().cursor().offset, 7);
    chain.move_cursor_right();
    assert_eq!(chain.view().edit_buffer().cursor().offset, 9);

    // Negative control: plain (non-virtual) touching marks do not jump atomically.
    let mut plain_eb = EditBuffer::with_text("abab");
    plain_eb.set_cursor_by_offset(1);
    let mut plain = create_extmarks_controller(EditorView::new(plain_eb));
    plain.create(ExtmarkOptions::new(1, 2));
    plain.create(ExtmarkOptions::new(2, 4));

    plain.move_cursor_right();
    assert_eq!(plain.view().edit_buffer().cursor().offset, 2);
    plain.move_cursor_right();
    assert_eq!(plain.view().edit_buffer().cursor().offset, 3);
    Ok(())
}

#[test]
fn t2_copy_and_range_preserve_trailing_and_edge_zero_width_characters() -> TestResult {
    // Upstream #2244: copying or reading a range ending with U+200B must return the same
    // text whether built as one string or inserted incrementally.
    let one_shot = EditBuffer::with_text("a\u{200b}");
    let mut incremental = EditBuffer::with_text("a");
    incremental.set_cursor_by_offset(1);
    incremental.insert("\u{200b}");

    assert_eq!(
        one_shot.text_range(0, one_shot.buffer().len_chars()),
        "a\u{200b}"
    );
    assert_eq!(
        incremental.text_range(0, incremental.buffer().len_chars()),
        "a\u{200b}"
    );
    assert_eq!(one_shot.text_range_by_coords(0, 0, 0, 2), "a\u{200b}");
    assert_eq!(incremental.text_range_by_coords(0, 0, 0, 2), "a\u{200b}");

    // Textarea select_all + selected_text after incremental U+200B insert preserves U+200B.
    let mut area = TextareaRenderable::new(
        "zwsp-area",
        RenderableOptions::default(),
        TextareaOptions::default(),
    );
    area.set_text("a");
    area.set_cursor_offset(1);
    area.insert("\u{200b}");
    assert!(area.select_all());
    assert_eq!(area.selected_text().as_deref(), Some("a\u{200b}"));

    // Multi-line line-end zero-width character matches across single-shot and incremental edits.
    let mut multiline = EditBuffer::with_text("a");
    multiline.set_cursor_by_offset(1);
    multiline.insert("\u{200b}");
    multiline.insert("\nb");
    assert_eq!(multiline.text_range_by_coords(0, 0, 0, 2), "a\u{200b}");
    assert_eq!(multiline.cell_offset_to_string_index(1), "a\u{200b}".len());
    assert_eq!(
        multiline.text_range(0, multiline.buffer().len_chars()),
        "a\u{200b}\nb"
    );

    // Negative control: range stopping before U+200B omits it.
    assert_eq!(incremental.text_range(0, 1), "a");
    Ok(())
}
