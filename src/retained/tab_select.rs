//! `TabSelectRenderable`: a row of tabs with one selected tab.
//!
//! Port of the state, navigation and scrolling rules of upstream
//! `TabSelectRenderable` (`packages/core/src/renderables/TabSelect.ts` in
//! `@opentui/core` 0.5.14). Line numbers below refer to that file.
//!
//! # Navigation
//!
//! [`TabSelectRenderable::move_left`] and [`TabSelectRenderable::move_right`]
//! move one tab (:234-260). At either end they go to the other end when
//! [`TabSelectRenderable::wrap_selection`] is `true`; otherwise they return
//! before the report, so a blocked move reports nothing. Each completed move
//! updates the scroll offset and then calls the selection callback.
//! [`TabSelectRenderable::set_selected_index`] accepts only an index inside
//! the list and reports it, even when it is the current index (:269-276).
//! [`TabSelectRenderable::select_current`] calls the item callback with the
//! selected tab, and does nothing on an empty list (:262-267).
//!
//! # Scrolling
//!
//! The node shows `max(1, floor(width / tab_width))` tabs (:114), with a
//! missing width counted as 0. The scroll offset is
//! `max(0, min(selected - floor(visible / 2), tabs - visible))` (:278-289).
//! The constructor does not compute it, so a new node starts at offset 0.
//!
//! # Drawing
//!
//! [`Renderable::render`] follows upstream `refreshFrameBuffer` (:138-192)
//! at the node position:
//!
//! 1. Fill the node rectangle with the background color.
//! 2. For each visible tab, from the scroll offset: the tab starts at
//!    `column * tab_width` and stops at the node width. The selected tab's
//!    cells on row 0 take the selected background. The name, cut to the tab
//!    width less 2, starts one cell in, in the selected text color for the
//!    selected tab and the text color for the others.
//! 3. With the underline on and a height of at least 2, row 1 under the
//!    selected tab is `▬` in the selected text color on the selected
//!    background.
//! 4. With the description on and a height of at least 3 (2 without the
//!    underline), the selected tab's description, cut to the node width
//!    less 2, starts at column 1 of the next row, in the description color.
//! 5. With the arrows on and more tabs than fit, `‹` at column 0 when tabs
//!    are hidden on the left and `›` at the last column when tabs are hidden
//!    on the right, both `#AAAAAA` (:189, :199-217).
//!
//! A text cut to `n` cells keeps the longest grapheme prefix that leaves
//! room for `…` and appends it (GH #48 / upstream PR #1828).
//!
//! While [`TabSelectRenderable::is_focused`] is `true`, the fill uses the
//! focused background and the names of tabs other than the selected one use
//! the focused text color (:141, :167).
//!
//! # Keys and focus
//!
//! [`TabSelectRenderable::handle_key_press`] looks the key up in the merged
//! bindings and runs the bound action: `left` and `[` move left, `right` and
//! `]` move right, `return` and `linefeed` choose the selected tab (:27-34).
//! It returns `true` for every bound key, even when the move is blocked, and
//! `false` for any other key (:311-329). It does not check the focus flag,
//! as upstream does not. Custom bindings replace a default binding with the
//! same key and flags, and custom aliases are merged over the default
//! aliases (:120-123, :436-446).
//!
//! [`TabSelectRenderable::focus`] and [`TabSelectRenderable::blur`] set a
//! flag that only picks the draw colors. A new node is not focused; a
//! destroyed node cannot be focused; hiding or showing a focused node blurs
//! it (`Renderable.ts:346-366`, `:399-464`).
//!
//! # Differences from upstream
//!
//! - Upstream 0.5.14 has no disabled option (:17-21), so no tab is skipped.
//! - Upstream `value?: any` is [`TabSelectOption::value`], an
//!   `Option<String>`.
//! - Upstream keys reach a focused node through the renderer's key input.
//!   Here the application calls [`TabSelectRenderable::handle_key_press`]
//!   (written exception R106). Upstream `focus` and `blur` also register
//!   the node with the renderer and emit `"focused"` and `"blurred"`; here
//!   they set only the draw flag (written exception R001).
//! - Upstream emits `"selectionChanged"` and `"itemSelected"` events. Here
//!   they reach the application through the callbacks in
//!   [`TabSelectRenderableOptions`]; no
//!   [`RenderableEvent`](crate::retained::RenderableEvent) variant is added.
//! - Upstream draws into its own frame buffer, cleared with the background
//!   color, and then composites it. Here the node fills its rectangle in the
//!   shared buffer, so the transparent default background leaves the cells
//!   below as they are (`fill_rect` skips a fully transparent fill). Not
//!   checked against upstream's compositing.
//! - Names and descriptions are drawn with no background, so their cells
//!   keep the fill below them. Upstream `drawText` gets no background either
//!   (:170, :185); its effect on the fill is not shown in its source.
//! - Truncation fits by terminal cell width without splitting grapheme
//!   clusters, matching upstream PR #1828. A tab with no text room draws no
//!   text.
//! - Positions assume one cell for each of `▬`, `…`, `‹` and `›`, which
//!   holds under the default width method. Text left of column 0 loses one
//!   char per cell.
//! - A tab width of 0 set after construction makes every tab visible, as
//!   upstream's division by zero gives `Infinity`. Upstream gives `NaN` when
//!   the width is also 0; this port treats that case the same way.

