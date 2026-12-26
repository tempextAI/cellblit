//! `SelectRenderable`: a retained vertical list with one selected entry.
//!
//! Port of upstream `SelectRenderable`
//! (`packages/core/src/renderables/Select.ts` in `@opentui/core` 0.5.14).
//! Line numbers below refer to that file. This module holds the state,
//! navigation, scrolling and drawing.
//!
//! # Navigation and scrolling
//!
//! [`SelectRenderable::move_up`] and [`SelectRenderable::move_down`] move by
//! a number of entries. A move past an end goes to the far end when wrap is
//! on, else it stops at the near end; wrap is not modular (:269-299). Both
//! report through [`SelectRenderableOptions::on_selection_changed`] on
//! every call, also when the index stays. The visible count is
//! `max(1, floor(height / rows per entry))`. Each entry takes 1 row for its
//! name in plain text, or the active [`AsciiFontName`] glyph height when a
//! font is set, plus 1 row when descriptions are shown, plus the item spacing
//! (:133-142). The scroll offset keeps the selection near the middle
//! (:317-330).
//!
//! # Differences from upstream
//!
//! - Upstream 0.5.14 has no disabled option (:18-22), so navigation never
//!   skips an entry.
//! - On an empty list upstream's `moveDown` stores index -1 and reports
//!   `(-1, null)` (:293). This port keeps index 0 and reports `(0, None)`.
//! - Indexes are `usize`, so upstream's negative start index (:117) cannot
//!   be given.
//! - Upstream's `value?: any` is [`SelectOption::value`], an optional
//!   string.
//! - Upstream emits `selectionChanged` and `itemSelected` events. This port
//!   calls the callbacks stored on the node at the same places;
//!   [`SelectRenderableEvent::as_str`] gives upstream's event names.
//! - Upstream draws into its own frame buffer, cleared with the background
//!   (:173-175). This port fills the node rectangle in the shared buffer
//!   with `fill_rect`, which skips a fully transparent color, so the default
//!   transparent background leaves the cells below. Drawing is clipped to
//!   the node rectangle.
//! - Upstream's `drawText` calls pass no background (:219, :224, :246).
//!   This port draws text with no background, so each cell keeps the row
//!   fill below it. Whether upstream does the same is not shown in its
//!   source.
//! - Upstream draws with the focused background and name colors while the
//!   node has focus (:174, :201). This port reads the flag that
//!   [`SelectRenderable::focus`] and [`SelectRenderable::blur`] set; keys
//!   and focus are in `select_input.rs`.
//! - The indicator takes 2 cells (:199), which holds only when `▶` is one
//!   cell wide, as under the default width method.
//! - An optional [`AsciiFontName`] can be set on [`SelectRenderable`] with
//!   [`SelectRenderable::with_font`] or [`SelectRenderable::set_font`] and
//!   read with [`SelectRenderable::font`]. As documented in
//!   [`crate::retained::ascii_font`] (written exception R128), original Rust
//!   glyph tables replace the GPL-licensed upstream cfonts data, so
//!   [`AsciiFontName::Tiny`] is 4 rows tall (2 upstream) and the large fonts
//!   (`Block`, `Shade`, `Slick`, `Huge`, `Grid`, `Pallet`) are 7 rows tall
//!   (6 to 11 upstream). Entry names draw over a transparent glyph background
//!   so the selected or unfocused row fill shows through, with the selection
//!   indicator drawn at the left of the first glyph row.

use std::fmt;

use crate::color::Rgba;
use crate::retained::action_key_binding::ActionKeyBindingMap;
use crate::retained::ascii_font::AsciiFontName;
use crate::retained::base::{Renderable, RenderableState, options_to_state_with_default_id};
use crate::retained::key_binding_map::{KeyAliasMap, default_key_aliases, merge_key_aliases};
use crate::retained::select_keys::{SelectAction, SelectKeyBinding};

#[path = "select_input.rs"]
mod input;

#[path = "select_options.rs"]
mod options;
mod render;
pub use options::{
    SelectChangeCallback, SelectItemCallback, SelectOption, SelectRenderableEvent,
    SelectRenderableOptions,
};

#[cfg(test)]
mod tests;

