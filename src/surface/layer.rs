use crate::cell::Cell;

/// Axis-aligned clipping rectangle for a layer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScissorRect {
    /// Left edge of the clip, as a column in layer coordinates.
    pub x: u16,
    /// Top edge of the clip, as a row in layer coordinates.
    pub y: u16,
    /// Width in cells; `0` makes the rectangle empty.
    pub width: u16,
    /// Height in cells; `0` makes the rectangle empty.
    pub height: u16,
}

impl ScissorRect {
    /// Creates a rectangle from its top-left corner `(x, y)` and its size in cells.
    #[must_use]
    pub const fn new(x: u16, y: u16, width: u16, height: u16) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Returns `true` when the width or the height is zero.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Returns `true` when the cell at column `x`, row `y` lies inside the rectangle.
    ///
    /// The right and bottom edges are exclusive and saturate at `u16::MAX`. An empty
    /// rectangle contains no cell.
    #[must_use]
    pub const fn contains(self, x: u16, y: u16) -> bool {
        if self.is_empty() {
            return false;
        }

        let max_x = self.x.saturating_add(self.width);
        let max_y = self.y.saturating_add(self.height);
        x >= self.x && y >= self.y && x < max_x && y < max_y
    }
}

/// Blend mode used when compositing a layer over another layer.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BlendMode {
    /// Replace-oriented blend (with opacity-applied colors).
    Normal,
    /// Alpha compositing (Porter-Duff over).
    #[default]
    Alpha,
    /// Additive light blend.
    Add,
    /// Multiplicative darkening blend.
    Multiply,
}

/// Read-only layer surface abstraction.
///
/// A layer provides cell data plus compositing metadata:
/// - optional scissor clip
/// - global opacity
/// - blend mode
pub trait Layer {
    /// Width of the layer in cells. The compositor samples no column at or past it.
    fn width(&self) -> u16;
    /// Height of the layer in cells. The compositor samples no row at or past it.
    fn height(&self) -> u16;
    /// Return the raw cell at `(x, y)` when present.
    ///
    /// Bounds and scissor clipping are applied by the compositor sampling path.
    fn draw(&self, x: u16, y: u16) -> Option<Cell>;

    /// Clip rectangle in layer coordinates; the compositor skips every cell outside
    /// it. The default is `None`, which means no clip.
    fn scissor(&self) -> Option<ScissorRect> {
        None
    }

    /// Opacity that multiplies the alpha of each cell's foreground and background.
    ///
    /// The compositor clamps it to `0.0..=1.0`, and at `0.0` the layer has no effect.
    /// The default is `1.0`.
    fn opacity(&self) -> f32 {
        1.0
    }

    /// How the compositor combines the cells of this layer with the cells below.
    /// The default is [`BlendMode::Alpha`].
    fn blend_mode(&self) -> BlendMode {
        BlendMode::Alpha
    }
}

/// Cell layer backing store.
#[derive(Clone, Debug)]
pub struct CellLayer {
    width: u16,
    height: u16,
    cells: Vec<Cell>,
    opacity: f32,
    blend_mode: BlendMode,
    scissor: Option<ScissorRect>,
}

impl CellLayer {
    /// Creates a `width` by `height` grid of [`Cell::transparent`] cells with opacity
    /// `1.0`, [`BlendMode::Alpha`] and no scissor. A zero width or height gives a layer
    /// with no cells.
    #[must_use]
    pub fn new(width: u16, height: u16) -> Self {
        let len = usize::from(width) * usize::from(height);
        Self {
            width,
            height,
            cells: vec![Cell::transparent(); len],
            opacity: 1.0,
            blend_mode: BlendMode::Alpha,
            scissor: None,
        }
    }

    /// Width of the grid in cells.
    #[must_use]
    pub const fn width(&self) -> u16 {
        self.width
    }

    /// Height of the grid in cells.
    #[must_use]
    pub const fn height(&self) -> u16 {
        self.height
    }

    /// Width and height of the grid in cells, in that order.
    #[must_use]
    pub fn dimensions(&self) -> (u16, u16) {
        (self.width, self.height)
    }

    /// Returns the layer with its blend mode set to `blend_mode`.
    #[must_use]
    pub fn with_blend_mode(mut self, blend_mode: BlendMode) -> Self {
        self.blend_mode = blend_mode;
        self
    }

    /// Returns the layer with its opacity set to `opacity`, clamped to `0.0..=1.0`.
    #[must_use]
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Returns the layer with its clip rectangle set to `scissor`; `None` removes the
    /// clip.
    #[must_use]
    pub fn with_scissor(mut self, scissor: Option<ScissorRect>) -> Self {
        self.scissor = scissor;
        self
    }

