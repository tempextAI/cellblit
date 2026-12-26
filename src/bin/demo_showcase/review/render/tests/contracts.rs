use super::*;

#[test]
fn direct_cell_contract_matrix() -> TestResult {
    typed_row_oracles()?;
    presentation_oracles()?;
    viewport_and_bounds_oracles()?;
    sanitizer_and_grapheme_oracles()?;
    Ok(())
}

pub(super) fn typed_row_oracles() -> TestResult {
    let tree = vec![
        TreeRow {
            path: path("src")?,
            depth: 0,
            kind: TreeRowKind::Directory { expanded: true },
        },
        TreeRow {
            path: path("src/main.rs")?,
            depth: 1,
            kind: TreeRowKind::File {
                status: PatchStatus::Modified,
            },
        },
    ];
    let diff = vec![
        ModelDiffRow::FileHeader {
            status: PatchStatus::Modified,
            old_path: Some(path("src/old.rs")?),
            new_path: Some(path("src/new.rs")?),
        },
        ModelDiffRow::HunkHeader {
            anchor: "h".to_owned(),
            old_start: 1,
            old_count: 2,
            new_start: 1,
            new_count: 2,
        },
        ModelDiffRow::Context {
            old_line: 1,
            new_line: 1,
            text: "same".to_owned(),
        },
        ModelDiffRow::Addition {
            new_line: 2,
            text: "new".to_owned(),
        },
        ModelDiffRow::Deletion {
            old_line: 2,
            text: "old".to_owned(),
        },
        ModelDiffRow::OldNoNewline { old_line: 2 },
        ModelDiffRow::NewNoNewline { new_line: 2 },
        ModelDiffRow::Binary,
        ModelDiffRow::Empty,
        ModelDiffRow::Decision {
            anchor: "h".to_owned(),
            decision: HunkDecision::AcceptTargetPostimage,
        },
        ModelDiffRow::Diagnostic {
            reason: DiffDiagnostic::DeclaredCountMismatch {
                side: "old",
                declared: 2,
                counted: 1,
            },
        },
    ];
    let frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Unified,
        CompactTab::Tree,
        ReviewFocus::Tree,
        1,
        &status(),
        &tree,
        &diff,
    );
    ensure(
        frame
            .tree_rows
            .iter()
            .map(|row| row.kind)
            .collect::<Vec<_>>()
            == [
                ReviewRenderRowKind::TreeDirectory,
                ReviewRenderRowKind::Focus,
            ],
        "tree and focus row kinds",
    )?;
    ensure(
        frame
            .diff_rows
            .iter()
            .map(|row| row.kind)
            .collect::<Vec<_>>()
            == [
                ReviewRenderRowKind::TreeFile,
                ReviewRenderRowKind::Hunk,
                ReviewRenderRowKind::Context,
                ReviewRenderRowKind::Addition,
                ReviewRenderRowKind::Deletion,
                ReviewRenderRowKind::NoNewline,
                ReviewRenderRowKind::NoNewline,
                ReviewRenderRowKind::Binary,
                ReviewRenderRowKind::Empty,
                ReviewRenderRowKind::Decision,
                ReviewRenderRowKind::Diagnostic,
            ],
        "every typed diff row kind",
    )?;
    let expected = [
        "file M src/old.rs -> src/new.rs",
        "@@ -1,2 +1,2 @@",
        "  1:1 same",
        "+ -:2 new",
        "- 2:- old",
        "\\ no newline after base line 2",
        "\\ no newline after target line 2",
        "binary file; content unavailable",
        "no textual changes",
        "decision: accept target (record only)",
        "diagnostic: old count 2, projected 1",
    ];
    for (row, expected) in frame.diff_rows.iter().zip(expected) {
        ensure(row.text.checked_text() == expected, "typed row text oracle")?;
    }
    Ok(())
}

