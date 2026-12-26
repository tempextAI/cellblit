//! Kitty direct placement helpers shared by
//! [`SurfaceRenderable`](crate::retained::SurfaceRenderable) and the
//! retained image renderable: the resolved placement, the fixed placement
//! id, the last placement sent, the PNG size read from `IHDR`, and the
//! clipping of a placement to the addressable screen. Also the last inline
//! image (iTerm2) a surface sent, so it sends again only on a change, and
//! the erase of the cells an iTerm2 or Sixel image left.

use std::num::NonZeroU32;

use crate::renderer::Rect;
use crate::retained::surface::SurfacePlacement;
use crate::terminal::Capabilities;
use crate::terminal::graphics::{CellPlacement, SourceRect};

/// The one placement id a surface uses for its direct placement, so each new
/// placement replaces the previous one.
pub const DIRECT_PLACEMENT_ID: NonZeroU32 = NonZeroU32::MIN;

/// A resolved placement: what a surface actually sends on one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementMode {
    /// Placeholder cells drawn by the renderable.
    Virtual,
    /// A cursor-addressed placement drawn by the terminal.
    Direct,
    /// An iTerm2 inline image (OSC 1337) drawn by the terminal at the cursor.
    Iterm2,
    /// A Sixel image drawn by the terminal at the cursor.
    Sixel,
}

impl PlacementMode {
    pub const fn for_frame(requested: SurfacePlacement, capabilities: &Capabilities) -> Self {
        match requested.resolve(capabilities) {
            SurfacePlacement::KittyDirect => Self::Direct,
            _ => Self::Virtual,
        }
    }
}

/// A direct placement as last sent: which pixels it showed, where, and the
/// render size it was sent under (a resize clears the screen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectPlacement {
    pub source: SourceRect,
    pub cells: CellPlacement,
    pub render_size: Option<(u32, u32)>,
}

/// An inline image as last sent: the protocol, the cells it fills, the
/// source revision it showed, the render size it was sent under (a resize
/// clears the screen), and the cells cut from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InlinePlacement {
    pub mode: PlacementMode,
    pub cells: CellPlacement,
    pub source_revision: u64,
    pub render_size: (u32, u32),
    /// Sixel only: the cell pixel size the image was scaled for.
    pub cell_pixels: Option<(u32, u32)>,
    /// The image's cells cut at the left and the top. A scroll that shows
    /// other cells of the image in the same screen cells changes it.
    pub cut: (u32, u32),
}

/// The width and height a PNG's `IHDR` chunk states, or `None` when the
/// signature, the chunk tag, or a dimension is wrong. Nothing else is
/// decoded.
pub fn png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let header = png.get(..24)?;
    if header[..8] != SIGNATURE || &header[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(header[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(header[20..24].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

/// The visible part of a direct placement of `source` into a `cols` by
/// `rows` cell rect whose top-left cell is at (`left`, `top`).
///
/// Cells left of column 0 or above row 0 cannot be addressed, so they are
/// cut off and the source rectangle loses the matching share of its pixels.
/// With a `clip`, cells outside it are cut off on all four sides by the same
/// rule. An empty clip hides the placement.
pub fn clipped_direct_placement(
    left: i32,
    top: i32,
    cols: u32,
    rows: u32,
    source: SourceRect,
    clip: Option<Rect>,
) -> ClippedPlacement {
    let (clip_left, clip_top, clip_right, clip_bottom) =
        clip.map_or((0, 0, i64::MAX, i64::MAX), |clip| {
            (
                i64::from(clip.x),
                i64::from(clip.y),
                i64::from(clip.x) + i64::from(clip.width),
                i64::from(clip.y) + i64::from(clip.height),
            )
        });
    let cut = |near: i64, far: i64, start: i32, cells: u32| {
        let start = i64::from(start);
        let end = start + i64::from(cells);
        let before = near.saturating_sub(start).clamp(0, i64::from(cells));
        let after = end.saturating_sub(far).clamp(0, i64::from(cells));
        (
            u32::try_from(before).unwrap_or(cells),
            u32::try_from(after).unwrap_or(cells),
        )
    };
    let (hidden_left, hidden_right) = cut(clip_left, clip_right, left, cols);
    let (hidden_top, hidden_bottom) = cut(clip_top, clip_bottom, top, rows);
    if u64::from(hidden_left) + u64::from(hidden_right) >= u64::from(cols)
        || u64::from(hidden_top) + u64::from(hidden_bottom) >= u64::from(rows)
    {
        return ClippedPlacement::Hidden;
    }
    let cut_x = scale_share(source.width, hidden_left, cols);
    let cut_y = scale_share(source.height, hidden_top, rows);
    let cut_x_end = scale_share(source.width, hidden_right, cols);
    let cut_y_end = scale_share(source.height, hidden_bottom, rows);
    let Ok(visible_source) = SourceRect::new(
        source.x.saturating_add(cut_x),
        source.y.saturating_add(cut_y),
        source.width.saturating_sub(cut_x).saturating_sub(cut_x_end),
        source
            .height
            .saturating_sub(cut_y)
            .saturating_sub(cut_y_end),
    ) else {
        return ClippedPlacement::Hidden;
    };
    let fields = (
        u16::try_from(i64::from(left).max(clip_left)),
        u16::try_from(i64::from(top).max(clip_top)),
        u16::try_from(cols - hidden_left - hidden_right),
        u16::try_from(rows - hidden_top - hidden_bottom),
    );
    let (Ok(column), Ok(row), Ok(width), Ok(height)) = fields else {
        return ClippedPlacement::TooLarge;
    };
    CellPlacement::new(column, row, width, height).map_or(ClippedPlacement::Hidden, |cells| {
        ClippedPlacement::Visible(visible_source, cells)
    })
}

/// The outcome of [`clipped_direct_placement`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClippedPlacement {
    /// The visible pixels and the cells they fill.
    Visible(SourceRect, CellPlacement),
    /// No cell of the rect is on the addressable screen.
    Hidden,
    /// The visible part does not fit the protocol's 16-bit cell fields.
    TooLarge,
}

/// `pixels * part / whole`, rounded down, in 64-bit arithmetic. `part` is
/// below `whole`, so the result is below `pixels`.
fn scale_share(pixels: u32, part: u32, whole: u32) -> u32 {
    let share = u64::from(pixels) * u64::from(part) / u64::from(whole.max(1));
    u32::try_from(share).unwrap_or(pixels)
}

/// Bytes that blank `cells` with the terminal's default background: for
/// each row a cursor move, an attribute reset, and erase-characters for the
/// rect width, inside a cursor save and restore like the image sequences.
pub fn erase_rect(cells: CellPlacement) -> Vec<u8> {
    let mut bytes = b"\x1b[s".to_vec();
    let column = u32::from(cells.column) + 1;
    let width = cells.width;
    for offset in 0..cells.height {
        let row = u32::from(cells.row) + u32::from(offset) + 1;
        bytes.extend_from_slice(format!("\x1b[{row};{column}H\x1b[0m\x1b[{width}X").as_bytes());
    }
    bytes.extend_from_slice(b"\x1b[u");
    bytes
}