use std::fmt;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::retained::action_key_binding::ActionKeyBindingMap;
use crate::retained::base::{
    Renderable, RenderableState, options_to_state_with_default_id, rect_from_box,
};
use crate::retained::key_binding_map::{KeyAliasMap, default_key_aliases, merge_key_aliases};
use crate::retained::select_keys::{TabSelectAction, TabSelectKeyBinding};
use crate::style::Style;

#[path = "tab_select_options.rs"]
mod options;
pub use options::{
    TabSelectChangeCallback, TabSelectItemCallback, TabSelectOption, TabSelectRenderableEvent,
    TabSelectRenderableOptions,
};

#[path = "tab_select_input.rs"]
mod input;

/// Upstream's scroll arrow color, `#AAAAAA` (:211, :215).
const ARROW_COLOR: Rgba = Rgba::from_rgb_u8(0xAA, 0xAA, 0xAA);

/// Upstream's tab width when the option is missing or 0 (:108).
const DEFAULT_TAB_WIDTH: u32 = 20;

/// A retained tab select: upstream `TabSelectRenderable`.
pub struct TabSelectRenderable {
    /// Shared retained state: position, size, visibility, and the rest.
    pub state: RenderableState,
    options: Vec<TabSelectOption>,
    selected_index: usize,
    scroll_offset: usize,
    tab_width: u32,
    max_visible_tabs: usize,
    background_color: Rgba,
    text_color: Rgba,
    focused_background_color: Rgba,
    focused_text_color: Rgba,
    selected_background_color: Rgba,
    selected_text_color: Rgba,
    selected_description_color: Rgba,
    show_scroll_arrows: bool,
    show_description: bool,
    show_underline: bool,
    wrap_selection: bool,
    on_selection_changed: Option<TabSelectChangeCallback>,
    on_item_selected: Option<TabSelectItemCallback>,
    focused: bool,
    key_bindings: Vec<TabSelectKeyBinding>,
    key_alias_map: KeyAliasMap,
    key_bindings_map: ActionKeyBindingMap<TabSelectAction>,
}

impl fmt::Debug for TabSelectRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TabSelectRenderable")
            .field("state", &self.state)
            .field("options", &self.options)
            .field("selected_index", &self.selected_index)
            .field("scroll_offset", &self.scroll_offset)
            .field("tab_width", &self.tab_width)
            .field("max_visible_tabs", &self.max_visible_tabs)
            .field("background_color", &self.background_color)
            .field("text_color", &self.text_color)
            .field("focused_background_color", &self.focused_background_color)
            .field("focused_text_color", &self.focused_text_color)
            .field("selected_background_color", &self.selected_background_color)
            .field("selected_text_color", &self.selected_text_color)
            .field(
                "selected_description_color",
                &self.selected_description_color,
            )
            .field("show_scroll_arrows", &self.show_scroll_arrows)
            .field("show_description", &self.show_description)
            .field("show_underline", &self.show_underline)
            .field("wrap_selection", &self.wrap_selection)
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
            .finish_non_exhaustive()
    }
}

