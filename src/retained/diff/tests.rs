use super::*;
use crate::buffer::OptimizedBuffer;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellContent;

    const SIMPLE: &str = "\
--- a/file.rs
+++ b/file.rs
@@ -1,3 +1,3 @@
 fn main() {
-    let a = 1;
+    let a = 2;
 }
";

    fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
        (0..buffer.width())
            .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
                Some(CellContent::Char(ch)) => ch,
                _ => ' ',
            })
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    type DiffTestResult = Result<(), Box<dyn std::error::Error>>;

    #[test]
    fn parsing_reads_the_file_paths() -> DiffTestResult {
        let patch = parse_patch(SIMPLE)?;
        assert_eq!(patch.old_file.as_deref(), Some("a/file.rs"));
        assert_eq!(patch.new_file.as_deref(), Some("b/file.rs"));
        Ok(())
    }

    #[test]
    fn parsing_reads_the_hunk_ranges() -> DiffTestResult {
        let patch = parse_patch(SIMPLE)?;
        assert_eq!(patch.hunks.len(), 1);
        let hunk = &patch.hunks[0];
        assert_eq!((hunk.old_start, hunk.old_lines), (1, 3));
        assert_eq!((hunk.new_start, hunk.new_lines), (1, 3));
        assert_eq!(hunk.lines.len(), 4);
        Ok(())
    }

    #[test]
    fn a_hunk_header_without_counts_defaults_to_one_line() -> DiffTestResult {
        let patch = parse_patch("@@ -3 +7 @@\n context\n")?;
        assert_eq!(patch.hunks.len(), 1);
        let hunk = &patch.hunks[0];
        assert_eq!((hunk.old_start, hunk.old_lines), (3, 1));
        assert_eq!((hunk.new_start, hunk.new_lines), (7, 1));
        let rows = unified_rows(&patch);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].content, "context");
        assert_eq!(rows[0].line_number, Some(7));
        Ok(())
    }

    #[test]
    fn a_hunk_header_may_carry_a_section_heading() -> DiffTestResult {
        let patch = parse_patch("@@ -1,2 +1,2 @@ fn main()\n a\n-b\n+c\n")?;
        let hunk = &patch.hunks[0];
        assert_eq!((hunk.old_start, hunk.old_lines), (1, 2));
        assert_eq!((hunk.new_start, hunk.new_lines), (1, 2));
        assert_eq!(hunk.lines.len(), 3);
        let rows = unified_rows(&patch);
        let contents: Vec<&str> = rows.iter().map(|row| row.content.as_str()).collect();
        assert_eq!(contents, vec!["a", "b", "c"]);
        assert_eq!(rows[1].mark, Some(DiffMark::Removed));
        assert_eq!(rows[2].mark, Some(DiffMark::Added));
        Ok(())
    }

    #[test]
    fn several_hunks_are_all_read() -> DiffTestResult {
        let diff = "@@ -1,1 +1,1 @@\n-a\n+b\n@@ -10,1 +10,1 @@\n-c\n+d\n";
        let patch = parse_patch(diff)?;
        assert_eq!(patch.hunks.len(), 2);
        assert_eq!(patch.hunks[0].old_start, 1);
        assert_eq!(patch.hunks[1].old_start, 10);
        let rows = unified_rows(&patch);
        let contents: Vec<&str> = rows.iter().map(|row| row.content.as_str()).collect();
        assert_eq!(contents, vec!["a", "b", "c", "d"]);
        Ok(())
    }

    #[test]
    fn a_multi_file_patch_keeps_only_its_first_file() -> DiffTestResult {
        let diff = "\
--- a/one
+++ b/one
@@ -1,1 +1,1 @@
-a
+b
--- a/two
+++ b/two
@@ -1,1 +1,1 @@
-c
+d
";
        let patch = parse_patch(diff)?;
        assert_eq!(patch.old_file.as_deref(), Some("a/one"));
        assert_eq!(patch.new_file.as_deref(), Some("b/one"));
        assert_eq!(patch.hunks.len(), 1);
        let rows = unified_rows(&patch);
        let contents: Vec<&str> = rows.iter().map(|row| row.content.as_str()).collect();
        assert_eq!(contents, vec!["a", "b"]);
        Ok(())
    }

    #[test]
    fn text_with_no_hunks_does_not_parse() {
        assert_eq!(parse_patch("not a diff\n"), Err(DiffParseError::NoHunks));
    }

    #[test]
    fn a_malformed_hunk_header_names_itself() {
        let result = parse_patch("@@ nonsense @@\n a\n");
        assert_eq!(
            result,
            Err(DiffParseError::MalformedHunkHeader(
                "@@ nonsense @@".to_string()
            ))
        );
        assert_ne!(result, Err(DiffParseError::NoHunks));
    }

    #[test]
    fn the_no_newline_note_produces_no_row() -> DiffTestResult {
        let diff = "@@ -1,1 +1,1 @@\n-a\n\\ No newline at end of file\n+b\n";
        let rows = unified_rows(&parse_patch(diff)?);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].content, "a");
        assert_eq!(rows[0].mark, Some(DiffMark::Removed));
        assert_eq!(rows[1].content, "b");
        assert_eq!(rows[1].mark, Some(DiffMark::Added));
        Ok(())
    }

    #[test]
    fn unified_interleaves_removals_and_additions_in_patch_order() -> DiffTestResult {
        let rows = unified_rows(&parse_patch(SIMPLE)?);
        let contents: Vec<&str> = rows.iter().map(|row| row.content.as_str()).collect();
        assert_eq!(
            contents,
            vec!["fn main() {", "    let a = 1;", "    let a = 2;", "}"]
        );
        Ok(())
    }

    #[test]
    fn unified_marks_the_changed_rows() -> DiffTestResult {
        let rows = unified_rows(&parse_patch(SIMPLE)?);
        assert_eq!(rows[0].mark, None);
        assert_eq!(rows[1].mark, Some(DiffMark::Removed));
        assert_eq!(rows[2].mark, Some(DiffMark::Added));
        assert_eq!(rows[3].mark, None);
        Ok(())
    }

    #[test]
    fn unified_numbers_a_removal_from_the_old_file() -> DiffTestResult {
        let diff = "@@ -10,2 +20,2 @@\n a\n-b\n+c\n";
        let rows = unified_rows(&parse_patch(diff)?);
        // Context takes the new file's number; the removal takes the old
        // file's, which has advanced past the context line.
        assert_eq!(rows[0].line_number, Some(20));
        assert_eq!(rows[1].line_number, Some(11));
        assert_eq!(rows[2].line_number, Some(21));
        Ok(())
    }

    #[test]
    fn unified_marks_the_first_row_of_every_hunk() -> DiffTestResult {
        let diff = "@@ -1,1 +1,1 @@\n-a\n+b\n@@ -10,1 +10,1 @@\n-c\n+d\n";
        let rows = unified_rows(&parse_patch(diff)?);
        assert!(rows[0].hunk_start);
        assert!(rows[2].hunk_start);
        assert_eq!(hunk_row_offsets(&rows), vec![0, 2]);
        Ok(())
    }

    #[test]
    fn split_puts_the_old_file_left_and_the_new_file_right() -> DiffTestResult {
        let (left, right) = split_rows(&parse_patch(SIMPLE)?);
        assert_eq!(left.len(), 3);
        assert_eq!(right.len(), 3);
        assert_eq!(left[1].content, "    let a = 1;");
        assert_eq!(left[1].mark, Some(DiffMark::Removed));
        assert_eq!(right[1].content, "    let a = 2;");
        assert_eq!(right[1].mark, Some(DiffMark::Added));
        assert_ne!(left[1].content, right[1].content);
        Ok(())
    }

    #[test]
    fn split_keeps_the_two_sides_level() -> DiffTestResult {
        let diff = "@@ -1,3 +1,2 @@\n-a\n-b\n+c\n d\n";
        let (left, right) = split_rows(&parse_patch(diff)?);
        assert_eq!(left.len(), 3);
        assert_eq!(right.len(), 3);
        assert_eq!(left[2].content, "d");
        assert_eq!(right[2].content, "d");
        assert_eq!(left[2].line_number, Some(3));
        assert_eq!(right[2].line_number, Some(2));
        Ok(())
    }

    #[test]
    fn split_pads_the_side_with_fewer_lines() -> DiffTestResult {
        let diff = "@@ -1,3 +1,2 @@\n-a\n-b\n+c\n d\n";
        let (left, right) = split_rows(&parse_patch(diff)?);
        // Two removals face one addition, so the right side gains a padding
        // row that belongs to neither file.
        assert_eq!(right[0].content, "c");
        assert_eq!(right[1], DiffRow::padding());
        assert_eq!(right[2].content, "d");
        assert_eq!(left[0].content, "a");
        assert_eq!(left[1].content, "b");
        assert_eq!(left[1].mark, Some(DiffMark::Removed));
        Ok(())
    }

    #[test]
    fn split_numbers_context_from_each_side_separately() -> DiffTestResult {
        let diff = "@@ -10,1 +20,1 @@\n a\n";
        let (left, right) = split_rows(&parse_patch(diff)?);
        assert_eq!(left.len(), 1);
        assert_eq!(right.len(), 1);
        assert_eq!(left[0].content, "a");
        assert_eq!(right[0].content, "a");
        assert_eq!(left[0].line_number, Some(10));
        assert_eq!(right[0].line_number, Some(20));
        assert_ne!(left[0].line_number, right[0].line_number);
        Ok(())
    }

    #[test]
    fn split_marks_the_first_row_of_every_hunk_on_the_left() -> DiffTestResult {
        let diff = "@@ -1,1 +1,1 @@\n-a\n+b\n@@ -10,1 +10,1 @@\n-c\n+d\n";
        let (left, _) = split_rows(&parse_patch(diff)?);
        assert_eq!(hunk_row_offsets(&left), vec![0, 1]);
        Ok(())
    }

    #[test]
    fn a_renderable_lays_out_the_unified_view_by_default() {
        let diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        assert_eq!(diff.view(), DiffView::Unified);
        assert_eq!(diff.row_count(), 4);
        assert!(diff.right().is_none());
        assert!(diff.parse_error().is_none());
    }

    #[test]
    fn switching_to_split_builds_the_right_column() -> DiffTestResult {
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.set_view(DiffView::Split);
        assert_eq!(diff.view(), DiffView::Split);
        let right = diff.right().ok_or("missing right column in split view")?;
        assert_eq!(diff.row_count(), 3);
        assert_eq!(right.line_count(), diff.row_count());
        assert!(diff.left().content().contains("let a = 1;"));
        assert!(right.content().contains("let a = 2;"));
        assert_ne!(diff.left().content(), right.content());
        Ok(())
    }

    #[test]
    fn switching_back_to_unified_drops_the_right_column() {
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.set_view(DiffView::Split);
        diff.set_view(DiffView::Unified);
        assert!(diff.right().is_none());
    }

    #[test]
    fn the_gutter_shows_the_numbers_the_layout_chose() {
        let diff = DiffRenderable::from_diff(
            "diff",
            "@@ -100,2 +200,2 @@\n a\n-b\n+c\n",
            RenderableOptions::default(),
        );
        assert_eq!(diff.left().view().displayed_line_number(0), Some(200));
        assert_eq!(diff.left().view().displayed_line_number(1), Some(101));
        assert_eq!(diff.left().view().displayed_line_number(2), Some(201));
    }

    #[test]
    fn a_padding_row_shows_no_number() -> DiffTestResult {
        let mut diff = DiffRenderable::from_diff(
            "diff",
            "@@ -1,3 +1,2 @@\n-a\n-b\n+c\n d\n",
            RenderableOptions::default(),
        );
        diff.set_view(DiffView::Split);
        let right = diff.right().ok_or("missing right column")?;
        assert_eq!(right.view().displayed_line_number(0), Some(1));
        assert_eq!(right.view().displayed_line_number(1), None);
        assert_eq!(right.view().displayed_line_number(2), Some(2));
        assert_eq!(diff.left().view().displayed_line_number(1), Some(2));
        Ok(())
    }

    #[test]
    fn an_unparseable_diff_still_shows_its_text() {
        let diff = DiffRenderable::from_diff(
            "diff",
            "this arrived truncated",
            RenderableOptions::default(),
        );
        assert_eq!(diff.parse_error(), Some(&DiffParseError::NoHunks));
        assert_eq!(diff.left().content(), "this arrived truncated");
    }

    #[test]
    fn recovering_from_an_unparseable_diff_clears_the_error() {
        let mut diff = DiffRenderable::from_diff("diff", "truncated", RenderableOptions::default());
        assert!(diff.parse_error().is_some());
        diff.set_diff(SIMPLE);
        assert!(diff.parse_error().is_none());
        assert_eq!(diff.row_count(), 4);
    }

    #[test]
    fn rendering_unified_paints_the_rows() {
        let mut buffer = OptimizedBuffer::new(60, 8);
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.set_show_line_numbers(false);
        diff.render(&mut buffer, 0.0);

        assert!(row_text(&buffer, 0).contains("fn main"));
        assert!(row_text(&buffer, 1).contains("let a = 1"));
        assert!(row_text(&buffer, 2).contains("let a = 2"));
    }

    #[test]
    fn rendering_split_puts_the_two_columns_on_one_row() {
        let mut buffer = OptimizedBuffer::new(60, 8);
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.set_show_line_numbers(false);
        diff.set_view(DiffView::Split);
        diff.render(&mut buffer, 0.0);

        let row = row_text(&buffer, 1);
        assert!(row.contains("let a = 1"), "{row:?}");
        assert!(row.contains("let a = 2"), "{row:?}");
    }

    #[test]
    fn a_removed_row_is_tinted() -> DiffTestResult {
        let mut buffer = OptimizedBuffer::new(60, 8);
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.set_show_line_numbers(false);
        diff.render(&mut buffer, 0.0);

        let context_bg = buffer.get(0, 0).ok_or("missing context cell")?.bg;
        let removed_bg = buffer.get(0, 1).ok_or("missing removed cell")?.bg;
        assert_ne!(context_bg, removed_bg);
        Ok(())
    }

    #[test]
    fn syncing_scroll_moves_both_columns() -> DiffTestResult {
        let long = "@@ -1,5 +1,5 @@\n a\n b\n c\n-d\n+D\n e\n";
        let mut diff = DiffRenderable::from_diff("diff", long, RenderableOptions::default());
        diff.set_view(DiffView::Split);
        diff.set_sync_scroll(true);
        diff.state.height = Some(2);

        let mut buffer = OptimizedBuffer::new(60, 8);
        diff.render(&mut buffer, 0.0);
        diff.scroll_by(2);

        assert_eq!(diff.scroll_offset(), 2);
        let right = diff.right().ok_or("missing right column")?;
        assert_eq!(right.scroll_offset(), 2);
        Ok(())
    }

    #[test]
    fn without_syncing_only_the_left_column_scrolls() -> DiffTestResult {
        let long = "@@ -1,5 +1,5 @@\n a\n b\n c\n-d\n+D\n e\n";
        let mut diff = DiffRenderable::from_diff("diff", long, RenderableOptions::default());
        diff.set_view(DiffView::Split);
        diff.state.height = Some(2);

        let mut buffer = OptimizedBuffer::new(60, 8);
        diff.render(&mut buffer, 0.0);
        diff.scroll_by(2);

        assert_eq!(diff.scroll_offset(), 2);
        let right = diff.right().ok_or("missing right column")?;
        assert_eq!(right.scroll_offset(), 0);
        Ok(())
    }

    #[test]
    fn jumping_to_a_hunk_scrolls_to_its_row() {
        let diff_text = "@@ -1,1 +1,1 @@\n-a\n+b\n@@ -10,1 +10,1 @@\n-c\n+d\n";
        let mut diff = DiffRenderable::from_diff("diff", diff_text, RenderableOptions::default());
        diff.state.height = Some(1);
        let mut buffer = OptimizedBuffer::new(60, 8);
        diff.render(&mut buffer, 0.0);

        assert!(diff.scroll_to_hunk(1));
        assert_eq!(diff.scroll_offset(), 2);
        assert!(!diff.scroll_to_hunk(9));
    }

    #[test]
    fn measuring_counts_the_rows() {
        let diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        assert_eq!(diff.measure(80), 4);
        assert_eq!(diff.measure(10), 4);
    }

    #[test]
    fn a_language_highlights_both_columns() -> DiffTestResult {
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.set_view(DiffView::Split);
        diff.set_filetype(Some("rust"));
        assert!(diff.left().has_tokenizer());
        let right = diff.right().ok_or("missing right column")?;
        assert!(right.has_tokenizer());
        // Rebuilding for the language must not lose the layout's numbering.
        assert_eq!(diff.left().view().displayed_line_number(0), Some(1));
        Ok(())
    }

    #[test]
    fn a_zero_sized_box_paints_nothing() {
        let mut buffer = OptimizedBuffer::new(60, 8);
        let mut diff = DiffRenderable::from_diff("diff", SIMPLE, RenderableOptions::default());
        diff.state.width = Some(0);
        diff.render(&mut buffer, 0.0);
        assert_eq!(
            buffer.get(0, 0).map(|cell| cell.content),
            Some(CellContent::Empty)
        );
    }

    #[test]
    fn diff_options_wrap_mode_configures_wrapping_at_construction() -> DiffTestResult {
        let patch = "\
@@ -1,2 +1,2 @@
-alpha beta gamma delta epsilon
+short
 tail
";
        let wrapped = DiffRenderable::new(
            "diff-wrap",
            DiffOptions {
                diff: patch.to_owned(),
                view: DiffView::Split,
                show_line_numbers: false,
                wrap_mode: Some(WrapMode::Word),
                renderable: RenderableOptions {
                    width: Some(24),
                    ..RenderableOptions::default()
                },
                ..DiffOptions::default()
            },
        );
        assert_eq!(wrapped.wrap_mode(), WrapMode::Word);
        assert_eq!(wrapped.left().wrap_mode(), WrapMode::Word);
        let wrapped_right = wrapped
            .right()
            .ok_or("missing right column in split view")?;
        assert_eq!(wrapped_right.wrap_mode(), WrapMode::Word);
        assert!(
            wrapped.row_count() > 2,
            "wrapped split diff must expand past 2 logical rows, got {}",
            wrapped.row_count()
        );
        assert!(
            wrapped_right.line_count() > 2,
            "split alignment must insert padding rows on the shorter right side at construction"
        );
        assert_eq!(
            wrapped_right.view().displayed_line_number(1),
            None,
            "inserted padding row must carry no line number"
        );

        // Negative control: default DiffOptions leaves wrapping off at construction.
        let unwrapped = DiffRenderable::new(
            "diff-nowrap",
            DiffOptions {
                diff: patch.to_owned(),
                view: DiffView::Split,
                show_line_numbers: false,
                renderable: RenderableOptions {
                    width: Some(24),
                    ..RenderableOptions::default()
                },
                ..DiffOptions::default()
            },
        );
        assert_eq!(unwrapped.wrap_mode(), WrapMode::None);
        assert_eq!(unwrapped.left().wrap_mode(), WrapMode::None);
        let unwrapped_right = unwrapped
            .right()
            .ok_or("missing right column in unwrapped split view")?;
        assert_eq!(unwrapped_right.wrap_mode(), WrapMode::None);
        assert_eq!(unwrapped.row_count(), 2);
        assert_ne!(wrapped.row_count(), unwrapped.row_count());
        Ok(())
    }

    #[test]
    fn diff_options_char_wrap_shifts_unified_hunk_offsets_at_construction() -> DiffTestResult {
        let patch = "\
@@ -1,1 +1,0 @@
-abcdefghijklmnopqrstuvwxyz
@@ -10,0 +10,1 @@
+z
";
        let wrapped = DiffRenderable::new(
            "diff-char",
            DiffOptions {
                diff: patch.to_owned(),
                view: DiffView::Unified,
                show_line_numbers: false,
                wrap_mode: Some(WrapMode::Char),
                renderable: RenderableOptions {
                    width: Some(10),
                    ..RenderableOptions::default()
                },
                ..DiffOptions::default()
            },
        );
        assert_eq!(wrapped.wrap_mode(), WrapMode::Char);
        let second_wrapped = wrapped
            .hunk_row_offsets()
            .get(1)
            .copied()
            .ok_or("missing second hunk offset in wrapped diff")?;
        assert!(
            second_wrapped > 1,
            "char wrapping must shift the second hunk past logical row 1, got {second_wrapped}"
        );

        // Negative control: WrapMode::None keeps the second hunk at logical row 1.
        let unwrapped = DiffRenderable::new(
            "diff-char-none",
            DiffOptions {
                diff: patch.to_owned(),
                view: DiffView::Unified,
                show_line_numbers: false,
                wrap_mode: Some(WrapMode::None),
                renderable: RenderableOptions {
                    width: Some(10),
                    ..RenderableOptions::default()
                },
                ..DiffOptions::default()
            },
        );
        assert_eq!(unwrapped.wrap_mode(), WrapMode::None);
        assert_eq!(unwrapped.hunk_row_offsets(), &[0, 1]);
        assert_ne!(wrapped.hunk_row_offsets(), unwrapped.hunk_row_offsets());
        Ok(())
    }
}
