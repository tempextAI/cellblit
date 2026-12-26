use std::collections::HashSet;

use crate::cell::GraphemeId;
use crate::color::Rgba;
use crate::retained::{BoxBorderStyle, BoxWidgetOptions, PositionMode, RenderableOptions};
use crate::unicode::WidthProfileError;

use super::implementation::validate_safe_text;
use super::types::{TerminalHostError, TerminalHostLimits, TerminalNode};
pub(super) const fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
    )
}

pub(super) struct ValidationState<'document> {
    pub(super) limits: TerminalHostLimits,
    ids: HashSet<&'document str>,
    pub(super) node_count: usize,
    text_bytes: usize,
    id_bytes: usize,
    title_bytes: usize,
    render_work: u64,
}

impl<'document> ValidationState<'document> {
    pub(super) fn new(limits: TerminalHostLimits) -> Self {
        Self {
            limits,
            ids: HashSet::new(),
            node_count: 0,
            text_bytes: 0,
            id_bytes: 0,
            title_bytes: 0,
            render_work: 0,
        }
    }

    pub(super) fn validate_node(
        &mut self,
        node: &'document TerminalNode,
        depth: usize,
    ) -> Result<(), TerminalHostError> {
        self.node_count =
            self.node_count
                .checked_add(1)
                .ok_or(TerminalHostError::NodeLimitExceeded {
                    count: usize::MAX,
                    max: self.limits.max_nodes,
                })?;
        if self.node_count > self.limits.max_nodes {
            return Err(TerminalHostError::NodeLimitExceeded {
                count: self.node_count,
                max: self.limits.max_nodes,
            });
        }
        if depth > self.limits.max_depth {
            return Err(TerminalHostError::DepthLimitExceeded {
                depth,
                max: self.limits.max_depth,
            });
        }

        match node {
            TerminalNode::Box {
                id,
                options,
                box_options,
                children,
            } => {
                self.validate_id(id)?;
                validate_common_options(options, self.limits.max_coordinate)?;
                validate_box_options(options, box_options)?;
                let title_work = self.validate_title(box_options.title.as_deref())?;
                validate_box_geometry(options, self.limits)?;
                self.add_render_work(box_render_work(options)?)?;
                self.add_render_work(title_work)?;

                let child_depth =
                    depth
                        .checked_add(1)
                        .ok_or(TerminalHostError::DepthLimitExceeded {
                            depth: usize::MAX,
                            max: self.limits.max_depth,
                        })?;
                for child in children {
                    self.validate_node(child, child_depth)?;
                }
            }
            TerminalNode::Text {
                id,
                content,
                options,
            } => {
                self.validate_id(id)?;
                validate_safe_text("text", content, true)?;
                validate_common_options(options, self.limits.max_coordinate)?;
                validate_text_options(options)?;
                self.add_text_bytes(content.len())?;
                validate_text_geometry(content, options, self.limits.max_coordinate)?;
                let work = profiled_text_work(content)?;
                self.add_render_work(work)?;
            }
        }
        Ok(())
    }

    pub(super) fn validate_id(&mut self, id: &'document str) -> Result<(), TerminalHostError> {
        if id.is_empty() {
            return Err(TerminalHostError::EmptyId);
        }
        validate_safe_text("id", id, false)?;
        if id.len() > self.limits.max_id_bytes {
            return Err(TerminalHostError::IdTooLong {
                id_bytes: id.len(),
                max: self.limits.max_id_bytes,
            });
        }

        self.id_bytes =
            self.id_bytes
                .checked_add(id.len())
                .ok_or(TerminalHostError::TotalIdLimitExceeded {
                    bytes: usize::MAX,
                    max: self.limits.max_total_id_bytes,
                })?;
        if self.id_bytes > self.limits.max_total_id_bytes {
            return Err(TerminalHostError::TotalIdLimitExceeded {
                bytes: self.id_bytes,
                max: self.limits.max_total_id_bytes,
            });
        }
        if !self.ids.insert(id) {
            return Err(TerminalHostError::DuplicateId { id: id.to_owned() });
        }
        Ok(())
    }

