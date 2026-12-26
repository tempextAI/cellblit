use super::*;

#[test]
fn commits_explicit_width_profiles_and_rolls_them_back_atomically()
-> Result<(), Box<dyn std::error::Error>> {
    let narrow = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth)
        .try_with_override('界', 1)?;
    let wide = crate::unicode::WidthProfile::new(crate::unicode::WidthMethod::WcWidth)
        .try_with_override('界', 2)?;
    let limits = TerminalHostLimits {
        max_coordinate: 1,
        ..TerminalHostLimits::default()
    };
    let candidate = || document(vec![text("profiled", "界X")], Rgba::BLACK);

    let mut narrow_host = TerminalHost::try_with_limits(limits)?;
    narrow_host.replace_document_with_profile(candidate(), narrow.clone())?;
    let committed_revision = narrow_host.revision();
    assert_eq!(narrow_host.width_profile(), &narrow);

    let rejected = narrow_host.replace_document_with_profile(candidate(), wide.clone());
    assert!(matches!(
        rejected,
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 3,
            max: 2
        })
    ));
    assert_eq!(narrow_host.revision(), committed_revision);
    assert_eq!(narrow_host.width_profile(), &narrow);

    let mut wide_host = TerminalHost::new();
    wide_host.replace_document_with_profile(candidate(), wide.clone())?;

    let mut narrow_buffer = OptimizedBuffer::new(4, 1);
    let mut wide_buffer = OptimizedBuffer::new(4, 1);
    render(&narrow_host, &mut narrow_buffer);
    render(&wide_host, &mut wide_buffer);

    let Some(CellContent::Grapheme(narrow_id)) = content_at(&narrow_buffer, 0, 0) else {
        return Err(std::io::Error::other("narrow profile did not pool non-ASCII text").into());
    };
    let Some(CellContent::Grapheme(wide_id)) = content_at(&wide_buffer, 0, 0) else {
        return Err(std::io::Error::other("wide profile did not pool non-ASCII text").into());
    };
    assert_eq!(narrow_id.width(), 1);
    assert_eq!(wide_id.width(), 2);
    assert_ne!(narrow_id, wide_id);
    assert_eq!(
        content_at(&narrow_buffer, 1, 0),
        Some(CellContent::Char('X'))
    );
    assert_eq!(
        content_at(&wide_buffer, 1, 0),
        Some(CellContent::Continuation)
    );
    assert_eq!(content_at(&wide_buffer, 2, 0), Some(CellContent::Char('X')));
    assert_eq!(narrow_host.width_profile(), &narrow);
    assert_eq!(wide_host.width_profile(), &wide);
    Ok(())
}

#[test]
fn validation_helpers_reject_invalid_inputs_directly() {
    let limits = TerminalHostLimits::default();
    assert_limit_validators_reject_invalid_inputs(limits);
    assert_document_text_validators_reject_invalid_inputs(limits);
    assert_validation_state_rejects_invalid_inputs(limits);
}

fn assert_limit_validators_reject_invalid_inputs(limits: TerminalHostLimits) {
    assert!(matches!(
        validate_limits(TerminalHostLimits {
            max_nodes: 0,
            ..limits
        }),
        Err(TerminalHostError::InvalidLimits {
            field: "max_nodes",
            value: 0,
            ..
        })
    ));
    assert!(matches!(
        validate_usize_limit("nodes", 0, 1),
        Err(TerminalHostError::InvalidLimits {
            field: "nodes",
            value: 0,
            hard_max: 1
        })
    ));
    assert!(matches!(
        validate_u32_limit("coordinate", 0, 1),
        Err(TerminalHostError::InvalidLimits {
            field: "coordinate",
            value: 0,
            hard_max: 1
        })
    ));
    assert!(matches!(
        validate_u64_limit("work", 0, 1),
        Err(TerminalHostError::InvalidLimits {
            field: "work",
            value: 0,
            hard_max: 1
        })
    ));
}

