//! Direct-cell rendering for the application-local PRS-V1 review surface.

use std::error::Error;
use std::fmt;

use cellblit::unicode::{display_width, graphemes};
use cellblit::{GraphemePool, OptimizedBuffer, Rect, Rgba, Style};

use super::actions::{CompactTab, HunkDecision, ReviewFocus, ReviewPresentation};
use super::model::{DiffDiagnostic, ModelDiffRow, StatusHeader, TreeRow, TreeRowKind};
use super::sanitize::{
    CheckedCellText, ReviewTextIngress, sanitize_review_fragments, sanitize_review_text,
};
use super::source::PatchStatus;

const TREE_MIN_WIDTH: u32 = 24;
const TREE_MAX_WIDTH: u32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReviewRenderRowKind {
    TreeDirectory,
    TreeFile,
    Hunk,
    Context,
    Addition,
    Deletion,
    NoNewline,
    Binary,
    Empty,
    Focus,
    Decision,
    Diagnostic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CheckedReviewRow {
    kind: ReviewRenderRowKind,
    text: CheckedCellText,
}

impl CheckedReviewRow {
    const fn new(kind: ReviewRenderRowKind, text: CheckedCellText) -> Self {
        Self { kind, text }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowViewport {
    pub(super) start: usize,
    pub(super) end: usize,
}

impl RowViewport {
    /// Builds an open-ended viewport. Every `usize` start is valid.
    pub(super) const fn from_start(start: usize) -> Self {
        Self {
            start,
            end: usize::MAX,
        }
    }

    pub(super) const fn new(start: usize, end: usize) -> Result<Self, ReviewRenderError> {
        if start > end {
            return Err(ReviewRenderError::InvalidViewport { start, end });
        }
        Ok(Self { start, end })
    }
}

/// The first row each pane shows: the tree and the diff scroll separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PaneViewports {
    pub(super) tree: RowViewport,
    pub(super) diff: RowViewport,
}

impl PaneViewports {
    /// Both panes from the same viewport.
    pub(super) const fn same(viewport: RowViewport) -> Self {
        Self {
            tree: viewport,
            diff: viewport,
        }
    }
}

/// Rows of tree or diff content one pane shows at `height` terminal rows:
/// the title and the status row take two rows in Unified, and the title,
/// the tab row and the status row take three in Compact.
pub(super) const fn pane_rows(presentation: ReviewPresentation, height: usize) -> usize {
    match presentation {
        ReviewPresentation::StatusOnly => 0,
        ReviewPresentation::Compact => height.saturating_sub(3),
        ReviewPresentation::Unified => height.saturating_sub(2),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CheckedReviewFrame {
    presentation: ReviewPresentation,
    compact_tab: CompactTab,
    status: CheckedCellText,
    tree_rows: Vec<CheckedReviewRow>,
    diff_rows: Vec<CheckedReviewRow>,
}

impl CheckedReviewFrame {
    pub(super) fn from_projections(
        presentation: ReviewPresentation,
        compact_tab: CompactTab,
        focus: ReviewFocus,
        focused_row: usize,
        status: &StatusHeader,
        tree_rows: &[TreeRow],
        diff_rows: &[ModelDiffRow],
    ) -> Self {
        let status = checked_status(status);
        let tree_rows = tree_rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                checked_tree_row(row, focus == ReviewFocus::Tree && index == focused_row)
            })
            .collect();
        let diff_rows = diff_rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                checked_diff_row(row, focus == ReviewFocus::Diff && index == focused_row)
            })
            .collect();
        Self {
            presentation,
            compact_tab,
            status,
            tree_rows,
            diff_rows,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ReviewRenderError {
    RegionOutsideBuffer {
        region: Rect,
        buffer: (u32, u32),
    },
    CoordinateOutsideRegion {
        x: u32,
        y: u32,
        region: Rect,
    },
    InvalidViewport {
        start: usize,
        end: usize,
    },
    GeometryTooSmall {
        presentation: ReviewPresentation,
        width: u32,
        height: u32,
    },
    ArithmeticOverflow,
}

impl fmt::Display for ReviewRenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{self:?}")
    }
}

impl Error for ReviewRenderError {}

pub(super) fn render_review_frame(
    buffer: &mut OptimizedBuffer,
    region: Rect,
    frame: &CheckedReviewFrame,
    viewport: RowViewport,
) -> Result<(), ReviewRenderError> {
    render_review_frame_inner(buffer, None, region, frame, PaneViewports::same(viewport))
}

pub(super) fn render_review_frame_with_pool(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    region: Rect,
    frame: &CheckedReviewFrame,
    viewport: RowViewport,
) -> Result<(), ReviewRenderError> {
    render_review_frame_inner(
        buffer,
        Some(pool),
        region,
        frame,
        PaneViewports::same(viewport),
    )
}

/// [`render_review_frame_with_pool`] with a separate viewport per pane.
pub(super) fn render_review_frame_with_pool_panes(
    buffer: &mut OptimizedBuffer,
    pool: &mut GraphemePool,
    region: Rect,
    frame: &CheckedReviewFrame,
    viewports: PaneViewports,
) -> Result<(), ReviewRenderError> {
    render_review_frame_inner(buffer, Some(pool), region, frame, viewports)
}

fn render_review_frame_inner(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    region: Rect,
    frame: &CheckedReviewFrame,
    viewports: PaneViewports,
) -> Result<(), ReviewRenderError> {
    validate_region(buffer, region)?;
    if region.is_empty() {
        return Ok(());
    }
    match frame.presentation {
        ReviewPresentation::StatusOnly => {
            render_status_only(buffer, pool.as_deref_mut(), region, &frame.status)
        }
        ReviewPresentation::Compact => {
            render_compact(buffer, pool.as_deref_mut(), region, frame, viewports)
        }
        ReviewPresentation::Unified => render_unified(buffer, pool, region, frame, viewports),
    }
}

fn checked_status(status: &StatusHeader) -> CheckedCellText {
    let files = status.changed_files.to_string();
    let decisions = status.decisions.to_string();
    sanitize_review_fragments(
        ReviewTextIngress::Status,
        &[
            "base ",
            &status.base,
            " -> target ",
            &status.target,
            " | artifact ",
            &status.artifact,
            " | files ",
            &files,
            " | decisions ",
            &decisions,
        ],
    )
}

fn checked_tree_row(row: &TreeRow, focused: bool) -> CheckedReviewRow {
    let indent = "  ".repeat(row.depth);
    let (kind, icon, status) = match row.kind {
        TreeRowKind::Directory { expanded: true } => (ReviewRenderRowKind::TreeDirectory, "v ", ""),
        TreeRowKind::Directory { expanded: false } => {
            (ReviewRenderRowKind::TreeDirectory, "> ", "")
        }
        TreeRowKind::File { status } => (ReviewRenderRowKind::TreeFile, "  ", patch_status(status)),
    };
    let prefix = if focused { ">" } else { " " };
    let text = sanitize_review_fragments(
        ReviewTextIngress::Path,
        &[prefix, &indent, icon, status, row.path.as_str()],
    );
    CheckedReviewRow::new(
        if focused {
            ReviewRenderRowKind::Focus
        } else {
            kind
        },
        text,
    )
}

fn checked_diff_row(row: &ModelDiffRow, focused: bool) -> CheckedReviewRow {
    let (kind, text) = match row {
        ModelDiffRow::FileHeader {
            status,
            old_path,
            new_path,
        } => {
            let old = old_path.as_ref().map_or("/dev/null", |path| path.as_str());
            let new = new_path.as_ref().map_or("/dev/null", |path| path.as_str());
            (
                ReviewRenderRowKind::TreeFile,
                sanitize_review_fragments(
                    ReviewTextIngress::Path,
                    &["file ", patch_status(*status), old, " -> ", new],
                ),
            )
        }
        ModelDiffRow::HunkHeader {
            old_start,
            old_count,
            new_start,
            new_count,
            ..
        } => (
            ReviewRenderRowKind::Hunk,
            sanitize_review_text(
                ReviewTextIngress::DiffRow,
                &format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@"),
            ),
        ),
        ModelDiffRow::Context {
            old_line,
            new_line,
            text,
        } => (
            ReviewRenderRowKind::Context,
            checked_source_line(" ", Some(*old_line), Some(*new_line), text),
        ),
        ModelDiffRow::Addition { new_line, text } => (
            ReviewRenderRowKind::Addition,
            checked_source_line("+", None, Some(*new_line), text),
        ),
        ModelDiffRow::Deletion { old_line, text } => (
            ReviewRenderRowKind::Deletion,
            checked_source_line("-", Some(*old_line), None, text),
        ),
        ModelDiffRow::OldNoNewline { old_line } => (
            ReviewRenderRowKind::NoNewline,
            sanitize_review_text(
                ReviewTextIngress::DiffRow,
                &format!("\\ no newline after base line {old_line}"),
            ),
        ),
        ModelDiffRow::NewNoNewline { new_line } => (
            ReviewRenderRowKind::NoNewline,
            sanitize_review_text(
                ReviewTextIngress::DiffRow,
                &format!("\\ no newline after target line {new_line}"),
            ),
        ),
        ModelDiffRow::Binary => (
            ReviewRenderRowKind::Binary,
            sanitize_review_text(
                ReviewTextIngress::Status,
                "binary file; content unavailable",
            ),
        ),
        ModelDiffRow::Empty => (
            ReviewRenderRowKind::Empty,
            sanitize_review_text(ReviewTextIngress::Status, "no textual changes"),
        ),
        ModelDiffRow::Decision { decision, .. } => (
            ReviewRenderRowKind::Decision,
            sanitize_review_text(
                ReviewTextIngress::Status,
                match decision {
                    HunkDecision::AcceptTargetPostimage => "decision: accept target (record only)",
                    HunkDecision::RejectBasePreimage => "decision: reject target (record only)",
                },
            ),
        ),
        ModelDiffRow::Diagnostic { reason } => {
            (ReviewRenderRowKind::Diagnostic, checked_diagnostic(reason))
        }
    };
    if focused {
        let focused_text =
            sanitize_review_fragments(ReviewTextIngress::Status, &[">", text.checked_text()]);
        CheckedReviewRow::new(ReviewRenderRowKind::Focus, focused_text)
    } else {
        CheckedReviewRow::new(kind, text)
    }
}

fn checked_source_line(
    mark: &str,
    old_line: Option<u64>,
    new_line: Option<u64>,
    text: &str,
) -> CheckedCellText {
    let old = old_line.map_or_else(|| "-".to_owned(), |line| line.to_string());
    let new = new_line.map_or_else(|| "-".to_owned(), |line| line.to_string());
    sanitize_review_fragments(
        ReviewTextIngress::DiffRow,
        &[mark, " ", &old, ":", &new, " ", text],
    )
}

fn checked_diagnostic(reason: &DiffDiagnostic) -> CheckedCellText {
    let message = match reason {
        DiffDiagnostic::DeclaredCountMismatch {
            side,
            declared,
            counted,
        } => format!("diagnostic: {side} count {declared}, projected {counted}"),
        DiffDiagnostic::CoordinateOverflow => "diagnostic: source coordinate overflow".to_owned(),
    };
    sanitize_review_text(ReviewTextIngress::Diagnostic, &message)
}

const fn patch_status(status: PatchStatus) -> &'static str {
    match status {
        PatchStatus::Modified => "M ",
        PatchStatus::Added => "A ",
        PatchStatus::Deleted => "D ",
        PatchStatus::Renamed => "R ",
        PatchStatus::Binary => "B ",
    }
}

