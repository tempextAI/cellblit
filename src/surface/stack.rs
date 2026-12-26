use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellColorIntent, blend_color_intent};
use crate::color::Rgba;
use crate::grapheme_pool;

use super::layer::{BlendMode, CellLayer, Layer};

/// Multi-layer surface compositor.
///
/// Composition order (painter's algorithm):
/// 1. base layer
/// 2. optional diorama layer
/// 3. zero or more overlay layers
/// 4. optional trusted top-z steering indicator (outside application clipping)
pub struct SurfaceStack {
    base: CellLayer,
    diorama: Option<Box<dyn Layer>>,
    overlays: Vec<Box<dyn Layer>>,
    trusted_steering: Option<crate::projection::SteeringIndicator>,
}

impl SurfaceStack {
    /// Creates a stack over `base`, with no diorama layer and no overlay layers.
    ///
    /// The base layer sets the size of the stack. The stack copies the base cells
    /// as they are, so the scissor, opacity and blend mode of the base layer have no effect.
    #[must_use]
    pub fn new(base: CellLayer) -> Self {
        Self {
            base,
            diorama: None,
            overlays: Vec::new(),
            trusted_steering: None,
        }
    }

    /// Width and height of the stack in cells, taken from the base layer.
    #[must_use]
    pub fn dimensions(&self) -> (u16, u16) {
        self.base.dimensions()
    }

    /// The base layer, at the bottom of the stack.
    #[must_use]
    pub fn base_layer(&self) -> &CellLayer {
        &self.base
    }

    /// Mutable access to the base layer, for example to change its cells before the
    /// next composite.
    pub fn base_layer_mut(&mut self) -> &mut CellLayer {
        &mut self.base
    }

    /// Sets the diorama layer, which paints over the base layer and under every
    /// overlay layer. A diorama layer set before is dropped.
    pub fn set_diorama_layer<L>(&mut self, layer: L)
    where
        L: Layer + 'static,
    {
        self.diorama = Some(Box::new(layer));
    }

    /// Removes the diorama layer, if one is set.
    pub fn clear_diorama_layer(&mut self) {
        self.diorama = None;
    }

    /// Adds an overlay layer on top of the stack.
    ///
    /// Overlay layers paint in the order they are pushed, so the last one pushed is
    /// on top.
    pub fn push_overlay_layer<L>(&mut self, layer: L)
    where
        L: Layer + 'static,
    {
        self.overlays.push(Box::new(layer));
    }

    /// Removes every overlay layer.
    pub fn clear_overlay_layers(&mut self) {
        self.overlays.clear();
    }

    /// Install or clear the trusted top-z steering indicator.
    ///
    /// The indicator composites strictly after the base, diorama, and all
    /// application overlay layers, outside every application scissor clip.
    /// Returns
    /// [`crate::projection::SteeringPlacementStatus::SuspendedInsufficientViewport`]
    /// when the current stack dimensions cannot display the complete badge without
    /// truncation so callers suspend steering instead of hiding custody.
    pub fn set_steering_indicator(
        &mut self,
        indicator: Option<crate::projection::SteeringIndicator>,
    ) -> crate::projection::SteeringPlacementStatus {
        let (width, height) = self.base.dimensions();
        if let Some(ind) = indicator {
            let status = ind.evaluate_viewport(width, height);
            self.trusted_steering = Some(ind);
            status
        } else {
            self.trusted_steering = None;
            crate::projection::SteeringPlacementStatus::Visible {
                rect: crate::renderer::Rect::new(0, 0, 0, 0),
                text: String::new(),
            }
        }
    }

    /// Current trusted steering indicator, if installed.
    #[must_use]
    pub const fn steering_indicator(&self) -> Option<&crate::projection::SteeringIndicator> {
        self.trusted_steering.as_ref()
    }

    /// Re-evaluate steering badge fit after a base-layer resize.
    #[must_use]
    pub fn steering_placement_status(&self) -> Option<crate::projection::SteeringPlacementStatus> {
        let (width, height) = self.base.dimensions();
        self.trusted_steering
            .as_ref()
            .map(|ind| ind.evaluate_viewport(width, height))
    }

