//! Frame encoding and scroll planning for the render thread.

use super::super::super::{
    BufferDiff, DirtyRegion, FrameSideband, Renderer, SplitFooter, frame_emits_nothing,
    park_split_footer_cursor, scroll, write_frame_output,
};
use crate::ansi::AnsiWriter;
use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::terminal::Terminal;
use std::io::{self, Write};

/// Encode a full-frame repaint into `scratch`, optionally preceded by a split
/// footer prefix and followed by cursor parking.
pub(super) fn encode_full<W: Write>(
    terminal: &Terminal<W>,
    scratch: &mut Vec<u8>,
    buffer: &OptimizedBuffer,
    grapheme_pool: &GraphemePool,
    link_pool: &LinkPool,
    mut split: Option<&mut SplitFooter>,
) {
    let (width, height) = buffer.size();
    let color_mode = crate::ansi::ColorMode::from(terminal.capabilities().color);
    let mut writer = AnsiWriter::with_buffer(io::sink(), color_mode, std::mem::take(scratch));
    writer.set_link_policy(link_pool.policy().clone());
    writer.set_styled_underlines(terminal.capabilities().styled_underlines);
    if let Some(split_footer) = split.as_deref_mut() {
        let top = split_footer.write_prefix(&mut writer);
        writer.set_row_origin(top);
    }
    // Emit cursor home to synchronize terminal cursor with writer's internal tracking.
    // The writer starts tracking at (0,0), but the terminal cursor may be elsewhere
    // (e.g., pending-wrap state at end of previous frame).
    writer.write_home();
    // A full repaint restarts from a terminal whose link state we no longer
    // know, so the first cell must resynchronize rather than assume closed.
    if !link_pool.is_empty() {
        writer.mark_link_state_unknown();
    }

    let width = width as usize;
    if width > 0 {
        let has_links = !link_pool.is_empty();
        for (y, row) in buffer
            .cells()
            .chunks_exact(width)
            .take(height as usize)
            .enumerate()
        {
            writer.move_cursor(y as u32, 0);
            for cell in row {
                if !cell.is_continuation() {
                    let url = if has_links {
                        cell.attributes.link_id().and_then(|id| link_pool.get(id))
                    } else {
                        None
                    };
                    writer.write_cell_with_pool_and_link(cell, grapheme_pool, url);
                }
            }
        }
    }
    park_split_footer_cursor(&mut writer, split.as_deref());

    writer.reset();
    *scratch = writer.into_buffer();
}

#[allow(clippy::too_many_arguments)] // the frame's inputs, as render_diff takes them
pub fn render_full<W: Write>(
    terminal: &mut Terminal<W>,
    scratch: &mut Vec<u8>,
    encode: &mut Vec<u8>,
    buffer: &OptimizedBuffer,
    grapheme_pool: &GraphemePool,
    link_pool: &LinkPool,
    sideband: Option<&FrameSideband>,
    synchronized: bool,
) -> io::Result<()> {
    encode.clear();
    encode_full(terminal, scratch, buffer, grapheme_pool, link_pool, None);
    write_frame_output(terminal, scratch, sideband, synchronized)
}

/// Encode an incremental diff frame into `scratch`.
///
/// Returns `false` when the frame has no cell changes, no sideband bytes, and
/// no pending split-footer output so the caller can skip the terminal write.
#[allow(clippy::too_many_arguments)]
pub(super) fn encode_diff<W: Write>(
    terminal: &Terminal<W>,
    scratch: &mut Vec<u8>,
    buffer: &OptimizedBuffer,
    grapheme_pool: &GraphemePool,
    link_pool: &LinkPool,
    diff: &BufferDiff,
    sideband: Option<&FrameSideband>,
    mut split: Option<&mut SplitFooter>,
) -> bool {
    let has_split_output = split
        .as_deref()
        .is_some_and(SplitFooter::has_pending_output);
    if !has_split_output && frame_emits_nothing(&diff.dirty_regions, sideband) {
        return false;
    }

    let color_mode = crate::ansi::ColorMode::from(terminal.capabilities().color);
    let mut writer = AnsiWriter::with_buffer(io::sink(), color_mode, std::mem::take(scratch));
    writer.set_link_policy(link_pool.policy().clone());
    writer.set_styled_underlines(terminal.capabilities().styled_underlines);
    if let Some(split_footer) = split.as_deref_mut() {
        let top = split_footer.write_prefix(&mut writer);
        writer.set_row_origin(top);
    }
    // Emit cursor home to synchronize terminal cursor with writer's internal tracking.
    // The writer starts tracking at (0,0), but the terminal cursor may be elsewhere
    // from the previous frame. Without this, relative moves would be incorrect.
    writer.write_home();

    let width = buffer.width();
    // Row of a pending cursor resync after a last-column write, matching
    // `Renderer::emit_diff_cells`.
    let mut resync_row: Option<u32> = None;
    for &(x, y) in &diff.changed_cells {
        if let Some(cell) = buffer.get(x, y)
            && !cell.is_continuation()
        {
            if let Some(sync_y) = resync_row.take()
                && x != 0
            {
                writer.move_cursor(sync_y, 0);
            }
            let url = if link_pool.is_empty() {
                None
            } else {
                cell.attributes.link_id().and_then(|id| link_pool.get(id))
            };
            writer.move_cursor(y, x);
            let columns = writer.write_cell_with_pool_and_link_width(cell, grapheme_pool, url);
            if x.saturating_add(columns) >= width {
                resync_row = Some(y);
            }
        }
    }
    park_split_footer_cursor(&mut writer, split.as_deref());

    writer.reset();
    *scratch = writer.into_buffer();
    true
}