fn render_status_only(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    region: Rect,
    status: &CheckedCellText,
) -> Result<(), ReviewRenderError> {
    let title = sanitize_review_text(ReviewTextIngress::Status, "review: status only");
    draw_checked_with_pool(
        buffer,
        pool.as_deref_mut(),
        region,
        region.x,
        region.y,
        &title,
        Style::bold(),
    )?;
    if region.height > 1 {
        draw_checked_with_pool(
            buffer,
            pool,
            region,
            region.x,
            region.y.saturating_add(1),
            status,
            Style::dim(),
        )?;
    }
    Ok(())
}

fn render_compact(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    region: Rect,
    frame: &CheckedReviewFrame,
    viewports: PaneViewports,
) -> Result<(), ReviewRenderError> {
    let title = sanitize_review_text(ReviewTextIngress::Status, "Review");
    draw_checked_with_pool(
        buffer,
        pool.as_deref_mut(),
        region,
        region.x,
        region.y,
        &title,
        Style::bold(),
    )?;
    if region.height > 1 {
        let tabs = sanitize_review_text(
            ReviewTextIngress::Status,
            match frame.compact_tab {
                CompactTab::Tree => "[Tree]  Diff   Review ",
                CompactTab::Diff => " Tree  [Diff]  Review ",
                CompactTab::Review => " Tree   Diff  [Review]",
            },
        );
        draw_checked_with_pool(
            buffer,
            pool.as_deref_mut(),
            region,
            region.x,
            region.y.saturating_add(1),
            &tabs,
            Style::bold(),
        )?;
    }
    let (rows, viewport) = match frame.compact_tab {
        CompactTab::Tree => (frame.tree_rows.as_slice(), viewports.tree),
        CompactTab::Diff => (frame.diff_rows.as_slice(), viewports.diff),
        CompactTab::Review => (&[][..], viewports.diff),
    };
    if frame.compact_tab == CompactTab::Review && region.height > 3 {
        let record_only =
            sanitize_review_text(ReviewTextIngress::Status, "decisions are record only");
        draw_checked_with_pool(
            buffer,
            pool.as_deref_mut(),
            region,
            region.x,
            region.y.saturating_add(2),
            &record_only,
            Style::NONE,
        )?;
    } else {
        render_rows(
            buffer,
            pool.as_deref_mut(),
            RowPlacement {
                region,
                x: region.x,
                y: region.y.saturating_add(2),
                height: region.height.saturating_sub(3),
            },
            rows,
            viewport,
        )?;
    }
    draw_status_row(buffer, pool, region, &frame.status)
}

