use super::*;

#[test]
fn render_negative_paths_return_typed_errors() -> TestResult {
    ensure(
        matches!(
            RowViewport::new(1, 0),
            Err(ReviewRenderError::InvalidViewport { start: 1, end: 0 })
        ),
        "control: RowViewport::new rejects reversed bounds",
    )?;

    let frame = CheckedReviewFrame::from_projections(
        ReviewPresentation::Compact,
        CompactTab::Tree,
        ReviewFocus::Tree,
        0,
        &short_status(),
        &[],
        &[],
    );
    let mut buffer = OptimizedBuffer::new(2, 2);
    let outside = Rect::new(2, 0, 1, 1);
    ensure(
        matches!(
            render_review_frame(&mut buffer, outside, &frame, RowViewport::new(0, 0)?),
            Err(ReviewRenderError::RegionOutsideBuffer { .. })
        ),
        "control: render_review_frame rejects an outside region",
    )?;
    let mut pool = GraphemePool::new();
    ensure(
        matches!(
            render_review_frame_with_pool(
                &mut buffer,
                &mut pool,
                outside,
                &frame,
                RowViewport::new(0, 0)?
            ),
            Err(ReviewRenderError::RegionOutsideBuffer { .. })
        ),
        "control: render_review_frame_with_pool rejects an outside region",
    )?;
    ensure(
        matches!(
            render_review_frame_with_pool_panes(
                &mut buffer,
                &mut pool,
                outside,
                &frame,
                PaneViewports::same(RowViewport::new(0, 0)?)
            ),
            Err(ReviewRenderError::RegionOutsideBuffer { .. })
        ),
        "control: render_review_frame_with_pool_panes rejects an outside region",
    )?;
    ensure(
        matches!(
            render_review_frame_inner(
                &mut buffer,
                None,
                outside,
                &frame,
                PaneViewports::same(RowViewport::new(0, 0)?)
            ),
            Err(ReviewRenderError::RegionOutsideBuffer { .. })
        ),
        "control: render_review_frame_inner rejects an outside region",
    )?;

    let checked = sanitize_review_text(ReviewTextIngress::Status, "x");
    let empty = Rect::new(0, 0, 0, 1);
    ensure(
        matches!(
            render_status_only(&mut buffer, None, empty, &checked),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: render_status_only rejects an empty region",
    )?;
    ensure(
        matches!(
            render_compact(
                &mut buffer,
                None,
                empty,
                &frame,
                PaneViewports::same(RowViewport::new(0, 0)?)
            ),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: render_compact rejects an empty region",
    )?;
    let unified = CheckedReviewFrame {
        presentation: ReviewPresentation::Unified,
        compact_tab: CompactTab::Tree,
        status: checked.clone(),
        tree_rows: Vec::new(),
        diff_rows: Vec::new(),
    };
    ensure(
        matches!(
            render_unified(
                &mut buffer,
                None,
                Rect::new(0, 0, TREE_MIN_WIDTH, 1),
                &unified,
                PaneViewports::same(RowViewport::new(0, 0)?)
            ),
            Err(ReviewRenderError::GeometryTooSmall {
                presentation: ReviewPresentation::Unified,
                ..
            })
        ),
        "control: render_unified rejects narrow geometry",
    )?;
    ensure(
        matches!(
            draw_status_row(&mut buffer, None, empty, &checked),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: draw_status_row rejects an empty region",
    )?;
    let row = CheckedReviewRow::new(ReviewRenderRowKind::Context, checked.clone());
    ensure(
        matches!(
            render_rows(
                &mut buffer,
                None,
                RowPlacement {
                    region: empty,
                    x: 0,
                    y: 0,
                    height: 1
                },
                &[row],
                RowViewport::new(0, 1)?
            ),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: render_rows rejects an empty region",
    )?;
    ensure(
        matches!(
            draw_checked(&mut buffer, empty, 0, 0, &checked, Style::NONE),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: draw_checked rejects an empty region",
    )?;
    ensure(
        matches!(
            draw_checked_with_pool(
                &mut buffer,
                Some(&mut pool),
                empty,
                0,
                0,
                &checked,
                Style::NONE
            ),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: draw_checked_with_pool rejects an empty region",
    )?;
    ensure(
        matches!(
            validate_region(&buffer, outside),
            Err(ReviewRenderError::RegionOutsideBuffer { .. })
        ),
        "control: validate_region rejects an outside region",
    )?;
    ensure(
        matches!(
            validate_coordinate(empty, 0, 0),
            Err(ReviewRenderError::CoordinateOutsideRegion { .. })
        ),
        "control: validate_coordinate rejects an empty region",
    )
}