/// A retained select list: upstream `SelectRenderable`.
pub struct SelectRenderable {
    /// Shared retained state: position, size, visibility, and the rest.
    pub state: RenderableState,
    options: Vec<SelectOption>,
    selected_index: usize,
    scroll_offset: usize,
    max_visible_items: usize,
    lines_per_item: u32,
    background_color: Rgba,
    text_color: Rgba,
    focused_background_color: Rgba,
    focused_text_color: Rgba,
    selected_background_color: Rgba,
    selected_text_color: Rgba,
    description_color: Rgba,
    selected_description_color: Rgba,
    show_scroll_indicator: bool,
    wrap_selection: bool,
    show_description: bool,
    show_selection_indicator: bool,
    item_spacing: u32,
    font: Option<AsciiFontName>,
    fast_scroll_step: usize,
    on_selection_changed: Option<SelectChangeCallback>,
    on_item_selected: Option<SelectItemCallback>,
    focused: bool,
    key_bindings: Vec<SelectKeyBinding>,
    key_alias_map: KeyAliasMap,
    key_bindings_map: ActionKeyBindingMap<SelectAction>,
}

impl fmt::Debug for SelectRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelectRenderable")
            .field("state", &self.state)
            .field("options", &self.options)
            .field("selected_index", &self.selected_index)
            .field("scroll_offset", &self.scroll_offset)
            .field("max_visible_items", &self.max_visible_items)
            .field("lines_per_item", &self.lines_per_item)
            .field("background_color", &self.background_color)
            .field("text_color", &self.text_color)
            .field("focused_background_color", &self.focused_background_color)
            .field("focused_text_color", &self.focused_text_color)
            .field("selected_background_color", &self.selected_background_color)
            .field("selected_text_color", &self.selected_text_color)
            .field("description_color", &self.description_color)
            .field(
                "selected_description_color",
                &self.selected_description_color,
            )
            .field("show_scroll_indicator", &self.show_scroll_indicator)
            .field("wrap_selection", &self.wrap_selection)
            .field("show_description", &self.show_description)
            .field("show_selection_indicator", &self.show_selection_indicator)
            .field("item_spacing", &self.item_spacing)
            .field("font", &self.font)
            .field("fast_scroll_step", &self.fast_scroll_step)
            .field(
                "on_selection_changed",
                &self.on_selection_changed.as_ref().map(|_| "callback"),
            )
            .field(
                "on_item_selected",
                &self.on_item_selected.as_ref().map(|_| "callback"),
            )
            .field("focused", &self.focused)
            .field("key_bindings", &self.key_bindings)
            .field("key_alias_map", &self.key_alias_map)
            .field("key_bindings_map", &self.key_bindings_map)
            .finish()
    }
}

impl SelectRenderable {
    /// Create a list from its options (:113-161). The first index is
    /// clamped to the last entry, or 0 for an empty list; a fast step of 0
    /// becomes 5. The visible count comes from the height option, 0 when
    /// unset, so a list with no height shows one entry until a resize.
    #[must_use]
    pub fn new(options: SelectRenderableOptions) -> Self {
        let SelectRenderableOptions {
            renderable,
            options: entries,
            selected_index,
            background_color,
            text_color,
            focused_background_color,
            focused_text_color,
            selected_background_color,
            selected_text_color,
            description_color,
            selected_description_color,
            show_scroll_indicator,
            wrap_selection,
            show_description,
            show_selection_indicator,
            item_spacing,
            fast_scroll_step,
            on_selection_changed,
            on_item_selected,
            key_bindings,
            key_alias_map,
        } = options;
        let selected_index = clamp_index(selected_index, entries.len());
        let mut select = Self {
            state: options_to_state_with_default_id(renderable),
            options: entries,
            selected_index,
            scroll_offset: 0,
            max_visible_items: 1,
            lines_per_item: 1,
            background_color,
            text_color,
            focused_background_color,
            focused_text_color,
            selected_background_color,
            selected_text_color,
            description_color,
            selected_description_color,
            show_scroll_indicator,
            wrap_selection,
            show_description,
            show_selection_indicator,
            item_spacing,
            font: None,
            fast_scroll_step: if fast_scroll_step == 0 {
                DEFAULT_FAST_SCROLL_STEP
            } else {
                fast_scroll_step
            },
            on_selection_changed,
            on_item_selected,
            focused: false,
            key_bindings,
            key_alias_map: merge_key_aliases(&default_key_aliases(), &key_alias_map),
            key_bindings_map: ActionKeyBindingMap::default(),
        };
        select.rebuild_key_map();
        select.update_layout();
        select
    }

