use super::*;

#[test]
fn rejects_terminal_controls_and_bidi_controls() {
    let mut control_count = 0;
    for value in (0_u32..=0x1f).chain(0x7f..=0x9f) {
        let Some(control) = char::from_u32(value) else {
            continue;
        };
        control_count += 1;
        let id_result = replace_with_limits(
            TerminalHostLimits::default(),
            document(vec![text(format!("id{control}"), "safe")], Rgba::BLACK),
        );
        assert!(matches!(
            id_result,
            Err(TerminalHostError::UnsafeText {
                field: "id",
                char_index: 2
            })
        ));

        let title_result = replace_with_limits(
            TerminalHostLimits::default(),
            document(
                vec![box_node(
                    "box",
                    RenderableOptions::default(),
                    BoxWidgetOptions {
                        title: Some(format!("t{control}")),
                        ..Default::default()
                    },
                    Vec::new(),
                )],
                Rgba::BLACK,
            ),
        );
        assert!(matches!(
            title_result,
            Err(TerminalHostError::UnsafeText {
                field: "title",
                char_index: 1
            })
        ));

        if !matches!(control, '\n' | '\r') {
            let text_result = replace_with_limits(
                TerminalHostLimits::default(),
                document(vec![text("text", format!("x{control}"))], Rgba::BLACK),
            );
            assert!(matches!(
                text_result,
                Err(TerminalHostError::UnsafeText {
                    field: "text",
                    char_index: 1
                })
            ));
        }
    }
    assert_eq!(control_count, 65);

    let bidi_controls = [
        '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
        '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
    ];
    for control in bidi_controls {
        assert!(matches!(
            replace_with_limits(
                TerminalHostLimits::default(),
                document(vec![text(format!("i{control}"), "safe")], Rgba::BLACK)
            ),
            Err(TerminalHostError::UnsafeText {
                field: "id",
                char_index: 1
            })
        ));
        assert!(matches!(
            replace_with_limits(
                TerminalHostLimits::default(),
                document(
                    vec![box_node(
                        "box",
                        RenderableOptions::default(),
                        BoxWidgetOptions {
                            title: Some(format!("t{control}")),
                            ..Default::default()
                        },
                        Vec::new()
                    )],
                    Rgba::BLACK
                )
            ),
            Err(TerminalHostError::UnsafeText {
                field: "title",
                char_index: 1
            })
        ));
        assert!(matches!(
            replace_with_limits(
                TerminalHostLimits::default(),
                document(vec![text("text", format!("x{control}"))], Rgba::BLACK)
            ),
            Err(TerminalHostError::UnsafeText {
                field: "text",
                char_index: 1
            })
        ));
    }

    assert!(
        replace_with_limits(
            TerminalHostLimits::default(),
            document(vec![text("lines", "a\nb\rc")], Rgba::BLACK)
        )
        .is_ok()
    );

    let unsafe_before_duplicate = document(
        vec![
            text("duplicate", "safe"),
            text("duplicate", "unsafe\u{202e}"),
        ],
        Rgba::BLACK,
    );
    assert!(matches!(
        replace_with_limits(TerminalHostLimits::default(), unsafe_before_duplicate),
        Err(TerminalHostError::UnsafeText { field: "text", .. })
    ));
}

#[test]
fn formats_untrusted_id_error_values_safely() {
    let malicious = "\u{1b}]0;owned\u{7}\n\u{7f}\u{202e}".to_owned();
    let rendered = TerminalHostError::DuplicateId { id: malicious }.to_string();

    for control in ['\u{1b}', '\u{7}', '\n', '\u{7f}', '\u{202e}'] {
        assert!(
            !rendered.contains(control),
            "formatted error retained raw control U+{:04X}",
            u32::from(control)
        );
    }
    assert!(rendered.contains("owned"));
    assert!(rendered.contains("\\n"));
    assert!(rendered.contains("\\u{") || rendered.contains("\\x"));
}

