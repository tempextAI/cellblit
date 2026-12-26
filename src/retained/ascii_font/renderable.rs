//! `AsciiFontRenderable`: upstream `ASCIIFontOptions` and
//! `ASCIIFontRenderable` (`renderables/ASCIIFont.ts` at `da5507e1`).

use std::slice;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::base::{Renderable, RenderableOptions, RenderableState};
use crate::retained::frame_buffer::{FrameBufferOptions, FrameBufferRenderable};
use crate::retained::selection::LocalSelectionBounds;

use super::{
    AsciiFontName, AsciiFontSelectionHelper, RenderFontOptions, get_character_positions,
    measure_text, render_font_to_frame_buffer,
};

/// Options for an [`AsciiFontRenderable`]: upstream `ASCIIFontOptions`.
///
/// `#[non_exhaustive]`: start from [`AsciiFontOptions::new`] and set the rest
/// with the `with_*` methods or by assigning the public fields.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct AsciiFontOptions {
    /// Shared retained options: id, position, z-index, visibility, and
    /// opacity. The width and height are ignored: the node is the size of
    /// its text, as upstream's options omit both.
    pub renderable: RenderableOptions,
    /// The text. Default empty.
    pub text: String,
    /// The font. Default [`AsciiFontName::Tiny`].
    pub font: AsciiFontName,
    /// Glyph colors, one per color plane. Default `#FFFFFF`. The original
    /// fonts have one plane, so only the first color is drawn, and an empty
    /// list draws in white.
    pub color: Vec<Rgba>,
    /// The node's background, which also fills the cells around the glyphs.
    /// Default transparent.
    pub background_color: Rgba,
    /// Background of the selected characters. Default none.
    pub selection_bg: Option<Rgba>,
    /// Color of the selected characters. Default none.
    pub selection_fg: Option<Rgba>,
    /// Whether the renderer may select the text. Default `true`.
    pub selectable: bool,
}

impl Default for AsciiFontOptions {
    fn default() -> Self {
        Self::new("")
    }
}

impl AsciiFontOptions {
    /// Options for `text` with every other option at upstream's default.
    #[must_use]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            renderable: RenderableOptions::default(),
            text: text.into(),
            font: AsciiFontName::Tiny,
            color: vec![Rgba::WHITE],
            background_color: Rgba::TRANSPARENT,
            selection_bg: None,
            selection_fg: None,
            selectable: true,
        }
    }

    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the font.
    #[must_use]
    pub fn with_font(mut self, font: AsciiFontName) -> Self {
        self.font = font;
        self
    }

    /// Draw the glyphs in one color.
    #[must_use]
    pub fn with_color(mut self, color: Rgba) -> Self {
        self.color = vec![color];
        self
    }

    /// Set the glyph colors, one per color plane.
    #[must_use]
    pub fn with_colors(mut self, colors: Vec<Rgba>) -> Self {
        self.color = colors;
        self
    }

    /// Set the node's background.
    #[must_use]
    pub fn with_background_color(mut self, background_color: Rgba) -> Self {
        self.background_color = background_color;
        self
    }

    /// Set the background of the selected characters.
    #[must_use]
    pub fn with_selection_bg(mut self, selection_bg: Rgba) -> Self {
        self.selection_bg = Some(selection_bg);
        self
    }

    /// Set the color of the selected characters.
    #[must_use]
    pub fn with_selection_fg(mut self, selection_fg: Rgba) -> Self {
        self.selection_fg = Some(selection_fg);
        self
    }

    /// Allow or refuse renderer-level selection.
    #[must_use]
    pub fn with_selectable(mut self, selectable: bool) -> Self {
        self.selectable = selectable;
        self
    }
}