impl TabSelectRenderable {
    /// Create a tab select from its options (:98-124). The first tab is
    /// selected. The height is one row, plus one for the underline and one
    /// for the description; a height in the renderable options is ignored
    /// (:99-101).
    #[must_use]
    pub fn new(options: TabSelectRenderableOptions) -> Self {
        let TabSelectRenderableOptions {
            renderable,
            options,
            tab_width,
            background_color,
            text_color,
            focused_background_color,
            focused_text_color,
            selected_background_color,
            selected_text_color,
            selected_description_color,
            show_scroll_arrows,
            show_description,
            show_underline,
            wrap_selection,
            on_selection_changed,
            on_item_selected,
            key_bindings,
            key_alias_map,
        } = options;
        let mut state = options_to_state_with_default_id(renderable);
        state.height = Some(dynamic_height(show_underline, show_description));
        let tab_width = if tab_width == 0 {
            DEFAULT_TAB_WIDTH
        } else {
            tab_width
        };
        let max_visible_tabs = visible_tabs(state.width.unwrap_or(0), tab_width);
        let white = Rgba::from_rgb_u8(0xFF, 0xFF, 0xFF);
        let key_alias_map = merge_key_aliases(&default_key_aliases(), &key_alias_map);
        let key_bindings_map = input::bindings_map(&key_bindings, &key_alias_map);
        Self {
            state,
            options,
            selected_index: 0,
            scroll_offset: 0,
            tab_width,
            max_visible_tabs,
            background_color: background_color.unwrap_or(Rgba::TRANSPARENT),
            text_color: text_color.unwrap_or(white),
            // The focused colors fall back to the plain options first (:105-106).
            focused_background_color: focused_background_color
                .or(background_color)
                .unwrap_or(Rgba::from_rgb_u8(0x1a, 0x1a, 0x1a)),
            focused_text_color: focused_text_color.or(text_color).unwrap_or(white),
            selected_background_color: selected_background_color
                .unwrap_or(Rgba::from_rgb_u8(0x33, 0x44, 0x55)),
            selected_text_color: selected_text_color.unwrap_or(Rgba::from_rgb_u8(0xFF, 0xFF, 0x00)),
            selected_description_color: selected_description_color
                .unwrap_or(Rgba::from_rgb_u8(0xCC, 0xCC, 0xCC)),
            show_scroll_arrows,
            show_description,
            show_underline,
            wrap_selection,
            on_selection_changed,
            on_item_selected,
            focused: false,
            key_bindings,
            key_alias_map,
            key_bindings_map,
        }
    }

    /// The tabs, in order.
    #[must_use]
    pub fn options(&self) -> &[TabSelectOption] {
        &self.options
    }

    /// Replace the tabs. The selected index is clamped to the new list, and
    /// nothing is reported (:219-224, :335-340).
    pub fn set_options(&mut self, options: Vec<TabSelectOption>) {
        self.options = options;
        self.selected_index = self
            .selected_index
            .min(self.options.len().saturating_sub(1));
        self.update_scroll_offset();
        self.mark_dirty();
    }

    /// The selected tab, or `None` on an empty list (:226-228).
    #[must_use]
    pub fn selected_option(&self) -> Option<&TabSelectOption> {
        self.options.get(self.selected_index)
    }

    /// The selected index (:230-232).
    #[must_use]
    pub const fn selected_index(&self) -> usize {
        self.selected_index
    }

    /// Select `index` and report it, if it is inside the list; otherwise do
    /// nothing (:269-276).
    pub fn set_selected_index(&mut self, index: usize) {
        if index < self.options.len() {
            self.selected_index = index;
            self.update_scroll_offset();
            self.mark_dirty();
            self.report_selection();
        }
    }

    /// Select the tab to the left, or the last tab when wrapping from the
    /// first (:234-246). A blocked move reports nothing.
    pub fn move_left(&mut self) {
        if self.selected_index > 0 {
            self.selected_index -= 1;
        } else if self.wrap_selection && !self.options.is_empty() {
            self.selected_index = self.options.len() - 1;
        } else {
            return;
        }
        self.update_scroll_offset();
        self.mark_dirty();
        self.report_selection();
    }