fn render_unified(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    region: Rect,
    frame: &CheckedReviewFrame,
    viewports: PaneViewports,
) -> Result<(), ReviewRenderError> {
    if region.width <= TREE_MIN_WIDTH.saturating_add(1) {
        return Err(ReviewRenderError::GeometryTooSmall {
            presentation: ReviewPresentation::Unified,
            width: region.width,
            height: region.height,
        });
    }
    let proportional = region.width.saturating_mul(28) / 100;
    let tree_width = proportional.clamp(TREE_MIN_WIDTH, TREE_MAX_WIDTH);
    let divider_x = region
        .x
        .checked_add(tree_width)
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    let diff_x = divider_x
        .checked_add(1)
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    let right = region
        .x
        .checked_add(region.width)
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    let diff_width = right.saturating_sub(diff_x);
    let tree_region = Rect::new(
        region.x,
        region.y,
        tree_width,
        region.height.saturating_sub(1),
    );
    let diff_region = Rect::new(
        diff_x,
        region.y,
        diff_width,
        region.height.saturating_sub(1),
    );
    let tree_title = sanitize_review_text(ReviewTextIngress::Status, "Tree");
    let diff_title = sanitize_review_text(ReviewTextIngress::Status, "Unified diff");
    draw_checked_with_pool(
        buffer,
        pool.as_deref_mut(),
        tree_region,
        tree_region.x,
        tree_region.y,
        &tree_title,
        Style::bold(),
    )?;
    draw_checked_with_pool(
        buffer,
        pool.as_deref_mut(),
        diff_region,
        diff_region.x,
        diff_region.y,
        &diff_title,
        Style::bold(),
    )?;
    let divider = sanitize_review_text(ReviewTextIngress::Status, "|");
    for offset in 0..region.height.saturating_sub(1) {
        let y = region
            .y
            .checked_add(offset)
            .ok_or(ReviewRenderError::ArithmeticOverflow)?;
        draw_checked_with_pool(
            buffer,
            pool.as_deref_mut(),
            region,
            divider_x,
            y,
            &divider,
            Style::dim(),
        )?;
    }
    render_rows(
        buffer,
        pool.as_deref_mut(),
        RowPlacement {
            region: tree_region,
            x: tree_region.x,
            y: tree_region.y.saturating_add(1),
            height: tree_region.height.saturating_sub(1),
        },
        &frame.tree_rows,
        viewports.tree,
    )?;
    render_rows(
        buffer,
        pool.as_deref_mut(),
        RowPlacement {
            region: diff_region,
            x: diff_region.x,
            y: diff_region.y.saturating_add(1),
            height: diff_region.height.saturating_sub(1),
        },
        &frame.diff_rows,
        viewports.diff,
    )?;
    draw_status_row(buffer, pool, region, &frame.status)
}