    /// Sets the blend mode the compositor uses for this layer.
    pub fn set_blend_mode(&mut self, blend_mode: BlendMode) {
        self.blend_mode = blend_mode;
    }

    /// Sets the opacity, clamped to `0.0..=1.0`.
    pub fn set_opacity(&mut self, opacity: f32) {
        self.opacity = opacity.clamp(0.0, 1.0);
    }

    /// Sets the clip rectangle; `None` removes the clip.
    ///
    /// Only the compositor applies the clip: [`Self::get_cell`] and [`Layer::draw`]
    /// still return cells outside it.
    pub fn set_scissor(&mut self, scissor: Option<ScissorRect>) {
        self.scissor = scissor;
    }

    /// Number of cells in the grid, `width * height`.
    #[must_use]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Returns `true` when the grid has no cells, that is when the width or the
    /// height is zero.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// All cells in row-major order: row 0 first, `width` cells per row.
    #[must_use]
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// Resets every cell to [`Cell::transparent`]. The size, opacity, blend mode and
    /// scissor do not change.
    pub fn clear(&mut self) {
        self.cells.fill(Cell::transparent());
    }

    /// Returns a copy of the cell at column `x`, row `y`, or `None` when the position
    /// is outside the grid. The scissor does not apply here.
    #[must_use]
    pub fn get_cell(&self, x: u16, y: u16) -> Option<Cell> {
        let index = self.index(x, y)?;
        Some(self.cells[index])
    }

    /// Stores `cell` at column `x`, row `y` and returns `true`.
    ///
    /// Returns `false` and changes nothing when the position is outside the grid.
    pub fn set_cell(&mut self, x: u16, y: u16, cell: Cell) -> bool {
        let Some(index) = self.index(x, y) else {
            return false;
        };

        self.cells[index] = cell;
        true
    }

    #[must_use]
    fn index(&self, x: u16, y: u16) -> Option<usize> {
        if x >= self.width || y >= self.height {
            return None;
        }

        Some(usize::from(y) * usize::from(self.width) + usize::from(x))
    }
}

impl Layer for CellLayer {
    fn width(&self) -> u16 {
        self.width
    }

    fn height(&self) -> u16 {
        self.height
    }

    fn draw(&self, x: u16, y: u16) -> Option<Cell> {
        self.get_cell(x, y)
    }

    fn scissor(&self) -> Option<ScissorRect> {
        self.scissor
    }

    fn opacity(&self) -> f32 {
        self.opacity
    }

    fn blend_mode(&self) -> BlendMode {
        self.blend_mode
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Rgba;
    use crate::style::Style;

    #[test]
    fn cell_layer_set_and_get_roundtrip() {
        let mut layer = CellLayer::new(3, 2);
        let cell = Cell::new('X', Style::fg(Rgba::GREEN));
        assert!(layer.set_cell(1, 1, cell));

        let fetched = layer.get_cell(1, 1).expect("cell should exist");
        assert_eq!(fetched.content, cell.content);
        assert!(fetched.fg.bits_eq(cell.fg));
    }

    #[test]
    fn cell_layer_draw_is_not_scissor_clipped() {
        let mut layer = CellLayer::new(4, 1);
        layer.set_scissor(Some(ScissorRect::new(1, 0, 2, 1)));
        layer.set_cell(0, 0, Cell::new('A', Style::fg(Rgba::WHITE)));
        layer.set_cell(1, 0, Cell::new('B', Style::fg(Rgba::WHITE)));
        layer.set_cell(2, 0, Cell::new('C', Style::fg(Rgba::WHITE)));

        assert_eq!(
            layer.draw(0, 0).and_then(|c| c.content.as_char()),
            Some('A')
        );
        assert_eq!(
            layer.draw(1, 0).and_then(|c| c.content.as_char()),
            Some('B')
        );
        assert_eq!(
            layer.draw(2, 0).and_then(|c| c.content.as_char()),
            Some('C')
        );
        assert_eq!(layer.scissor(), Some(ScissorRect::new(1, 0, 2, 1)));
    }

    #[test]
    fn scissor_contains_bounds() {
        let rect = ScissorRect::new(2, 3, 4, 2);
        assert!(rect.contains(2, 3));
        assert!(rect.contains(5, 4));
        assert!(!rect.contains(6, 4));
        assert!(!rect.contains(5, 5));
    }
}
