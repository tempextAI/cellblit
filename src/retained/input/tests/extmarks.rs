use std::sync::Arc;

use super::super::{InputOptions, TextareaOptions};
use super::{row_text, textarea};
use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::highlight::SyntaxStyleRegistry;
use crate::retained::EditBufferRenderable;
use crate::retained::base::Renderable;
use crate::style::Style;
use crate::text::ExtmarkOptions;

#[test]
fn textarea_extmarks_adjust_on_edits_and_restore_on_undo_redo()
-> Result<(), Box<dyn std::error::Error>> {
    let mut registry = SyntaxStyleRegistry::new();
    let red = registry.register("plain", Style::fg(Rgba::from_rgb_u8(200, 10, 10)));
    let green = registry.register("mention", Style::fg(Rgba::from_rgb_u8(10, 200, 10)));

    let mut area = textarea(
        20,
        4,
        TextareaOptions {
            common: InputOptions {
                value: "say @bob hi".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.set_syntax_style(Arc::new(registry));

    let mention_type = area.extmarks_mut().register_type("mention");
    let plain = area
        .extmarks_mut()
        .create(ExtmarkOptions::new(0, 3).style_id(red).metadata("greeting"));
    let mention = area.extmarks_mut().create(
        ExtmarkOptions::new(4, 8)
            .virtual_mark(true)
            .style_id(green)
            .type_id(mention_type)
            .metadata("user:bob"),
    );

    {
        let marks = area.extmarks();
        assert_eq!(marks.get_all().len(), 2);
        assert_eq!(marks.get_virtual().len(), 1);
        assert_eq!(marks.type_id("mention"), Some(mention_type));
        assert_eq!(marks.type_name(mention_type), Some("mention"));
        assert_eq!(marks.metadata_for(plain), Some("greeting"));
        assert_eq!(marks.metadata_for(mention), Some("user:bob"));
    }

    // Insert at offset 0 shifts both marks right.
    area.set_cursor_offset(0);
    assert_eq!(area.insert("XX"), 2);
    assert_eq!(area.plain_text(), "XXsay @bob hi");
    {
        let marks = area.extmarks();
        let plain_mark = marks.get(plain).ok_or("plain mark missing after insert")?;
        let mention_mark = marks
            .get(mention)
            .ok_or("mention mark missing after insert")?;
        assert_eq!((plain_mark.start, plain_mark.end), (2, 5));
        assert_eq!((mention_mark.start, mention_mark.end), (6, 10));
        assert_eq!(marks.type_name(mention_type), Some("mention"));
    }

    // Newline at the end of `plain` keeps `plain` unchanged and shifts `mention`.
    area.set_cursor_offset(5);
    assert!(area.new_line());
    assert_eq!(area.plain_text(), "XXsay\n @bob hi");
    {
        let marks = area.extmarks();
        let plain_mark = marks.get(plain).ok_or("plain mark missing after newline")?;
        let mention_mark = marks
            .get(mention)
            .ok_or("mention mark missing after newline")?;
        assert_eq!((plain_mark.start, plain_mark.end), (2, 5));
        assert_eq!((mention_mark.start, mention_mark.end), (7, 11));
    }

    // Backspace deletes the newline and shifts `mention` back.
    area.delete_backward();
    assert_eq!(area.plain_text(), "XXsay @bob hi");
    {
        let marks = area.extmarks();
        let mention_mark = marks
            .get(mention)
            .ok_or("mention mark missing after backspace")?;
        assert_eq!((mention_mark.start, mention_mark.end), (6, 10));
    }

    // Forward delete at offset 0 shifts both marks left by one.
    area.set_cursor_offset(0);
    area.delete_forward();
    assert_eq!(area.plain_text(), "Xsay @bob hi");
    {
        let marks = area.extmarks();
        let plain_mark = marks
            .get(plain)
            .ok_or("plain mark missing after delete_forward")?;
        let mention_mark = marks
            .get(mention)
            .ok_or("mention mark missing after delete_forward")?;
        assert_eq!((plain_mark.start, plain_mark.end), (1, 4));
        assert_eq!((mention_mark.start, mention_mark.end), (5, 9));
    }

    // Deleting selected text shifts both marks left by the selection length.
    area.set_selection(0, 1);
    assert!(area.delete_selection());
    assert_eq!(area.plain_text(), "say @bob hi");
    {
        let marks = area.extmarks();
        let plain_mark = marks
            .get(plain)
            .ok_or("plain mark missing after delete_selection")?;
        let mention_mark = marks
            .get(mention)
            .ok_or("mention mark missing after delete_selection")?;
        assert_eq!((plain_mark.start, plain_mark.end), (0, 3));
        assert_eq!((mention_mark.start, mention_mark.end), (4, 8));
    }

    // Backspace at the end of a virtual mark removes the whole mark atomically.
    area.set_cursor_offset(8);
    area.delete_backward();
    assert_eq!(area.plain_text(), "say  hi");
    assert!(
        area.extmarks().get(mention).is_none(),
        "virtual mark should be removed by atomic backspace"
    );

    // Undo restores the text, the deleted virtual mark, its original ID, type, and metadata.
    assert!(area.undo());
    assert_eq!(area.plain_text(), "say @bob hi");
    {
        let marks = area.extmarks();
        let restored = marks
            .get(mention)
            .ok_or("undo must restore deleted virtual mark")?;
        assert_eq!(restored.id, mention);
        assert_eq!((restored.start, restored.end), (4, 8));
        assert!(restored.is_virtual);
        assert_eq!(restored.type_id, mention_type);
        assert_eq!(restored.metadata.as_deref(), Some("user:bob"));
    }

    // Redo removes the virtual mark again, and a second undo restores it again.
    assert!(area.redo());
    assert_eq!(area.plain_text(), "say  hi");
    assert!(
        area.extmarks().get(mention).is_none(),
        "redo must re-delete the virtual mark"
    );
    assert!(area.undo());
    assert_eq!(area.plain_text(), "say @bob hi");
    assert_eq!(
        area.extmarks().get(mention).map(|m| (m.start, m.end)),
        Some((4, 8))
    );
    Ok(())
}

#[test]
fn textarea_virtual_extmarks_skip_on_cursor_movement_and_render_highlights()
-> Result<(), Box<dyn std::error::Error>> {
    let base = Rgba::from_rgb_u8(10, 20, 30);
    let red = Rgba::from_rgb_u8(200, 10, 10);
    let green = Rgba::from_rgb_u8(10, 200, 10);

    let mut registry = SyntaxStyleRegistry::new();
    let red_id = registry.register("plain", Style::fg(red));
    let green_id = registry.register("mention", Style::fg(green));
    let styles = Arc::new(registry);

    let mut area = textarea(
        20,
        3,
        TextareaOptions {
            common: InputOptions {
                value: "say @bob hi".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.set_text_color(Some(base));
    area.set_syntax_style(Arc::clone(&styles));

    let plain = area
        .extmarks_mut()
        .create(ExtmarkOptions::new(0, 3).style_id(red_id));
    let virt = area.extmarks_mut().create(
        ExtmarkOptions::new(4, 8)
            .virtual_mark(true)
            .style_id(green_id),
    );
    assert_eq!(plain.raw(), 1);
    assert_eq!(virt.raw(), 2);

    // Moving right/left and setting offset across a virtual mark skips over it.
    area.set_cursor_offset(3);
    area.move_right();
    assert_eq!(area.cursor_offset(), 8);
    area.move_left();
    assert_eq!(area.cursor_offset(), 3);
    area.set_cursor_offset(6);
    assert_eq!(area.cursor_offset(), 8);
    area.set_cursor_offset(10);
    area.set_cursor_offset(6);
    assert_eq!(area.cursor_offset(), 3);

    // Negative control: a regular (non-virtual) extmark is not skipped.
    area.set_cursor_offset(0);
    area.move_right();
    assert_eq!(area.cursor_offset(), 1);
    area.set_cursor_offset(2);
    assert_eq!(area.cursor_offset(), 2);

    // Rendering applies both plain and virtual extmark highlights.
    let mut frame = OptimizedBuffer::new(20, 3);
    area.render(&mut frame, 0.0);
    assert_eq!(frame.get(0, 0).ok_or("cell (0,0) missing")?.fg, red);
    assert_eq!(frame.get(2, 0).ok_or("cell (2,0) missing")?.fg, red);
    assert_eq!(frame.get(3, 0).ok_or("cell (3,0) missing")?.fg, base);
    assert_eq!(frame.get(4, 0).ok_or("cell (4,0) missing")?.fg, green);
    assert_eq!(frame.get(7, 0).ok_or("cell (7,0) missing")?.fg, green);
    assert_eq!(frame.get(9, 0).ok_or("cell (9,0) missing")?.fg, base);

    // After an insert, highlights move with the shifted marks on re-render.
    area.set_cursor_offset(0);
    area.insert("!");
    let mut moved_frame = OptimizedBuffer::new(20, 3);
    area.render(&mut moved_frame, 0.0);
    assert_eq!(moved_frame.get(0, 0).ok_or("cell (0,0) missing")?.fg, base);
    assert_eq!(moved_frame.get(1, 0).ok_or("cell (1,0) missing")?.fg, red);
    assert_eq!(moved_frame.get(5, 0).ok_or("cell (5,0) missing")?.fg, green);

    // Styled mark created before attaching the syntax style registry still renders highlighted.
    let mut late = textarea(
        20,
        2,
        TextareaOptions {
            common: InputOptions {
                value: "hello".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    late.set_text_color(Some(base));
    late.extmarks_mut()
        .create(ExtmarkOptions::new(1, 4).style_id(red_id));
    late.set_syntax_style(styles);
    let mut late_frame = OptimizedBuffer::new(20, 2);
    late.render(&mut late_frame, 0.0);
    assert_eq!(late_frame.get(0, 0).ok_or("cell (0,0) missing")?.fg, base);
    assert_eq!(late_frame.get(1, 0).ok_or("cell (1,0) missing")?.fg, red);
    assert_eq!(late_frame.get(3, 0).ok_or("cell (3,0) missing")?.fg, red);
    assert_eq!(late_frame.get(4, 0).ok_or("cell (4,0) missing")?.fg, base);
    Ok(())
}

#[test]
fn textarea_extmark_delete_negative_control_leaves_zero_marks()
-> Result<(), Box<dyn std::error::Error>> {
    let base = Rgba::from_rgb_u8(10, 20, 30);
    let red = Rgba::from_rgb_u8(200, 10, 10);

    let mut registry = SyntaxStyleRegistry::new();
    let red_id = registry.register("tag", Style::fg(red));

    let mut area = textarea(
        20,
        3,
        TextareaOptions {
            common: InputOptions {
                value: "hello world".into(),
                ..Default::default()
            },
            ..Default::default()
        },
    );
    area.set_text_color(Some(base));
    area.set_syntax_style(Arc::new(registry));

    let id = area
        .extmarks_mut()
        .create(ExtmarkOptions::new(0, 5).style_id(red_id));

    let mut before_delete = OptimizedBuffer::new(20, 3);
    area.render(&mut before_delete, 0.0);
    assert_eq!(before_delete.get(0, 0).ok_or("cell (0,0) missing")?.fg, red);

    // First delete returns true; second delete returns false (negative control).
    assert!(area.extmarks_mut().delete(id));
    assert!(!area.extmarks_mut().delete(id));
    assert!(
        area.extmarks().get(id).is_none(),
        "deleted extmark should no longer be readable"
    );
    assert!(
        area.extmarks().get_all().is_empty(),
        "expected zero extmarks after delete, got {:?}",
        area.extmarks().get_all()
    );

    // Edits after removal leave zero extmarks and no stale highlights.
    area.set_cursor_offset(0);
    area.insert("XX");
    area.delete_backward();
    assert!(area.new_line());
    area.set_selection(0, 1);
    assert!(area.delete_selection());

    let first_borrow = area.extmarks();
    let second_borrow = area.extmarks();
    assert!(
        first_borrow.get_all().is_empty(),
        "expected zero extmarks after edits, got {:?}",
        first_borrow.get_all()
    );
    assert!(
        second_borrow.get_all().is_empty(),
        "concurrent read-only extmarks borrow must agree, got {:?}",
        second_borrow.get_all()
    );
    assert_eq!(area.plain_text(), "\nhello world");
    drop(second_borrow);
    drop(first_borrow);

    let mut after_delete = OptimizedBuffer::new(20, 3);
    area.render(&mut after_delete, 0.0);
    assert_eq!(row_text(&after_delete, 1), "hello world");
    assert_eq!(after_delete.get(0, 1).ok_or("cell (0,1) missing")?.fg, base);
    Ok(())
}
