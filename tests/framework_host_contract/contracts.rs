use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use cellblit::buffer::TitleAlign;
use cellblit::framework::{
    MAX_CLASS_BYTES, MAX_CLASS_TOKENS, TerminalClassError, TerminalClassStyle, TerminalDocument,
    TerminalHost, TerminalHostCommit, TerminalHostError, TerminalHostLimits, TerminalNode,
    WidthProfile, WidthProfileError, resolve_terminal_classes,
};
use cellblit::retained::{BoxBorderStyle, BoxWidgetOptions, RenderableOptions};
use cellblit::{
    Cell, CellContent, GraphemeId, GraphemePool, OptimizedBuffer, Rgba, TextAttributes, WidthMethod,
};

pub const WIDTH_CHILD_MARKER: &str = "GENESIS_FWKC4_WIDTH_CHILD_18E30B9";
pub const WIDTH_CHILD_COMPLETE: &str = "FWKC4 frozen profile child complete\n";
pub const POOL_REUSE_MARKER: &str = "GENESIS_FWKC6_POOL_REUSE_MARKER";
pub const POOL_REUSE_COMPLETE: &str = "FWKC6 pool reuse child complete\n";

pub const FRAMEWORK_MOD_SOURCE: &str = include_str!("../../src/framework/mod.rs");
pub const HOST_SOURCE: &str = concat!(
    include_str!("../../src/framework/host/types.rs"),
    "\n",
    include_str!("../../src/framework/host/implementation.rs"),
);
pub const DIOXUS_SOURCE: &str = include_str!("../../src/framework/dioxus.rs");
pub const LEPTOS_SOURCE: &str = include_str!("../../src/framework/leptos.rs");
pub const DRAWING_SOURCE: &str = include_str!("../../src/buffer/drawing.rs");
pub const MANIFEST_SOURCE: &str = include_str!("../../Cargo.toml");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContentView {
    Character(char),
    Grapheme {
        width: usize,
        global: bool,
        placeholder: bool,
    },
    Empty,
    Continuation,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellView {
    pub content: ContentView,
    foreground: Rgba,
    background: Rgba,
    attributes: TextAttributes,
}

impl From<&Cell> for CellView {
    fn from(cell: &Cell) -> Self {
        let content = match cell.content {
            CellContent::Char(character) => ContentView::Character(character),
            CellContent::Grapheme(id) => ContentView::Grapheme {
                width: id.width(),
                global: id.is_global(),
                placeholder: id.is_placeholder(),
            },
            CellContent::Empty => ContentView::Empty,
            CellContent::Continuation => ContentView::Continuation,
        };
        Self {
            content,
            foreground: cell.fg,
            background: cell.bg,
            attributes: cell.attributes,
        }
    }
}

pub const fn document(roots: Vec<TerminalNode>, background: Rgba) -> TerminalDocument {
    TerminalDocument { roots, background }
}

pub fn text_node(
    id: impl Into<String>,
    content: impl Into<String>,
    options: RenderableOptions,
) -> TerminalNode {
    TerminalNode::Text {
        id: id.into(),
        content: content.into(),
        options,
    }
}

pub fn box_node(
    id: impl Into<String>,
    options: RenderableOptions,
    box_options: BoxWidgetOptions,
    children: Vec<TerminalNode>,
) -> TerminalNode {
    TerminalNode::Box {
        id: id.into(),
        options,
        box_options,
        children,
    }
}

#[cfg(any(feature = "framework-dioxus", feature = "framework-leptos"))]
pub fn invalid_duplicate_document(background: Rgba) -> TerminalDocument {
    document(
        vec![
            text_node("duplicate", "first", RenderableOptions::default()),
            text_node("duplicate", "second", RenderableOptions::default()),
        ],
        background,
    )
}

pub fn positioned_text_document(content: &str, background: Rgba) -> TerminalDocument {
    document(
        vec![text_node(
            "message",
            content,
            RenderableOptions {
                left: 2,
                top: 1,
                fg: Some(Rgba::WHITE),
                ..Default::default()
            },
        )],
        background,
    )
}

pub fn assert_commit(commit: TerminalHostCommit, revision: u64, node_count: usize) {
    assert_eq!(commit.revision(), revision);
    assert_eq!(commit.node_count(), node_count);
}

pub fn buffer_views(buffer: &OptimizedBuffer) -> Vec<CellView> {
    buffer.cells().iter().map(CellView::from).collect()
}

pub fn render_host_views(
    host: &TerminalHost,
    width: u32,
    height: u32,
    pool: &mut GraphemePool,
) -> Vec<CellView> {
    let mut buffer = OptimizedBuffer::new(width, height);
    host.render_to_buffer(&mut buffer, pool, 0.0);
    let views = buffer_views(&buffer);
    buffer.clear_with_pool(pool, Rgba::BLACK);
    views
}

pub fn test_error(message: &str) -> io::Error {
    io::Error::other(message)
}

fn resolve_parent_class_style() -> Result<TerminalClassStyle, Box<dyn Error>> {
    let parent_style: TerminalClassStyle =
        resolve_terminal_classes("left-10 top-5 w-4 h-3 z-1 bg-blue border-ascii border-red fill")?;
    assert_eq!(parent_style.renderable.left, 10);
    assert_eq!(parent_style.renderable.top, 5);
    assert_eq!(parent_style.renderable.width, Some(4));
    assert_eq!(parent_style.renderable.height, Some(3));
    assert_eq!(parent_style.renderable.bg, Some(Rgba::BLUE));
    assert_eq!(parent_style.box_widget.background_color, Some(Rgba::BLUE));
    assert_eq!(parent_style.box_widget.border_style, BoxBorderStyle::Ascii);
    assert_eq!(parent_style.box_widget.border_color, Some(Rgba::RED));
    assert!(parent_style.box_widget.border);
    assert!(parent_style.box_widget.should_fill);
    Ok(parent_style)
}

fn resolve_descendant_class_styles(
    child_fill: Rgba,
    text_background: Rgba,
) -> Result<(TerminalClassStyle, TerminalClassStyle), Box<dyn Error>> {
    let child_style = resolve_terminal_classes("left-4 top-2 w-5 h-3 bg-#102030 fill")?;
    assert_eq!(child_style.renderable.bg, Some(child_fill));
    assert_eq!(child_style.box_widget.background_color, Some(child_fill));

    let grandchild_style =
        resolve_terminal_classes("left-2 top-1 text-green bg-#405060 font-bold underline visible")?;
    assert_eq!(grandchild_style.renderable.fg, Some(Rgba::GREEN));
    assert_eq!(grandchild_style.renderable.bg, Some(text_background));
    assert!(grandchild_style.renderable.bold);
    assert!(grandchild_style.renderable.underline);
    Ok((child_style, grandchild_style))
}

fn build_nested_class_document(
    parent_style: TerminalClassStyle,
    child_style: TerminalClassStyle,
    grandchild_style: TerminalClassStyle,
    canvas: Rgba,
) -> TerminalDocument {
    let parent = box_node(
        "parent",
        parent_style.renderable,
        parent_style.box_widget,
        vec![
            box_node(
                "child",
                child_style.renderable,
                child_style.box_widget,
                vec![text_node("grandchild", "G", grandchild_style.renderable)],
            ),
            text_node(
                "low",
                "L",
                RenderableOptions {
                    left: 6,
                    top: 3,
                    z_index: 1,
                    ..Default::default()
                },
            ),
            text_node(
                "high",
                "H",
                RenderableOptions {
                    left: 6,
                    top: 3,
                    z_index: 2,
                    ..Default::default()
                },
            ),
            text_node(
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
            text_node(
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
    document(vec![parent], canvas)
}

fn assert_nested_canvas_cells(
    buffer: &OptimizedBuffer,
    canvas: Rgba,
    child_fill: Rgba,
    text_background: Rgba,
) {
    assert_eq!(
        buffer
            .get(10, 5)
            .map(|cell| (cell.content, cell.fg, cell.bg)),
        Some((CellContent::Char('+'), Rgba::RED, Rgba::BLUE))
    );
    assert_eq!(
        buffer.get(11, 6).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, Rgba::BLUE))
    );
    assert_eq!(
        buffer
            .get(2, 1)
            .map(|cell| (cell.content, cell.fg, cell.bg, cell.attributes)),
        Some((
            CellContent::Char('G'),
            Rgba::GREEN,
            text_background,
            TextAttributes::BOLD | TextAttributes::UNDERLINE,
        ))
    );
    assert_eq!(
        buffer.get(12, 6).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, Rgba::BLUE)),
        "nested coordinates must remain canvas-absolute"
    );
    assert_eq!(
        buffer.get(6, 3).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Char('H'), child_fill)),
        "higher sibling z-index must win"
    );
    assert_eq!(
        buffer.get(7, 3).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, child_fill)),
        "hidden content must leave the prior fill intact"
    );
    assert_eq!(
        buffer.get(0, 0).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, canvas)),
        "negative coordinates must clip at the canvas edge, not shift to the origin"
    );
    assert_eq!(
        buffer.get(15, 9).map(|cell| (cell.content, cell.bg)),
        Some((CellContent::Empty, canvas))
    );
}

