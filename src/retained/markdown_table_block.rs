//! Hosted Markdown tables in block-children mode.
//!
//! Upstream `MarkdownRenderable` (`src/renderables/Markdown.ts` of
//! `anomalyco/opentui`) hosts each top-level table block as a
//! `TextTableRenderable` built from the table's cells and the Markdown table
//! options (`createTableBlock`, `resolveTableRenderableOptions`). With
//! [`MarkdownRenderable::set_block_children`] on and no render-node hook, this
//! crate does the same. In upstream's top-level mode an unset
//! [`MarkdownTableOptions::style`] means `Columns`, so a table with no options
//! set draws borderless columns two cells apart, each as wide as its widest
//! cell.
//!
//! Without an inline hook, cells keep their text and link destinations; the
//! header cells are bold and the body cells use the table defaults. The
//! table's foreground is the table
//! renderable's default and its border colour, when unset, is upstream's
//! `#888888` fallback.
//!
//! The hosted table is sized to its own height, and the flat draw reserves
//! that height for the block, so the blocks after it move. Its rows differ
//! from the flat draw's table rows: the flat draw, with no options set, draws
//! a `│` after every cell and no rules, where the hosted table draws columns
//! two cells apart with no separators; with `borders` on, the hosted table
//! draws a full box with a rule between the rows. The flat draw puts no blank
//! row after a hosted table, so the next block starts on the row under it.
//!
//! Each hosted table block keeps the cell texts it was built from on its
//! block state. No behaviour reads them yet: a block whose kind and raw text
//! are unchanged keeps its child whole, and a change of table options drops
//! the hosted tables so the next pass builds them again from their tokens
//! (see `markdown_refresh`).
//!
//! [`MarkdownRenderable::set_block_children`]: super::MarkdownRenderable::set_block_children

use pulldown_cmark::{Alignment, Event, Options, Parser, Tag, TagEnd};

use super::{MarkdownToken, MarkdownTokenKind};
use crate::buffer::{Align, BorderStyle};
use crate::color::Rgba;
use crate::retained::base::Renderable;
use crate::retained::markdown_table_options::{MarkdownTableOptions, MarkdownTableStyle};
use crate::retained::text_table::{
    TextTableColumnFitter, TextTableColumnWidthMode, TextTableContent, TextTableOptions,
    TextTableRenderable,
};
use crate::style::TextAttributes;
use crate::text::{TextChunk, WrapMode};

/// One parsed table cell keeping its raw Markdown source and inline span
/// metadata (`code`, `link`, emphasis) so inline hooks see accurate spans.
#[derive(Clone, Debug)]
pub(super) struct TableCellData {
    pub(super) source: String,
    pub(super) spans: Vec<crate::markdown::MarkdownInlineSpan>,
}

/// The parsed cells of each row; the header row first.
pub(super) type TableCells = Vec<Vec<TableCellData>>;

/// Parsed table content and per-column GFM alignments.
#[derive(Clone, Debug)]
pub(super) struct TableData {
    pub(super) cells: TableCells,
    pub(super) alignments: Vec<Align>,
}

fn cell_inline_attributes(bold: usize, italic: usize, strike: usize) -> Option<TextAttributes> {
    let mut attrs = TextAttributes::empty();
    if bold > 0 {
        attrs |= TextAttributes::BOLD;
    }
    if italic > 0 {
        attrs |= TextAttributes::ITALIC;
    }
    if strike > 0 {
        attrs |= TextAttributes::STRIKETHROUGH;
    }
    (!attrs.is_empty()).then_some(attrs)
}

fn trim_outer_whitespace(spans: &mut Vec<crate::markdown::MarkdownInlineSpan>) {
    while let Some(first) = spans.first_mut() {
        let trimmed = first.text.trim_start();
        if trimmed.is_empty() {
            spans.remove(0);
        } else {
            if trimmed.len() != first.text.len() {
                first.text = trimmed.to_owned();
            }
            break;
        }
    }
    while let Some(last) = spans.last_mut() {
        let trimmed = last.text.trim_end();
        if trimmed.is_empty() {
            spans.truncate(spans.len().saturating_sub(1));
        } else {
            if trimmed.len() != last.text.len() {
                last.text = trimmed.to_owned();
            }
            break;
        }
    }
}

