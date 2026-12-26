use super::*;

#[test]
fn replaces_document_atomically() {
    let mut host = TerminalHost::new();
    assert_eq!(host.revision(), 0);
    assert!(host.is_empty());

    let first = replace(
        &mut host,
        document(vec![text("message", "LONG")], Rgba::BLACK),
    );
    assert!(matches!(
        first,
        Ok(commit) if commit.revision() == 1 && commit.node_count() == 1
    ));

    let mut buffer = OptimizedBuffer::new(6, 2);
    buffer.fill_rect(0, 0, 6, 2, Rgba::RED);
    render(&host, &mut buffer);
    assert_eq!(content_at(&buffer, 0, 0), Some(CellContent::Char('L')));
    assert_eq!(content_at(&buffer, 3, 0), Some(CellContent::Char('G')));

    let second = replace(&mut host, document(vec![text("message", "S")], Rgba::BLACK));
    assert!(matches!(
        second,
        Ok(commit) if commit.revision() == 2 && commit.node_count() == 1
    ));
    render(&host, &mut buffer);
    assert_eq!(content_at(&buffer, 0, 0), Some(CellContent::Char('S')));
    assert_eq!(content_at(&buffer, 1, 0), Some(CellContent::Empty));
    assert_eq!(buffer.get(1, 0).map(|cell| cell.bg), Some(Rgba::BLACK));

    let empty = replace(&mut host, document(Vec::new(), Rgba::BLUE));
    assert!(matches!(
        empty,
        Ok(commit) if commit.revision() == 3 && commit.node_count() == 0
    ));
    assert!(host.is_empty());
    render(&host, &mut buffer);
    assert!(
        buffer
            .cells()
            .iter()
            .all(|cell| { cell.content == CellContent::Empty && cell.bg == Rgba::BLUE })
    );

    let cleared = host.clear();
    assert!(matches!(
        cleared,
        Ok(commit) if commit.revision() == 4 && commit.node_count() == 0
    ));
    render(&host, &mut buffer);
    assert!(
        buffer
            .cells()
            .iter()
            .all(|cell| { cell.content == CellContent::Empty && cell.bg == Rgba::BLACK })
    );
}

#[test]
fn rejects_invalid_document_without_state_change() {
    let mut host = TerminalHost::new();
    let valid = document(
        vec![text_with_options(
            "stable",
            "kept",
            RenderableOptions {
                left: 1,
                top: 1,
                fg: Some(Rgba::GREEN),
                ..Default::default()
            },
        )],
        Rgba::RED,
    );
    assert!(replace(&mut host, valid).is_ok());

    let mut before = OptimizedBuffer::new(8, 3);
    render(&host, &mut before);
    let revision = host.revision();

    let duplicate = document(
        vec![text("duplicate", "new"), text("duplicate", "bad")],
        Rgba::BLUE,
    );
    let rejected = replace(&mut host, duplicate);
    assert!(matches!(
        rejected,
        Err(TerminalHostError::DuplicateId { ref id }) if id == "duplicate"
    ));
    assert_eq!(host.revision(), revision);
    assert!(!host.is_empty());

    let mut after = OptimizedBuffer::new(8, 3);
    after.fill_rect(0, 0, 8, 3, Rgba::BLUE);
    render(&host, &mut after);
    assert_eq!(before.cells(), after.cells());
    assert_eq!(content_at(&after, 1, 1), Some(CellContent::Char('k')));
    assert_eq!(after.get(0, 0).map(|cell| cell.bg), Some(Rgba::RED));
}

#[test]
fn enforces_exact_and_plus_one_limits() {
    let defaults = TerminalHostLimits::default();
    assert_eq!(
        defaults,
        TerminalHostLimits {
            max_nodes: 4_096,
            max_depth: 64,
            max_text_bytes: 1_048_576,
            max_id_bytes: 256,
            max_total_id_bytes: 1_048_576,
            max_title_bytes: 4_096,
            max_total_title_bytes: 1_048_576,
            max_coordinate: 65_535,
            max_extent: 16_384,
            max_render_work: 8_388_608,
        }
    );

    let hard = TerminalHostLimits {
        max_nodes: HARD_MAX_NODES,
        max_depth: HARD_MAX_DEPTH,
        max_text_bytes: HARD_MAX_TEXT_BYTES,
        max_id_bytes: HARD_MAX_ID_BYTES,
        max_total_id_bytes: HARD_MAX_TOTAL_ID_BYTES,
        max_title_bytes: HARD_MAX_TITLE_BYTES,
        max_total_title_bytes: HARD_MAX_TOTAL_TITLE_BYTES,
        max_coordinate: HARD_MAX_COORDINATE,
        max_extent: HARD_MAX_EXTENT,
        max_render_work: HARD_MAX_RENDER_WORK,
    };
    assert!(TerminalHost::try_with_limits(hard).is_ok());

    assert_invalid_hard_limits(hard);
    assert_zero_limits(defaults);
    assert_id_limits();
    assert_title_limits();
    assert_node_depth_and_text_limits();
    assert_geometry_limits();
}