#[test]
pub fn nested_document_applies_resolved_classes_to_exact_canvas_cells() -> Result<(), Box<dyn Error>>
{
    let canvas = Rgba::from_rgb_u8(1, 2, 3);
    let child_fill = Rgba::from_rgb_u8(0x10, 0x20, 0x30);
    let text_background = Rgba::from_rgb_u8(0x40, 0x50, 0x60);

    let parent_style = resolve_parent_class_style()?;
    let (child_style, grandchild_style) =
        resolve_descendant_class_styles(child_fill, text_background)?;
    let doc = build_nested_class_document(parent_style, child_style, grandchild_style, canvas);

    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let mut host = TerminalHost::new();
    let commit = host.replace_document_with_profile(doc, profile)?;
    assert_commit(commit, 1, 7);
    assert_eq!(host.revision(), 1);
    assert!(!host.is_empty());

    let mut pool = GraphemePool::new();
    let mut buffer = OptimizedBuffer::new(16, 10);
    host.render_to_buffer(&mut buffer, &mut pool, 0.0);

    assert_nested_canvas_cells(&buffer, canvas, child_fill, text_background);
    assert_eq!(pool.active_count(), 0);
    buffer.clear_with_pool(&mut pool, Rgba::BLACK);
    Ok(())
}

#[test]
pub fn terminal_class_parser_is_strict_and_bounded() -> Result<(), Box<dyn Error>> {
    let precedence = resolve_terminal_classes("hidden visible left-1 left--2 text-red text-blue")?;
    assert!(precedence.renderable.visible);
    assert_eq!(precedence.renderable.left, -2);
    assert_eq!(precedence.renderable.fg, Some(Rgba::BLUE));

    assert!(matches!(
        resolve_terminal_classes("flex"),
        Err(TerminalClassError::UnknownToken { ref token }) if token == "flex"
    ));
    assert!(matches!(
        resolve_terminal_classes("left-"),
        Err(TerminalClassError::MissingValue { ref token }) if token == "left-"
    ));
    assert!(matches!(
        resolve_terminal_classes("left-2147483648"),
        Err(TerminalClassError::IntegerOutOfRange { ref token })
            if token == "left-2147483648"
    ));

    let exact_bytes = format!("visible{}", " ".repeat(MAX_CLASS_BYTES - "visible".len()));
    assert_eq!(exact_bytes.len(), MAX_CLASS_BYTES);
    assert!(resolve_terminal_classes(&exact_bytes)?.renderable.visible);
    let overlong = format!("{exact_bytes}x");
    assert!(matches!(
        resolve_terminal_classes(&overlong),
        Err(TerminalClassError::InputTooLong { bytes, max })
            if bytes == MAX_CLASS_BYTES + 1 && max == MAX_CLASS_BYTES
    ));

    let exact_tokens = vec!["visible"; MAX_CLASS_TOKENS].join(" ");
    assert!(resolve_terminal_classes(&exact_tokens)?.renderable.visible);
    let too_many_tokens = vec!["visible"; MAX_CLASS_TOKENS + 1].join(" ");
    assert!(matches!(
        resolve_terminal_classes(&too_many_tokens),
        Err(TerminalClassError::TooManyTokens { count, max })
            if count == MAX_CLASS_TOKENS + 1 && max == MAX_CLASS_TOKENS
    ));
    Ok(())
}

