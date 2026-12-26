//! Options, entries, events and callbacks of
//! [`TabSelectRenderable`](super::TabSelectRenderable): upstream
//! `TabSelectOption`, `TabSelectRenderableOptions` and
//! `TabSelectRenderableEvents` (`TabSelect.ts:17-58`). Line numbers refer to
//! `TabSelect.ts` in `@opentui/core` 0.5.14.

use std::fmt;

use crate::color::Rgba;
use crate::retained::base::RenderableOptions;
use crate::retained::key_binding_map::KeyAliasMap;
use crate::retained::select_keys::TabSelectKeyBinding;

/// One tab: upstream `TabSelectOption` (:17-21).
///
/// Upstream 0.5.14 has no disabled flag, so no tab can be disabled.
/// Upstream's `value?: any` is a string here.
/// `#[non_exhaustive]`: build it with [`TabSelectOption::new`].
#[non_exhaustive]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabSelectOption {
    /// The text shown on the tab.
    pub name: String,
    /// The text shown below the tabs while this tab is selected.
    pub description: String,
    /// A value the application attaches to the tab.
    pub value: Option<String>,
}

impl TabSelectOption {
    /// A tab with a name, a description and no value.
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

/// The two events of a tab select: upstream `TabSelectRenderableEvents`
/// (:55-58). They reach the application through the callbacks in
/// [`TabSelectRenderableOptions`].
///
/// The set is closed, as upstream's is, so the enum is exhaustive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabSelectRenderableEvent {
    /// The selected index changed: upstream `"selectionChanged"`.
    SelectionChanged,
    /// The application chose the selected tab: upstream `"itemSelected"`.
    ItemSelected,
}

impl TabSelectRenderableEvent {
    /// The upstream event name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelectionChanged => "selectionChanged",
            Self::ItemSelected => "itemSelected",
        }
    }
}

/// Called with the new index and the tab at that index after each selection
/// change: upstream `"selectionChanged"`.
pub type TabSelectChangeCallback = Box<dyn FnMut(usize, Option<&TabSelectOption>)>;

/// Called with the index and the tab when the application chooses the
/// selected tab: upstream `"itemSelected"`.
pub type TabSelectItemCallback = Box<dyn FnMut(usize, &TabSelectOption)>;

/// Options for a [`TabSelectRenderable`](super::TabSelectRenderable):
/// upstream `TabSelectRenderableOptions` (:36-53).
///
/// The height in [`TabSelectRenderableOptions::renderable`] is ignored, as
/// upstream ignores its `height` option (:99-101): the node is one row high,
/// plus one row for the underline and one for the description.
///
/// A color left at `None` takes upstream's default (:103-118).
/// `#[non_exhaustive]`: start from [`TabSelectRenderableOptions::new`] and set
/// the rest with the `with_*` methods or by assigning the public fields.
#[non_exhaustive]
pub struct TabSelectRenderableOptions {
    /// Shared retained options: id, position, width, visibility, and opacity.
    pub renderable: RenderableOptions,
    /// The tabs, in order.
    pub options: Vec<TabSelectOption>,
    /// Columns per tab. Default 20; 0 also gives 20, as upstream's `||`
    /// does (:108).
    pub tab_width: u32,
    /// Background. Default transparent.
    pub background_color: Option<Rgba>,
    /// Tab name color. Default `#FFFFFF`.
    pub text_color: Option<Rgba>,
    /// Background while focused. Default the background option, else
    /// `#1a1a1a` (:105).
    pub focused_background_color: Option<Rgba>,
    /// Tab name color while focused. Default the text color option, else
    /// `#FFFFFF` (:106).
    pub focused_text_color: Option<Rgba>,
    /// Background of the selected tab. Default `#334455`.
    pub selected_background_color: Option<Rgba>,
    /// Name color of the selected tab. Default `#FFFF00`.
    pub selected_text_color: Option<Rgba>,
    /// Description color. Default `#CCCCCC`.
    pub selected_description_color: Option<Rgba>,
    /// Whether arrows show that tabs are scrolled out of view. Default `true`.
    pub show_scroll_arrows: bool,
    /// Whether the selected tab's description is shown. Default `true`.
    pub show_description: bool,
    /// Whether the selected tab is underlined. Default `true`.
    pub show_underline: bool,
    /// Whether moving past either end goes to the other end. Default
    /// `false`.
    pub wrap_selection: bool,
    /// Called after each selection change.
    pub on_selection_changed: Option<TabSelectChangeCallback>,
    /// Called when the application chooses the selected tab.
    pub on_item_selected: Option<TabSelectItemCallback>,
    /// Custom key bindings, merged over the defaults by identity (:121-122).
    /// Default empty.
    pub key_bindings: Vec<TabSelectKeyBinding>,
    /// Custom key aliases, merged over the default aliases (:120). Default
    /// empty.
    pub key_alias_map: KeyAliasMap,
}