    /// Blends all layers and returns the frame as `width * height` cells in
    /// row-major order.
    ///
    /// The base layer comes first, then the diorama layer, then the overlay layers,
    /// and finally any trusted top-z steering indicator outside application clipping.
    /// Each layer contributes only the cells inside its own size, its scissor and
    /// the size of the stack.
    #[must_use]
    pub fn composite(&self) -> Vec<Cell> {
        if self.diorama.is_none() && self.overlays.is_empty() && self.trusted_steering.is_none() {
            return self.base.cells().to_vec();
        }

        let mut out =
            Vec::with_capacity(usize::from(self.base.width()) * usize::from(self.base.height()));

        for y in 0..self.base.height() {
            for x in 0..self.base.width() {
                let cell = self.base.get_cell(x, y).unwrap_or_else(Cell::transparent);
                out.push(cell);
            }
        }

        if let Some(layer) = self.diorama.as_ref() {
            self.composite_layer(&mut out, layer.as_ref());
        }

        for overlay in &self.overlays {
            self.composite_layer(&mut out, overlay.as_ref());
        }

        if let Some(steering) = self.trusted_steering.as_ref() {
            let width = self.base.width();
            let height = self.base.height();
            for x in 0..width {
                if let Some(cell) = steering.sample_cell(x, 0, width, height) {
                    out[usize::from(x)] = cell;
                }
            }
        }

        out
    }

    /// Composite all layers and write the final result into the given `OptimizedBuffer`.
    ///
    /// This is the primary integration point for rendering a `SurfaceStack` into the
    /// rest of the renderer. Every cell inside the stack's own footprint is
    /// written by the pool-aware row path below, which orphans whatever
    /// content — plain or a pooled grapheme reference — it displaces, so a
    /// target reused frame over frame stays correct. A target with extra
    /// rows or columns beyond the stack's footprint has that outside region
    /// blanked separately (see the `clear_rect_orphaning` calls below) so it
    /// does not retain stale content; a target smaller than the stack
    /// receives the overlapping region through `OptimizedBuffer` bounds
    /// checks.
    ///
    /// Composites row by row directly into `target` instead of building a
    /// full-screen intermediate buffer: each row is assembled once (base cells,
    /// then the diorama and overlay layers blended in) into a small
    /// width-sized scratch buffer reused across rows, then written into
    /// `target` through `OptimizedBuffer::composite_row`, which resolves
    /// bounds and scissor clipping once per row rather than once per cell.
    /// Semantics match calling [`Self::composite`] followed by a per-cell
    /// scatter into `target` through `OptimizedBuffer::set`: cell content,
    /// blending, and grapheme-pool accounting are identical, cell for cell.
    pub fn composite_to_buffer(&self, target: &mut OptimizedBuffer) {
        let stack_width = u32::from(self.base.width());
        let stack_height = u32::from(self.base.height());
        let target_width = target.width();
        let target_height = target.height();

        // `OptimizedBuffer::clear` fills every cell with no grapheme-pool
        // bookkeeping at all — not even queuing a displaced reference the
        // way `set` does — so clearing the region the row loop below is
        // about to write would silently drop whatever pooled grapheme a
        // previous frame left there. That region does not need clearing
        // anyway: `composite_row` below writes every one of its cells
        // through the pool-aware store path, which orphans displaced
        // content itself. Only the strip(s) of `target` outside the
        // stack's footprint — which the row loop never touches — need
        // blanking, and `clear_rect_orphaning` does that with the same
        // orphaning `set` would use. When `target` fits entirely inside the
        // stack's footprint (equal size or smaller), neither strip exists
        // and zero cells are cleared here.
        if target_height > stack_height {
            target.clear_rect_orphaning(
                0,
                stack_height,
                target_width,
                target_height - stack_height,
                Rgba::TRANSPARENT,
            );
        }
        if target_width > stack_width {
            let covered_height = stack_height.min(target_height);
            target.clear_rect_orphaning(
                stack_width,
                0,
                target_width - stack_width,
                covered_height,
                Rgba::TRANSPARENT,
            );
        }

        let width = usize::from(self.base.width());
        let base_cells = self.base.cells();

        if self.diorama.is_none() && self.overlays.is_empty() && self.trusted_steering.is_none() {
            // No layers to blend: each row is already a contiguous slice of
            // the base layer's own storage, so no scratch buffer is needed.
            for y in 0..self.base.height() {
                let start = usize::from(y) * width;
                let row = &base_cells[start..start + width];
                acquire_global_graphemes(target, u32::from(y), row);
                target.composite_row(u32::from(y), 0, row);
            }
            return;
        }

        // One width-sized scratch row, reused for every row in the stack:
        // allocation proportional to width, not to the full screen.
        let mut row_buf: Vec<Cell> = Vec::with_capacity(width);
        let stack_w_u16 = self.base.width();
        let stack_h_u16 = self.base.height();
        for y in 0..stack_h_u16 {
            let start = usize::from(y) * width;
            row_buf.clear();
            row_buf.extend_from_slice(&base_cells[start..start + width]);

            if let Some(layer) = self.diorama.as_ref() {
                self.composite_layer_row(&mut row_buf, layer.as_ref(), y);
            }
            for overlay in &self.overlays {
                self.composite_layer_row(&mut row_buf, overlay.as_ref(), y);
            }
            if y == 0
                && let Some(steering) = self.trusted_steering.as_ref()
            {
                for x in 0..stack_w_u16 {
                    if let Some(cell) = steering.sample_cell(x, 0, stack_w_u16, stack_h_u16) {
                        row_buf[usize::from(x)] = cell;
                    }
                }
            }

            acquire_global_graphemes(target, u32::from(y), &row_buf);
            target.composite_row(u32::from(y), 0, &row_buf);
        }
    }