type LimitMutator = fn(&mut TerminalHostLimits);

fn assert_invalid_hard_limits(hard: TerminalHostLimits) {
    let cases: [(&str, LimitMutator); 10] = [
        ("max_nodes", |limits| limits.max_nodes = HARD_MAX_NODES + 1),
        ("max_depth", |limits| limits.max_depth = HARD_MAX_DEPTH + 1),
        ("max_text_bytes", |limits| {
            limits.max_text_bytes = HARD_MAX_TEXT_BYTES + 1;
        }),
        ("max_id_bytes", |limits| {
            limits.max_id_bytes = HARD_MAX_ID_BYTES + 1;
        }),
        ("max_total_id_bytes", |limits| {
            limits.max_total_id_bytes = HARD_MAX_TOTAL_ID_BYTES + 1;
        }),
        ("max_title_bytes", |limits| {
            limits.max_title_bytes = HARD_MAX_TITLE_BYTES + 1;
        }),
        ("max_total_title_bytes", |limits| {
            limits.max_total_title_bytes = HARD_MAX_TOTAL_TITLE_BYTES + 1;
        }),
        ("max_coordinate", |limits| {
            limits.max_coordinate = HARD_MAX_COORDINATE + 1;
        }),
        ("max_extent", |limits| {
            limits.max_extent = HARD_MAX_EXTENT + 1;
        }),
        ("max_render_work", |limits| {
            limits.max_render_work = HARD_MAX_RENDER_WORK + 1;
        }),
    ];
    for (expected_field, mutate) in cases {
        let mut limits = hard;
        mutate(&mut limits);
        assert!(matches!(
            TerminalHost::try_with_limits(limits),
            Err(TerminalHostError::InvalidLimits { field, .. }) if field == expected_field
        ));
    }
}

fn assert_zero_limits(defaults: TerminalHostLimits) {
    let cases: [(&str, u64, LimitMutator); 10] = [
        ("max_nodes", HARD_MAX_NODES as u64, |limits| {
            limits.max_nodes = 0;
        }),
        ("max_depth", HARD_MAX_DEPTH as u64, |limits| {
            limits.max_depth = 0;
        }),
        ("max_text_bytes", HARD_MAX_TEXT_BYTES as u64, |limits| {
            limits.max_text_bytes = 0;
        }),
        ("max_id_bytes", HARD_MAX_ID_BYTES as u64, |limits| {
            limits.max_id_bytes = 0;
        }),
        (
            "max_total_id_bytes",
            HARD_MAX_TOTAL_ID_BYTES as u64,
            |limits| {
                limits.max_total_id_bytes = 0;
            },
        ),
        ("max_title_bytes", HARD_MAX_TITLE_BYTES as u64, |limits| {
            limits.max_title_bytes = 0;
        }),
        (
            "max_total_title_bytes",
            HARD_MAX_TOTAL_TITLE_BYTES as u64,
            |limits| {
                limits.max_total_title_bytes = 0;
            },
        ),
        ("max_coordinate", u64::from(HARD_MAX_COORDINATE), |limits| {
            limits.max_coordinate = 0;
        }),
        ("max_extent", u64::from(HARD_MAX_EXTENT), |limits| {
            limits.max_extent = 0;
        }),
        ("max_render_work", HARD_MAX_RENDER_WORK, |limits| {
            limits.max_render_work = 0;
        }),
    ];
    for (expected_field, expected_hard_max, mutate) in cases {
        let mut limits = defaults;
        mutate(&mut limits);
        assert!(matches!(
            TerminalHost::try_with_limits(limits),
            Err(TerminalHostError::InvalidLimits {
                field,
                value: 0,
                hard_max,
            }) if field == expected_field && hard_max == expected_hard_max
        ));
    }
}

fn assert_id_limits() {
    assert!(matches!(
        replace_with_limits(
            TerminalHostLimits::default(),
            document(vec![text("", "content")], Rgba::BLACK)
        ),
        Err(TerminalHostError::EmptyId)
    ));

    let id_limits = TerminalHostLimits {
        max_id_bytes: 4,
        max_total_id_bytes: 4,
        ..TerminalHostLimits::default()
    };
    assert!(replace_with_limits(id_limits, document(vec![text("1234", "")], Rgba::BLACK)).is_ok());
    assert!(matches!(
        replace_with_limits(id_limits, document(vec![text("12345", "")], Rgba::BLACK)),
        Err(TerminalHostError::IdTooLong {
            id_bytes: 5,
            max: 4
        })
    ));

    let total_id_limits = TerminalHostLimits {
        max_id_bytes: 8,
        max_total_id_bytes: 4,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            total_id_limits,
            document(vec![text("aa", ""), text("bb", "")], Rgba::BLACK)
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            total_id_limits,
            document(
                vec![text("aa", ""), text("bb", ""), text("c", "")],
                Rgba::BLACK
            )
        ),
        Err(TerminalHostError::TotalIdLimitExceeded { bytes: 5, max: 4 })
    ));
}