fn assert_crlf_limit_rejects_atomically(
    limits: TerminalHostLimits,
    initial_bg: Rgba,
    profile: &WidthProfile,
    expected_error: TerminalHostError,
) -> Result<(), Box<dyn Error>> {
    let mut host = TerminalHost::try_with_limits(limits)?;
    assert_commit(
        host.replace_document_with_profile(
            document(
                vec![text_node("stable", "OK", RenderableOptions::default())],
                initial_bg,
            ),
            profile.clone(),
        )?,
        1,
        1,
    );
    let mut pool = GraphemePool::new();
    let before = render_host_views(&host, 2, 2, &mut pool);
    let error = host.replace_document_with_profile(
        document(
            vec![text_node(
                "candidate",
                "é\r\nZ",
                RenderableOptions::default(),
            )],
            Rgba::BLUE,
        ),
        profile.clone(),
    );
    assert_eq!(error, Err(expected_error));
    assert_eq!(host.revision(), 1);
    assert_eq!(host.width_profile(), profile);
    assert_eq!(render_host_views(&host, 2, 2, &mut pool), before);
    Ok(())
}

fn assert_exact_crlf_limit_renders_normalized(
    base_limits: TerminalHostLimits,
    profile: WidthProfile,
) -> Result<(), Box<dyn Error>> {
    let mut exact_host = TerminalHost::try_with_limits(TerminalHostLimits {
        max_text_bytes: 5,
        max_render_work: 5,
        ..base_limits
    })?;
    assert_commit(
        exact_host.replace_document_with_profile(
            document(
                vec![text_node(
                    "candidate",
                    "é\r\nZ",
                    RenderableOptions::default(),
                )],
                Rgba::BLUE,
            ),
            profile,
        )?,
        1,
        1,
    );
    let mut exact_pool = GraphemePool::new();
    let mut exact_buffer = OptimizedBuffer::new(2, 2);
    exact_host.render_to_buffer(&mut exact_buffer, &mut exact_pool, 0.0);
    let Some(CellContent::Grapheme(accented)) = exact_buffer.get(0, 0).map(|cell| cell.content)
    else {
        return Err(test_error("normalized first cell was not a frozen grapheme").into());
    };
    assert!(accented.is_global());
    assert_eq!(accented.width(), 1);
    assert_eq!(
        exact_buffer.get(0, 1).map(|cell| cell.content),
        Some(CellContent::Char('Z'))
    );
    for (x, y) in [(1, 0), (1, 1)] {
        assert_eq!(
            exact_buffer.get(x, y).map(|cell| (cell.content, cell.bg)),
            Some((CellContent::Empty, Rgba::BLUE))
        );
    }
    assert_eq!(exact_host.revision(), 1);
    exact_buffer.clear_with_pool(&mut exact_pool, Rgba::BLACK);
    assert_eq!(exact_pool.active_count(), 0);
    Ok(())
}