#[test]
fn validates_multiline_geometry_and_carriage_returns() {
    let limits = TerminalHostLimits {
        max_coordinate: 3,
        ..TerminalHostLimits::default()
    };
    assert!(
        replace_with_limits(
            limits,
            document(
                vec![text_with_options(
                    "exact",
                    "abc\nx\nx",
                    RenderableOptions {
                        left: 1,
                        top: 1,
                        ..Default::default()
                    }
                )],
                Rgba::BLACK
            )
        )
        .is_ok()
    );
    assert!(
        replace_with_limits(
            limits,
            document(
                vec![text_with_options(
                    "reset",
                    "abc\rz",
                    RenderableOptions {
                        left: 1,
                        ..Default::default()
                    }
                )],
                Rgba::BLACK
            )
        )
        .is_ok()
    );
    assert!(matches!(
        replace_with_limits(
            limits,
            document(
                vec![text_with_options(
                    "wide",
                    "abcd",
                    RenderableOptions {
                        left: 1,
                        ..Default::default()
                    }
                )],
                Rgba::BLACK
            )
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 5,
            max: 4
        })
    ));

    let mut host = TerminalHost::new();
    assert!(
        replace(
            &mut host,
            document(
                vec![text_with_options(
                    "cells",
                    "ab\ncd\re",
                    RenderableOptions {
                        left: 1,
                        ..Default::default()
                    }
                )],
                Rgba::BLACK
            )
        )
        .is_ok()
    );
    let mut buffer = OptimizedBuffer::new(5, 3);
    render(&host, &mut buffer);
    assert_eq!(content_at(&buffer, 1, 0), Some(CellContent::Char('a')));
    assert_eq!(content_at(&buffer, 2, 0), Some(CellContent::Char('b')));
    assert_eq!(content_at(&buffer, 1, 1), Some(CellContent::Char('e')));
    assert_eq!(content_at(&buffer, 2, 1), Some(CellContent::Char('d')));
    assert!(matches!(
        replace_with_limits(
            limits,
            document(
                vec![text_with_options(
                    "tall",
                    "a\nb\nc\nd",
                    RenderableOptions {
                        top: 1,
                        ..Default::default()
                    }
                )],
                Rgba::BLACK
            )
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_vertical_edge",
            value: 5,
            max: 4
        })
    ));
}

#[test]
fn bounds_raw_non_ascii_crlf_before_normalization() -> Result<(), TerminalHostError> {
    let byte_limited = TerminalHostLimits {
        max_text_bytes: 4,
        max_coordinate: 1,
        ..TerminalHostLimits::default()
    };
    assert!(matches!(
        replace_with_limits(
            byte_limited,
            document(vec![text("crlf", "é\r\nZ")], Rgba::BLACK)
        ),
        Err(TerminalHostError::TextLimitExceeded { bytes: 5, max: 4 })
    ));

    let work_limited = TerminalHostLimits {
        max_render_work: 4,
        max_coordinate: 1,
        ..TerminalHostLimits::default()
    };
    let work_result = replace_with_limits(
        work_limited,
        document(vec![text("crlf", "é\r\nZ")], Rgba::BLACK),
    );
    assert!(
        matches!(
            work_result,
            Err(TerminalHostError::RenderWorkLimitExceeded { work: 5, max: 4 })
        ),
        "unexpected raw render-work result: {work_result:?}"
    );

    let exact_limits = TerminalHostLimits {
        max_text_bytes: 5,
        max_render_work: 5,
        max_coordinate: 1,
        ..TerminalHostLimits::default()
    };
    let mut host = TerminalHost::try_with_limits(exact_limits)?;
    replace(
        &mut host,
        document(vec![text("crlf", "é\r\nZ")], Rgba::BLACK),
    )?;

    let mut buffer = OptimizedBuffer::new(2, 2);
    render(&host, &mut buffer);
    assert_eq!(resolved_grapheme_at(&buffer, 0, 0).as_deref(), Some("é"));
    assert_eq!(content_at(&buffer, 0, 1), Some(CellContent::Char('Z')));
    assert_eq!(content_at(&buffer, 1, 0), Some(CellContent::Empty));
    assert_eq!(content_at(&buffer, 1, 1), Some(CellContent::Empty));
    Ok(())
}