/// A line of ASCII-font text on a [`FrameBufferRenderable`]: upstream
/// `ASCIIFontRenderable`.
///
/// Upstream's class extends `FrameBufferRenderable`. Rust has no subclasses,
/// so this node owns one and hands it the retained state, the drawing, and
/// the destruction. The framebuffer is alpha-blended over the frame
/// (`respectAlpha: true`, as upstream), and [`AsciiFontRenderable::frame_buffer`]
/// reads it, as upstream's public `frameBuffer` does.
///
/// # Drawing
///
/// Each change of the text, font, colors, or selection draws the text into
/// the framebuffer again, as upstream's `renderFontToBuffer` does: the buffer
/// is cleared to the background color, the text is drawn at `(0, 0)` with
/// [`render_font_to_frame_buffer`], and then, when a range is selected and a
/// selection color is set, the selected characters are highlighted. The
/// highlight fills the selected columns with `selection_bg`, from the start of
/// the first selected character to the start of the character after the
/// range ([`get_character_positions`]), and draws the selected characters
/// again from that start column, in `selection_fg` or the glyph colors, on
/// `selection_bg` or the background. As upstream, the positions count letter
/// spacing after a character without a glyph and the drawing does not. So
/// for each such character before the selection, the highlight starts one
/// column further right than the glyphs under it.
///
/// The node's size is the measured text, [`measure_text`], with each side at
/// least one cell, as upstream's layout keeps it.
///
/// # Selection
///
/// The node takes part in the retained renderer's selection through the
/// [`Renderable`] selection hooks, with an [`AsciiFontSelectionHelper`]. A
/// change of text or font applies the last selection again to the new text,
/// as upstream does.
///
/// # Differences from upstream
///
/// - The glyphs are original fonts, not the cfonts tables; see the
///   [module documentation](super) for the mapping and what it changes.
/// - [`Renderable::on_selection_changed`] returns whether a range is
///   selected, which is what the retained renderer reads. At `da5507e1`,
///   upstream's returns whether the range changed, and upstream's renderer
///   reads that as "has a selection", so a selection step that leaves the
///   range unchanged drops the text from the renderer's selected text there.
///   The reviewed head `32d67005` returns whether a range is selected, as
///   here.
/// - The selection ignores [`LocalSelectionBounds::behavior`], so a double or
///   triple click selects as a single press and drag does. The `da5507e1`
///   helper has no word or line selection either.
/// - The text and font setters resize the node at once and apply the last
///   selection to the new size. Upstream resizes on its next layout pass, so
///   it applies the selection against the old height.
/// - Colors are [`Rgba`] values; [`parse_color`](crate::color::parse_color)
///   reads upstream's color strings. An empty color list draws in white.
/// - Upstream passes `flexShrink: 0` to its layout. The retained tree has no
///   flex layout.
/// - [`AsciiFontRenderable::new`] clamps each side to at least one cell, so
///   creating the frame buffer cannot fail.
/// - [`Renderable::clear_selection`], which the retained renderer calls when
///   it clears every selection, drops the selected range as a cleared
///   selection does. Upstream has no such hook.
#[derive(Debug)]
pub struct AsciiFontRenderable {
    node: FrameBufferRenderable,
    text: String,
    font: AsciiFontName,
    color: Vec<Rgba>,
    background_color: Rgba,
    selection_bg: Option<Rgba>,
    selection_fg: Option<Rgba>,
    selectable: bool,
    selection: AsciiFontSelectionHelper,
    last_local_selection: Option<LocalSelectionBounds>,
}

impl AsciiFontRenderable {
    /// Create the node and draw its text.
    ///
    /// The id, position, and other shared options come from
    /// `options.renderable`; the size is the measured text.
    ///
    #[must_use]
    pub fn new(options: AsciiFontOptions) -> Self {
        let AsciiFontOptions {
            renderable,
            text,
            font,
            color,
            background_color,
            selection_bg,
            selection_fg,
            selectable,
        } = options;
        let size = measure_text(&text, font);
        let width = std::num::NonZeroU32::new(size.width).unwrap_or(std::num::NonZeroU32::MIN);
        let height = std::num::NonZeroU32::new(size.height).unwrap_or(std::num::NonZeroU32::MIN);
        let node = FrameBufferRenderable::with_nonzero_size(
            FrameBufferOptions::new(width.get(), height.get())
                .with_renderable(renderable)
                .with_respect_alpha(true),
            width,
            height,
        );
        let mut font_node = Self {
            node,
            text,
            font,
            color,
            background_color,
            selection_bg,
            selection_fg,
            selectable,
            selection: AsciiFontSelectionHelper::new(),
            last_local_selection: None,
        };
        font_node.draw();
        font_node
    }

    /// The text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Replace the text, resize the node to it, and draw it.
    pub fn set_text(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.refresh_size();
    }

    /// The font.
    #[must_use]
    pub const fn font(&self) -> AsciiFontName {
        self.font
    }

    /// Change the font, resize the node, and draw the text.
    pub fn set_font(&mut self, font: AsciiFontName) {
        self.font = font;
        self.refresh_size();
    }

    /// The glyph colors.
    #[must_use]
    pub fn color(&self) -> &[Rgba] {
        &self.color
    }

    /// Replace the glyph colors and draw the text.
    pub fn set_color(&mut self, colors: Vec<Rgba>) {
        self.color = colors;
        self.draw();
    }

    /// The background color.
    #[must_use]
    pub const fn background_color(&self) -> Rgba {
        self.background_color
    }

    /// Replace the background color and draw the text.
    pub fn set_background_color(&mut self, background_color: Rgba) {
        self.background_color = background_color;
        self.draw();
    }

    /// Allow or refuse renderer-level selection: upstream's public
    /// `selectable` field. An existing selection is kept, as upstream keeps
    /// it.
    pub fn set_selectable(&mut self, selectable: bool) {
        self.selectable = selectable;
    }

