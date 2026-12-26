//! Table options for a [`MarkdownRenderable`](super::MarkdownRenderable).
//!
//! Mirrors upstream `MarkdownTableStyle` and `MarkdownTableOptions`. Every
//! field is an `Option`: `None` leaves the flat renderer's own behaviour
//! alone, so a default value changes nothing.

use crate::buffer::BorderStyle;
use crate::color::Rgba;
use crate::text::WrapMode;
use crate::text::table_width::{TextTableColumnFitter, TextTableColumnWidthMode};

/// Visual preset for a Markdown table: upstream `MarkdownTableStyle`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MarkdownTableStyle {
    /// Upstream `"grid"`: a boxed table with visible borders.
    #[default]
    Grid,
    /// Upstream `"columns"`: borderless columns.
    Columns,
}

/// Options for tables drawn inside a Markdown document: upstream
/// `MarkdownTableOptions`.
///
/// Only [`style`](Self::style), [`borders`](Self::borders),
/// [`outer_border`](Self::outer_border),
/// [`border_style`](Self::border_style), [`border_color`](Self::border_color),
/// [`cell_padding_x`](Self::cell_padding_x),
/// [`width_mode`](Self::width_mode) and
/// [`column_fitter`](Self::column_fitter) change the drawn table today. The
/// other fields are stored and read back, and do not change the output yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MarkdownTableOptions {
    /// Upstream `style`. `Grid` boxes the table: outer edge, rules above and
    /// below the rows and under the header, and `│` between columns.
    /// `Columns` draws none of these. `None` keeps the flat renderer's
    /// current layout. Upstream default: `Columns` in top-level block mode,
    /// else `Grid`.
    pub style: Option<MarkdownTableStyle>,
    /// Upstream `widthMode`. Applied when set. `Full` grows a table narrower
    /// than its space to fill it: the extra cells go to the columns in equal
    /// shares and the remainder to the first columns. `Content` keeps the
    /// content widths. `None` keeps the content widths, as `Content` does.
    pub width_mode: Option<TextTableColumnWidthMode>,
    /// Upstream `columnFitter`. Applied when set. `Balanced` shrinks a table
    /// wider than its space by upstream's balanced rule, which ignores the
    /// longest-word floors. `Proportional` and `None` keep the renderer's
    /// default shrink, which keeps each column's longest word whole when it
    /// can.
    pub column_fitter: Option<TextTableColumnFitter>,
    /// Upstream `wrapMode`. Stored, not applied yet.
    pub wrap_mode: Option<WrapMode>,
    /// Upstream `cellPadding`. Stored, not applied yet.
    pub cell_padding: Option<u32>,
    /// Upstream `cellPaddingX`: blank columns on each side of every column
    /// separator. `None` keeps the flat renderer's current padding.
    pub cell_padding_x: Option<u32>,
    /// Upstream `cellPaddingY`. Stored, not applied yet.
    pub cell_padding_y: Option<u32>,
    /// Upstream `borders`: the `│` separators and the rules. Upstream
    /// default: true for `Grid`, false for `Columns`.
    pub borders: Option<bool>,
    /// Upstream `outerBorder`: the table's left edge. Upstream default: the
    /// value of `borders`. The flat table always ends each row with a
    /// separator, so this does not remove the right edge.
    pub outer_border: Option<bool>,
    /// Upstream `borderStyle`: the characters of the separators and the rules.
    /// Unset keeps the single-line characters.
    pub border_style: Option<BorderStyle>,
    /// Upstream `borderColor`: the foreground colour of the separators and the
    /// rules. Unset keeps the body colour.
    pub border_color: Option<Rgba>,
    /// Upstream `selectable`. Stored, not applied yet.
    pub selectable: Option<bool>,
}