    /// The entries.
    #[must_use]
    pub fn options(&self) -> &[SelectOption] {
        &self.options
    }

    /// Replace the entries (:254-259). The index is clamped to the new last
    /// entry. Nothing is reported.
    pub fn set_options(&mut self, options: Vec<SelectOption>) {
        self.selected_index = self.selected_index.min(options.len().saturating_sub(1));
        self.options = options;
        self.update_scroll_offset();
        self.mark_dirty();
    }

    /// The selected entry, or `None` for an empty list (:261-263).
    #[must_use]
    pub fn selected_option(&self) -> Option<&SelectOption> {
        self.options.get(self.selected_index)
    }

    /// The selected index (:265-267).
    #[must_use]
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Select `index` and report it, also when it is the current index
    /// (:308-315). An index past the last entry changes nothing.
    pub fn set_selected_index(&mut self, index: usize) {
        if index < self.options.len() {
            self.selected_index = index;
            self.update_scroll_offset();
            self.mark_dirty();
            self.report_selection();
        }
    }

    /// Select `index` clamped to the last entry, or 0 for an empty list,
    /// without a report: upstream's `selectedIndex` setter (:526-534).
    pub fn set_selected_index_quiet(&mut self, index: usize) {
        let clamped = clamp_index(index, self.options.len());
        if clamped != self.selected_index {
            self.selected_index = clamped;
            self.update_scroll_offset();
            self.mark_dirty();
        }
    }

    /// Move the selection up by `steps` and report it (:269-283). A move
    /// past the first entry goes to the last entry when wrap is on, else to
    /// the first entry. Every call reports, also when the index stays.
    pub fn move_up(&mut self, steps: usize) {
        self.selected_index = if steps <= self.selected_index {
            self.selected_index - steps
        } else if self.wrap_selection && !self.options.is_empty() {
            self.options.len() - 1
        } else {
            0
        };
        self.update_scroll_offset();
        self.mark_dirty();
        self.report_selection();
    }

    /// Move the selection down by `steps` and report it (:285-299). A move
    /// past the last entry goes to the first entry when wrap is on, else to
    /// the last entry. Every call reports, also when the index stays.
    ///
    /// Difference from upstream: on an empty list upstream stores index -1
    /// and reports `(-1, null)` (:293); this port keeps index 0 and reports
    /// `(0, None)`.
    pub fn move_down(&mut self, steps: usize) {
        let next = self.selected_index.saturating_add(steps);
        self.selected_index = if next < self.options.len() {
            next
        } else if self.wrap_selection && !self.options.is_empty() {
            0
        } else {
            self.options.len().saturating_sub(1)
        };
        self.update_scroll_offset();
        self.mark_dirty();
        self.report_selection();
    }

    /// Report the selected entry as chosen (:301-306). An empty list reports
    /// nothing.
    pub fn select_current(&mut self) {
        if let (Some(option), Some(callback)) = (
            self.options.get(self.selected_index),
            self.on_item_selected.as_mut(),
        ) {
            callback(self.selected_index, option);
        }
    }

    /// The index of the first visible entry.
    #[must_use]
    pub const fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// Whether moves wrap at the ends.
    #[must_use]
    pub const fn wrap_selection(&self) -> bool {
        self.wrap_selection
    }

    /// Set whether moves wrap at the ends (:411-413).
    pub fn set_wrap_selection(&mut self, wrap: bool) {
        self.wrap_selection = wrap;
    }

    /// Set the entries moved by a fast move. Any value is stored, 0
    /// included, as upstream's setter does (:510-512).
    pub fn set_fast_scroll_step(&mut self, step: usize) {
        self.fast_scroll_step = step;
    }

