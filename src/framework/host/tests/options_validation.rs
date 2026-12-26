use super::*;

#[test]
fn rejects_unsupported_options_conflicts_and_invalid_colors() {
    assert_text_option_rejections();
    assert_text_inset_and_color_rejections();
    assert_unsupported_box_renderable_options();
    assert_box_conflict_and_widget_option_rejections();
}

fn replace_text_options(
    options: RenderableOptions,
) -> Result<TerminalHostCommit, TerminalHostError> {
    replace_with_limits(
        TerminalHostLimits::default(),
        document(vec![text_with_options("text", "x", options)], Rgba::BLACK),
    )
}

fn assert_text_option_rejections() {
    assert!(matches!(
        replace_with_limits(
            TerminalHostLimits::default(),
            document(Vec::new(), Rgba::new(f32::NAN, 0.0, 0.0, 1.0))
        ),
        Err(TerminalHostError::InvalidColor {
            field: "background"
        })
    ));
    assert!(matches!(
        replace_text_options(RenderableOptions {
            width: Some(1),
            ..Default::default()
        }),
        Err(TerminalHostError::UnsupportedOption { field: "width" })
    ));
    let text_option_cases = [
        (
            "id",
            RenderableOptions {
                id: Some("nested-identity".to_owned()),
                ..Default::default()
            },
        ),
        (
            "height",
            RenderableOptions {
                height: Some(1),
                ..Default::default()
            },
        ),
    ];
    for (field, options) in text_option_cases {
        assert!(matches!(
            replace_text_options(options),
            Err(TerminalHostError::UnsupportedOption { field: actual }) if actual == field
        ));
    }
    assert!(matches!(
        replace_text_options(RenderableOptions {
            opacity: 0.5,
            ..Default::default()
        }),
        Err(TerminalHostError::UnsupportedOpacity)
    ));
    assert!(matches!(
        replace_text_options(RenderableOptions {
            position: PositionMode::Relative,
            ..Default::default()
        }),
        Err(TerminalHostError::UnsupportedPositionMode)
    ));
}

fn assert_text_inset_and_color_rejections() {
    assert!(matches!(
        replace_text_options(RenderableOptions {
            right: Some(0),
            ..Default::default()
        }),
        Err(TerminalHostError::UnsupportedInset { field: "right" })
    ));
    assert!(matches!(
        replace_text_options(RenderableOptions {
            bottom: Some(0),
            ..Default::default()
        }),
        Err(TerminalHostError::UnsupportedInset { field: "bottom" })
    ));
    assert!(matches!(
        replace_text_options(RenderableOptions {
            fg: Some(Rgba::new(2.0, 0.0, 0.0, 1.0)),
            ..Default::default()
        }),
        Err(TerminalHostError::InvalidColor { field: "fg" })
    ));
}

fn assert_unsupported_box_renderable_options() {
    let unsupported_box_options = [
        (
            "fg",
            RenderableOptions {
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        ),
        (
            "bold",
            RenderableOptions {
                bold: true,
                ..Default::default()
            },
        ),
        (
            "italic",
            RenderableOptions {
                italic: true,
                ..Default::default()
            },
        ),
        (
            "underline",
            RenderableOptions {
                underline: true,
                ..Default::default()
            },
        ),
        (
            "strikethrough",
            RenderableOptions {
                strikethrough: true,
                ..Default::default()
            },
        ),
        (
            "dim",
            RenderableOptions {
                dim: true,
                ..Default::default()
            },
        ),
        (
            "blink",
            RenderableOptions {
                blink: true,
                ..Default::default()
            },
        ),
    ];
    for (field, options) in unsupported_box_options {
        let unsupported_box = box_node("box", options, BoxWidgetOptions::default(), Vec::new());
        assert!(matches!(
            replace_with_limits(
                TerminalHostLimits::default(),
                document(vec![unsupported_box], Rgba::BLACK)
            ),
            Err(TerminalHostError::UnsupportedOption { field: actual }) if actual == field
        ));
    }
}

fn assert_box_conflict_and_widget_option_rejections() {
    let conflicting_box = box_node(
        "box",
        RenderableOptions {
            bg: Some(Rgba::RED),
            ..Default::default()
        },
        BoxWidgetOptions {
            background_color: Some(Rgba::BLUE),
            ..Default::default()
        },
        Vec::new(),
    );
    assert!(matches!(
        replace_with_limits(
            TerminalHostLimits::default(),
            document(vec![conflicting_box], Rgba::BLACK)
        ),
        Err(TerminalHostError::ConflictingOption {
            first: "bg",
            second: "background_color"
        })
    ));

    let title_color = box_node(
        "box",
        RenderableOptions::default(),
        BoxWidgetOptions {
            title_color: Some(Rgba::WHITE),
            ..Default::default()
        },
        Vec::new(),
    );
    assert!(matches!(
        replace_with_limits(
            TerminalHostLimits::default(),
            document(vec![title_color], Rgba::BLACK)
        ),
        Err(TerminalHostError::UnsupportedOption {
            field: "title_color"
        })
    ));

    let invalid_box_color = box_node(
        "box",
        RenderableOptions::default(),
        BoxWidgetOptions {
            border_color: Some(Rgba::new(0.0, 0.0, f32::INFINITY, 1.0)),
            ..Default::default()
        },
        Vec::new(),
    );
    assert!(matches!(
        replace_with_limits(
            TerminalHostLimits::default(),
            document(vec![invalid_box_color], Rgba::BLACK)
        ),
        Err(TerminalHostError::InvalidColor {
            field: "border_color"
        })
    ));
}

#[test]
fn normalizes_box_background_and_preserves_revision_overflow_state() {
    let color = Rgba::from_rgb_u8(12, 34, 56);
    let candidate = document(
        vec![box_node(
            "box",
            RenderableOptions {
                bg: Some(color),
                width: Some(3),
                height: Some(2),
                ..Default::default()
            },
            BoxWidgetOptions {
                should_fill: true,
                ..Default::default()
            },
            Vec::new(),
        )],
        Rgba::BLUE,
    );
    let mut host = TerminalHost::new();
    assert!(replace(&mut host, candidate).is_ok());
    let mut before = OptimizedBuffer::new(4, 3);
    render(&host, &mut before);
    assert_eq!(before.get(1, 1).map(|cell| cell.bg), Some(color));

    host.revision = u64::MAX;
    let replacement = replace(&mut host, document(vec![text("new", "N")], Rgba::RED));
    assert!(matches!(
        replacement,
        Err(TerminalHostError::RevisionOverflow)
    ));
    assert!(matches!(
        host.clear(),
        Err(TerminalHostError::RevisionOverflow)
    ));
    assert_eq!(host.revision(), u64::MAX);
    assert!(!host.is_empty());

    let mut after = OptimizedBuffer::new(4, 3);
    render(&host, &mut after);
    assert_eq!(before.cells(), after.cells());
}
