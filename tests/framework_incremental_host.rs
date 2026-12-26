//! End-to-end behavioral tests and negative controls for `IncrementalHost` (V2).

use std::error::Error;
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use cellblit::framework::{
    HostEvent, HostEventKind, HostEventModifiers, HostMouseButton, HostPatch, HostScrollDirection,
    IncrementalHost, IncrementalHostError, IncrementalHostLimits, IncrementalNodeSpec, NodeId,
    RenderCommand, TerminalDocument, TerminalHost, TerminalNode, WidthProfile,
};
use cellblit::retained::{
    BoxBorderStyle, BoxWidgetOptions, DiffView, InputOptions, ProgressBarColors, ProgressBarStyle,
    ProgressBarThresholds, RenderableOptions, ScrollBoxOptions, SelectOption, TabSelectOption,
    TextareaOptions,
};
use cellblit::{CellContent, GraphemePool, OptimizedBuffer, Rgba, WidthMethod};

fn box_spec(rect: (i32, i32, u32, u32), bg: Rgba, border: bool) -> IncrementalNodeSpec {
    box_spec_styled(rect, bg, border, 1.0, false)
}

fn box_spec_styled(
    (left, top, width, height): (i32, i32, u32, u32),
    bg: Rgba,
    border: bool,
    opacity: f32,
    buffered: bool,
) -> IncrementalNodeSpec {
    IncrementalNodeSpec::Box {
        options: RenderableOptions {
            left,
            top,
            width: Some(width),
            height: Some(height),
            bg: Some(bg),
            opacity,
            ..Default::default()
        },
        box_options: BoxWidgetOptions {
            background_color: Some(bg),
            border,
            border_style: BoxBorderStyle::Ascii,
            border_color: Some(Rgba::WHITE),
            should_fill: true,
            ..Default::default()
        },
        buffered,
    }
}

fn text_spec(left: i32, top: i32, content: &str, fg: Rgba) -> IncrementalNodeSpec {
    IncrementalNodeSpec::Text {
        content: content.to_owned(),
        options: RenderableOptions {
            left,
            top,
            fg: Some(fg),
            ..Default::default()
        },
        buffered: false,
    }
}

fn row_string(buffer: &OptimizedBuffer, y: u32) -> String {
    let mut out = String::new();
    for x in 0..buffer.width() {
        match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(ch)) => out.push(ch),
            _ => out.push(' '),
        }
    }
    out
}

fn buffer_has_non_empty_in_rect(
    buffer: &OptimizedBuffer,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    bg: Rgba,
) -> bool {
    for y in y0..y0.saturating_add(h).min(buffer.height()) {
        for x in x0..x0.saturating_add(w).min(buffer.width()) {
            if let Some(cell) = buffer.get(x, y)
                && (cell.content != CellContent::Empty || cell.bg != bg)
            {
                return true;
            }
        }
    }
    false
}