fn assert_document_text_validators_reject_invalid_inputs(limits: TerminalHostLimits) {
    let invalid_document = document(vec![text("\u{1b}", "safe")], Rgba::BLACK);
    assert!(matches!(
        prevalidate_document(&invalid_document, limits),
        Err(TerminalHostError::UnsafeText {
            field: "id",
            char_index: 0
        })
    ));
    assert!(matches!(
        validate_document(
            &document(Vec::new(), Rgba::new(0.0, 0.0, 0.0, f32::NAN)),
            limits
        ),
        Err(TerminalHostError::InvalidColor {
            field: "background"
        })
    ));
    assert!(matches!(
        validate_untrusted_nodes(&[text("bad\u{1b}", "safe")], 1, limits, &mut 0),
        Err(TerminalHostError::UnsafeText {
            field: "id",
            char_index: 3
        })
    ));
    assert!(matches!(
        validate_safe_text("id", "bad\u{1b}", false),
        Err(TerminalHostError::UnsafeText {
            field: "id",
            char_index: 3
        })
    ));
}

fn assert_validation_state_rejects_invalid_inputs(limits: TerminalHostLimits) {
    let mut state = ValidationState::new(limits);
    let empty_node = text("", "safe");
    assert!(matches!(
        state.validate_node(&empty_node, 1),
        Err(TerminalHostError::EmptyId)
    ));
    assert!(matches!(
        state.validate_id(""),
        Err(TerminalHostError::EmptyId)
    ));
    let mut titled_state = ValidationState::new(TerminalHostLimits {
        max_title_bytes: 1,
        ..limits
    });
    assert!(matches!(
        titled_state.validate_title(Some("xx")),
        Err(TerminalHostError::TitleTooLong {
            title_bytes: 2,
            max: 1
        })
    ));
    let mut text_state = ValidationState::new(TerminalHostLimits {
        max_text_bytes: 1,
        ..limits
    });
    assert!(matches!(
        text_state.add_text_bytes(2),
        Err(TerminalHostError::TextLimitExceeded { bytes: 2, max: 1 })
    ));
    let mut work_state = ValidationState::new(TerminalHostLimits {
        max_render_work: 1,
        ..limits
    });
    assert!(matches!(
        work_state.add_render_work(2),
        Err(TerminalHostError::RenderWorkLimitExceeded { work: 2, max: 1 })
    ));
}

#[test]
fn option_and_geometry_helpers_reject_invalid_inputs_directly() {
    let mut common = RenderableOptions {
        id: Some("unsupported".to_owned()),
        ..Default::default()
    };
    assert!(matches!(
        validate_common_options(&common, 1),
        Err(TerminalHostError::UnsupportedOption { field: "id" })
    ));
    common.id = None;
    common.width = Some(1);
    assert!(matches!(
        validate_text_options(&common),
        Err(TerminalHostError::UnsupportedOption { field: "width" })
    ));
    common.width = None;
    common.fg = Some(Rgba::RED);
    assert!(matches!(
        validate_box_options(&common, &BoxWidgetOptions::default()),
        Err(TerminalHostError::UnsupportedOption { field: "fg" })
    ));
    assert!(matches!(
        validate_color("color", Rgba::new(0.0, 0.0, 0.0, f32::NAN)),
        Err(TerminalHostError::InvalidColor { field: "color" })
    ));

    assert_geometry_and_work_validators_reject_invalid_inputs();
}

fn assert_geometry_and_work_validators_reject_invalid_inputs() {
    assert!(matches!(
        validate_start("left", 2, 1),
        Err(TerminalHostError::InvalidGeometry {
            field: "left",
            value: 2,
            max: 1
        })
    ));
    let box_options = RenderableOptions {
        width: Some(2),
        ..Default::default()
    };
    assert!(matches!(
        validate_box_geometry(
            &box_options,
            TerminalHostLimits {
                max_extent: 1,
                ..TerminalHostLimits::default()
            }
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "width",
            value: 2,
            max: 1
        })
    ));
    assert!(matches!(
        validate_extent("width", 2, 1),
        Err(TerminalHostError::InvalidGeometry {
            field: "width",
            value: 2,
            max: 1
        })
    ));
    assert!(matches!(
        validate_text_geometry("ab", &RenderableOptions::default(), 0),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 2,
            max: 1
        })
    ));
    assert!(matches!(
        validate_edge("edge", u64::MAX, 1, 1),
        Err(TerminalHostError::GeometryOverflow)
    ));
    assert!(matches!(
        box_render_work(&RenderableOptions {
            width: Some(u32::MAX),
            height: Some(u32::MAX),
            ..Default::default()
        }),
        Err(TerminalHostError::RenderWorkOverflow)
    ));
}