    pub(super) fn validate_title(&mut self, title: Option<&str>) -> Result<u64, TerminalHostError> {
        let Some(title) = title else {
            return Ok(0);
        };
        validate_safe_text("title", title, false)?;
        if title.len() > self.limits.max_title_bytes {
            return Err(TerminalHostError::TitleTooLong {
                title_bytes: title.len(),
                max: self.limits.max_title_bytes,
            });
        }

        self.title_bytes = self.title_bytes.checked_add(title.len()).ok_or(
            TerminalHostError::TotalTitleLimitExceeded {
                bytes: usize::MAX,
                max: self.limits.max_total_title_bytes,
            },
        )?;
        if self.title_bytes > self.limits.max_total_title_bytes {
            return Err(TerminalHostError::TotalTitleLimitExceeded {
                bytes: self.title_bytes,
                max: self.limits.max_total_title_bytes,
            });
        }
        profiled_text_work(title)
    }

    pub(super) fn add_text_bytes(&mut self, bytes: usize) -> Result<(), TerminalHostError> {
        self.text_bytes =
            self.text_bytes
                .checked_add(bytes)
                .ok_or(TerminalHostError::TextLimitExceeded {
                    bytes: usize::MAX,
                    max: self.limits.max_text_bytes,
                })?;
        if self.text_bytes > self.limits.max_text_bytes {
            return Err(TerminalHostError::TextLimitExceeded {
                bytes: self.text_bytes,
                max: self.limits.max_text_bytes,
            });
        }
        Ok(())
    }

    pub(super) fn add_render_work(&mut self, work: u64) -> Result<(), TerminalHostError> {
        self.render_work = self
            .render_work
            .checked_add(work)
            .ok_or(TerminalHostError::RenderWorkOverflow)?;
        if self.render_work > self.limits.max_render_work {
            return Err(TerminalHostError::RenderWorkLimitExceeded {
                work: self.render_work,
                max: self.limits.max_render_work,
            });
        }
        Ok(())
    }
}

pub(super) fn validate_common_options(
    options: &RenderableOptions,
    max_coordinate: u32,
) -> Result<(), TerminalHostError> {
    if options.id.is_some() {
        return Err(TerminalHostError::UnsupportedOption { field: "id" });
    }
    if options.position != PositionMode::Absolute {
        return Err(TerminalHostError::UnsupportedPositionMode);
    }
    if options.right.is_some() {
        return Err(TerminalHostError::UnsupportedInset { field: "right" });
    }
    if options.bottom.is_some() {
        return Err(TerminalHostError::UnsupportedInset { field: "bottom" });
    }
    if options.opacity.to_bits() != 1.0_f32.to_bits() {
        return Err(TerminalHostError::UnsupportedOpacity);
    }

    validate_start("left", options.left, max_coordinate)?;
    validate_start("top", options.top, max_coordinate)?;
    Ok(())
}

pub(super) fn validate_text_options(options: &RenderableOptions) -> Result<(), TerminalHostError> {
    if options.width.is_some() {
        return Err(TerminalHostError::UnsupportedOption { field: "width" });
    }
    if options.height.is_some() {
        return Err(TerminalHostError::UnsupportedOption { field: "height" });
    }
    if let Some(color) = options.fg {
        validate_color("fg", color)?;
    }
    if let Some(color) = options.bg {
        validate_color("bg", color)?;
    }
    Ok(())
}

pub(super) fn validate_box_options(
    options: &RenderableOptions,
    box_options: &BoxWidgetOptions,
) -> Result<(), TerminalHostError> {
    if options.fg.is_some() {
        return Err(TerminalHostError::UnsupportedOption { field: "fg" });
    }
    for (enabled, field) in [
        (options.bold, "bold"),
        (options.italic, "italic"),
        (options.underline, "underline"),
        (options.strikethrough, "strikethrough"),
        (options.dim, "dim"),
        (options.blink, "blink"),
    ] {
        if enabled {
            return Err(TerminalHostError::UnsupportedOption { field });
        }
    }
    if box_options.title_color.is_some() {
        return Err(TerminalHostError::UnsupportedOption {
            field: "title_color",
        });
    }

    if let Some(color) = options.bg {
        validate_color("bg", color)?;
    }
    if let Some(color) = box_options.background_color {
        validate_color("background_color", color)?;
    }
    if let Some(color) = box_options.border_color {
        validate_color("border_color", color)?;
    }
    if let (Some(first), Some(second)) = (options.bg, box_options.background_color) {
        if first != second {
            return Err(TerminalHostError::ConflictingOption {
                first: "bg",
                second: "background_color",
            });
        }
    }
    validate_border_glyph_widths(box_options)
}