    /// Select the tab to the right, or the first tab when wrapping from the
    /// last (:248-260). A blocked move reports nothing.
    pub fn move_right(&mut self) {
        if self.selected_index + 1 < self.options.len() {
            self.selected_index += 1;
        } else if self.wrap_selection && !self.options.is_empty() {
            self.selected_index = 0;
        } else {
            return;
        }
        self.update_scroll_offset();
        self.mark_dirty();
        self.report_selection();
    }

    /// Call the item callback with the selected tab; on an empty list do
    /// nothing (:262-267).
    pub fn select_current(&mut self) {
        if let (Some(option), Some(callback)) = (
            self.options.get(self.selected_index),
            self.on_item_selected.as_mut(),
        ) {
            callback(self.selected_index, option);
        }
    }

    /// Columns per tab (:307-309).
    #[must_use]
    pub const fn tab_width(&self) -> u32 {
        self.tab_width
    }

    /// Set the columns per tab, then recompute the visible tabs and the
    /// scroll offset (:297-305). An equal width changes nothing. Unlike the
    /// option, 0 is stored as given.
    pub fn set_tab_width(&mut self, tab_width: u32) {
        if self.tab_width == tab_width {
            return;
        }
        self.tab_width = tab_width;
        self.max_visible_tabs = visible_tabs(self.state.width.unwrap_or(0), tab_width);
        self.update_scroll_offset();
        self.mark_dirty();
    }

    /// The index of the first visible tab.
    #[must_use]
    pub const fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// How many tabs fit in the width.
    #[must_use]
    pub const fn max_visible_tabs(&self) -> usize {
        self.max_visible_tabs
    }

    /// Whether moves wrap at either end (:414-416).
    #[must_use]
    pub const fn wrap_selection(&self) -> bool {
        self.wrap_selection
    }

    /// Set whether moves wrap at either end (:418-420).
    pub const fn set_wrap_selection(&mut self, wrap: bool) {
        self.wrap_selection = wrap;
    }

    /// Set the background (:342-345).
    pub fn set_background_color(&mut self, color: Rgba) {
        self.background_color = color;
        self.mark_dirty();
    }

    /// Set the tab name color (:347-350).
    pub fn set_text_color(&mut self, color: Rgba) {
        self.text_color = color;
        self.mark_dirty();
    }

    /// Set the background used while focused (:352-355).
    pub fn set_focused_background_color(&mut self, color: Rgba) {
        self.focused_background_color = color;
        self.mark_dirty();
    }

    /// Set the tab name color used while focused (:357-360).
    pub fn set_focused_text_color(&mut self, color: Rgba) {
        self.focused_text_color = color;
        self.mark_dirty();
    }

    /// Set the background of the selected tab (:362-365).
    pub fn set_selected_background_color(&mut self, color: Rgba) {
        self.selected_background_color = color;
        self.mark_dirty();
    }

    /// Set the name color of the selected tab (:367-370).
    pub fn set_selected_text_color(&mut self, color: Rgba) {
        self.selected_text_color = color;
        self.mark_dirty();
    }

    /// Set the description color (:372-375).
    pub fn set_selected_description_color(&mut self, color: Rgba) {
        self.selected_description_color = color;
        self.mark_dirty();
    }

    /// Whether the selected tab's description is shown (:377-379).
    #[must_use]
    pub const fn show_description(&self) -> bool {
        self.show_description
    }

    /// Show or hide the description (:381-388). A change sets the height:
    /// one row, plus one for the underline and one for the description.
    pub fn set_show_description(&mut self, show: bool) {
        if self.show_description != show {
            self.show_description = show;
            self.set_height(Some(dynamic_height(self.show_underline, show)));
            self.mark_dirty();
        }
    }

    /// Whether the selected tab is underlined (:390-392).
    #[must_use]
    pub const fn show_underline(&self) -> bool {
        self.show_underline
    }