#[test]
fn incremental_patch_lifecycle_renders_and_mutates_in_place() -> Result<(), Box<dyn Error>> {
    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = IncrementalHost::new();
    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(30, 8);

    let panel_a = NodeId::new(1);
    let panel_b = NodeId::new(2);
    let label_1 = NodeId::new(10);
    let label_2 = NodeId::new(11);

    let commit1 = host.apply_patches_with_profile(
        &[
            HostPatch::SetBackground {
                color: Rgba::from_rgb_u8(5, 10, 15),
            },
            HostPatch::Insert {
                id: panel_a,
                parent: None,
                index: None,
                node: box_spec((0, 0, 14, 4), Rgba::BLUE, true),
            },
            HostPatch::Insert {
                id: panel_b,
                parent: None,
                index: None,
                node: box_spec((15, 0, 14, 4), Rgba::from_rgb_u8(20, 40, 20), true),
            },
            HostPatch::Insert {
                id: label_1,
                parent: Some(panel_a),
                index: None,
                node: text_spec(2, 1, "ALPHA", Rgba::WHITE),
            },
            HostPatch::Insert {
                id: label_2,
                parent: Some(panel_a),
                index: Some(0),
                node: text_spec(2, 2, "BETA", Rgba::from_rgb_u8(255, 255, 0)),
            },
        ],
        profile.clone(),
    )?;

    assert_eq!(commit1.revision(), 1);
    assert_eq!(commit1.node_count(), 4);
    assert_eq!(commit1.applied_patches(), 5);
    assert_eq!(
        host.children_of(Some(panel_a)),
        Some(&[label_2, label_1][..])
    );

    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(
        buffer.get(0, 0).map(|c| c.content),
        Some(CellContent::Char('+'))
    );
    assert!(row_string(&buffer, 1).contains("ALPHA"));
    assert!(row_string(&buffer, 2).contains("BETA"));

    // Fast in-place text update touches only 1 node.
    let commit2 = host.apply_patches_with_profile(
        &[HostPatch::UpdateText {
            id: label_1,
            text: "OMEGA".to_owned(),
        }],
        profile.clone(),
    )?;
    assert_eq!(commit2.revision(), 2);
    assert_eq!(commit2.dirty_node_count(), 1);
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert!(row_string(&buffer, 1).contains("OMEGA"));
    assert!(!row_string(&buffer, 1).contains("ALPHA"));

    // Move label_2 from panel_a into panel_b and reposition via UpdateProps.
    let commit3 = host.apply_patches_with_profile(
        &[
            HostPatch::Move {
                id: label_2,
                new_parent: Some(panel_b),
                new_index: Some(0),
            },
            HostPatch::UpdateProps {
                id: label_2,
                node: text_spec(17, 2, "MOVED", Rgba::GREEN),
            },
        ],
        profile.clone(),
    )?;
    assert_eq!(commit3.revision(), 3);
    assert_eq!(host.children_of(Some(panel_a)), Some(&[label_1][..]));
    assert_eq!(host.children_of(Some(panel_b)), Some(&[label_2][..]));
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert!(row_string(&buffer, 2).contains("MOVED"));

    // Removing panel_b recursively removes its child label_2 as well.
    let commit4 = host.apply_patches_with_profile(&[HostPatch::Remove { id: panel_b }], profile)?;
    assert_eq!(commit4.revision(), 4);
    assert_eq!(commit4.node_count(), 2);
    assert!(!host.contains(panel_b));
    assert!(!host.contains(label_2));
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert!(!row_string(&buffer, 2).contains("MOVED"));

    // Clear resets everything cleanly.
    let commit5 = host.clear()?;
    assert_eq!(commit5.revision(), 5);
    assert_eq!(commit5.node_count(), 0);
    assert!(host.is_empty());
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(
        buffer.get(0, 0).map(|c| c.content),
        Some(CellContent::Empty)
    );
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn expanded_node_catalogue_renders_every_supported_widget() -> Result<(), Box<dyn Error>> {
    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = IncrementalHost::new();
    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(64, 34);
    let bg = Rgba::BLACK;

    let patches = vec![
        HostPatch::Insert {
            id: NodeId::new(1),
            parent: None,
            index: None,
            node: box_spec((0, 0, 12, 3), Rgba::from_rgb_u8(15, 25, 45), true),
        },
        HostPatch::Insert {
            id: NodeId::new(2),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::Fragment,
        },
        HostPatch::Insert {
            id: NodeId::new(3),
            parent: Some(NodeId::new(2)),
            index: None,
            node: text_spec(14, 0, "FRAG-TEXT", Rgba::WHITE),
        },
        HostPatch::Insert {
            id: NodeId::new(4),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::ScrollBox {
                options: RenderableOptions {
                    left: 0,
                    top: 4,
                    width: Some(16),
                    height: Some(3),
                    ..Default::default()
                },
                scroll_options: ScrollBoxOptions {
                    content_width: 16,
                    content_height: 6,
                    background_color: Some(Rgba::from_rgb_u8(12, 12, 24)),
                    ..Default::default()
                },
                scroll_top: 1,
                scroll_left: 0,
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(5),
            parent: Some(NodeId::new(4)),
            index: None,
            node: text_spec(0, 1, "SCROLLED-ROW", Rgba::from_rgb_u8(0, 255, 255)),
        },
        HostPatch::Insert {
            id: NodeId::new(6),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::Input {
                options: RenderableOptions {
                    left: 20,
                    top: 4,
                    width: Some(16),
                    height: Some(1),
                    ..Default::default()
                },
                input_options: InputOptions {
                    value: "hello-input".to_owned(),
                    ..Default::default()
                },
                focused: false,
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(7),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::Textarea {
                options: RenderableOptions {
                    left: 20,
                    top: 6,
                    width: Some(18),
                    height: Some(2),
                    ..Default::default()
                },
                textarea_options: TextareaOptions {
                    common: InputOptions {
                        value: "line-one\nline-two".to_owned(),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                focused: false,
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(8),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::Select {
                options: RenderableOptions {
                    left: 0,
                    top: 9,
                    width: Some(20),
                    height: Some(4),
                    ..Default::default()
                },
                items: vec![
                    SelectOption::new("OptionA", "First"),
                    SelectOption::new("OptionB", "Second"),
                ],
                selected_index: 1,
                show_description: true,
                show_selection_indicator: true,
                wrap_selection: true,
                background_color: Rgba::from_rgb_u8(16, 16, 20),
                text_color: Rgba::WHITE,
                selected_background_color: Rgba::BLUE,
                selected_text_color: Rgba::from_rgb_u8(255, 255, 0),
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(9),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::TabSelect {
                options: RenderableOptions {
                    left: 24,
                    top: 9,
                    width: Some(30),
                    height: Some(3),
                    ..Default::default()
                },
                tabs: vec![
                    TabSelectOption::new("Files", "Browse"),
                    TabSelectOption::new("Diffs", "Review"),
                ],
                selected_index: 0,
                tab_width: 12,
                show_description: true,
                show_underline: true,
                wrap_selection: false,
                background_color: Some(Rgba::from_rgb_u8(18, 18, 22)),
                text_color: Some(Rgba::WHITE),
                selected_background_color: Some(Rgba::BLUE),
                selected_text_color: Some(Rgba::from_rgb_u8(255, 255, 0)),
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(10),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::Code {
                content: "fn main() {}".to_owned(),
                filetype: Some("rust".to_owned()),
                show_line_numbers: true,
                first_line_number: 1,
                options: RenderableOptions {
                    left: 0,
                    top: 14,
                    width: Some(26),
                    height: Some(3),
                    ..Default::default()
                },
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(11),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::Diff {
                diff: "--- a/x.rs\n+++ b/x.rs\n@@ -1,1 +1,1 @@\n-old\n+new\n".to_owned(),
                view: DiffView::Unified,
                filetype: Some("rust".to_owned()),
                show_line_numbers: true,
                options: RenderableOptions {
                    left: 30,
                    top: 14,
                    width: Some(28),
                    height: Some(4),
                    ..Default::default()
                },
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(12),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::TextTable {
                rows: vec![
                    vec!["Key".to_owned(), "Val".to_owned()],
                    vec!["CPU".to_owned(), "42%".to_owned()],
                ],
                border: true,
                show_borders: true,
                cell_padding: 0,
                options: RenderableOptions {
                    left: 0,
                    top: 19,
                    width: Some(24),
                    height: Some(5),
                    ..Default::default()
                },
                buffered: false,
            },
        },
        HostPatch::Insert {
            id: NodeId::new(13),
            parent: None,
            index: None,
            node: IncrementalNodeSpec::ProgressBar {
                fraction: 0.65,
                pace_fraction: Some(0.5),
                style: ProgressBarStyle::Solid,
                thresholds: ProgressBarThresholds::default(),
                invert_thresholds: false,
                colors: ProgressBarColors::default(),
                options: RenderableOptions {
                    left: 30,
                    top: 19,
                    width: Some(20),
                    height: Some(1),
                    ..Default::default()
                },
                buffered: false,
            },
        },
    ];

    let commit = host.apply_patches_with_profile(&patches, profile.clone())?;
    assert_eq!(commit.node_count(), 13);

    // Markdown: real rendering when `markdown` enabled; fail-closed otherwise.
    let md_patch = HostPatch::Insert {
        id: NodeId::new(14),
        parent: None,
        index: None,
        node: IncrementalNodeSpec::Markdown {
            content: "# Heading\n\nBody text".to_owned(),
            streaming: false,
            conceal: false,
            options: RenderableOptions {
                left: 0,
                top: 25,
                width: Some(26),
                height: Some(4),
                ..Default::default()
            },
            buffered: false,
        },
    };
    #[cfg(feature = "markdown")]
    {
        host.apply_patches_with_profile(&[md_patch], profile.clone())?;
    }
    #[cfg(not(feature = "markdown"))]
    {
        assert_eq!(
            host.apply_patches_with_profile(&[md_patch], profile.clone()),
            Err(IncrementalHostError::FeatureDisabled {
                feature: "markdown",
            })
        );
    }

    // Image: real rendering when `image` enabled; fail-closed otherwise.
    let rgba = [255_u8, 40, 40, 255].repeat(16); // 4x4 bright red image
    let img_patch = HostPatch::Insert {
        id: NodeId::new(15),
        parent: None,
        index: None,
        node: IncrementalNodeSpec::Image {
            width_px: 4,
            height_px: 4,
            rgba,
            options: RenderableOptions {
                left: 30,
                top: 25,
                width: Some(6),
                height: Some(3),
                ..Default::default()
            },
            buffered: false,
        },
    };
    #[cfg(feature = "image")]
    {
        host.apply_patches_with_profile(&[img_patch], profile.clone())?;
    }
    #[cfg(not(feature = "image"))]
    {
        assert_eq!(
            host.apply_patches_with_profile(&[img_patch], profile.clone()),
            Err(IncrementalHostError::FeatureDisabled { feature: "image" })
        );
    }

    host.render_to_buffer(&mut buffer, &mut pool, 0.0);

    // Verify observable cell output for every rendered widget region.
    assert!(row_string(&buffer, 0).contains("FRAG-TEXT"));
    assert!(row_string(&buffer, 4).contains("SCROLLED-ROW"));
    assert!(row_string(&buffer, 4).contains("hello-input"));
    assert!(row_string(&buffer, 6).contains("line-one"));
    assert!(buffer_has_non_empty_in_rect(&buffer, 0, 9, 20, 4, bg));
    assert!(row_string(&buffer, 9).contains("Files"));
    assert!(row_string(&buffer, 14).contains("main"));
    assert!(buffer_has_non_empty_in_rect(&buffer, 30, 14, 28, 4, bg));
    assert!(buffer_has_non_empty_in_rect(&buffer, 0, 19, 24, 5, bg));
    assert!(buffer_has_non_empty_in_rect(&buffer, 30, 19, 20, 1, bg));

    #[cfg(feature = "markdown")]
    {
        assert!(row_string(&buffer, 25).contains("Heading"));
        host.apply_patches_with_profile(
            &[HostPatch::UpdateText {
                id: NodeId::new(14),
                text: "# UpdatedMD".to_owned(),
            }],
            profile.clone(),
        )?;
        host.render_to_buffer(&mut buffer, &mut pool, 0.0);
        assert!(row_string(&buffer, 25).contains("UpdatedMD"));
    }

    #[cfg(feature = "image")]
    {
        assert!(buffer_has_non_empty_in_rect(&buffer, 30, 25, 6, 3, bg));
    }

    // In-place UpdateText on Input, Textarea, Code, Diff works cleanly.
    host.apply_patches_with_profile(
        &[
            HostPatch::UpdateText {
                id: NodeId::new(6),
                text: "edited-input".to_owned(),
            },
            HostPatch::UpdateText {
                id: NodeId::new(10),
                text: "let x = 99;".to_owned(),
            },
        ],
        profile,
    )?;
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert!(row_string(&buffer, 4).contains("edited-input"));
    assert!(row_string(&buffer, 14).contains("99"));

    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn atomic_batch_rejection_preserves_prior_state_and_rendered_frame() -> Result<(), Box<dyn Error>> {
    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = IncrementalHost::try_with_limits(IncrementalHostLimits {
        max_nodes: 4,
        max_depth: 3,
        max_patches_per_batch: 4,
        max_text_bytes: 64,
        ..IncrementalHostLimits::default()
    })?;

    let root_box = NodeId::new(1);
    let child_box = NodeId::new(2);
    let leaf_text = NodeId::new(3);
    host.apply_patches_with_profile(
        &[
            HostPatch::Insert {
                id: root_box,
                parent: None,
                index: None,
                node: box_spec((0, 0, 12, 4), Rgba::BLUE, true),
            },
            HostPatch::Insert {
                id: child_box,
                parent: Some(root_box),
                index: None,
                node: box_spec((1, 1, 8, 2), Rgba::GREEN, false),
            },
            HostPatch::Insert {
                id: leaf_text,
                parent: Some(child_box),
                index: None,
                node: text_spec(2, 1, "STABLE", Rgba::WHITE),
            },
        ],
        profile.clone(),
    )?;

    let mut pool = GraphemePool::new();
    let mut baseline = OptimizedBuffer::new(16, 6);
    host.render_to_buffer(&mut baseline, &mut pool, 0.0);
    let baseline_cells = baseline.cells().to_vec();

    // Every single batch below has a VALID first patch followed by an INVALID second patch.
    // Atomicity requires the entire batch to fail with zero changes to revision, tree, or frame.
    let invalid_batches: Vec<(Vec<HostPatch>, IncrementalHostError)> = vec![
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "MUTATED".to_owned(),
                },
                HostPatch::Insert {
                    id: leaf_text,
                    parent: None,
                    index: None,
                    node: text_spec(0, 0, "DUP", Rgba::RED),
                },
            ],
            IncrementalHostError::DuplicateNodeId { id: leaf_text },
        ),
        (
            vec![
                HostPatch::SetBackground { color: Rgba::RED },
                HostPatch::Insert {
                    id: NodeId::new(99),
                    parent: Some(NodeId::new(777)),
                    index: None,
                    node: text_spec(0, 0, "ORPHAN", Rgba::RED),
                },
            ],
            IncrementalHostError::MissingParent {
                parent: NodeId::new(777),
            },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "MUTATED".to_owned(),
                },
                HostPatch::Remove {
                    id: NodeId::new(888),
                },
            ],
            IncrementalHostError::MissingNode {
                id: NodeId::new(888),
            },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "MUTATED".to_owned(),
                },
                HostPatch::Insert {
                    id: NodeId::new(4),
                    parent: Some(root_box),
                    index: Some(9),
                    node: text_spec(0, 0, "OOB", Rgba::RED),
                },
            ],
            IncrementalHostError::IndexOutOfBounds {
                parent: Some(root_box),
                index: 9,
                len: 1,
            },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "MUTATED".to_owned(),
                },
                HostPatch::Move {
                    id: root_box,
                    new_parent: Some(child_box),
                    new_index: None,
                },
            ],
            IncrementalHostError::CycleDetected {
                id: root_box,
                new_parent: child_box,
            },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "MUTATED".to_owned(),
                },
                HostPatch::UpdateProps {
                    id: leaf_text,
                    node: box_spec((0, 0, 2, 2), Rgba::RED, false),
                },
            ],
            IncrementalHostError::NodeKindMismatch {
                id: leaf_text,
                expected: "Text",
                actual: "Box",
            },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "MUTATED".to_owned(),
                },
                HostPatch::UpdateText {
                    id: root_box,
                    text: "NOT-TEXT".to_owned(),
                },
            ],
            IncrementalHostError::UnsupportedTextUpdate {
                id: root_box,
                kind: "Box",
            },
        ),
        (
            vec![HostPatch::Insert {
                id: NodeId::new(4),
                parent: Some(leaf_text),
                index: None,
                node: text_spec(0, 0, "DEEP", Rgba::WHITE),
            }],
            IncrementalHostError::DepthLimitExceeded { depth: 4, max: 3 },
        ),
        (
            vec![
                HostPatch::Insert {
                    id: NodeId::new(4),
                    parent: None,
                    index: None,
                    node: text_spec(0, 0, "OK", Rgba::WHITE),
                },
                HostPatch::Insert {
                    id: NodeId::new(5),
                    parent: None,
                    index: None,
                    node: text_spec(0, 0, "OVER", Rgba::WHITE),
                },
            ],
            IncrementalHostError::NodeLimitExceeded { count: 5, max: 4 },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "A".to_owned(),
                },
                HostPatch::UpdateProps {
                    id: child_box,
                    node: box_spec_styled((1, 1, 8, 2), Rgba::GREEN, false, 1.5, false),
                },
            ],
            IncrementalHostError::InvalidOpacity {
                value_bits: 1.5_f32.to_bits(),
            },
        ),
        (
            vec![
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "A".to_owned(),
                },
                HostPatch::SetBackground {
                    color: Rgba::new(2.0, 0.0, 0.0, 1.0),
                },
            ],
            IncrementalHostError::InvalidColor {
                field: "background",
            },
        ),
        (
            vec![
                HostPatch::SetBackground { color: Rgba::RED },
                HostPatch::UpdateText {
                    id: leaf_text,
                    text: "bad\x1bseq".to_owned(),
                },
            ],
            IncrementalHostError::UnsafeText {
                field: "text",
                char_index: 3,
            },
        ),
    ];

    for (batch, expected) in invalid_batches {
        let result = host.apply_patches_with_profile(&batch, profile.clone());
        assert_eq!(result, Err(expected));
        assert_eq!(host.revision(), 1);
        assert_eq!(host.node_count(), 3);
        assert!(host.contains(root_box));
        assert!(host.contains(child_box));
        assert!(host.contains(leaf_text));
        assert!(!host.contains(NodeId::new(4)));

        let mut check = OptimizedBuffer::new(16, 6);
        host.render_to_buffer(&mut check, &mut pool, 0.0);
        assert_eq!(check.cells(), baseline_cells.as_slice());
        check.clear_with_pool(&mut pool, Rgba::BLACK);
    }

    // Batch-length limit negative control.
    let too_many = vec![
        HostPatch::SetBackground { color: Rgba::BLACK },
        HostPatch::SetBackground { color: Rgba::BLACK },
        HostPatch::SetBackground { color: Rgba::BLACK },
        HostPatch::SetBackground { color: Rgba::BLACK },
        HostPatch::SetBackground { color: Rgba::BLACK },
    ];
    assert_eq!(
        host.apply_patches_with_profile(&too_many, profile),
        Err(IncrementalHostError::PatchBatchLimitExceeded { patches: 5, max: 4 })
    );
    assert_eq!(host.revision(), 1);

    baseline.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn render_with_commands_applies_opacity_buffered_subtrees_and_overlays()
