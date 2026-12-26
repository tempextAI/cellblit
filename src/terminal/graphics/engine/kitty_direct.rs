//! Kitty direct placements of a pixel rectangle of a held image.
//!
//! The terminal holds an image sent once with
//! [`Encoder::encode_kitty_transmit_png`]. Each frame then shows a part of it
//! with [`Encoder::encode_kitty_place`]: a short cursor-addressed command
//! naming the pixel rectangle and the cells it fills. A placement with the
//! same image and placement id replaces the earlier one, so a scrolling panel
//! costs one command and no pixels. tmux does not carry these placements;
//! under tmux use virtual placements ([`super::kitty_virtual`]).
//!
//! Each placement carries a z. The default, [`KITTY_PLACE_DEFAULT_Z`], puts
//! the image under the cell text and above non-default cell backgrounds.

use std::num::NonZeroU32;

use super::{
    CellPlacement, EncodeError, Encoder, GraphicsFrame, ImageId, PlacementError, Protocol,
    validate_png,
};

/// The z that [`crate::terminal::graphics::Encoder::encode_kitty_place`] gives every placement.
///
/// Kitty draws a placement with z below `i32::MIN / 2` under cells with a
/// non-default background. It draws z of 0 or more over the cell text. This
/// value is the lowest z in `[i32::MIN / 2, 0)`: under the text, so a menu
/// drawn over an image stays visible, and above themed cell backgrounds.
/// It is the base value upstream opentui chose in its change #1525.
pub const KITTY_PLACE_DEFAULT_Z: i32 = i32::MIN / 2;

/// A rectangle of an image's pixels, from its top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceRect {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl SourceRect {
    /// Construct a non-empty pixel rectangle. Kitty reads a zero width or
    /// height as "to the image's edge", so an empty one is refused.
    pub fn new(x: u32, y: u32, width: u32, height: u32) -> Result<Self, PlacementError> {
        if width == 0 || height == 0 {
            return Err(PlacementError);
        }
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }
}

impl Encoder {
    /// Encode one Kitty PNG transfer with no placement.
    ///
    /// The terminal keeps the image under `id` until it is deleted; later
    /// frames show parts of it with [`Encoder::encode_kitty_place`]. The
    /// transfer goes in `before_cells`. Only [`Protocol::Kitty`] supports
    /// this; other protocols return [`EncodeError::UnsupportedOperation`].
    pub fn encode_kitty_transmit_png(
        &self,
        id: ImageId,
        png: &[u8],
    ) -> Result<GraphicsFrame, EncodeError> {
        self.require_kitty("transmit without placement")?;
        validate_png(png, self.max_png_bytes)?;
        Ok(GraphicsFrame {
            before_cells: self.kitty_transmit(id, png),
            after_cells: Vec::new(),
        })
    }

    /// Encode one Kitty direct placement of `source`, a pixel rectangle of
    /// an image the terminal already holds, scaled to `placement`'s cells.
    ///
    /// The command is cursor-addressed and goes in `after_cells`. A
    /// placement with the same `id` and `placement_id` replaces the earlier
    /// one, so moving or scrolling a shown image costs one short command and
    /// no pixels. Placements carry z = [`KITTY_PLACE_DEFAULT_Z`], so they sit
    /// under the cell text and above non-default cell backgrounds. Up to
    /// 0.1.6 they carried no z and sat above the text. Use
    /// [`Encoder::encode_kitty_place_at_z`] to choose another z.
    ///
    /// tmux does not carry these placements; under tmux use virtual
    /// placements ([`Encoder::encode_kitty_virtual_png`]) instead.
    ///
    /// Only [`Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`].
    pub fn encode_kitty_place(
        &self,
        id: ImageId,
        placement_id: NonZeroU32,
        source: SourceRect,
        placement: CellPlacement,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.encode_kitty_place_at_z(id, placement_id, source, placement, KITTY_PLACE_DEFAULT_Z)
    }

    /// Encode one Kitty direct placement, as [`Encoder::encode_kitty_place`]
    /// does, at the stacking order `z`.
    ///
    /// Kitty draws z of 0 or more over the cell text, z in
    /// `[i32::MIN / 2, 0)` under the text and above non-default cell
    /// backgrounds, and lower z under those backgrounds too. Among
    /// overlapping placements the higher z is drawn on top. The value is
    /// written as given.
    ///
    /// Only [`Protocol::Kitty`] supports this; other protocols return
    /// [`EncodeError::UnsupportedOperation`].
    pub fn encode_kitty_place_at_z(
        &self,
        id: ImageId,
        placement_id: NonZeroU32,
        source: SourceRect,
        placement: CellPlacement,
        z: i32,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.require_kitty("place a source rectangle")?;
        let command = format!(
            "\x1b_Gq=2,a=p,i={},p={},x={},y={},w={},h={},c={},r={},C=1,z={}\x1b\\",
            id.get(),
            placement_id.get(),
            source.x,
            source.y,
            source.width,
            source.height,
            placement.width,
            placement.height,
            z
        );
        Ok(GraphicsFrame {
            before_cells: Vec::new(),
            after_cells: self.positioned_command(placement, command.as_bytes()),
        })
    }

    /// Encode the removal of one Kitty placement. The image stays held, so
    /// it can be placed again without a transfer.
    pub fn delete_placement(
        &self,
        id: ImageId,
        placement_id: NonZeroU32,
    ) -> Result<GraphicsFrame, EncodeError> {
        self.require_kitty("delete one placement")?;
        let command = format!(
            "\x1b_Gq=2,a=d,d=i,i={},p={}\x1b\\",
            id.get(),
            placement_id.get()
        );
        Ok(GraphicsFrame {
            before_cells: self.wrap_protocol(command.as_bytes()),
            after_cells: Vec::new(),
        })
    }

    pub(crate) fn require_kitty(&self, operation: &'static str) -> Result<(), EncodeError> {
        if self.protocol == Protocol::Kitty {
            Ok(())
        } else {
            Err(EncodeError::UnsupportedOperation {
                protocol: self.protocol,
                operation,
            })
        }
    }
}
