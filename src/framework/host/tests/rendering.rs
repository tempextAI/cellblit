use super::*;

#[test]
fn bounds_aggregate_render_work() -> Result<(), TerminalHostError> {
    let limits = TerminalHostLimits {
        max_render_work: 27,
        ..TerminalHostLimits::default()
    };
    let candidate = |content: &str| {
        document(
            vec![box_node(
                "box",
                RenderableOptions {
                    width: Some(2),
                    height: Some(3),
                    visible: false,
                    ..Default::default()
                },
                BoxWidgetOptions {
                    title: Some("x".to_owned()),
                    ..Default::default()
                },
                vec![text("hidden-child", content)],
            )],
            Rgba::BLACK,
        )
    };

    let mut host = TerminalHost::try_with_limits(limits)?;
    assert!(matches!(
        replace(&mut host, candidate("data")),
        Ok(commit) if commit.node_count() == 2 && commit.revision() == 1
    ));
    assert!(matches!(
        replace(&mut host, candidate("data!")),
        Err(TerminalHostError::RenderWorkLimitExceeded { work: 28, max: 27 })
    ));
    assert_eq!(host.revision(), 1);

    let default_box_limits = TerminalHostLimits {
        max_render_work: 6,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            default_box_limits,
            document(
                vec![box_node(
                    "default-size",
                    RenderableOptions::default(),
                    BoxWidgetOptions::default(),
                    Vec::new()
                )],
                Rgba::BLACK
            )
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            default_box_limits,
            document(
                vec![box_node(
                    "default-size",
                    RenderableOptions::default(),
                    BoxWidgetOptions {
                        title: Some("x".to_owned()),
                        ..Default::default()
                    },
                    Vec::new()
                )],
                Rgba::BLACK
            )
        ),
        Err(TerminalHostError::RenderWorkLimitExceeded { work: 7, max: 6 })
    ));
    Ok(())
}

#[test]
fn renders_nested_canvas_coordinates() {
    let fill = Rgba::BLUE;
    let parent = box_node(
        "parent",
        RenderableOptions {
            left: 10,
            top: 5,
            width: Some(4),
            height: Some(3),
            ..Default::default()
        },
        BoxWidgetOptions {
            border: true,
            border_style: BoxBorderStyle::Single,
            border_color: Some(Rgba::RED),
            ..Default::default()
        },
        vec![
            box_node(
                "child",
                RenderableOptions {
                    left: 4,
                    top: 2,
                    width: Some(5),
                    height: Some(3),
                    ..Default::default()
                },
                BoxWidgetOptions {
                    background_color: Some(fill),
                    should_fill: true,
                    ..Default::default()
                },
                vec![text_with_options(
                    "grandchild",
                    "G",
                    RenderableOptions {
                        left: 2,
                        top: 1,
                        ..Default::default()
                    },
                )],
            ),
            text_with_options(
                "low",
                "L",
                RenderableOptions {
                    left: 6,
                    top: 3,
                    z_index: 1,
                    ..Default::default()
                },
            ),
            text_with_options(
                "high",
                "H",
                RenderableOptions {
                    left: 6,
                    top: 3,
                    z_index: 2,
                    ..Default::default()
                },
            ),
            text_with_options(
                "hidden",
                "X",
                RenderableOptions {
                    left: 7,
                    top: 3,
                    z_index: 3,
                    visible: false,
                    ..Default::default()
                },
            ),
            text_with_options(
                "negative",
                "N",
                RenderableOptions {
                    left: -5,
                    top: -4,
                    z_index: 4,
                    ..Default::default()
                },
            ),
        ],
    );

    let mut host = TerminalHost::new();
    assert!(replace(&mut host, document(vec![parent], Rgba::BLACK)).is_ok());
    let mut buffer = OptimizedBuffer::new(16, 10);
    render(&host, &mut buffer);

    assert_eq!(resolved_grapheme_at(&buffer, 10, 5).as_deref(), Some("┌"));
    assert_eq!(buffer.get(10, 5).map(|cell| cell.fg), Some(Rgba::RED));
    assert_eq!(content_at(&buffer, 2, 1), Some(CellContent::Char('G')));
    assert_ne!(content_at(&buffer, 12, 6), Some(CellContent::Char('G')));
    assert_eq!(content_at(&buffer, 6, 3), Some(CellContent::Char('H')));
    assert_eq!(content_at(&buffer, 7, 3), Some(CellContent::Empty));
    assert_eq!(buffer.get(7, 3).map(|cell| cell.bg), Some(fill));
    // A node at a negative position clips instead of shifting to (0, 0).
    assert_eq!(content_at(&buffer, 0, 0), Some(CellContent::Empty));
}

#[test]
fn suppresses_hidden_subtrees_and_preserves_nested_z_order() {
    let layered = document(
        vec![
            text_with_options(
                "root-layer",
                "R",
                RenderableOptions {
                    left: 1,
                    top: 1,
                    z_index: 5,
                    ..Default::default()
                },
            ),
            box_node(
                "nested-parent",
                RenderableOptions {
                    z_index: 10,
                    ..Default::default()
                },
                BoxWidgetOptions::default(),
                vec![text_with_options(
                    "nested-low-z",
                    "N",
                    RenderableOptions {
                        left: 1,
                        top: 1,
                        z_index: -100,
                        ..Default::default()
                    },
                )],
            ),
            box_node(
                "hidden-parent",
                RenderableOptions {
                    visible: false,
                    z_index: 20,
                    ..Default::default()
                },
                BoxWidgetOptions::default(),
                vec![text_with_options(
                    "visible-child",
                    "X",
                    RenderableOptions {
                        left: 2,
                        top: 1,
                        visible: true,
                        ..Default::default()
                    },
                )],
            ),
        ],
        Rgba::BLACK,
    );
    let mut host = TerminalHost::new();
    assert!(replace(&mut host, layered).is_ok());
    let revision = host.revision();
    let mut buffer = OptimizedBuffer::new(4, 3);
    render(&host, &mut buffer);

    // A global z-sort would draw root-layer after nested-low-z. Tree-order
    // traversal draws the higher-z parent subtree last, so N must win.
    assert_eq!(content_at(&buffer, 1, 1), Some(CellContent::Char('N')));
    assert_eq!(content_at(&buffer, 2, 1), Some(CellContent::Empty));

    let branch_duplicates = document(
        vec![
            box_node(
                "branch-a",
                RenderableOptions::default(),
                BoxWidgetOptions::default(),
                vec![text("duplicate-in-branches", "a")],
            ),
            box_node(
                "branch-b",
                RenderableOptions::default(),
                BoxWidgetOptions::default(),
                vec![text("duplicate-in-branches", "b")],
            ),
        ],
        Rgba::RED,
    );
    assert!(matches!(
        replace(&mut host, branch_duplicates),
        Err(TerminalHostError::DuplicateId { ref id }) if id == "duplicate-in-branches"
    ));
    assert_eq!(host.revision(), revision);
    render(&host, &mut buffer);
    assert_eq!(content_at(&buffer, 1, 1), Some(CellContent::Char('N')));
    assert_eq!(content_at(&buffer, 2, 1), Some(CellContent::Empty));
}