-> Result<(), Box<dyn Error>> {
    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = IncrementalHost::new();
    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(24, 8);

    let translucent_id = NodeId::new(1);
    let buffered_box = NodeId::new(2);
    let buffered_label = NodeId::new(3);

    host.apply_patches_with_profile(
        &[
            HostPatch::SetBackground { color: Rgba::BLUE },
            HostPatch::Insert {
                id: translucent_id,
                parent: None,
                index: None,
                node: box_spec_styled((0, 0, 6, 3), Rgba::RED, false, 0.5, false),
            },
            HostPatch::Insert {
                id: buffered_box,
                parent: None,
                index: None,
                node: box_spec_styled(
                    (8, 1, 12, 4),
                    Rgba::from_rgb_u8(10, 40, 10),
                    true,
                    1.0,
                    true,
                ),
            },
            HostPatch::Insert {
                id: buffered_label,
                parent: Some(buffered_box),
                index: None,
                node: text_spec(10, 2, "CACHED", Rgba::WHITE),
            },
        ],
        profile.clone(),
    )?;

    let overlay = [RenderCommand::Text {
        x: 0,
        y: 6,
        text: "OVERLAY".to_owned(),
        fg: Rgba::from_rgb_u8(255, 255, 0),
        bg: Rgba::BLACK,
    }];
    host.render_with_commands(&mut buffer, &mut pool, 0.0, &overlay);

    // Translucent 0.5 red box over solid blue background must alpha-blend both red and blue channels.
    let blended = buffer.get(2, 1).ok_or("missing blended cell")?.bg;
    assert!(
        blended.r > 0.2 && blended.r < 0.8 && blended.b > 0.2 && blended.b < 0.8,
        "expected 0.5 alpha blend between red and blue, got {blended:?}"
    );

    // Buffered subtree painted its border and nested label.
    assert_eq!(
        buffer.get(8, 1).map(|c| c.content),
        Some(CellContent::Char('+'))
    );
    assert!(row_string(&buffer, 2).contains("CACHED"));

    // Overlay command painted at row 6.
    assert!(row_string(&buffer, 6).contains("OVERLAY"));

    // Mutating the child inside the buffered subtree must invalidate the offscreen cache.
    host.apply_patches_with_profile(
        &[HostPatch::UpdateText {
            id: buffered_label,
            text: "FRESH!".to_owned(),
        }],
        profile,
    )?;
    host.render_with_commands(&mut buffer, &mut pool, 0.0, &overlay);
    assert!(row_string(&buffer, 2).contains("FRESH!"));
    assert!(!row_string(&buffer, 2).contains("CACHED"));

    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn hit_test_and_event_routing_respect_z_order_clipping_and_removal() -> Result<(), Box<dyn Error>> {
    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = IncrementalHost::new();
    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(24, 10);

    let back_box = NodeId::new(1);
    let front_box = NodeId::new(2);
    let nested_btn = NodeId::new(3);
    let hidden_box = NodeId::new(4);

    let mut back_opts = RenderableOptions {
        left: 1,
        top: 1,
        width: Some(10),
        height: Some(6),
        z_index: 1,
        bg: Some(Rgba::BLUE),
        ..Default::default()
    };
    let front_opts = RenderableOptions {
        left: 4,
        top: 2,
        width: Some(8),
        height: Some(4),
        z_index: 5,
        bg: Some(Rgba::GREEN),
        ..Default::default()
    };
    let hidden_opts = RenderableOptions {
        left: 4,
        top: 2,
        width: Some(8),
        height: Some(4),
        z_index: 10,
        visible: false,
        bg: Some(Rgba::RED),
        ..Default::default()
    };

    back_opts.bg = Some(Rgba::BLUE);
    host.apply_patches_with_profile(
        &[
            HostPatch::Insert {
                id: back_box,
                parent: None,
                index: None,
                node: IncrementalNodeSpec::Box {
                    options: back_opts,
                    box_options: BoxWidgetOptions {
                        background_color: Some(Rgba::BLUE),
                        should_fill: true,
                        ..Default::default()
                    },
                    buffered: false,
                },
            },
            HostPatch::Insert {
                id: front_box,
                parent: None,
                index: None,
                node: IncrementalNodeSpec::Box {
                    options: front_opts,
                    box_options: BoxWidgetOptions {
                        background_color: Some(Rgba::GREEN),
                        should_fill: true,
                        ..Default::default()
                    },
                    buffered: false,
                },
            },
            HostPatch::Insert {
                id: nested_btn,
                parent: Some(front_box),
                index: None,
                node: box_spec((5, 3, 4, 2), Rgba::from_rgb_u8(255, 255, 0), false),
            },
            HostPatch::Insert {
                id: hidden_box,
                parent: None,
                index: None,
                node: IncrementalNodeSpec::Box {
                    options: hidden_opts,
                    box_options: BoxWidgetOptions {
                        background_color: Some(Rgba::RED),
                        should_fill: true,
                        ..Default::default()
                    },
                    buffered: false,
                },
            },
        ],
        profile.clone(),
    )?;

    host.render_to_buffer(&mut buffer, &mut pool, 0.0);

    // Non-overlapping region of back_box hits back_box.
    assert_eq!(host.hit_test(2, 2), Some(back_box));
    // Overlap region hits front_box (z_index 5 > 1), ignoring hidden_box (z_index 10, visible=false).
    assert_eq!(host.hit_test(4, 2), Some(front_box));
    // Child inside front_box hits nested_btn and bubbles [nested_btn, front_box].
    assert_eq!(host.hit_test(6, 3), Some(nested_btn));
    assert_eq!(host.hit_test_ancestors(6, 3), vec![nested_btn, front_box]);
    // Outside all nodes returns None.
    assert_eq!(host.hit_test(23, 9), None);

    let click = HostEventKind::PointerDown {
        x: 6,
        y: 3,
        button: HostMouseButton::Left,
        modifiers: HostEventModifiers {
            shift: true,
            alt: false,
            ctrl: false,
        },
    };
    assert_eq!(
        host.route_event(click),
        Some(HostEvent {
            target_id: nested_btn,
            event: click,
        })
    );
    let wheel_miss = HostEventKind::Scroll {
        x: 23,
        y: 9,
        direction: HostScrollDirection::Down,
        delta: 1,
        modifiers: HostEventModifiers::default(),
    };
    assert_eq!(host.route_event(wheel_miss), None);

    // After removing front_box (and nested_btn), (6, 3) falls through to back_box.
    host.apply_patches_with_profile(&[HostPatch::Remove { id: front_box }], profile)?;
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);
    assert_eq!(host.hit_test(6, 3), Some(back_box));
    assert_eq!(host.hit_test_ancestors(6, 3), vec![back_box]);

    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn thousand_node_incremental_patch_beats_full_rebuild_by_at_least_5x() -> Result<(), Box<dyn Error>>
{
    const GROUPS: u64 = 10;
    const LEAVES_PER_GROUP: u64 = 100;
    const TOTAL_NODES: usize = (GROUPS + GROUPS * LEAVES_PER_GROUP) as usize;
    const ITERATIONS: usize = 200;
    let profile = WidthProfile::new(WidthMethod::WcWidth);

    // Populate IncrementalHost once with 1,010 nodes.
    let mut inc_host = IncrementalHost::new();
    let mut init_patches = Vec::with_capacity(TOTAL_NODES);
    for g in 0..GROUPS {
        let group_id = NodeId::new(1 + g);
        init_patches.push(HostPatch::Insert {
            id: group_id,
            parent: None,
            index: None,
            node: box_spec((0, g as i32, 40, 1), Rgba::BLACK, false),
        });
        for l in 0..LEAVES_PER_GROUP {
            let leaf_id = NodeId::new(100 + g * LEAVES_PER_GROUP + l);
            init_patches.push(HostPatch::Insert {
                id: leaf_id,
                parent: Some(group_id),
                index: None,
                node: text_spec(
                    (l % 20) as i32,
                    g as i32,
                    &format!("item-{g}-{l}"),
                    Rgba::WHITE,
                ),
            });
        }
    }
    let init_commit = inc_host.apply_patches_with_profile(&init_patches, profile.clone())?;
    assert_eq!(init_commit.node_count(), TOTAL_NODES);

    // Pre-build a reusable 1,010-node V1 TerminalDocument template for full rebuild timing.
    let make_v1_doc = |updated_value: &str| -> TerminalDocument {
        let mut roots = Vec::with_capacity(GROUPS as usize);
        for g in 0..GROUPS {
            let mut children = Vec::with_capacity(LEAVES_PER_GROUP as usize);
            for l in 0..LEAVES_PER_GROUP {
                let text = if g == 7 && l == 50 {
                    updated_value.to_owned()
                } else {
                    format!("item-{g}-{l}")
                };
                children.push(TerminalNode::Text {
                    id: format!("leaf-{g}-{l}"),
                    content: text,
                    options: RenderableOptions {
                        left: (l % 20) as i32,
                        top: g as i32,
                        fg: Some(Rgba::WHITE),
                        ..Default::default()
                    },
                });
            }
            roots.push(TerminalNode::Box {
                id: format!("group-{g}"),
                options: RenderableOptions {
                    left: 0,
                    top: g as i32,
                    width: Some(40),
                    height: Some(1),
                    bg: Some(Rgba::BLACK),
                    ..Default::default()
                },
                box_options: BoxWidgetOptions {
                    background_color: Some(Rgba::BLACK),
                    border: false,
                    should_fill: true,
                    ..Default::default()
                },
                children,
            });
        }
        TerminalDocument {
            roots,
            background: Rgba::BLACK,
        }
    };

    let mut v1_host = TerminalHost::new();
    let v1_init = v1_host.replace_document_with_profile(make_v1_doc("init"), profile.clone())?;
    assert_eq!(v1_init.node_count(), TOTAL_NODES);

    let target_leaf = NodeId::new(100 + 7 * LEAVES_PER_GROUP + 50);

    // Measure incremental single-leaf patches.
    let inc_start = Instant::now();
    for step in 0..ITERATIONS {
        let patch = [HostPatch::UpdateText {
            id: target_leaf,
            text: format!("tick-{step}"),
        }];
        let commit = inc_host.apply_patches_with_profile(black_box(&patch), profile.clone())?;
        assert_eq!(commit.dirty_node_count(), 1);
        black_box(commit);
    }
    let inc_elapsed = inc_start.elapsed();

    // Measure V1 full-tree replacement for the same single-leaf edit.
    let v1_start = Instant::now();
    for step in 0..ITERATIONS {
        let doc = make_v1_doc(&format!("tick-{step}"));
        let commit = v1_host.replace_document_with_profile(black_box(doc), profile.clone())?;
        black_box(commit);
    }
    let v1_elapsed = v1_start.elapsed();

    let ratio = v1_elapsed.as_secs_f64() / inc_elapsed.as_secs_f64().max(1e-9);
    eprintln!(
        "1,010-node single-leaf patch benchmark ({ITERATIONS} iters): inc={inc_elapsed:?}, full={v1_elapsed:?}, speedup={ratio:.1}x"
    );
    assert!(
        ratio >= 5.0,
        "expected >= 5x speedup over 1,010-node full rebuild; got {ratio:.2}x (inc={inc_elapsed:?}, full={v1_elapsed:?})"
    );

    // Verify rendered output parity on the edited row.
    let mut pool = GraphemePool::new();
    let mut buf_inc = OptimizedBuffer::new(40, 12);
    let mut buf_v1 = OptimizedBuffer::new(40, 12);
    inc_host.render_to_buffer(&mut buf_inc, &mut pool, 0.0);
    v1_host.render_to_buffer(&mut buf_v1, &mut pool, 0.0);
    assert_eq!(row_string(&buf_inc, 7), row_string(&buf_v1, 7));
    buf_inc.clear_with_pool(&mut pool, Rgba::BLACK);
    buf_v1.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

#[test]
fn incremental_host_source_hygiene_control() -> Result<(), Box<dyn Error>> {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/framework/host");
    let mut sources = vec![(
        "incremental.rs".to_owned(),
        std::fs::read_to_string(base.join("incremental.rs"))?,
    )];
    for entry in std::fs::read_dir(base.join("incremental"))? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().and_then(|v| v.to_str()) == Some("rs") {
            let name = path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or("non-UTF8 filename")?
                .to_owned();
            sources.push((name, std::fs::read_to_string(path)?));
        }
    }

    let check_source = |source: &str| -> Vec<&'static str> {
        let production = source
            .split_once("\n#[cfg(test)]")
            .map_or(source, |(head, _)| head);
        let forbidden = [
            "unsafe {",
            "unsafe fn",
            "unsafe impl",
            "unsafe extern",
            ".unwrap(",
            ".expect(",
            "panic!(",
            "todo!(",
            "unimplemented!(",
            "crate::terminal::",
            "crate::input::",
            "std::thread::",
            "std::process::",
            "std::time::",
        ];
        forbidden
            .into_iter()
            .filter(|needle| production.contains(needle))
            .collect()
    };

    for (name, source) in &sources {
        let hits = check_source(source);
        assert_eq!(
            hits,
            Vec::<&'static str>::new(),
            "incremental host source {name} violated hygiene controls"
        );
    }

    // Negative control: prove the hygiene check catches forbidden tokens.
    assert!(check_source("fn bad(v: Option<u8>) { let _ = v.unwrap(); }").contains(&".unwrap("));
    assert!(check_source("fn bad() { unsafe { } }").contains(&"unsafe {"));
    Ok(())
}