#[test]
pub fn raw_limits_precede_crlf_normalization_atomically() -> Result<(), Box<dyn Error>> {
    let profile = WidthProfile::new(WidthMethod::WcWidth);
    let base_limits = TerminalHostLimits {
        max_coordinate: 1,
        ..TerminalHostLimits::default()
    };

    assert_crlf_limit_rejects_atomically(
        TerminalHostLimits {
            max_text_bytes: 4,
            ..base_limits
        },
        Rgba::RED,
        &profile,
        TerminalHostError::TextLimitExceeded { bytes: 5, max: 4 },
    )?;
    assert_crlf_limit_rejects_atomically(
        TerminalHostLimits {
            max_render_work: 4,
            ..base_limits
        },
        Rgba::GREEN,
        &profile,
        TerminalHostError::RenderWorkLimitExceeded { work: 5, max: 4 },
    )?;
    assert_exact_crlf_limit_renders_normalized(base_limits, profile)
}

#[test]
pub fn line_controls_add_no_public_cell_work_to_a_dominant_grapheme() -> Result<(), Box<dyn Error>>
{
    let profile = WidthProfile::new(WidthMethod::WcWidth).try_with_override('Ω', 20)?;
    let mut host = TerminalHost::try_with_limits(TerminalHostLimits {
        max_render_work: 20,
        ..TerminalHostLimits::default()
    })?;
    for (index, content) in ["Ω", "Ω\r", "Ω\n", "Ω\r\n"].into_iter().enumerate() {
        assert_commit(
            host.replace_document_with_profile(
                document(
                    vec![text_node(
                        format!("control-{index}"),
                        content,
                        RenderableOptions::default(),
                    )],
                    Rgba::BLACK,
                ),
                profile.clone(),
            )?,
            u64::try_from(index + 1)?,
            1,
        );
    }
    let mut pool = GraphemePool::new();
    let frame = render_host_views(&host, 20, 2, &mut pool);
    assert_eq!(
        frame.first().map(|cell| cell.content),
        Some(ContentView::Grapheme {
            width: 20,
            global: true,
            placeholder: false,
        })
    );
    assert!((1..20).all(|index| frame[index].content == ContentView::Continuation));
    assert!((20..40).all(|index| frame[index].content == ContentView::Empty));

    let mut one_less = TerminalHost::try_with_limits(TerminalHostLimits {
        max_render_work: 19,
        ..TerminalHostLimits::default()
    })?;
    assert_eq!(
        one_less.replace_document_with_profile(
            document(
                vec![text_node(
                    "grapheme-only",
                    "Ω",
                    RenderableOptions::default(),
                )],
                Rgba::RED,
            ),
            profile,
        ),
        Err(TerminalHostError::RenderWorkLimitExceeded { work: 20, max: 19 })
    );
    assert_eq!(one_less.revision(), 0);
    assert_eq!(pool.active_count(), 0);
    Ok(())
}