    /// Show or hide the underline (:394-401). A change sets the height:
    /// one row, plus one for the underline and one for the description.
    pub fn set_show_underline(&mut self, show: bool) {
        if self.show_underline != show {
            self.show_underline = show;
            self.set_height(Some(dynamic_height(show, self.show_description)));
            self.mark_dirty();
        }
    }

    /// Whether the scroll arrows are shown (:403-405).
    #[must_use]
    pub const fn show_scroll_arrows(&self) -> bool {
        self.show_scroll_arrows
    }

    /// Show or hide the scroll arrows (:407-412).
    pub fn set_show_scroll_arrows(&mut self, show: bool) {
        if self.show_scroll_arrows != show {
            self.show_scroll_arrows = show;
            self.mark_dirty();
        }
    }

    /// Set the callback for selection changes; `None` removes it.
    pub fn set_on_selection_changed(&mut self, callback: Option<TabSelectChangeCallback>) {
        self.on_selection_changed = callback;
    }

    /// Set the callback for a chosen tab; `None` removes it.
    pub fn set_on_item_selected(&mut self, callback: Option<TabSelectItemCallback>) {
        self.on_item_selected = callback;
    }

    /// Upstream `refreshFrameBuffer` (:138-192), drawn at the node position.
    /// `focused` picks the focused background and name color (:141, :167).
    fn draw(&self, buffer: &mut OptimizedBuffer, focused: bool) {
        let (background, base_text) = if focused {
            (self.focused_background_color, self.focused_text_color)
        } else {
            (self.background_color, self.text_color)
        };
        let width = self.state.width.unwrap_or(0);
        let height = self.state.height.unwrap_or(0);
        let left = i64::from(self.state.left);
        let top = i64::from(self.state.top);
        fill(buffer, left, top, width, height, background);
        if self.options.is_empty() {
            return;
        }
        let content_width = i64::from(width);
        let tab_width = i64::from(self.tab_width);
        let visible = self
            .options
            .iter()
            .enumerate()
            .skip(self.scroll_offset)
            .take(self.max_visible_tabs);
        for (column, (index, option)) in (0_i64..).zip(visible) {
            let tab_x = column.saturating_mul(tab_width);
            if tab_x >= content_width {
                break;
            }
            let actual_width = tab_width.min(content_width - tab_x);
            let selected = index == self.selected_index;
            if selected {
                let fill_width = u32::try_from(actual_width).unwrap_or(0);
                fill(
                    buffer,
                    left + tab_x,
                    top,
                    fill_width,
                    1,
                    self.selected_background_color,
                );
            }
            let name_color = if selected {
                self.selected_text_color
            } else {
                base_text
            };
            let name_room = u32::try_from(actual_width - 2).unwrap_or(0);
            if name_room > 0 {
                let (name, _) = crate::buffer::fit_text_to_width(&option.name, name_room, true);
                if !name.is_empty() {
                    draw_text_at(buffer, left + tab_x + 1, top, &name, Style::fg(name_color));
                }
            }
            if selected && self.show_underline && height >= 2 {
                let underline = "▬".repeat(usize::try_from(actual_width).unwrap_or(0));
                let style = Style {
                    fg: Some(name_color),
                    bg: Some(self.selected_background_color),
                    ..Style::NONE
                };
                draw_text_at(buffer, left + tab_x, top + 1, &underline, style);
            }
        }
        let description_row = if self.show_underline { 2 } else { 1 };
        if self.show_description && height > description_row {
            let desc_room = u32::try_from(content_width - 2).unwrap_or(0);
            if desc_room > 0
                && let Some(option) = self.selected_option()
            {
                let (text, _) =
                    crate::buffer::fit_text_to_width(&option.description, desc_room, true);
                if !text.is_empty() {
                    let style = Style::fg(self.selected_description_color);
                    draw_text_at(
                        buffer,
                        left + 1,
                        top + i64::from(description_row),
                        &text,
                        style,
                    );
                }
            }
        }
        if self.show_scroll_arrows && self.options.len() > self.max_visible_tabs {
            let style = Style::fg(ARROW_COLOR);
            if self.scroll_offset > 0 {
                draw_text_at(buffer, left, top, "‹", style);
            }
            if self.scroll_offset.saturating_add(self.max_visible_tabs) < self.options.len() {
                draw_text_at(buffer, left + content_width - 1, top, "›", style);
            }
        }
    }