    /// Set the callback that receives each selection change.
    pub fn set_on_selection_changed(
        &mut self,
        callback: impl FnMut(usize, Option<&SelectOption>) + 'static,
    ) {
        self.on_selection_changed = Some(Box::new(callback));
    }

    /// Set the callback that receives each chosen entry.
    pub fn set_on_item_selected(&mut self, callback: impl FnMut(usize, &SelectOption) + 'static) {
        self.on_item_selected = Some(Box::new(callback));
    }

    /// Whether the scroll indicator is drawn.
    #[must_use]
    pub const fn show_scroll_indicator(&self) -> bool {
        self.show_scroll_indicator
    }

    /// Set whether the scroll indicator is drawn (:368-371).
    pub fn set_show_scroll_indicator(&mut self, show: bool) {
        self.show_scroll_indicator = show;
        self.mark_dirty();
    }

    /// Whether each entry has a description row.
    #[must_use]
    pub const fn show_description(&self) -> bool {
        self.show_description
    }

    /// Set whether each entry has a description row (:377-393). A change
    /// recomputes the rows per entry, the visible count and the scroll
    /// offset.
    pub fn set_show_description(&mut self, show: bool) {
        if self.show_description != show {
            self.show_description = show;
            self.update_layout();
            self.mark_dirty();
        }
    }

    /// Whether the selected entry shows the indicator.
    #[must_use]
    pub const fn show_selection_indicator(&self) -> bool {
        self.show_selection_indicator
    }

    /// Set whether the selected entry shows the indicator (:399-405).
    /// Upstream also takes `null` to restore the default; this port takes a
    /// `bool` only.
    pub fn set_show_selection_indicator(&mut self, show: bool) {
        if self.show_selection_indicator != show {
            self.show_selection_indicator = show;
            self.mark_dirty();
        }
    }

    /// Blank rows after each entry.
    #[must_use]
    pub const fn item_spacing(&self) -> u32 {
        self.item_spacing
    }

    /// Set the blank rows after each entry (:495-508). The rows per entry,
    /// the visible count and the scroll offset are recomputed.
    pub fn set_item_spacing(&mut self, spacing: u32) {
        self.item_spacing = spacing;
        self.update_layout();
        self.mark_dirty();
    }

    /// Set the ASCII font used to draw entry names and recompute layout.
    #[must_use]
    pub fn with_font(mut self, font: AsciiFontName) -> Self {
        self.font = Some(font);
        self.update_layout();
        self.mark_dirty();
        self
    }

    /// The ASCII font used to draw entry names, or `None` for plain text.
    #[must_use]
    pub const fn font(&self) -> Option<AsciiFontName> {
        self.font
    }

    /// Set or clear the ASCII font used to draw entry names. A change
    /// recomputes the rows per entry, the visible count, and the scroll
    /// offset.
    pub fn set_font(&mut self, font: Option<AsciiFontName>) {
        if self.font != font {
            self.font = font;
            self.update_layout();
            self.mark_dirty();
        }
    }

    /// The unfocused background.
    #[must_use]
    pub const fn background_color(&self) -> Rgba {
        self.background_color
    }

    /// Set the unfocused background (:415-421). Only a new color marks the node dirty.
    pub fn set_background_color(&mut self, color: Rgba) {
        if replace_color(&mut self.background_color, color) {
            self.mark_dirty();
        }
    }

    /// The unfocused name color.
    #[must_use]
    pub const fn text_color(&self) -> Rgba {
        self.text_color
    }

    /// Set the unfocused name color (:423-429). Only a new color marks the node dirty.
    pub fn set_text_color(&mut self, color: Rgba) {
        if replace_color(&mut self.text_color, color) {
            self.mark_dirty();
        }
    }

    /// The focused background.
    #[must_use]
    pub const fn focused_background_color(&self) -> Rgba {
        self.focused_background_color
    }

    /// Set the focused background (:431-437). Only a new color marks the node dirty.
    pub fn set_focused_background_color(&mut self, color: Rgba) {
        if replace_color(&mut self.focused_background_color, color) {
            self.mark_dirty();
        }
    }

    /// The focused name color.
    #[must_use]
    pub const fn focused_text_color(&self) -> Rgba {
        self.focused_text_color
    }