pub struct RestoreWidthGlobals {
    restored: bool,
}

impl RestoreWidthGlobals {
    const fn new() -> Self {
        Self { restored: false }
    }

    fn restore(&mut self) {
        cellblit::unicode::clear_width_overrides();
        cellblit::unicode::set_width_method(WidthMethod::WcWidth);
        self.restored = true;
    }
}

impl Drop for RestoreWidthGlobals {
    fn drop(&mut self) {
        if !self.restored {
            self.restore();
        }
    }
}

pub fn remove_file_if_present(path: &Path) -> Result<(), io::Error> {
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn run_isolated_test_with_marker(
    test_name: &str,
    marker_env: &str,
    marker_prefix: &str,
    expected_marker: &str,
    timeout: Duration,
) -> Result<(), Box<dyn Error>> {
    let marker =
        std::env::temp_dir().join(format!("{marker_prefix}-{}.marker", std::process::id()));
    remove_file_if_present(&marker)?;
    let mut child = Command::new(std::env::current_exe()?)
        .args(["--exact", test_name, "--nocapture"])
        .env(marker_env, &marker)
        .spawn()?;
    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let kill_result = child.kill();
            let reap_result = child.wait();
            remove_file_if_present(&marker)?;
            if let Err(error) = kill_result
                && error.kind() != io::ErrorKind::InvalidInput
            {
                return Err(error.into());
            }
            let _reaped = reap_result?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("isolated test {test_name} exceeded {timeout:?}"),
            )
            .into());
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let marker_contents = std::fs::read_to_string(&marker);
    remove_file_if_present(&marker)?;
    assert!(status.success(), "isolated test {test_name} failed");
    assert_eq!(marker_contents?, expected_marker);
    Ok(())
}

