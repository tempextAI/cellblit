//! Options, list entries, event names and callbacks of
//! [`SelectRenderable`](super::SelectRenderable): upstream `SelectOption`,
//! `SelectRenderableOptions` and `SelectRenderableEvents` (`Select.ts:18-64`
//! in `@opentui/core` 0.5.14). Line numbers refer to that file.

use std::fmt;

use crate::color::Rgba;
use crate::retained::base::RenderableOptions;
use crate::retained::key_binding_map::KeyAliasMap;
use crate::retained::select_keys::SelectKeyBinding;

/// One entry of a select list: upstream `SelectOption` (:18-22).
///
/// Upstream 0.5.14 has no disabled flag, so navigation never skips an entry.
/// Upstream's `value?: any` is an optional string here.
/// `#[non_exhaustive]`: start from [`SelectOption::new`].
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SelectOption {
    /// The name drawn on the entry's first row.
    pub name: String,
    /// The description drawn below the name.
    pub description: String,
    /// An optional value the application attaches to the entry.
    pub value: Option<String>,
}

impl SelectOption {
    /// An entry with a name and a description and no value.
    #[must_use]
    pub fn new(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            value: None,
        }
    }

    /// Set the value.
    #[must_use]
    pub fn with_value(mut self, value: impl Into<String>) -> Self {
        self.value = Some(value.into());
        self
    }
}

/// The two select events: upstream `SelectRenderableEvents` (:61-64).
///
/// The node reports them through callbacks, not through
/// [`RenderableEvent`](crate::retained::RenderableEvent).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SelectRenderableEvent {
    /// The selected index was set or moved.
    SelectionChanged,
    /// The selected entry was chosen.
    ItemSelected,
}

impl SelectRenderableEvent {
    /// Upstream's event name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelectionChanged => "selectionChanged",
            Self::ItemSelected => "itemSelected",
        }
    }
}

/// Called with the selected index and entry after each selection change:
/// upstream `selectionChanged`. The entry is `None` for an empty list.
pub type SelectChangeCallback = Box<dyn FnMut(usize, Option<&SelectOption>)>;

/// Called with the index and entry that was chosen: upstream `itemSelected`.
pub type SelectItemCallback = Box<dyn FnMut(usize, &SelectOption)>;

/// Options for a [`SelectRenderable`](super::SelectRenderable): upstream
/// `SelectRenderableOptions` (:39-59) without `font`.
///
/// `new` sets upstream's defaults (:95-111). `#[non_exhaustive]`: start from
/// [`SelectRenderableOptions::new`] and set the rest with the `with_*`
/// methods or by assigning the public fields.
#[non_exhaustive]
pub struct SelectRenderableOptions {
    /// Shared retained options: id, position, size, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// The entries. Default empty.
    pub options: Vec<SelectOption>,
    /// The first selected index, clamped to the last entry. Default 0.
    pub selected_index: usize,
    /// Background while unfocused. Default transparent.
    pub background_color: Rgba,
    /// Name color while unfocused. Default `#FFFFFF`.
    pub text_color: Rgba,
    /// Background while focused. Default `#1a1a1a`.
    pub focused_background_color: Rgba,
    /// Name color while focused. Default `#FFFFFF`.
    pub focused_text_color: Rgba,
    /// Background of the selected entry. Default `#334455`.
    pub selected_background_color: Rgba,
    /// Name color of the selected entry. Default `#FFFF00`.
    pub selected_text_color: Rgba,
    /// Description color. Default `#888888`.
    pub description_color: Rgba,
    /// Description color of the selected entry. Default `#CCCCCC`.
    pub selected_description_color: Rgba,
    /// Whether the scroll indicator is drawn. Default `false`.
    pub show_scroll_indicator: bool,
    /// Whether moving past either end wraps to the other end. Default
    /// `false`.
    pub wrap_selection: bool,
    /// Whether each entry has a description row. Default `true`.
    pub show_description: bool,
    /// Whether the selected entry shows the `▶` indicator. Default `true`.
    pub show_selection_indicator: bool,
    /// Blank rows after each entry. Default 0.
    pub item_spacing: u32,
    /// Entries moved by a fast move. Default 5; 0 also gives 5, as
    /// upstream's `||` does (:152).
    pub fast_scroll_step: usize,
    /// Called after each selection change.
    pub on_selection_changed: Option<SelectChangeCallback>,
    /// Called when an entry is chosen.
    pub on_item_selected: Option<SelectItemCallback>,
    /// Custom key bindings, merged over the defaults by key identity
    /// (:155-156). Default empty.
    pub key_bindings: Vec<SelectKeyBinding>,
    /// Custom key aliases, merged over the default aliases (:154). Default
    /// empty.
    pub key_alias_map: KeyAliasMap,
}