    /// Upstream `updateScrollOffset` (:278-289). Saturating subtraction gives
    /// the same result as upstream's `max(0, min(..))` over signed values.
    fn update_scroll_offset(&mut self) {
        let half_visible = self.max_visible_tabs / 2;
        let offset = self
            .selected_index
            .saturating_sub(half_visible)
            .min(self.options.len().saturating_sub(self.max_visible_tabs));
        if offset != self.scroll_offset {
            self.scroll_offset = offset;
            self.mark_dirty();
        }
    }

    /// Upstream `emit(SELECTION_CHANGED, index, option)`.
    fn report_selection(&mut self) {
        if let Some(callback) = self.on_selection_changed.as_mut() {
            callback(self.selected_index, self.options.get(self.selected_index));
        }
    }
}

impl Renderable for TabSelectRenderable {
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

    /// Store the flag like the base method; a change while focused also
    /// blurs the node (`Renderable.ts:346-366`).
    fn set_visible(&mut self, v: bool) {
        if self.state.visible != v {
            self.state.visible = v;
            self.mark_dirty();
            self.blur();
        }
    }

    /// Recompute the visible tabs from the new width, then the scroll offset
    /// (:291-295).
    fn on_resize(&mut self, width: Option<u32>, _height: Option<u32>) {
        self.max_visible_tabs = visible_tabs(width.unwrap_or(0), self.tab_width);
        self.update_scroll_offset();
        self.mark_dirty();
    }

    /// Draw the tabs, the underline, the description and the scroll arrows
    /// (:138-217). See the module docs for the rules.
    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        let opacity = self.state.opacity;
        if opacity < 1.0 {
            buffer.push_opacity(opacity);
        }
        self.draw(buffer, self.focused);
        if opacity < 1.0 {
            buffer.pop_opacity();
        }
    }

    /// `render` applies the opacity itself, so the render commands push none
    /// and do not apply it a second time.
    fn render_command_opacity(&self) -> f32 {
        1.0
    }
}

/// Upstream `calculateDynamicHeight` (:60-72).
const fn dynamic_height(show_underline: bool, show_description: bool) -> u32 {
    1 + show_underline as u32 + show_description as u32
}

/// `max(1, floor(width / tab_width))` (:114). A tab width of 0 gives
/// `usize::MAX`, upstream's `Infinity`.
fn visible_tabs(width: u32, tab_width: u32) -> usize {
    width
        .checked_div(tab_width)
        .map_or(usize::MAX, |tabs| {
            usize::try_from(tabs).unwrap_or(usize::MAX)
        })
        .max(1)
}

/// Fill `width` x `height` cells at (`x`, `y`) with `color`, clipped to the
/// buffer's top left. A fully transparent color leaves the cells as they
/// are (`fill_rect`).
fn fill(buffer: &mut OptimizedBuffer, x: i64, y: i64, width: u32, height: u32, color: Rgba) {
    let clamp =
        |value: i64| i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX });
    if let Some(rect) = rect_from_box(clamp(x), clamp(y), width, height) {
        buffer.fill_rect(rect.x, rect.y, rect.width, rect.height, color);
    }
}

/// Draw `text` with its first cell at (`x`, `y`). Chars left of column 0 are
/// dropped, one cell each (design ruling 12); a row above 0 draws nothing.
fn draw_text_at(buffer: &mut OptimizedBuffer, x: i64, y: i64, text: &str, style: Style) {
    let Ok(row) = u32::try_from(y) else {
        return;
    };
    let skip = usize::try_from(x.min(0).unsigned_abs()).unwrap_or(usize::MAX);
    let Ok(column) = u32::try_from(x.max(0)) else {
        return;
    };
    if skip == 0 {
        buffer.draw_text(column, row, text, style);
    } else {
        let visible: String = text.chars().skip(skip).collect();
        buffer.draw_text(column, row, &visible, style);
    }
}