fn profiled_width_document() -> TerminalDocument {
    document(
        vec![box_node(
            "profiled-box",
            RenderableOptions {
                left: 1,
                top: 0,
                width: Some(12),
                height: Some(4),
                bg: Some(Rgba::BLUE),
                ..Default::default()
            },
            BoxWidgetOptions {
                background_color: Some(Rgba::BLUE),
                border: true,
                border_style: BoxBorderStyle::Single,
                border_color: Some(Rgba::RED),
                title: Some("①".to_owned()),
                title_alignment: TitleAlign::Right,
                should_fill: true,
                ..Default::default()
            },
            vec![text_node(
                "profiled-text",
                "①X",
                RenderableOptions {
                    left: 2,
                    top: 2,
                    fg: Some(Rgba::GREEN),
                    ..Default::default()
                },
            )],
        )],
        Rgba::BLACK,
    )
}

fn pooled_grapheme_at(
    buffer: &OptimizedBuffer,
    x: u32,
    y: u32,
    message: &str,
) -> Result<GraphemeId, Box<dyn Error>> {
    let Some(CellContent::Grapheme(id)) = buffer.get(x, y).map(|cell| cell.content) else {
        return Err(test_error(message).into());
    };
    Ok(id)
}

fn assert_frozen_profile_cells(before: &OptimizedBuffer) -> Result<GraphemeId, Box<dyn Error>> {
    let border_id = pooled_grapheme_at(before, 1, 0, "frozen border cell was not pooled")?;
    let title_id = pooled_grapheme_at(before, 10, 0, "right-aligned frozen title was not pooled")?;
    let horizontal_id =
        pooled_grapheme_at(before, 9, 0, "frozen horizontal border was not pooled")?;
    let text_id = pooled_grapheme_at(before, 2, 2, "frozen body text was not pooled")?;
    assert!(border_id.is_global());
    assert!(horizontal_id.is_global());
    assert!(title_id.is_global());
    assert_eq!(title_id, text_id);
    assert_eq!(border_id.width(), 1);
    assert_eq!(horizontal_id.width(), 1);
    assert_eq!(title_id.width(), 1);
    assert_eq!(
        before.get(1, 0).map(|cell| (cell.fg, cell.bg)),
        Some((Rgba::RED, Rgba::BLUE))
    );
    assert_eq!(
        before.get(9, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(horizontal_id)),
        "right-aligned width-one title must leave the preceding border cell"
    );
    assert_eq!(
        before.get(11, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(horizontal_id)),
        "right-aligned width-one title must leave the following border cell"
    );
    assert_eq!(
        before
            .get(3, 2)
            .map(|cell| (cell.content, cell.fg, cell.bg)),
        Some((CellContent::Char('X'), Rgba::GREEN, Rgba::BLUE))
    );
    Ok(title_id)
}

fn assert_frozen_after_global_width_change(
    host: &TerminalHost,
    before: &OptimizedBuffer,
    title_id: GraphemeId,
    committed_profile: &WidthProfile,
    committed_revision: u64,
    pool: &mut GraphemePool,
) {
    cellblit::unicode::set_width_method(WidthMethod::Unicode);
    cellblit::unicode::set_width_override('①', 2);
    for glyph in ['┌', '┐', '└', '┘', '─', '│'] {
        cellblit::unicode::set_width_override(glyph, 2);
    }
    assert_eq!(cellblit::unicode::display_width("①"), 2);
    assert_eq!(cellblit::unicode::display_width_char('┌'), 2);
    let mut after = OptimizedBuffer::new(16, 5);
    host.render_to_buffer(&mut after, pool, 0.0);
    assert_eq!(
        before.cells(),
        after.cells(),
        "title, border, geometry, styles, and exact pooled IDs must stay frozen"
    );
    assert_eq!(
        after.get(10, 0).map(|cell| cell.content),
        Some(CellContent::Grapheme(title_id))
    );
    assert_eq!(
        after.get(3, 2).map(|cell| cell.content),
        Some(CellContent::Char('X'))
    );
    assert_eq!(host.width_profile(), committed_profile);
    assert_eq!(host.revision(), committed_revision);
    after.clear_with_pool(pool, Rgba::BLACK);
}