    /// Set the focused name color (:439-445). Only a new color marks the node dirty.
    pub fn set_focused_text_color(&mut self, color: Rgba) {
        if replace_color(&mut self.focused_text_color, color) {
            self.mark_dirty();
        }
    }

    /// The background of the selected entry.
    #[must_use]
    pub const fn selected_background_color(&self) -> Rgba {
        self.selected_background_color
    }

    /// Set the background of the selected entry (:447-453). Only a new color marks the node dirty.
    pub fn set_selected_background_color(&mut self, color: Rgba) {
        if replace_color(&mut self.selected_background_color, color) {
            self.mark_dirty();
        }
    }

    /// The name color of the selected entry.
    #[must_use]
    pub const fn selected_text_color(&self) -> Rgba {
        self.selected_text_color
    }

    /// Set the name color of the selected entry (:455-461). Only a new color marks the node dirty.
    pub fn set_selected_text_color(&mut self, color: Rgba) {
        if replace_color(&mut self.selected_text_color, color) {
            self.mark_dirty();
        }
    }

    /// The description color.
    #[must_use]
    pub const fn description_color(&self) -> Rgba {
        self.description_color
    }

    /// Set the description color (:463-469). Only a new color marks the node dirty.
    pub fn set_description_color(&mut self, color: Rgba) {
        if replace_color(&mut self.description_color, color) {
            self.mark_dirty();
        }
    }

    /// The description color of the selected entry.
    #[must_use]
    pub const fn selected_description_color(&self) -> Rgba {
        self.selected_description_color
    }

    /// Set the description color of the selected entry (:471-477). Only a new color marks the node dirty.
    pub fn set_selected_description_color(&mut self, color: Rgba) {
        if replace_color(&mut self.selected_description_color, color) {
            self.mark_dirty();
        }
    }

    /// Rows occupied by an entry's name: the ASCII font's line count (at least
    /// 1) when a font is set, or 1 for plain text.
    fn name_rows(&self) -> u32 {
        self.font.map_or(1, |font| font.definition().lines().max(1))
    }

    /// Recompute the rows per entry and the visible count from the stored
    /// height, then the scroll offset (:133-142). The rows per entry are the
    /// name height (1 for plain text, or the ASCII font's line count), plus 1
    /// when descriptions are shown, plus the item spacing.
    fn update_layout(&mut self) {
        let description_rows = u32::from(self.show_description);
        self.lines_per_item = self
            .name_rows()
            .saturating_add(description_rows)
            .saturating_add(self.item_spacing);
        self.update_visible_items(self.state.height.unwrap_or(0));
    }

    /// `max(1, floor(height / lines_per_item))`, then the scroll offset
    /// (:142, :333-334).
    fn update_visible_items(&mut self, height: u32) {
        let fit = height / self.lines_per_item.max(1);
        self.max_visible_items = usize::try_from(fit).unwrap_or(usize::MAX).max(1);
        self.update_scroll_offset();
    }

    /// Keep the selection near the middle (:317-330):
    /// `max(0, min(selected - floor(visible / 2), len - visible))`.
    fn update_scroll_offset(&mut self) {
        let half = self.max_visible_items / 2;
        let offset = self
            .selected_index
            .saturating_sub(half)
            .min(self.options.len().saturating_sub(self.max_visible_items));
        if offset != self.scroll_offset {
            self.scroll_offset = offset;
            self.mark_dirty();
        }
    }

    /// Call the selection callback with the current index and entry.
    fn report_selection(&mut self) {
        if let Some(callback) = self.on_selection_changed.as_mut() {
            callback(self.selected_index, self.options.get(self.selected_index));
        }
    }
}

/// Upstream's first-index clamp (:117, :528): the last entry at most, 0 for
/// an empty list.
fn clamp_index(index: usize, len: usize) -> usize {
    index.min(len.saturating_sub(1))
}

/// Upstream's default `fastScrollStep` (:110).
const DEFAULT_FAST_SCROLL_STEP: usize = 5;

/// Store `color` in `slot` and report whether it changed.
fn replace_color(slot: &mut Rgba, color: Rgba) -> bool {
    if *slot == color {
        false
    } else {
        *slot = color;
        true
    }
}