/// The cells and column alignments of a table block, or `None` for any other
/// block or a table with no columns. Upstream falls back to a code block for
/// an empty table; this crate keeps the default child for it.
pub(super) fn table_cells(token: &MarkdownToken) -> Option<TableData> {
    if token.kind != MarkdownTokenKind::Table {
        return None;
    }
    let mut rows: TableCells = Vec::new();
    let mut alignments: Vec<Align> = Vec::new();
    let mut cell_spans: Option<Vec<crate::markdown::MarkdownInlineSpan>> = None;
    let mut cell_range: Option<std::ops::Range<usize>> = None;
    let mut bold_depth = 0usize;
    let mut italic_depth = 0usize;
    let mut strike_depth = 0usize;
    let mut active_links: Vec<String> = Vec::new();

    let opts = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH;
    for (event, range) in Parser::new_ext(&token.raw, opts).into_offset_iter() {
        match event {
            Event::Start(Tag::Table(cols)) => {
                alignments = cols
                    .into_iter()
                    .map(|align| match align {
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::End,
                        Alignment::None | Alignment::Left => Align::Start,
                    })
                    .collect();
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
            Event::Start(Tag::TableCell) => {
                cell_spans = Some(Vec::new());
                cell_range = Some(range);
                bold_depth = 0;
                italic_depth = 0;
                strike_depth = 0;
                active_links.clear();
            }
            Event::End(TagEnd::TableCell) => {
                if let (Some(mut spans), Some(row)) = (cell_spans.take(), rows.last_mut()) {
                    trim_outer_whitespace(&mut spans);
                    let source = cell_range
                        .take()
                        .and_then(|r| token.raw.get(r))
                        .map(|raw| raw.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| {
                            spans
                                .iter()
                                .map(|s| s.text.as_str())
                                .collect::<Vec<_>>()
                                .join("")
                        });
                    row.push(TableCellData { source, spans });
                }
            }
            Event::Start(Tag::Strong) => bold_depth += 1,
            Event::End(TagEnd::Strong) => bold_depth = bold_depth.saturating_sub(1),
            Event::Start(Tag::Emphasis) => italic_depth += 1,
            Event::End(TagEnd::Emphasis) => italic_depth = italic_depth.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => strike_depth += 1,
            Event::End(TagEnd::Strikethrough) => strike_depth = strike_depth.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => active_links.push(dest_url.to_string()),
            Event::End(TagEnd::Link) => {
                active_links.truncate(active_links.len().saturating_sub(1));
            }
            Event::Text(text) => {
                if let Some(spans) = cell_spans.as_mut() {
                    spans.push(crate::markdown::MarkdownInlineSpan {
                        text: text.to_string(),
                        fg: None,
                        bg: None,
                        attributes: cell_inline_attributes(bold_depth, italic_depth, strike_depth),
                        link: active_links.last().cloned(),
                        code: false,
                        target: None,
                    });
                }
            }
            Event::Code(text) | Event::InlineMath(text) => {
                if let Some(spans) = cell_spans.as_mut() {
                    spans.push(crate::markdown::MarkdownInlineSpan {
                        text: text.to_string(),
                        fg: None,
                        bg: None,
                        attributes: cell_inline_attributes(bold_depth, italic_depth, strike_depth),
                        link: active_links.last().cloned(),
                        code: true,
                        target: None,
                    });
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(spans) = cell_spans.as_mut() {
                    spans.push(crate::markdown::MarkdownInlineSpan {
                        text: " ".to_owned(),
                        fg: None,
                        bg: None,
                        attributes: cell_inline_attributes(bold_depth, italic_depth, strike_depth),
                        link: active_links.last().cloned(),
                        code: false,
                        target: None,
                    });
                }
            }
            _ => {}
        }
    }
    let columns = rows.first().map_or(0, Vec::len);
    (columns > 0).then_some(TableData {
        cells: rows,
        alignments,
    })
}

/// The table content for `cells`: the header row bold, the body rows plain,
/// passing each cell through `inline_hook` when set and matching `filter`.
fn table_content(
    cells: &TableCells,
    inline_hook: Option<&crate::markdown::MarkdownInlineHook>,
    inline_hook_filter: Option<&[String]>,
    style: &crate::markdown::MarkdownStyle,
    conceal: bool,
) -> TextTableContent {
    cells
        .iter()
        .enumerate()
        .map(|(row_index, row)| {
            let header_attrs = (row_index == 0).then_some(TextAttributes::BOLD);
            row.iter()
                .map(|cell| {
                    if let Some(hook) = inline_hook
                        && crate::markdown::inline_hook::matches_inline_hook_filter(
                            inline_hook_filter,
                            &cell.source,
                        )
                    {
                        let initial: Vec<crate::markdown::MarkdownInlineSpan> = cell
                            .spans
                            .iter()
                            .cloned()
                            .map(|mut span| {
                                if let Some(h) = header_attrs {
                                    span.attributes =
                                        Some(span.attributes.map_or(h, |existing| existing | h));
                                }
                                span
                            })
                            .collect();
                        let ctx = crate::markdown::MarkdownInlineContext {
                            source: &cell.source,
                            conceal,
                            style,
                            table_cell: true,
                        };
                        let rewritten = hook.call(initial, &ctx);
                        let chunks: Vec<TextChunk> = rewritten
                            .into_iter()
                            .map(|span| TextChunk {
                                text: span.text,
                                fg: span.fg,
                                bg: span.bg,
                                attributes: span.attributes.or(header_attrs),
                                link: span.link.map(|url| crate::text::TextChunkLink { url }),
                            })
                            .collect();
                        return Some(chunks);
                    }
                    if cell.spans.iter().all(|span| span.link.is_none()) {
                        let plain: String = cell.spans.iter().map(|s| s.text.as_str()).collect();
                        return Some(vec![TextChunk {
                            text: plain,
                            fg: None,
                            bg: None,
                            attributes: header_attrs,
                            link: None,
                        }]);
                    }
                    Some(
                        cell.spans
                            .iter()
                            .map(|span| TextChunk {
                                text: span.text.clone(),
                                fg: None,
                                bg: None,
                                attributes: header_attrs,
                                link: span
                                    .link
                                    .clone()
                                    .map(|url| crate::text::TextChunkLink { url }),
                            })
                            .collect(),
                    )
                })
                .collect()
        })
        .collect()
}

/// The table options with upstream's top-level defaults for unset fields:
/// upstream `resolveTableRenderableOptions`.
fn resolved_options(
    options: &MarkdownTableOptions,
    content: TextTableContent,
    column_alignments: Vec<Align>,
) -> TextTableOptions {
    let style = options.style.unwrap_or(MarkdownTableStyle::Columns);
    let borders = options.borders.unwrap_or(style == MarkdownTableStyle::Grid);
    let borderless_columns = style == MarkdownTableStyle::Columns && !borders;
    let cell_padding = options.cell_padding.unwrap_or(0);
    TextTableOptions {
        content,
        column_alignments,
        wrap_mode: options.wrap_mode.unwrap_or(WrapMode::Word),
        column_width_mode: options.width_mode.unwrap_or(match style {
            MarkdownTableStyle::Columns => TextTableColumnWidthMode::Content,
            MarkdownTableStyle::Grid => TextTableColumnWidthMode::Full,
        }),
        column_fitter: options
            .column_fitter
            .unwrap_or(TextTableColumnFitter::Proportional),
        cell_padding,
        cell_padding_x: Some(options.cell_padding_x.unwrap_or(cell_padding)),
        cell_padding_y: Some(options.cell_padding_y.unwrap_or(cell_padding)),
        column_gap: if borderless_columns { 2 } else { 0 },
        show_borders: borders,
        border: borders,
        outer_border: Some(options.outer_border.unwrap_or(borders)),
        selectable: options.selectable.unwrap_or(true),
        border_style: options.border_style.unwrap_or(BorderStyle::Single),
        border_color: options
            .border_color
            .unwrap_or_else(|| Rgba::from_hex_js("#888888")),
        ..TextTableOptions::default()
    }
}

/// A hosted table for `table`, `width` cells wide and as tall as its rows.
#[allow(clippy::too_many_arguments)]
pub(super) fn table_renderable(
    id: &str,
    table_data: &TableData,
    options: &MarkdownTableOptions,
    width: u32,
    inline_hook: Option<&crate::markdown::MarkdownInlineHook>,
    inline_hook_filter: Option<&[String]>,
    style: &crate::markdown::MarkdownStyle,
    conceal: bool,
) -> Box<dyn Renderable> {
    let mut table = TextTableRenderable::new(resolved_options(
        options,
        table_content(
            &table_data.cells,
            inline_hook,
            inline_hook_filter,
            style,
            conceal,
        ),
        table_data.alignments.clone(),
    ));
    let state = table.state_mut();
    id.clone_into(&mut state.id);
    state.width = Some(width);
    let height = table
        .hit_rect(width, u32::MAX)
        .map_or(1, |rect| rect.height);
    table.state_mut().height = Some(height);
    Box::new(table)
}