fn assert_rejected_width_override_rolls_back(
    host: &mut TerminalHost,
    before: &OptimizedBuffer,
    committed_profile: &WidthProfile,
    committed_revision: u64,
    pool: &mut GraphemePool,
) {
    cellblit::unicode::set_width_override('①', 128);
    assert_eq!(
        host.replace_document(positioned_text_document("NEW", Rgba::RED)),
        Err(TerminalHostError::WidthProfile(
            WidthProfileError::WidthTooLarge {
                width: 128,
                max: 127,
            }
        ))
    );
    assert_eq!(host.width_profile(), committed_profile);
    assert_eq!(host.revision(), committed_revision);
    let mut rollback = OptimizedBuffer::new(16, 5);
    host.render_to_buffer(&mut rollback, pool, 0.0);
    assert_eq!(before.cells(), rollback.cells());
    rollback.clear_with_pool(pool, Rgba::BLACK);
}

fn run_width_profile_isolation_child(marker: &Path) -> Result<(), Box<dyn Error>> {
    let mut restore = RestoreWidthGlobals::new();
    cellblit::unicode::clear_width_overrides();
    cellblit::unicode::set_width_method(WidthMethod::WcWidth);
    cellblit::unicode::set_width_override('①', 1);

    let mut host = TerminalHost::new();
    assert_commit(host.replace_document(profiled_width_document())?, 1, 2);
    assert_eq!(host.width_profile().method(), WidthMethod::WcWidth);
    assert_eq!(host.width_profile().override_for('①'), Some(1));
    assert_eq!(host.width_profile().override_for('┌'), None);
    let committed_profile = host.width_profile().clone();
    let committed_revision = host.revision();

    let mut pool = GraphemePool::new();
    let mut before = OptimizedBuffer::new(16, 5);
    host.render_to_buffer(&mut before, &mut pool, 0.0);
    let title_id = assert_frozen_profile_cells(&before)?;

    assert_frozen_after_global_width_change(
        &host,
        &before,
        title_id,
        &committed_profile,
        committed_revision,
        &mut pool,
    );
    assert_rejected_width_override_rolls_back(
        &mut host,
        &before,
        &committed_profile,
        committed_revision,
        &mut pool,
    );

    before.clear_with_pool(&mut pool, Rgba::BLACK);
    assert_eq!(pool.active_count(), 0);
    restore.restore();
    assert_eq!(
        cellblit::unicode::width_method(),
        WidthMethod::WcWidth
    );
    assert_eq!(cellblit::unicode::get_width_override('①'), None);
    assert_eq!(cellblit::unicode::get_width_override('┌'), None);
    std::fs::write(marker, WIDTH_CHILD_COMPLETE)?;
    Ok(())
}

#[test]
pub fn width_profile_globals_are_isolated_and_commits_stay_frozen() -> Result<(), Box<dyn Error>> {
    if let Some(marker) = std::env::var_os(WIDTH_CHILD_MARKER) {
        return run_width_profile_isolation_child(&PathBuf::from(marker));
    }

    run_isolated_test_with_marker(
        "contracts::width_profile_globals_are_isolated_and_commits_stay_frozen",
        WIDTH_CHILD_MARKER,
        "genesis-fwkc4-width-profile",
        WIDTH_CHILD_COMPLETE,
        Duration::from_secs(30),
    )
}