pub(super) fn presentation_oracles() -> TestResult {
    let tree = vec![TreeRow {
        path: path("a.rs")?,
        depth: 0,
        kind: TreeRowKind::File {
            status: PatchStatus::Added,
        },
    }];
    let diff = vec![ModelDiffRow::Addition {
        new_line: 1,
        text: "yes".to_owned(),
    }];
    let viewport = RowViewport::new(0, usize::MAX)?;

    let mut status_buffer = OptimizedBuffer::new(24, 3);
    let status_frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::StatusOnly,
        CompactTab::Tree,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &tree,
        &diff,
    );
    render_review_frame(
        &mut status_buffer,
        Rect::new(0, 0, 24, 3),
        &status_frame,
        viewport,
    )?;
    ensure_grid(
        &grid(&status_buffer, Rect::new(0, 0, 24, 3)),
        "review: status only     \nbase b -> target t | art\n                        ",
        "StatusOnly literal grid",
    )?;

    let mut compact_buffer = OptimizedBuffer::new(32, 6);
    let compact_frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Diff,
        ReviewFocus::Diff,
        0,
        &short_status(),
        &tree,
        &diff,
    );
    render_review_frame(
        &mut compact_buffer,
        Rect::new(0, 0, 32, 6),
        &compact_frame,
        viewport,
    )?;
    ensure_grid(
        &grid(&compact_buffer, Rect::new(0, 0, 32, 6)),
        concat!(
            "Review                          \n",
            " Tree  [Diff]  Review           \n",
            ">+ -:1 yes                      \n",
            "                                \n",
            "                                \n",
            "base b -> target t | artifact a "
        ),
        "Compact literal grid",
    )?;

    let mut compact_tree_buffer = OptimizedBuffer::new(32, 6);
    let compact_tree_frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Tree,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &tree,
        &diff,
    );
    render_review_frame(
        &mut compact_tree_buffer,
        Rect::new(0, 0, 32, 6),
        &compact_tree_frame,
        viewport,
    )?;
    ensure_grid(
        &grid(&compact_tree_buffer, Rect::new(0, 0, 32, 6)),
        concat!(
            "Review                          \n",
            "[Tree]  Diff   Review           \n",
            ">  A a.rs                       \n",
            "                                \n",
            "                                \n",
            "base b -> target t | artifact a "
        ),
        "Compact Tree-tab literal grid",
    )?;

    let mut compact_review_buffer = OptimizedBuffer::new(32, 6);
    let compact_review_frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Review,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &tree,
        &diff,
    );
    render_review_frame(
        &mut compact_review_buffer,
        Rect::new(0, 0, 32, 6),
        &compact_review_frame,
        viewport,
    )?;
    ensure_grid(
        &grid(&compact_review_buffer, Rect::new(0, 0, 32, 6)),
        concat!(
            "Review                          \n",
            " Tree   Diff  [Review]          \n",
            "decisions are record only       \n",
            "                                \n",
            "                                \n",
            "base b -> target t | artifact a "
        ),
        "Compact Review-tab literal grid",
    )?;

    let mut unified_buffer = OptimizedBuffer::new(80, 5);
    let unified_frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Unified,
        CompactTab::Tree,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &tree,
        &diff,
    );
    render_review_frame(
        &mut unified_buffer,
        Rect::new(0, 0, 80, 5),
        &unified_frame,
        viewport,
    )?;
    ensure_grid(
        &grid(&unified_buffer, Rect::new(0, 0, 80, 5)),
        concat!(
            "Tree                    |Unified diff                                           \n",
            ">  A a.rs               |+ -:1 yes                                              \n",
            "                        |                                                       \n",
            "                        |                                                       \n",
            "base b -> target t | artifact a | files 1 | decisions 0                         "
        ),
        "Unified literal grid",
    )?;
    Ok(())
}

