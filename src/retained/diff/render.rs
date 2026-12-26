use crate::buffer::OptimizedBuffer;
use crate::renderer::Rect;
use crate::retained::CodeRenderable;
use crate::retained::base::{
    LifecyclePass, Renderable, RenderableState, draw_at_signed_origin, reach_to_frame_edge,
};
use crate::text::CodeView;

use super::{DiffGutterOptions, DiffRenderable, DiffRow};

/// The minimum width is zero, as upstream sets it: the paddings and digits
/// set the width, and a floor would turn into extra left padding. The default
/// paddings make every gutter at least three columns, so the default width
/// does not change.
pub(super) fn apply_gutter(view: &mut CodeView, gutter: DiffGutterOptions) {
    view.set_min_gutter_width(0);
    view.set_gutter_padding(gutter.padding_left, gutter.padding_right);
    view.set_min_line_number_digits(gutter.min_digits.unwrap_or(0));
    // A fixed digit count lines diffs up only if sides without marks keep the
    // mark column too.
    view.set_reserve_mark_column(gutter.min_digits.is_some());
}

/// The row index each hunk starts at.
pub(super) fn hunk_row_offsets(rows: &[DiffRow]) -> Vec<u32> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| row.hunk_start)
        .filter_map(|(index, _)| u32::try_from(index).ok())
        .collect()
}

impl Renderable for DiffRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn measured_height(&self, width: u32) -> Option<u32> {
        Some(self.measure(self.state.width.unwrap_or(width)))
    }

    /// Lay the diff out again when the width its wrapped rows were counted
    /// at changed, as upstream rebuilds when a pane width differs from the
    /// last build and recounts its hunk offsets when line info changes.
    fn on_lifecycle_pass(&mut self, _pass: LifecyclePass) {
        if self.needs_realign() {
            self.rebuild();
            self.mark_dirty();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        let width = self
            .state
            .width
            .unwrap_or_else(|| reach_to_frame_edge(buffer.width(), self.state.left));
        self.drawn_width.set(Some(width));
        let height = self
            .state
            .height
            .unwrap_or_else(|| reach_to_frame_edge(buffer.height(), self.state.top));
        if width == 0 || height == 0 {
            return;
        }
        draw_at_signed_origin(
            buffer,
            self.state.left,
            self.state.top,
            width,
            height,
            |buffer, x, y| self.draw_columns(buffer, x, y, width, height, delta_time),
        );
    }
}

impl DiffRenderable {
    /// Draw the one or two columns into the box at `(x, y)`.
    fn draw_columns(
        &self,
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        delta_time: f64,
    ) {
        let Some(right) = self.right.as_ref() else {
            place(&self.left, x, y, width, height);
            self.left.render(buffer, delta_time);
            return;
        };

        // Split the box down the middle. The left column takes the odd column
        // when the width is odd, because the old file is the one being read
        // against.
        let left_width = width.div_ceil(2);
        place(&self.left, x, y, left_width, height);
        self.left.render(buffer, delta_time);
        place(right, x + left_width, y, width - left_width, height);
        right.render(buffer, delta_time);
    }
}

/// Put a column's box where the diff decided it goes.
///
/// The columns are owned by the diff rather than held as tree children, so
/// their boxes are derived from the diff's box every frame instead of being
/// written back into their own state on resize.
fn place(side: &CodeRenderable, x: u32, y: u32, width: u32, height: u32) {
    side.set_viewport(Rect::new(x, y, width, height));
}