    fn composite_layer(&self, out: &mut [Cell], layer: &dyn Layer) {
        // Spatial optimization: when a layer has a scissor rect, only iterate
        // within its bounding box instead of the full layer dimensions.
        let (y_start, y_end, x_start, x_end) = layer.scissor().map_or_else(
            || (0, self.base.height(), 0, self.base.width()),
            |scissor| {
                let sx = scissor.x;
                let sy = scissor.y;
                let sw = scissor.width.min(self.base.width().saturating_sub(sx));
                let sh = scissor.height.min(self.base.height().saturating_sub(sy));
                (sy, sy.saturating_add(sh), sx, sx.saturating_add(sw))
            },
        );

        for y in y_start..y_end {
            for x in x_start..x_end {
                let Some(src) = sample_layer_cell(layer, x, y) else {
                    continue;
                };

                let index = usize::from(y) * usize::from(self.base.width()) + usize::from(x);
                let dst = out[index];
                out[index] = blend_cell(dst, src, layer.blend_mode(), layer.opacity());
            }
        }
    }

    /// Blend one layer's contribution into a single row scratch buffer for
    /// row `y`. Same per-cell logic as [`Self::composite_layer`]
    /// (`sample_layer_cell` + `blend_cell`), scoped to one row so the index
    /// into `row` is the column directly, with no `y * width` term.
    fn composite_layer_row(&self, row: &mut [Cell], layer: &dyn Layer, y: u16) {
        let (y_start, y_end, x_start, x_end) = layer.scissor().map_or_else(
            || (0, self.base.height(), 0, self.base.width()),
            |scissor| {
                let sx = scissor.x;
                let sy = scissor.y;
                let sw = scissor.width.min(self.base.width().saturating_sub(sx));
                let sh = scissor.height.min(self.base.height().saturating_sub(sy));
                (sy, sy.saturating_add(sh), sx, sx.saturating_add(sw))
            },
        );

        if y < y_start || y >= y_end {
            return;
        }

        for x in x_start..x_end {
            let Some(src) = sample_layer_cell(layer, x, y) else {
                continue;
            };

            let index = usize::from(x);
            let dst = row[index];
            row[index] = blend_cell(dst, src, layer.blend_mode(), layer.opacity());
        }
    }
}

/// `composite_row` takes ownership of one reference per pooled cell it
/// stores, but the layers keep theirs, so add one for each default-pool id
/// copied out of them. A cell whose target position is clipped or out of
/// bounds gets none, because `composite_row` does not store it and does not
/// release a global id it does not store. A visible target cell that already
/// holds the same content keeps the reference from the last frame, because
/// `composite_row` keeps a global id equal to the one stored, so it gets no
/// new one. Caller-pool ids are left alone.
fn acquire_global_graphemes(target: &OptimizedBuffer, y: u32, row: &[Cell]) {
    grapheme_pool::incref_global_iter((0_u32..).zip(row).filter_map(|(x, cell)| {
        let id = cell.content.grapheme_id()?;
        if !id.is_global() || !target.is_visible(x, y) {
            return None;
        }
        let held = target
            .get(x, y)
            .is_some_and(|old| old.content == cell.content);
        (!held).then_some(id)
    }));
}

fn sample_layer_cell(layer: &dyn Layer, x: u16, y: u16) -> Option<Cell> {
    if x >= layer.width() || y >= layer.height() {
        return None;
    }

    if let Some(scissor) = layer.scissor()
        && !scissor.contains(x, y)
    {
        return None;
    }

    layer.draw(x, y)
}

fn blend_cell(dst: Cell, src: Cell, mode: BlendMode, layer_opacity: f32) -> Cell {
    let opacity = layer_opacity.clamp(0.0, 1.0);
    if opacity <= 0.0 {
        return dst;
    }

    let src = apply_layer_opacity(src, opacity);
    if src.content.is_empty() && src.fg.a <= 0.0 && src.bg.a <= 0.0 {
        return dst;
    }

    match mode {
        BlendMode::Normal => blend_normal(dst, src),
        BlendMode::Alpha => blend_alpha(dst, src),
        BlendMode::Add => blend_add(dst, src),
        BlendMode::Multiply => blend_multiply(dst, src),
    }
}