impl Default for SelectRenderableOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl SelectRenderableOptions {
    /// Options with every value at upstream's default.
    #[must_use]
    pub fn new() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            options: Vec::new(),
            selected_index: 0,
            background_color: Rgba::TRANSPARENT,
            text_color: Rgba::from_rgb_u8(255, 255, 255),
            focused_background_color: Rgba::from_rgb_u8(26, 26, 26),
            focused_text_color: Rgba::from_rgb_u8(255, 255, 255),
            selected_background_color: Rgba::from_rgb_u8(51, 68, 85),
            selected_text_color: Rgba::from_rgb_u8(255, 255, 0),
            description_color: Rgba::from_rgb_u8(136, 136, 136),
            selected_description_color: Rgba::from_rgb_u8(204, 204, 204),
            show_scroll_indicator: false,
            wrap_selection: false,
            show_description: true,
            show_selection_indicator: true,
            item_spacing: 0,
            fast_scroll_step: 5,
            on_selection_changed: None,
            on_item_selected: None,
            key_bindings: Vec::new(),
            key_alias_map: KeyAliasMap::new(),
        }
    }

    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the entries.
    #[must_use]
    pub fn with_options(mut self, options: Vec<SelectOption>) -> Self {
        self.options = options;
        self
    }

    /// Set the first selected index.
    #[must_use]
    pub const fn with_selected_index(mut self, index: usize) -> Self {
        self.selected_index = index;
        self
    }

    /// Set the unfocused background.
    #[must_use]
    pub const fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = color;
        self
    }

    /// Set the unfocused name color.
    #[must_use]
    pub const fn with_text_color(mut self, color: Rgba) -> Self {
        self.text_color = color;
        self
    }

    /// Set the focused background.
    #[must_use]
    pub const fn with_focused_background_color(mut self, color: Rgba) -> Self {
        self.focused_background_color = color;
        self
    }

    /// Set the focused name color.
    #[must_use]
    pub const fn with_focused_text_color(mut self, color: Rgba) -> Self {
        self.focused_text_color = color;
        self
    }

    /// Set the background of the selected entry.
    #[must_use]
    pub const fn with_selected_background_color(mut self, color: Rgba) -> Self {
        self.selected_background_color = color;
        self
    }

    /// Set the name color of the selected entry.
    #[must_use]
    pub const fn with_selected_text_color(mut self, color: Rgba) -> Self {
        self.selected_text_color = color;
        self
    }

    /// Set the description color.
    #[must_use]
    pub const fn with_description_color(mut self, color: Rgba) -> Self {
        self.description_color = color;
        self
    }

    /// Set the description color of the selected entry.
    #[must_use]
    pub const fn with_selected_description_color(mut self, color: Rgba) -> Self {
        self.selected_description_color = color;
        self
    }

    /// Set whether the scroll indicator is drawn.
    #[must_use]
    pub const fn with_show_scroll_indicator(mut self, show: bool) -> Self {
        self.show_scroll_indicator = show;
        self
    }

    /// Set whether moves wrap at the ends.
    #[must_use]
    pub const fn with_wrap_selection(mut self, wrap: bool) -> Self {
        self.wrap_selection = wrap;
        self
    }

    /// Set whether each entry has a description row.
    #[must_use]
    pub const fn with_show_description(mut self, show: bool) -> Self {
        self.show_description = show;
        self
    }

    /// Set whether the selected entry shows the indicator.
    #[must_use]
    pub const fn with_show_selection_indicator(mut self, show: bool) -> Self {
        self.show_selection_indicator = show;
        self
    }

    /// Set the blank rows after each entry.
    #[must_use]
    pub const fn with_item_spacing(mut self, spacing: u32) -> Self {
        self.item_spacing = spacing;
        self
    }

    /// Set the entries moved by a fast move.
    #[must_use]
    pub const fn with_fast_scroll_step(mut self, step: usize) -> Self {
        self.fast_scroll_step = step;
        self
    }

    /// Set the callback that receives each selection change.
    #[must_use]
    pub fn with_on_selection_changed(
        mut self,
        callback: impl FnMut(usize, Option<&SelectOption>) + 'static,
    ) -> Self {
        self.on_selection_changed = Some(Box::new(callback));
        self
    }

    /// Set the callback that receives each chosen entry.
    #[must_use]
    pub fn with_on_item_selected(
        mut self,
        callback: impl FnMut(usize, &SelectOption) + 'static,
    ) -> Self {
        self.on_item_selected = Some(Box::new(callback));
        self
    }

    /// Set the custom key bindings. An entry with the same key identity as
    /// a default replaces it; the rest are added.
    #[must_use]
    pub fn with_key_bindings(mut self, bindings: Vec<SelectKeyBinding>) -> Self {
        self.key_bindings = bindings;
        self
    }

    /// Set the custom key aliases, merged over the default aliases.
    #[must_use]
    pub fn with_key_alias_map(mut self, aliases: KeyAliasMap) -> Self {
        self.key_alias_map = aliases;
        self
    }
}

impl fmt::Debug for SelectRenderableOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SelectRenderableOptions")
            .field("renderable", &self.renderable)
            .field("options", &self.options)
            .field("selected_index", &self.selected_index)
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
            .field("fast_scroll_step", &self.fast_scroll_step)
            .field(
                "on_selection_changed",
                &self.on_selection_changed.as_ref().map(|_| "callback"),
            )
            .field(
                "on_item_selected",
                &self.on_item_selected.as_ref().map(|_| "callback"),
            )
            .field("key_bindings", &self.key_bindings)
            .field("key_alias_map", &self.key_alias_map)
            .finish()
    }
}