pub(super) fn validate_border_glyph_widths(
    box_options: &BoxWidgetOptions,
) -> Result<(), TerminalHostError> {
    if !box_options.border {
        return Ok(());
    }
    let glyphs: &[char] = match box_options.border_style {
        BoxBorderStyle::Single => &['┌', '┐', '└', '┘', '─', '│'],
        BoxBorderStyle::Double => &['╔', '╗', '╚', '╝', '═', '║'],
        BoxBorderStyle::Round => &['╭', '╮', '╰', '╯', '─', '│'],
        BoxBorderStyle::Bold => &['┏', '┓', '┗', '┛', '━', '┃'],
        BoxBorderStyle::Ascii => &['+', '-', '|'],
        BoxBorderStyle::None => &[],
    };
    for &glyph in glyphs {
        let width = crate::unicode::display_width_char(glyph);
        if width != 1 {
            return Err(TerminalHostError::InvalidBorderGlyphWidth { glyph, width });
        }
    }
    Ok(())
}

pub(super) fn validate_color(field: &'static str, color: Rgba) -> Result<(), TerminalHostError> {
    for channel in [color.r, color.g, color.b, color.a] {
        if !channel.is_finite() || !(0.0..=1.0).contains(&channel) {
            return Err(TerminalHostError::InvalidColor { field });
        }
    }
    Ok(())
}

pub(super) fn validate_start(
    field: &'static str,
    value: i32,
    max_coordinate: u32,
) -> Result<u64, TerminalHostError> {
    let clamped = u64::try_from(value.max(0)).map_err(|_| TerminalHostError::GeometryOverflow)?;
    let max = u64::from(max_coordinate);
    if clamped > max {
        return Err(TerminalHostError::InvalidGeometry {
            field,
            value: i64::from(value.max(0)),
            max,
        });
    }
    Ok(clamped)
}

pub(super) fn validate_box_geometry(
    options: &RenderableOptions,
    limits: TerminalHostLimits,
) -> Result<(), TerminalHostError> {
    let left = validate_start("left", options.left, limits.max_coordinate)?;
    let top = validate_start("top", options.top, limits.max_coordinate)?;
    let width = options.width.unwrap_or(1);
    let height = options.height.unwrap_or(1);
    validate_extent("width", width, limits.max_extent)?;
    validate_extent("height", height, limits.max_extent)?;
    validate_edge(
        "horizontal_edge",
        left,
        u64::from(width),
        limits.max_coordinate,
    )?;
    validate_edge(
        "vertical_edge",
        top,
        u64::from(height),
        limits.max_coordinate,
    )
}

pub(super) fn validate_extent(
    field: &'static str,
    value: u32,
    max_extent: u32,
) -> Result<(), TerminalHostError> {
    if value > max_extent {
        return Err(TerminalHostError::InvalidGeometry {
            field,
            value: i64::from(value),
            max: u64::from(max_extent),
        });
    }
    Ok(())
}

pub(super) fn validate_text_geometry(
    content: &str,
    options: &RenderableOptions,
    max_coordinate: u32,
) -> Result<(), TerminalHostError> {
    let left = validate_start("left", options.left, max_coordinate)?;
    let top = validate_start("top", options.top, max_coordinate)?;
    let mut line_count = 1_u64;
    let mut column = 0_u64;

    if content.is_ascii() && !crate::unicode::has_active_char_overrides() {
        for &byte in content.as_bytes() {
            match byte {
                b'\n' => {
                    line_count = line_count
                        .checked_add(1)
                        .ok_or(TerminalHostError::GeometryOverflow)?;
                    column = 0;
                }
                b'\r' => column = 0,
                _ => {
                    let width = u64::from((b' '..=b'~').contains(&byte));
                    column = column
                        .checked_add(width)
                        .ok_or(TerminalHostError::GeometryOverflow)?;
                    validate_edge("text_horizontal_edge", left, column, max_coordinate)?;
                }
            }
        }
    } else {
        let method = crate::unicode::width_method();
        for grapheme in crate::unicode::graphemes_with_method(content, method) {
            if matches!(grapheme, "\n" | "\r\n") {
                line_count = line_count
                    .checked_add(1)
                    .ok_or(TerminalHostError::GeometryOverflow)?;
                column = 0;
            } else if grapheme == "\r" {
                column = 0;
            } else {
                let width = checked_rendered_cluster_width(grapheme)?;
                column = column
                    .checked_add(width)
                    .ok_or(TerminalHostError::GeometryOverflow)?;
                validate_edge("text_horizontal_edge", left, column, max_coordinate)?;
            }
        }
    }

    validate_edge("text_vertical_edge", top, line_count, max_coordinate)
}

