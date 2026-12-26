//! Styled-line output for report cards, for a tool without a renderer.

use crate::buffer::OptimizedBuffer;
use crate::cell::CellContent;

/// Write rows `y..y + height` of `buffer` to `out` as styled lines, for a
/// tool that prints a card into its normal output instead of running a
/// renderer.
///
/// Each row ends with an SGR reset and a newline; trailing empty cells are
/// not written. `color_mode` follows the terminal
/// ([`ColorMode::from`](crate::ansi::ColorMode) of
/// [`Capabilities::color`](crate::terminal::Capabilities::color)); a pipe or
/// a log should take [`ResultCard::to_text`](crate::report::ResultCard::to_text) instead.
///
/// # Errors
///
/// Returns the write error from `out`.
pub fn write_cells(
    buffer: &OptimizedBuffer,
    y: u32,
    height: u32,
    out: &mut impl std::io::Write,
    color_mode: crate::ansi::ColorMode,
) -> std::io::Result<()> {
    let mut bytes = Vec::new();
    for row in y..y.saturating_add(height).min(buffer.height()) {
        let last = (0..buffer.width())
            .rev()
            .find(|&x| {
                buffer.get(x, row).is_some_and(|cell| {
                    !matches!(cell.content, CellContent::Empty) || cell.bg.a > 0.0
                })
            })
            .map_or(0, |x| x + 1);
        let mut writer = crate::ansi::AnsiWriter::with_color_mode(&mut bytes, color_mode);
        for x in 0..last {
            if let Some(cell) = buffer.get(x, row)
                && !cell.is_continuation()
            {
                writer.write_cell(cell);
            }
        }
        writer.reset();
        writer.write_str("\n");
        writer.flush()?;
    }
    out.write_all(&bytes)?;
    out.flush()
}