    /// The framebuffer the text is drawn into.
    #[must_use]
    pub fn frame_buffer(&self) -> &OptimizedBuffer {
        self.node.frame_buffer()
    }

    /// The node's size in cells.
    fn size(&self) -> (u32, u32) {
        self.node.frame_buffer().size()
    }

    /// Upstream `updateDimensions`, the layout pass after it, and the
    /// setter's selection update and redraw.
    fn refresh_size(&mut self) {
        let measured = measure_text(&self.text, self.font);
        if self
            .node
            .resize(measured.width.max(1), measured.height.max(1))
            .is_err()
        {
            // Only a destroyed node refuses a size of at least one cell, and
            // a destroyed node draws nothing.
            return;
        }
        if let Some(bounds) = self.last_local_selection {
            let (_, height) = self.size();
            self.selection
                .on_local_selection_changed(&self.text, self.font, Some(&bounds), height);
        }
        self.draw();
    }

    /// Upstream `renderFontToBuffer`: clear the framebuffer to the
    /// background and draw the text and any selection highlight.
    fn draw(&mut self) {
        if self.node.is_destroyed() {
            return;
        }
        let selected = self.selection.selection();
        let buffer = self.node.frame_buffer_mut();
        buffer.clear(self.background_color);
        let options = RenderFontOptions::new(&self.text)
            .with_color(&self.color)
            .with_background_color(self.background_color)
            .with_font(self.font);
        render_font_to_frame_buffer(buffer, &options);
        let Some(range) = selected else {
            return;
        };
        if self.selection_bg.is_none() && self.selection_fg.is_none() {
            return;
        }
        // Upstream `renderSelectionHighlight`.
        let selected_text: String = self
            .text
            .chars()
            .skip(range.start)
            .take(range.end.saturating_sub(range.start))
            .collect();
        if selected_text.is_empty() {
            return;
        }
        let positions = get_character_positions(&self.text, self.font);
        let start_x = positions.get(range.start).copied().unwrap_or(0);
        let end_x = positions
            .get(range.end)
            .copied()
            .unwrap_or_else(|| measure_text(&self.text, self.font).width);
        if let Some(selection_bg) = self.selection_bg {
            let height = buffer.height();
            buffer.fill_rect(
                start_x,
                0,
                end_x.saturating_sub(start_x),
                height,
                selection_bg,
            );
        }
        let colors = match &self.selection_fg {
            Some(selection_fg) => slice::from_ref(selection_fg),
            None => self.color.as_slice(),
        };
        let highlight = RenderFontOptions::new(&selected_text)
            .with_position(i32::try_from(start_x).unwrap_or(i32::MAX), 0)
            .with_color(colors)
            .with_background_color(self.selection_bg.unwrap_or(self.background_color))
            .with_font(self.font);
        render_font_to_frame_buffer(buffer, &highlight);
    }
}

impl Renderable for AsciiFontRenderable {
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }

    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn state(&self) -> &RenderableState {
        self.node.state()
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        self.node.state_mut()
    }

    fn selectable(&self) -> bool {
        self.selectable
    }

    fn should_start_selection(&self, local_x: i32, local_y: i32) -> bool {
        let (width, height) = self.size();
        self.selection
            .should_start_selection(&self.text, self.font, local_x, local_y, width, height)
    }

    fn on_selection_changed(&mut self, selection: Option<&LocalSelectionBounds>) -> bool {
        self.last_local_selection = selection.copied();
        let (_, height) = self.size();
        let changed = self
            .selection
            .on_local_selection_changed(&self.text, self.font, selection, height);
        if changed {
            self.draw();
        }
        self.selection.has_selection()
    }

    /// The selected characters: upstream `getSelectedText`, which returns an
    /// empty string where this returns `None`.
    fn selection_text(&self) -> Option<String> {
        let range = self.selection.selection()?;
        Some(
            self.text
                .chars()
                .skip(range.start)
                .take(range.end.saturating_sub(range.start))
                .collect(),
        )
    }

    fn has_selection(&self) -> bool {
        self.selection.has_selection()
    }

    fn clear_selection(&mut self) {
        self.last_local_selection = None;
        let (_, height) = self.size();
        if self
            .selection
            .on_local_selection_changed(&self.text, self.font, None, height)
        {
            self.draw();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.node.render(buffer, delta_time);
    }

    /// The owned node's `render` applies the opacity itself, so the render
    /// commands push none and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }

    fn destroy(&mut self) {
        self.node.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_returns_a_node_for_empty_text() {
        let node = AsciiFontRenderable::new(AsciiFontOptions::new(""));
        assert_eq!(node.text(), "");
    }
}