#[allow(clippy::too_many_arguments)]
pub fn render_diff<W: Write>(
    terminal: &mut Terminal<W>,
    scratch: &mut Vec<u8>,
    encode: &mut Vec<u8>,
    buffer: &OptimizedBuffer,
    grapheme_pool: &GraphemePool,
    link_pool: &LinkPool,
    diff: &BufferDiff,
    sideband: Option<&FrameSideband>,
    synchronized: bool,
) -> io::Result<()> {
    encode.clear();
    if !encode_diff(
        terminal,
        scratch,
        buffer,
        grapheme_pool,
        link_pool,
        diff,
        sideband,
        None,
    ) {
        return Ok(());
    }
    write_frame_output(terminal, scratch, sideband, synchronized)
}

/// Find a scroll worth emitting for the next frame and, when there is one,
/// shift `front` the way the terminal will scroll.
///
/// `changed` is the cell count of the plain diff between the unshifted
/// buffers. [`scroll::could_pay`] rules out a frame whose change is too small
/// for any scroll to pay, so such a frame skips [`scroll::detect`], which
/// hashes every row of both frames, and gets the result running it would
/// give.
pub(super) fn plan_scroll(
    front: &mut OptimizedBuffer,
    back: &OptimizedBuffer,
    changed: usize,
) -> Option<scroll::ScrollPlan> {
    if !scroll::could_pay(changed, front.width()) {
        return None;
    }
    let plan = scroll::ScrollPlan::for_hunk(scroll::detect(front, back)?);
    if !scroll::worth_it(front, back, plan) {
        return None;
    }
    shift_rows(front, plan);
    Some(plan)
}

/// Move `buffer`'s rows the way the terminal moves them for `plan`, and blank
/// the rows the terminal vacates.
///
/// Unlike the direct renderer's shift, this leaves the grapheme pool alone.
/// The threaded handle's `clear` drops the references in the buffer it gets
/// back without releasing them, so a caller may draw one grapheme id in frame
/// after frame on a single reference; releasing the references in the rows
/// scrolled off here could free a grapheme the next frame still draws. The
/// rows scrolled off are dropped the way that `clear` drops the rest of the
/// buffer, so a caller that releases references itself with `clear_with_pool`
/// does not get those rows' references back. The front buffer is only the
/// diff base, and [`encode_scrolled_diff`] repaints the vacated rows in full,
/// so the blank cells are never drawn.
fn shift_rows(buffer: &mut OptimizedBuffer, plan: scroll::ScrollPlan) {
    if plan.lines == 0 || plan.top > plan.bottom || plan.bottom >= buffer.height() {
        return;
    }
    let width = buffer.width() as usize;
    let start = plan.top as usize * width;
    let end = (plan.bottom as usize + 1) * width;
    let Some(region) = buffer.cells_mut().get_mut(start..end) else {
        return;
    };
    // At most the whole region, so the slices below stay in bounds.
    let shift = plan.lines.min(plan.bottom - plan.top + 1) as usize * width;
    let blank = Cell::clear(Rgba::TRANSPARENT);
    if plan.up {
        region.rotate_left(shift);
        let vacated = region.len() - shift;
        region[vacated..].fill(blank);
    } else {
        region.rotate_right(shift);
        region[..shift].fill(blank);
    }
}

/// Encode one incremental frame that begins with a detected scroll into `scratch`.
///
/// The diff behind `regions` was taken against the front buffer after the
/// shift, so it holds only what the scroll leaves wrong. The scroll goes
/// first, and DECSTBM homes the cursor, so a cursor home follows it. The rows
/// the terminal blanks replace their diff regions with one region that covers
/// them in full, because the terminal fills them with its own default colors,
/// which the diff cannot see; the direct renderer marks the same rows dirty.
/// Cells are emitted as the direct renderer emits them, which moves the
/// cursor back to column 0 after a write that reaches the last column.
pub(super) fn encode_scrolled_diff<W: Write>(
    terminal: &Terminal<W>,
    scratch: &mut Vec<u8>,
    buffer: &OptimizedBuffer,
    grapheme_pool: &GraphemePool,
    link_pool: &LinkPool,
    regions: &mut Vec<DirtyRegion>,
    plan: scroll::ScrollPlan,
) {
    let vacated_end = plan.vacated_top.saturating_add(plan.lines);
    regions.retain(|region| region.y < plan.vacated_top || region.y >= vacated_end);
    regions.push(DirtyRegion::new(
        0,
        plan.vacated_top,
        buffer.width(),
        plan.lines,
    ));

    let color_mode = crate::ansi::ColorMode::from(terminal.capabilities().color);
    let mut writer = AnsiWriter::with_buffer(io::sink(), color_mode, std::mem::take(scratch));
    writer.set_link_policy(link_pool.policy().clone());
    writer.set_styled_underlines(terminal.capabilities().styled_underlines);
    let mut scroll_buf = [0u8; 64];
    let mut cursor = io::Cursor::new(&mut scroll_buf[..]);
    match plan.write(&mut cursor) {
        Ok(()) => {
            let len = cursor.position() as usize;
            writer.write_raw(&scroll_buf[..len]);
        }
        Err(error) => {
            tracing::error!(%error, "in-memory scroll sequence encode failed");
        }
    }
    writer.write_home();
    Renderer::emit_diff_cells(&mut writer, regions, buffer, grapheme_pool, link_pool);

    writer.reset();
    *scratch = writer.into_buffer();
}