fn apply_layer_opacity(mut cell: Cell, opacity: f32) -> Cell {
    cell.fg = cell.fg.multiply_alpha(opacity);
    cell.bg = cell.bg.multiply_alpha(opacity);
    cell
}

fn blend_normal(dst: Cell, src: Cell) -> Cell {
    if src.content.is_empty() && src.blends_with_alpha() {
        return src.blend_over(&dst);
    }
    let (content, attributes, ext) = select_content_and_attributes(dst, src);
    if src.content.is_empty() {
        Cell {
            content,
            fg: src.fg.blend_over(dst.fg),
            bg: src.bg.blend_over(dst.bg),
            fg_intent: blend_color_intent(src.fg, src.fg_intent, dst.fg, dst.fg_intent),
            bg_intent: blend_color_intent(src.bg, src.bg_intent, dst.bg, dst.bg_intent),
            attributes,
            ext,
        }
    } else {
        Cell {
            content,
            fg: src.fg,
            bg: src.bg,
            fg_intent: src.fg_intent,
            bg_intent: src.bg_intent,
            attributes,
            ext,
        }
    }
}

fn blend_alpha(dst: Cell, src: Cell) -> Cell {
    if src.content.is_empty() && src.blends_with_alpha() {
        return src.blend_over(&dst);
    }
    let (content, attributes, ext) = select_content_and_attributes(dst, src);
    Cell {
        content,
        fg: src.fg.blend_over(dst.fg),
        bg: src.bg.blend_over(dst.bg),
        fg_intent: blend_color_intent(src.fg, src.fg_intent, dst.fg, dst.fg_intent),
        bg_intent: blend_color_intent(src.bg, src.bg_intent, dst.bg, dst.bg_intent),
        attributes,
        ext,
    }
}

fn blend_add(dst: Cell, src: Cell) -> Cell {
    let (content, attributes, ext) = select_content_and_attributes(dst, src);
    Cell {
        content,
        fg: add_color(dst.fg, src.fg),
        bg: add_color(dst.bg, src.bg),
        fg_intent: if src.fg.a <= 0.0 {
            dst.fg_intent
        } else {
            CellColorIntent::Rgba
        },
        bg_intent: if src.bg.a <= 0.0 {
            dst.bg_intent
        } else {
            CellColorIntent::Rgba
        },
        attributes,
        ext,
    }
}

fn blend_multiply(dst: Cell, src: Cell) -> Cell {
    let (content, attributes, ext) = select_content_and_attributes(dst, src);
    Cell {
        content,
        fg: multiply_color(dst.fg, src.fg),
        bg: multiply_color(dst.bg, src.bg),
        fg_intent: if src.fg.a <= 0.0 {
            dst.fg_intent
        } else {
            CellColorIntent::Rgba
        },
        bg_intent: if src.bg.a <= 0.0 {
            dst.bg_intent
        } else {
            CellColorIntent::Rgba
        },
        attributes,
        ext,
    }
}

/// The glyph, attributes and extended style of the composite: the source's
/// when it has a glyph, otherwise the destination's. The extended style
/// travels with the glyph it decorates.
fn select_content_and_attributes(
    dst: Cell,
    src: Cell,
) -> (
    crate::cell::CellContent,
    crate::style::TextAttributes,
    crate::style::ExtendedStyle,
) {
    if src.content.is_empty() {
        (dst.content, dst.attributes, dst.ext)
    } else {
        (src.content, src.attributes, src.ext)
    }
}

fn add_color(dst: Rgba, src: Rgba) -> Rgba {
    let w = src.a.clamp(0.0, 1.0);
    Rgba {
        r: (dst.r + src.r * w).clamp(0.0, 1.0),
        g: (dst.g + src.g * w).clamp(0.0, 1.0),
        b: (dst.b + src.b * w).clamp(0.0, 1.0),
        a: (dst.a + src.a * (1.0 - dst.a)).clamp(0.0, 1.0),
    }
}

fn multiply_color(dst: Rgba, src: Rgba) -> Rgba {
    let w = src.a.clamp(0.0, 1.0);
    Rgba {
        r: (dst.r * (1.0 - w + src.r * w)).clamp(0.0, 1.0),
        g: (dst.g * (1.0 - w + src.g * w)).clamp(0.0, 1.0),
        b: (dst.b * (1.0 - w + src.b * w)).clamp(0.0, 1.0),
        a: (dst.a + src.a * (1.0 - dst.a)).clamp(0.0, 1.0),
    }
}

#[cfg(test)]
mod tests {
    mod composition;
}