fn draw_status_row(
    buffer: &mut OptimizedBuffer,
    pool: Option<&mut GraphemePool>,
    region: Rect,
    status: &CheckedCellText,
) -> Result<(), ReviewRenderError> {
    let y = region
        .y
        .checked_add(region.height.saturating_sub(1))
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    draw_checked_with_pool(buffer, pool, region, region.x, y, status, Style::dim())
}

/// Where a block of rows is drawn: the clipping region, and the origin and
/// height of the block inside it.
#[derive(Clone, Copy)]
struct RowPlacement {
    region: Rect,
    x: u32,
    y: u32,
    height: u32,
}

fn render_rows(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    placement: RowPlacement,
    rows: &[CheckedReviewRow],
    viewport: RowViewport,
) -> Result<(), ReviewRenderError> {
    for (screen_offset, row) in rows
        .get(viewport.start.min(rows.len())..viewport.end.min(rows.len()))
        .unwrap_or(&[])
        .iter()
        .take(placement.height as usize)
        .enumerate()
    {
        let screen_offset =
            u32::try_from(screen_offset).map_err(|_| ReviewRenderError::ArithmeticOverflow)?;
        let screen_y = placement
            .y
            .checked_add(screen_offset)
            .ok_or(ReviewRenderError::ArithmeticOverflow)?;
        draw_checked_with_pool(
            buffer,
            pool.as_deref_mut(),
            placement.region,
            placement.x,
            screen_y,
            &row.text,
            row_style(row.kind),
        )?;
    }
    Ok(())
}