pub(super) fn viewport_and_bounds_oracles() -> TestResult {
    let rows = vec![
        ModelDiffRow::Context {
            old_line: 1,
            new_line: 1,
            text: "zero".to_owned(),
        },
        ModelDiffRow::Context {
            old_line: 2,
            new_line: 2,
            text: "one".to_owned(),
        },
        ModelDiffRow::Context {
            old_line: 3,
            new_line: 3,
            text: "two".to_owned(),
        },
    ];
    let frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Diff,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &[],
        &rows,
    );
    let mut buffer = OptimizedBuffer::new(34, 6);
    render_review_frame(
        &mut buffer,
        Rect::new(2, 0, 30, 6),
        &frame,
        RowViewport::new(1, 2)?,
    )?;
    ensure_grid(
        &grid(&buffer, Rect::new(0, 0, 34, 6)),
        concat!(
            "  Review                          \n",
            "   Tree  [Diff]  Review           \n",
            "    2:2 one                       \n",
            "                                  \n",
            "                                  \n",
            "  base b -> target t | artifact   "
        ),
        "viewport and offset literal grid",
    )?;
    ensure(
        matches!(
            render_review_frame(
                &mut buffer,
                Rect::new(30, 0, 5, 1),
                &frame,
                RowViewport::new(0, 1)?
            ),
            Err(ReviewRenderError::RegionOutsideBuffer { .. })
        ),
        "region outside buffer is a typed error",
    )?;
    let checked = sanitize_review_text(ReviewTextIngress::Status, "x");
    ensure(
        matches!(
            draw_checked(
                &mut buffer,
                Rect::new(2, 1, 4, 2),
                6,
                1,
                &checked,
                Style::NONE
            ),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "column outside region is a typed error",
    )?;
    let mut narrow = OptimizedBuffer::new(40, 4);
    ensure(
        matches!(
            render_review_frame(
                &mut narrow,
                Rect::new(2, 0, TREE_MIN_WIDTH, 4),
                &CheckedReviewFrame {
                    presentation: ReviewPresentation::Unified,
                    compact_tab: CompactTab::Tree,
                    status: sanitize_review_text(ReviewTextIngress::Status, "status"),
                    tree_rows: Vec::new(),
                    diff_rows: Vec::new(),
                },
                RowViewport::new(0, 0)?
            ),
            Err(ReviewRenderError::GeometryTooSmall {
                presentation: ReviewPresentation::Unified,
                width: TREE_MIN_WIDTH,
                height: 4,
            })
        ) && buffer_scalars(&narrow).is_empty(),
        "narrow Unified geometry fails before writing outside the region",
    )?;
    ensure(
        matches!(
            RowViewport::new(2, 1),
            Err(ReviewRenderError::InvalidViewport { .. })
        ),
        "reversed viewport is a typed error",
    )?;
    Ok(())
}