pub(super) fn checked_text_cluster_width(grapheme: &str) -> Result<u64, TerminalHostError> {
    if crate::unicode::has_active_width_profile() {
        return checked_unicode_width(grapheme);
    }
    if grapheme.len() == 1 {
        let character = grapheme.as_bytes()[0] as char;
        return Ok(u64::from((' '..='~').contains(&character)));
    }

    let mut characters = grapheme.chars();
    let Some(first) = characters.next() else {
        return Ok(0);
    };
    if characters.next().is_none() {
        let width = crate::unicode::display_width_char(first);
        return u64::try_from(width).map_err(|_| TerminalHostError::GeometryOverflow);
    }

    checked_unicode_width(grapheme)
}

pub(super) fn checked_rendered_cluster_width(grapheme: &str) -> Result<u64, TerminalHostError> {
    let width = checked_text_cluster_width(grapheme)?;
    let max = usize::from(GraphemeId::MAX_WIDTH);
    if width > u64::from(GraphemeId::MAX_WIDTH) {
        let width = usize::try_from(width).map_err(|_| TerminalHostError::GeometryOverflow)?;
        return Err(TerminalHostError::WidthProfile(
            WidthProfileError::WidthTooLarge { width, max },
        ));
    }
    Ok(width)
}

pub(super) fn profiled_text_work(value: &str) -> Result<u64, TerminalHostError> {
    let byte_work =
        u64::try_from(value.len()).map_err(|_| TerminalHostError::RenderWorkOverflow)?;
    let method = crate::unicode::width_method();
    let mut cell_work = 0_u64;
    for grapheme in crate::unicode::graphemes_with_method(value, method) {
        if matches!(grapheme, "\n" | "\r" | "\r\n") {
            continue;
        }
        let width = checked_rendered_cluster_width(grapheme)?.max(1);
        cell_work = cell_work
            .checked_add(width)
            .ok_or(TerminalHostError::RenderWorkOverflow)?;
    }
    Ok(byte_work.max(cell_work))
}

pub(super) fn checked_unicode_width(value: &str) -> Result<u64, TerminalHostError> {
    let width = crate::unicode::display_width(value);
    u64::try_from(width).map_err(|_| TerminalHostError::GeometryOverflow)
}

pub(super) fn validate_edge(
    field: &'static str,
    start: u64,
    extent: u64,
    max_coordinate: u32,
) -> Result<(), TerminalHostError> {
    let edge = start
        .checked_add(extent)
        .ok_or(TerminalHostError::GeometryOverflow)?;
    let max = u64::from(max_coordinate)
        .checked_add(1)
        .ok_or(TerminalHostError::GeometryOverflow)?;
    if edge > max {
        let value = i64::try_from(edge).map_err(|_| TerminalHostError::GeometryOverflow)?;
        return Err(TerminalHostError::InvalidGeometry { field, value, max });
    }
    Ok(())
}

pub(super) fn box_render_work(options: &RenderableOptions) -> Result<u64, TerminalHostError> {
    let width = u64::from(options.width.unwrap_or(1));
    let height = u64::from(options.height.unwrap_or(1));

    let area = width
        .checked_mul(height)
        .and_then(|value| value.checked_mul(2))
        .ok_or(TerminalHostError::RenderWorkOverflow)?;
    let horizontal = width
        .checked_mul(2)
        .ok_or(TerminalHostError::RenderWorkOverflow)?;
    let vertical = height
        .checked_mul(2)
        .ok_or(TerminalHostError::RenderWorkOverflow)?;
    area.checked_add(horizontal)
        .and_then(|value| value.checked_add(vertical))
        .ok_or(TerminalHostError::RenderWorkOverflow)
}
