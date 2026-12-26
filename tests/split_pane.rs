use cellblit::{Rect, SplitDirection, SplitPane};

#[test]
fn horizontal_layout_allocates_columns_and_dividers() {
    let split = SplitPane::new(
        Rect::new(2, 1, 30, 10),
        SplitDirection::Horizontal,
        [1, 2, 1],
    )
    .with_min_size(4)
    .with_handle_size(1);

    let layout = split.layout();

    assert_eq!(
        layout.panes(),
        &[
            Rect::new(2, 1, 7, 10),
            Rect::new(10, 1, 14, 10),
            Rect::new(25, 1, 7, 10),
        ]
    );
    assert_eq!(
        layout.dividers(),
        &[Rect::new(9, 1, 1, 10), Rect::new(24, 1, 1, 10)]
    );
}

#[test]
fn vertical_layout_reserves_horizontal_divider_rows() {
    let split = SplitPane::new(Rect::new(0, 3, 20, 12), SplitDirection::Vertical, [1, 1])
        .with_min_size(5)
        .with_handle_size(1);

    let layout = split.layout();

    assert_eq!(
        layout.panes(),
        &[Rect::new(0, 3, 20, 6), Rect::new(0, 10, 20, 5)]
    );
    assert_eq!(layout.dividers(), &[Rect::new(0, 9, 20, 1)]);
}

#[test]
fn resize_adjacent_clamps_to_minimum_size() {
    let mut split = SplitPane::new(Rect::new(0, 0, 30, 8), SplitDirection::Horizontal, [1, 1])
        .with_min_size(5)
        .with_handle_size(1);

    assert!(split.resize_adjacent(0, 20));

    let layout = split.layout();
    assert_eq!(
        layout.panes(),
        &[Rect::new(0, 0, 24, 8), Rect::new(25, 0, 5, 8)]
    );
    assert_eq!(layout.dividers(), &[Rect::new(24, 0, 1, 8)]);
}

#[test]
fn empty_or_zero_weight_ratios_fall_back_to_even_panes() {
    let split = SplitPane::new(Rect::new(0, 0, 9, 4), SplitDirection::Horizontal, [0, 0, 0]);

    let layout = split.layout();

    assert_eq!(
        layout.panes(),
        &[
            Rect::new(0, 0, 3, 4),
            Rect::new(4, 0, 2, 4),
            Rect::new(7, 0, 2, 4),
        ]
    );
    assert_eq!(
        layout.dividers(),
        &[Rect::new(3, 0, 1, 4), Rect::new(6, 0, 1, 4)]
    );
}