const fn row_style(kind: ReviewRenderRowKind) -> Style {
    match kind {
        ReviewRenderRowKind::Addition => Style::fg(Rgba::GREEN),
        ReviewRenderRowKind::Deletion | ReviewRenderRowKind::Diagnostic => Style::fg(Rgba::RED),
        ReviewRenderRowKind::Hunk | ReviewRenderRowKind::Decision => Style::fg(Rgba::BLUE),
        ReviewRenderRowKind::Focus => Style::inverse(),
        ReviewRenderRowKind::NoNewline
        | ReviewRenderRowKind::Binary
        | ReviewRenderRowKind::Empty => Style::dim(),
        ReviewRenderRowKind::TreeDirectory
        | ReviewRenderRowKind::TreeFile
        | ReviewRenderRowKind::Context => Style::NONE,
    }
}

fn draw_checked(
    buffer: &mut OptimizedBuffer,
    region: Rect,
    x: u32,
    y: u32,
    checked: &CheckedCellText,
    style: Style,
) -> Result<(), ReviewRenderError> {
    draw_checked_with_pool(buffer, None, region, x, y, checked, style)
}

fn draw_checked_with_pool(
    buffer: &mut OptimizedBuffer,
    mut pool: Option<&mut GraphemePool>,
    region: Rect,
    x: u32,
    y: u32,
    checked: &CheckedCellText,
    style: Style,
) -> Result<(), ReviewRenderError> {
    validate_coordinate(region, x, y)?;
    let right = region
        .x
        .checked_add(region.width)
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    let available = right.saturating_sub(x) as usize;
    let mut used = 0_usize;
    for grapheme in graphemes(checked.checked_text()) {
        let grapheme_width = display_width(grapheme);
        let Some(next) = used.checked_add(grapheme_width) else {
            return Err(ReviewRenderError::ArithmeticOverflow);
        };
        if next > available {
            break;
        }
        let column = x
            .checked_add(u32::try_from(used).map_err(|_| ReviewRenderError::ArithmeticOverflow)?)
            .ok_or(ReviewRenderError::ArithmeticOverflow)?;
        if let Some(pool) = pool.as_deref_mut() {
            buffer.draw_text_with_pool(pool, column, y, grapheme, style);
        } else {
            buffer.draw_text(column, y, grapheme, style);
        }
        used = next;
    }
    Ok(())
}

fn validate_region(buffer: &OptimizedBuffer, region: Rect) -> Result<(), ReviewRenderError> {
    let right = region.x.checked_add(region.width);
    let bottom = region.y.checked_add(region.height);
    if right.is_none_or(|right| right > buffer.width())
        || bottom.is_none_or(|bottom| bottom > buffer.height())
    {
        return Err(ReviewRenderError::RegionOutsideBuffer {
            region,
            buffer: buffer.size(),
        });
    }
    Ok(())
}

fn validate_coordinate(region: Rect, x: u32, y: u32) -> Result<(), ReviewRenderError> {
    let right = region
        .x
        .checked_add(region.width)
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    let bottom = region
        .y
        .checked_add(region.height)
        .ok_or(ReviewRenderError::ArithmeticOverflow)?;
    if x < region.x || x >= right || y < region.y || y >= bottom {
        return Err(ReviewRenderError::CoordinateOutsideRegion { x, y, region });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