fn assert_title_limits() {
    let title_limits = TerminalHostLimits {
        max_title_bytes: 4,
        max_total_title_bytes: 4,
        ..TerminalHostLimits::default()
    };
    let titled = |id: &str, title: &str| {
        box_node(
            id,
            RenderableOptions::default(),
            BoxWidgetOptions {
                title: Some(title.to_owned()),
                ..Default::default()
            },
            Vec::new(),
        )
    };
    assert!(
        replace_with_limits(
            title_limits,
            document(vec![titled("box", "1234")], Rgba::BLACK)
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            title_limits,
            document(vec![titled("box", "12345")], Rgba::BLACK)
        ),
        Err(TerminalHostError::TitleTooLong {
            title_bytes: 5,
            max: 4
        })
    ));
    assert!(
        replace_with_limits(
            title_limits,
            document(vec![titled("a", "12"), titled("b", "34")], Rgba::BLACK)
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            title_limits,
            document(vec![titled("a", "12"), titled("b", "345")], Rgba::BLACK)
        ),
        Err(TerminalHostError::TotalTitleLimitExceeded { bytes: 5, max: 4 })
    ));
}

fn assert_node_depth_and_text_limits() {
    let node_limits = TerminalHostLimits {
        max_nodes: 2,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            node_limits,
            document(vec![text("a", ""), text("b", "")], Rgba::BLACK)
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            node_limits,
            document(
                vec![text("a", ""), text("b", ""), text("c", "")],
                Rgba::BLACK
            )
        ),
        Err(TerminalHostError::NodeLimitExceeded { count: 3, max: 2 })
    ));

    let depth_limits = TerminalHostLimits {
        max_depth: 2,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            depth_limits,
            document(
                vec![box_node(
                    "outer",
                    RenderableOptions::default(),
                    BoxWidgetOptions::default(),
                    vec![text("inner", "")]
                )],
                Rgba::BLACK
            )
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            depth_limits,
            document(
                vec![box_node(
                    "outer",
                    RenderableOptions::default(),
                    BoxWidgetOptions::default(),
                    vec![box_node(
                        "middle",
                        RenderableOptions::default(),
                        BoxWidgetOptions::default(),
                        vec![text("inner", "")]
                    )]
                )],
                Rgba::BLACK
            )
        ),
        Err(TerminalHostError::DepthLimitExceeded { depth: 3, max: 2 })
    ));

    let text_limits = TerminalHostLimits {
        max_text_bytes: 4,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            text_limits,
            document(vec![text("a", "é"), text("b", "é")], Rgba::BLACK)
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            text_limits,
            document(vec![text("a", "é"), text("b", "éa")], Rgba::BLACK)
        ),
        Err(TerminalHostError::TextLimitExceeded { bytes: 5, max: 4 })
    ));
}

fn box_geometry_doc(id: &str, options: RenderableOptions) -> TerminalDocument {
    document(
        vec![box_node(
            id,
            options,
            BoxWidgetOptions::default(),
            Vec::new(),
        )],
        Rgba::BLACK,
    )
}

fn assert_geometry_limits() {
    let geometry_limits = TerminalHostLimits {
        max_coordinate: 3,
        max_extent: 3,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            geometry_limits,
            box_geometry_doc(
                "edge",
                RenderableOptions {
                    left: 1,
                    top: 1,
                    width: Some(3),
                    height: Some(3),
                    ..Default::default()
                },
            )
        )
        .is_ok()
    );
    assert!(
        replace_with_limits(
            geometry_limits,
            box_geometry_doc(
                "zero",
                RenderableOptions {
                    left: 3,
                    top: 3,
                    width: Some(0),
                    height: Some(0),
                    ..Default::default()
                },
            )
        )
        .is_ok()
    );
    assert_geometry_limit_rejections(geometry_limits);
}

fn assert_geometry_limit_rejections(geometry_limits: TerminalHostLimits) {
    assert!(matches!(
        replace_with_limits(
            geometry_limits,
            box_geometry_doc(
                "start",
                RenderableOptions {
                    left: 4,
                    width: Some(0),
                    height: Some(0),
                    ..Default::default()
                },
            )
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "left",
            value: 4,
            max: 3
        })
    ));
    assert!(matches!(
        replace_with_limits(
            geometry_limits,
            box_geometry_doc(
                "extent",
                RenderableOptions {
                    width: Some(4),
                    ..Default::default()
                },
            )
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "width",
            value: 4,
            max: 3
        })
    ));
    assert!(matches!(
        replace_with_limits(
            geometry_limits,
            box_geometry_doc(
                "edge",
                RenderableOptions {
                    left: 2,
                    width: Some(3),
                    ..Default::default()
                },
            )
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "horizontal_edge",
            value: 5,
            max: 4
        })
    ));
}