pub(super) fn sanitizer_and_grapheme_oracles() -> TestResult {
    let hostile = vec![ModelDiffRow::Addition {
        new_line: 1,
        text: "A\u{1b}[31mB".to_owned(),
    }];
    let frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Diff,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &[],
        &hostile,
    );
    ensure(
        frame.diff_rows[0].text.checked_text() == "+ -:1 A<C0:ESC>[31mB",
        "untrusted model field renders a visible control marker",
    )?;
    let mut sanitized = OptimizedBuffer::new(32, 4);
    render_review_frame(
        &mut sanitized,
        Rect::new(0, 0, 32, 4),
        &frame,
        RowViewport::new(0, 1)?,
    )?;
    ensure(
        !buffer_scalars(&sanitized).contains(&'\u{1b}'),
        "sanitized render contains no ESC scalar",
    )?;

    let mut raw_control = OptimizedBuffer::new(16, 1);
    unchecked_raw_text_draw(&mut raw_control, "A\u{1b}[31mB");
    ensure(
        buffer_scalars(&raw_control) == ['A', '\u{1b}', '[', '3', '1', 'm', 'B'],
        "positive control proves the same unchecked fragment retains ESC",
    )?;

    let mut wide = OptimizedBuffer::new(4, 2);
    let wide_checked = sanitize_review_text(ReviewTextIngress::DiffRow, "abc界");
    draw_checked(
        &mut wide,
        Rect::new(0, 0, 4, 1),
        0,
        0,
        &wide_checked,
        Style::NONE,
    )?;
    let combining_checked = sanitize_review_text(ReviewTextIngress::DiffRow, "abcx\u{301}");
    draw_checked(
        &mut wide,
        Rect::new(0, 1, 3, 1),
        0,
        1,
        &combining_checked,
        Style::NONE,
    )?;
    ensure_grid(
        &grid(&wide, Rect::new(0, 0, 4, 2)),
        "abc \nabc ",
        "wide and combining graphemes clip whole at the right edge",
    )?;
    ensure(
        wide_checked.display_width() == 5 && combining_checked.display_width() == 4,
        "checked width is measured after sanitization",
    )?;

    let mut zwj = OptimizedBuffer::new(5, 2);
    let mut zwj_pool = GraphemePool::new();
    let zwj_checked =
        sanitize_review_text(ReviewTextIngress::DiffRow, "abc\u{1f469}\u{200d}\u{1f4bb}");
    draw_checked_with_pool(
        &mut zwj,
        Some(&mut zwj_pool),
        Rect::new(0, 0, 4, 1),
        0,
        0,
        &zwj_checked,
        Style::NONE,
    )?;
    draw_checked_with_pool(
        &mut zwj,
        Some(&mut zwj_pool),
        Rect::new(0, 1, 5, 1),
        0,
        1,
        &zwj_checked,
        Style::NONE,
    )?;
    ensure_grid(
        &grid(&zwj, Rect::new(0, 0, 5, 2)),
        "abc  \nabc¤~",
        "an emoji ZWJ sequence clips whole to a blank cell at the right edge",
    )?;
    ensure(
        zwj_checked.checked_text() == "abc\u{1f469}\u{200d}\u{1f4bb}"
            && zwj_checked.display_width() == 5,
        "the joiner survives sanitization and the sequence is two columns wide",
    )?;

    let families = vec![
        ModelDiffRow::Addition {
            new_line: 1,
            text: "A\u{1b}[2JB".to_owned(),
        },
        ModelDiffRow::Addition {
            new_line: 2,
            text: "A\u{1b}]0;owned\u{7}B".to_owned(),
        },
        ModelDiffRow::Addition {
            new_line: 3,
            text: "A\u{9b}31mB".to_owned(),
        },
        ModelDiffRow::Addition {
            new_line: 4,
            text: "A\u{202e}txtB".to_owned(),
        },
    ];
    let family_frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Diff,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &[],
        &families,
    );
    let mut family_buffer = OptimizedBuffer::new(40, 7);
    render_review_frame(
        &mut family_buffer,
        Rect::new(0, 0, 40, 7),
        &family_frame,
        RowViewport::new(0, 4)?,
    )?;
    ensure_grid(
        &grid(&family_buffer, Rect::new(0, 2, 40, 4)),
        concat!(
            "+ -:1 A<C0:ESC>[2JB                     \n",
            "+ -:2 A<C0:ESC>]0;owned<C0:BEL>B        \n",
            "+ -:3 A<C1:CSI>31mB                     \n",
            "+ -:4 A<BIDI:RLO>txtB                   "
        ),
        "CSI, OSC, C1 CSI and bidi override rows render as visible markers",
    )?;
    ensure(
        !buffer_scalars(&family_buffer)
            .iter()
            .any(|scalar| matches!(scalar, '\u{1b}' | '\u{7}' | '\u{9b}' | '\u{202e}')),
        "sanitized render contains no ESC, BEL, C1 CSI or RLO scalar",
    )?;
    Ok(())
}