impl Default for TabSelectRenderableOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            options: Vec::new(),
            tab_width: 20,
            background_color: None,
            text_color: None,
            focused_background_color: None,
            focused_text_color: None,
            selected_background_color: None,
            selected_text_color: None,
            selected_description_color: None,
            show_scroll_arrows: true,
            show_description: true,
            show_underline: true,
            wrap_selection: false,
            on_selection_changed: None,
            on_item_selected: None,
            key_bindings: Vec::new(),
            key_alias_map: KeyAliasMap::new(),
        }
    }
}

impl TabSelectRenderableOptions {
    /// Options with every value at upstream's default and no tabs.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the shared retained options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the tabs.
    #[must_use]
    pub fn with_options(mut self, options: Vec<TabSelectOption>) -> Self {
        self.options = options;
        self
    }

    /// Set the columns per tab.
    #[must_use]
    pub const fn with_tab_width(mut self, tab_width: u32) -> Self {
        self.tab_width = tab_width;
        self
    }

    /// Set the background.
    #[must_use]
    pub const fn with_background_color(mut self, color: Rgba) -> Self {
        self.background_color = Some(color);
        self
    }

    /// Set the tab name color.
    #[must_use]
    pub const fn with_text_color(mut self, color: Rgba) -> Self {
        self.text_color = Some(color);
        self
    }

    /// Set the background while focused.
    #[must_use]
    pub const fn with_focused_background_color(mut self, color: Rgba) -> Self {
        self.focused_background_color = Some(color);
        self
    }

    /// Set the tab name color while focused.
    #[must_use]
    pub const fn with_focused_text_color(mut self, color: Rgba) -> Self {
        self.focused_text_color = Some(color);
        self
    }

    /// Set the background of the selected tab.
    #[must_use]
    pub const fn with_selected_background_color(mut self, color: Rgba) -> Self {
        self.selected_background_color = Some(color);
        self
    }

    /// Set the name color of the selected tab.
    #[must_use]
    pub const fn with_selected_text_color(mut self, color: Rgba) -> Self {
        self.selected_text_color = Some(color);
        self
    }

    /// Set the description color.
    #[must_use]
    pub const fn with_selected_description_color(mut self, color: Rgba) -> Self {
        self.selected_description_color = Some(color);
        self
    }

    /// Set whether the scroll arrows are shown.
    #[must_use]
    pub const fn with_show_scroll_arrows(mut self, show: bool) -> Self {
        self.show_scroll_arrows = show;
        self
    }

    /// Set whether the description is shown.
    #[must_use]
    pub const fn with_show_description(mut self, show: bool) -> Self {
        self.show_description = show;
        self
    }

    /// Set whether the selected tab is underlined.
    #[must_use]
    pub const fn with_show_underline(mut self, show: bool) -> Self {
        self.show_underline = show;
        self
    }

    /// Set whether moves wrap at either end.
    #[must_use]
    pub const fn with_wrap_selection(mut self, wrap: bool) -> Self {
        self.wrap_selection = wrap;
        self
    }

    /// Set the custom key bindings. A binding with the same key and flags as
    /// a default binding replaces it; the others are added (:121-122).
    #[must_use]
    pub fn with_key_bindings(mut self, bindings: Vec<TabSelectKeyBinding>) -> Self {
        self.key_bindings = bindings;
        self
    }

    /// Set the custom key aliases. An alias with the same name as a default
    /// alias replaces it (:120).
    #[must_use]
    pub fn with_key_alias_map(mut self, aliases: KeyAliasMap) -> Self {
        self.key_alias_map = aliases;
        self
    }

    /// Set the callback for selection changes.
    #[must_use]
    pub fn with_on_selection_changed(
        mut self,
        callback: impl FnMut(usize, Option<&TabSelectOption>) + 'static,
    ) -> Self {
        self.on_selection_changed = Some(Box::new(callback));
        self
    }

    /// Set the callback for a chosen tab.
    #[must_use]
    pub fn with_on_item_selected(
        mut self,
        callback: impl FnMut(usize, &TabSelectOption) + 'static,
    ) -> Self {
        self.on_item_selected = Some(Box::new(callback));
        self
    }
}

impl fmt::Debug for TabSelectRenderableOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TabSelectRenderableOptions")
            .field("renderable", &self.renderable)
            .field("options", &self.options)
            .field("tab_width", &self.tab_width)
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
            .field("key_bindings", &self.key_bindings)
            .field("key_alias_map", &self.key_alias_map)
            .finish()
    }
}