#[test]
fn line_controls_add_no_cell_work_to_a_dominant_grapheme() -> Result<(), Box<dyn std::error::Error>>
{
    let profile =
        WidthProfile::new(crate::unicode::WidthMethod::WcWidth).try_with_override('Ω', 20)?;
    let limits = TerminalHostLimits {
        max_render_work: 20,
        ..TerminalHostLimits::default()
    };
    let mut host = TerminalHost::try_with_limits(limits)?;
    for (index, content) in ["Ω", "Ω\r", "Ω\n", "Ω\r\n"].into_iter().enumerate() {
        let commit = host.replace_document_with_profile(
            document(vec![text(format!("control-{index}"), content)], Rgba::BLACK),
            profile.clone(),
        )?;
        assert_eq!(commit.revision(), u64::try_from(index + 1)?);
    }

    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(20, 2);
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    let Some(CellContent::Grapheme(id)) = content_at(&buffer, 0, 0) else {
        return Err(std::io::Error::other("high-width control test was not pooled").into());
    };
    assert_eq!(id.width(), 20);
    assert!((1..20).all(|x| content_at(&buffer, x, 0) == Some(CellContent::Continuation)));
    assert!((0..20).all(|x| content_at(&buffer, x, 1) == Some(CellContent::Empty)));

    assert_eq!(
        replace_with_limits_and_profile(
            TerminalHostLimits {
                max_render_work: 19,
                ..TerminalHostLimits::default()
            },
            document(vec![text("grapheme-only", "Ω")], Rgba::RED),
            profile,
        ),
        Err(TerminalHostError::RenderWorkLimitExceeded { work: 20, max: 19 })
    );
    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    Ok(())
}

#[test]
fn matches_checked_width_validation_to_retained_drawing() -> Result<(), Box<dyn std::error::Error>>
{
    let base = WidthProfile::new(crate::unicode::WidthMethod::WcWidth);
    let ascii_profile = base.try_with_override('A', 2)?;
    let ascii_limits = TerminalHostLimits {
        max_coordinate: 5,
        ..TerminalHostLimits::default()
    };
    let mut ascii_host = TerminalHost::try_with_limits(ascii_limits)?;
    ascii_host.replace_document_with_profile(
        document(vec![text("ascii", "AAA")], Rgba::BLACK),
        ascii_profile.clone(),
    )?;
    assert_eq!(ascii_host.width_profile().override_for('A'), Some(2));
    let mut ascii_buffer = OptimizedBuffer::new(6, 1);
    render(&ascii_host, &mut ascii_buffer);
    for x in [0, 2, 4] {
        assert_eq!(
            resolved_grapheme_at(&ascii_buffer, x, 0).as_deref(),
            Some("A")
        );
        assert_eq!(
            ascii_buffer.get(x, 0).map(crate::cell::Cell::display_width),
            Some(2)
        );
    }
    for x in [1, 3, 5] {
        assert_eq!(
            content_at(&ascii_buffer, x, 0),
            Some(CellContent::Continuation)
        );
    }
    assert!(matches!(
        replace_with_limits_and_profile(
            TerminalHostLimits {
                max_coordinate: 4,
                ..TerminalHostLimits::default()
            },
            document(vec![text("ascii", "AAA")], Rgba::BLACK),
            ascii_profile
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 6,
            max: 5
        })
    ));

    let wide_profile = base.try_with_override('界', 5)?;
    assert!(matches!(
        replace_with_limits_and_profile(
            TerminalHostLimits {
                max_coordinate: 3,
                ..TerminalHostLimits::default()
            },
            document(vec![text("wide", "界")], Rgba::BLACK),
            wide_profile
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 5,
            max: 4
        })
    ));

    let combined_five = base
        .try_with_override('e', 2)?
        .try_with_override('\u{301}', 3)?;
    assert!(
        replace_with_limits_and_profile(
            TerminalHostLimits {
                max_coordinate: 4,
                ..TerminalHostLimits::default()
            },
            document(vec![text("combined", "e\u{301}")], Rgba::BLACK),
            combined_five
        )
        .is_ok()
    );
    let combined_six = base
        .try_with_override('e', 2)?
        .try_with_override('\u{301}', 4)?;
    assert!(matches!(
        replace_with_limits_and_profile(
            TerminalHostLimits {
                max_coordinate: 4,
                ..TerminalHostLimits::default()
            },
            document(vec![text("combined", "e\u{301}")], Rgba::BLACK),
            combined_six
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 6,
            max: 5
        })
    ));

    let no_zwj = WidthProfile::new(crate::unicode::WidthMethod::NoZwj);
    assert!(matches!(
        replace_with_limits_and_profile(
            TerminalHostLimits {
                max_coordinate: 4,
                ..TerminalHostLimits::default()
            },
            document(vec![text("method", "👨‍👩‍👧")], Rgba::BLACK),
            no_zwj
        ),
        Err(TerminalHostError::InvalidGeometry {
            field: "text_horizontal_edge",
            value: 6,
            max: 5
        })
    ));
    Ok(())
}
