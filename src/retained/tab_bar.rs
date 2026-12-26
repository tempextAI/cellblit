//! Single-line grouped `TabBarRenderable` with automatic overflow indicators,
//! right-aligned action slot, and built-in click hit-testing.

use std::fmt;

use unicode_width::UnicodeWidthStr;

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::input::{KeyCode, KeyEvent};
use crate::retained::base::{
    Renderable, RenderableOptions, RenderableState, options_to_state_with_default_id,
};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{RenderableMouseEvent, RenderableMouseEventType};
use crate::style::Style;
use crate::terminal::MouseButton;

/// One tab entry in a [`TabBarRenderable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBarItem {
    /// Stable identifier for this tab.
    pub id: String,
    /// Display label rendered in the tab strip.
    pub label: String,
    /// Optional section heading displayed once before the first visible tab in a section.
    pub section: Option<String>,
}

impl TabBarItem {
    /// Create a tab item with no section heading.
    #[must_use]
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            section: None,
        }
    }

    /// Attach a section heading to this tab item.
    #[must_use]
    pub fn with_section(mut self, section: impl Into<String>) -> Self {
        self.section = Some(section.into());
        self
    }
}

/// Right-aligned action button (for example, `esc`) in a [`TabBarRenderable`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabBarAction {
    /// Display label for the right-aligned action slot.
    pub label: String,
}

impl TabBarAction {
    /// Create a right-aligned tab-bar action.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
        }
    }
}

/// Hit-test target produced by [`TabBarRenderable::hit_test`] and [`TabBarRenderable::handle_click`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TabBarHit {
    /// Clicked tab at the given zero-based index.
    Tab(usize),
    /// Clicked the left overflow indicator (`‹`).
    PrevOverflow,
    /// Clicked the right overflow indicator (`›`).
    NextOverflow,
    /// Clicked the right-aligned action slot.
    Action,
}

/// Callback invoked when the active tab changes.
pub type TabBarSelectCallback = Box<dyn FnMut(usize, &TabBarItem)>;

/// Callback invoked when the right-aligned action is activated.
pub type TabBarActionCallback = Box<dyn FnMut()>;

/// Configuration options for [`TabBarRenderable`].
#[non_exhaustive]
pub struct TabBarOptions {
    /// Shared retained geometry, visibility, and z-index options.
    pub renderable: RenderableOptions,
    /// Optional leading title printed before the tab strip.
    pub title: Option<String>,
    /// Tabs displayed in order.
    pub items: Vec<TabBarItem>,
    /// Initial selected tab index.
    pub selected: usize,
    /// Optional right-aligned action slot (e.g., `"esc"`).
    pub action: Option<TabBarAction>,
    /// Whether to display section headings before grouped tabs when space permits.
    pub show_sections: bool,
    /// Bar background color.
    pub background_color: Rgba,
    /// Leading title foreground color.
    pub title_color: Rgba,
    /// Section heading foreground color.
    pub section_color: Rgba,
    /// Unselected tab foreground color.
    pub tab_color: Rgba,
    /// Selected tab foreground color.
    pub selected_color: Rgba,
    /// Selected tab background color.
    pub selected_background_color: Rgba,
    /// Overflow chevron foreground color.
    pub overflow_color: Rgba,
    /// Right-aligned action foreground color.
    pub action_color: Rgba,
    /// Callback invoked when the selected tab changes.
    pub on_select: Option<TabBarSelectCallback>,
    /// Callback invoked when the right-aligned action is triggered.
    pub on_action: Option<TabBarActionCallback>,
}

impl Default for TabBarOptions {
    fn default() -> Self {
        Self {
            renderable: RenderableOptions::default(),
            title: None,
            items: Vec::new(),
            selected: 0,
            action: None,
            show_sections: true,
            background_color: Rgba::from_rgb_hex(0x1E2233),
            title_color: Rgba::from_rgb_hex(0x7AA2F7),
            section_color: Rgba::from_rgb_hex(0x7F88AE),
            tab_color: Rgba::from_rgb_hex(0x7F88AE),
            selected_color: Rgba::from_rgb_hex(0x161822),
            selected_background_color: Rgba::from_rgb_hex(0x7AA2F7),
            overflow_color: Rgba::from_rgb_hex(0xD8DEF6),
            action_color: Rgba::from_rgb_hex(0x7F88AE),
            on_select: None,
            on_action: None,
        }
    }
}

impl TabBarOptions {
    /// Create tab bar options for a list of items.
    #[must_use]
    pub fn new(items: Vec<TabBarItem>) -> Self {
        Self {
            items,
            ..Self::default()
        }
    }

    /// Set shared renderable options.
    #[must_use]
    pub fn with_renderable(mut self, renderable: RenderableOptions) -> Self {
        self.renderable = renderable;
        self
    }

    /// Set the leading title.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set the initial selected index.
    #[must_use]
    pub fn with_selected(mut self, selected: usize) -> Self {
        self.selected = selected;
        self
    }

    /// Set the right-aligned action slot.
    #[must_use]
    pub fn with_action(mut self, action: TabBarAction) -> Self {
        self.action = Some(action);
        self
    }

    /// Set whether section labels are shown.
    #[must_use]
    pub fn with_show_sections(mut self, show: bool) -> Self {
        self.show_sections = show;
        self
    }

    /// Set the selection change callback.
    #[must_use]
    pub fn with_on_select(mut self, cb: impl FnMut(usize, &TabBarItem) + 'static) -> Self {
        self.on_select = Some(Box::new(cb));
        self
    }

    /// Set the action trigger callback.
    #[must_use]
    pub fn with_on_action(mut self, cb: impl FnMut() + 'static) -> Self {
        self.on_action = Some(Box::new(cb));
        self
    }
}

impl fmt::Debug for TabBarOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TabBarOptions")
            .field("renderable", &self.renderable)
            .field("title", &self.title)
            .field("items", &self.items)
            .field("selected", &self.selected)
            .field("action", &self.action)
            .field("show_sections", &self.show_sections)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug)]
struct HitSpan {
    start_x: u32,
    width: u32,
    hit: TabBarHit,
}

#[derive(Clone, Debug)]
enum DrawSegment {
    Title { x: u32, text: String },
    Section { x: u32, text: String },
    Tab { x: u32, index: usize, text: String },
    PrevOverflow { x: u32 },
    NextOverflow { x: u32 },
    Action { x: u32, text: String },
}

#[derive(Clone, Debug, Default)]
struct ComputedLayout {
    segments: Vec<DrawSegment>,
    hits: Vec<HitSpan>,
    effective_scroll: usize,
}

fn display_width(text: &str) -> u32 {
    u32::try_from(UnicodeWidthStr::width(text)).unwrap_or(u32::MAX)
}

fn tab_pill_width(item: &TabBarItem) -> u32 {
    display_width(&item.label).saturating_add(2)
}

/// Single-line grouped tab bar with overflow indicators, right-aligned action, and click hit-testing.
pub struct TabBarRenderable {
    /// Shared retained renderable state.
    pub state: RenderableState,
    options: TabBarOptions,
    scroll_offset: usize,
}

impl fmt::Debug for TabBarRenderable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TabBarRenderable")
            .field("state", &self.state)
            .field("selected", &self.options.selected)
            .field("scroll_offset", &self.scroll_offset)
            .finish_non_exhaustive()
    }
}

impl TabBarRenderable {
    /// Create a new [`TabBarRenderable`].
    #[must_use]
    pub fn new(mut options: TabBarOptions) -> Self {
        let state = options_to_state_with_default_id(options.renderable.clone());
        if options.items.is_empty() {
            options.selected = 0;
        } else if options.selected >= options.items.len() {
            options.selected = options.items.len() - 1;
        }
        Self {
            state,
            options,
            scroll_offset: 0,
        }
    }

    /// Return the currently selected tab index.
    #[must_use]
    pub const fn selected_index(&self) -> usize {
        self.options.selected
    }

    /// Return the currently selected tab item, if any.
    #[must_use]
    pub fn selected_item(&self) -> Option<&TabBarItem> {
        self.options.items.get(self.options.selected)
    }

    /// Return the current horizontal scroll offset (index of first visible tab).
    #[must_use]
    pub const fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    /// Return all tab items.
    #[must_use]
    pub fn items(&self) -> &[TabBarItem] {
        &self.options.items
    }

    /// Select a tab by index. Returns `false` if out of bounds.
    pub fn set_selected(&mut self, index: usize) -> bool {
        if index >= self.options.items.len() {
            return false;
        }
        self.options.selected = index;
        self.sync_scroll_to_selection();
        self.mark_dirty();
        if let (Some(cb), Some(item)) = (
            self.options.on_select.as_mut(),
            self.options.items.get(index),
        ) {
            cb(index, item);
        }
        true
    }

    /// Advance selection to the next tab, wrapping at the end.
    pub fn select_next(&mut self) -> bool {
        if self.options.items.is_empty() {
            return false;
        }
        let next = (self.options.selected + 1) % self.options.items.len();
        self.set_selected(next)
    }

    /// Move selection to the previous tab, wrapping at the start.
    pub fn select_prev(&mut self) -> bool {
        if self.options.items.is_empty() {
            return false;
        }
        let len = self.options.items.len();
        let prev = (self.options.selected + len - 1) % len;
        self.set_selected(prev)
    }

    /// Hit-test a cell coordinate against this tab bar's laid-out spans.
    #[must_use]
    pub fn hit_test(&self, col: u32, row: u32) -> Option<TabBarHit> {
        let (x, y, width) = self.origin_and_width()?;
        if row != y || width == 0 {
            return None;
        }
        let layout = self.compute_layout(x, width);
        for span in &layout.hits {
            if col >= span.start_x && col < span.start_x.saturating_add(span.width) {
                return Some(span.hit);
            }
        }
        None
    }

    /// Handle a left click at `(col, row)`, updating selection or invoking the action callback.
    pub fn handle_click(&mut self, col: u32, row: u32) -> Option<TabBarHit> {
        let hit = self.hit_test(col, row)?;
        match hit {
            TabBarHit::Tab(index) => {
                if !self.set_selected(index) {
                    return None;
                }
            }
            TabBarHit::PrevOverflow => {
                if !self.select_prev() {
                    return None;
                }
            }
            TabBarHit::NextOverflow => {
                if !self.select_next() {
                    return None;
                }
            }
            TabBarHit::Action => {
                if let Some(cb) = self.options.on_action.as_mut() {
                    cb();
                }
            }
        }
        Some(hit)
    }

    /// Handle keyboard navigation (`Tab`, `BackTab`, `Left`, `Right`, `Esc`).
    pub fn handle_key_press(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Tab | KeyCode::Right => self.select_next(),
            KeyCode::BackTab | KeyCode::Left => self.select_prev(),
            KeyCode::Esc => self.options.on_action.as_mut().is_some_and(|cb| {
                cb();
                true
            }),
            _ => false,
        }
    }

    /// Render the tab bar at an explicit position and width.
    pub fn render_at(&self, buffer: &mut OptimizedBuffer, x: u32, y: u32, width: u32) {
        if width == 0 || y >= buffer.height() || x >= buffer.width() {
            return;
        }
        let draw_width = width.min(buffer.width().saturating_sub(x));
        buffer.fill_rect(x, y, draw_width, 1, self.options.background_color);
        let layout = self.compute_layout(x, draw_width);
        let bg = self.options.background_color;

        for segment in &layout.segments {
            match segment {
                DrawSegment::Title { x: sx, text } => {
                    buffer.draw_text(
                        *sx,
                        y,
                        text,
                        Style::fg(self.options.title_color).with_bg(bg).with_bold(),
                    );
                }
                DrawSegment::Section { x: sx, text } => {
                    buffer.draw_text(
                        *sx,
                        y,
                        text,
                        Style::fg(self.options.section_color).with_bg(bg),
                    );
                }
                DrawSegment::Tab { x: sx, index, text } => {
                    let style = if *index == self.options.selected {
                        Style::fg(self.options.selected_color)
                            .with_bg(self.options.selected_background_color)
                            .with_bold()
                    } else {
                        Style::fg(self.options.tab_color).with_bg(bg)
                    };
                    buffer.draw_text(*sx, y, text, style);
                }
                DrawSegment::PrevOverflow { x: sx } => {
                    buffer.draw_text(
                        *sx,
                        y,
                        "‹",
                        Style::fg(self.options.overflow_color)
                            .with_bg(bg)
                            .with_bold(),
                    );
                }
                DrawSegment::NextOverflow { x: sx } => {
                    buffer.draw_text(
                        *sx,
                        y,
                        "›",
                        Style::fg(self.options.overflow_color)
                            .with_bg(bg)
                            .with_bold(),
                    );
                }
                DrawSegment::Action { x: sx, text } => {
                    buffer.draw_text(
                        *sx,
                        y,
                        text,
                        Style::fg(self.options.action_color).with_bg(bg),
                    );
                }
            }
        }
    }

    fn origin_and_width(&self) -> Option<(u32, u32, u32)> {
        if self.state.left < 0 || self.state.top < 0 {
            return None;
        }
        let width = self.state.width.unwrap_or(0);
        Some((self.state.left as u32, self.state.top as u32, width))
    }

    fn sync_scroll_to_selection(&mut self) {
        if let Some((x, _, width)) = self.origin_and_width()
            && width > 0
        {
            let layout = self.compute_layout(x, width);
            self.scroll_offset = layout.effective_scroll;
        }
    }

    fn compute_layout(&self, origin_x: u32, width: u32) -> ComputedLayout {
        let mut layout = ComputedLayout::default();
        if width == 0 {
            return layout;
        }

        let end_x = origin_x.saturating_add(width);
        let mut cursor_x = origin_x;

        // Reserve right-aligned action first so it stays pinned even under overflow.
        let mut strip_right = end_x;
        if let Some(action) = self.options.action.as_ref()
            && !action.label.is_empty()
        {
            let action_w = display_width(&action.label);
            if action_w < width {
                let action_x = end_x.saturating_sub(action_w).saturating_sub(1);
                layout.segments.push(DrawSegment::Action {
                    x: action_x,
                    text: action.label.clone(),
                });
                layout.hits.push(HitSpan {
                    start_x: action_x,
                    width: action_w,
                    hit: TabBarHit::Action,
                });
                strip_right = action_x.saturating_sub(1);
            }
        }

        // Draw leading title when room remains for at least one tab.
        if let Some(title) = self.options.title.as_deref()
            && !title.is_empty()
        {
            let formatted = format!(" {title} ");
            let title_w = display_width(&formatted);
            if cursor_x.saturating_add(title_w).saturating_add(4) < strip_right {
                layout.segments.push(DrawSegment::Title {
                    x: cursor_x,
                    text: formatted,
                });
                cursor_x = cursor_x.saturating_add(title_w).saturating_add(1);
            }
        }

        if self.options.items.is_empty() || cursor_x >= strip_right {
            return layout;
        }

        let strip_w = strip_right.saturating_sub(cursor_x);
        if self.all_items_fit(strip_w, self.options.show_sections) {
            self.emit_full_strip(
                cursor_x,
                strip_right,
                self.options.show_sections,
                &mut layout,
            );
            layout.effective_scroll = 0;
            return layout;
        }

        if self.options.show_sections && self.all_items_fit(strip_w, false) {
            self.emit_full_strip(cursor_x, strip_right, false, &mut layout);
            layout.effective_scroll = 0;
            return layout;
        }

        self.emit_overflow_strip(cursor_x, strip_right, &mut layout);
        layout
    }

    fn all_items_fit(&self, strip_w: u32, include_sections: bool) -> bool {
        let mut needed: u32 = 0;
        let mut active_section: Option<&str> = None;
        for (idx, item) in self.options.items.iter().enumerate() {
            if idx > 0 {
                needed = needed.saturating_add(1);
            }
            if include_sections
                && let Some(section) = item.section.as_deref()
                && active_section != Some(section)
            {
                active_section = Some(section);
                needed = needed
                    .saturating_add(display_width(section))
                    .saturating_add(2);
            }
            needed = needed.saturating_add(tab_pill_width(item));
        }
        needed <= strip_w
    }

    fn emit_full_strip(
        &self,
        start_x: u32,
        strip_right: u32,
        include_sections: bool,
        layout: &mut ComputedLayout,
    ) {
        let mut x = start_x;
        let mut active_section: Option<&str> = None;
        for (idx, item) in self.options.items.iter().enumerate() {
            if include_sections
                && let Some(section) = item.section.as_deref()
                && active_section != Some(section)
            {
                active_section = Some(section);
                let heading = format!("{section}:");
                let hw = display_width(&heading);
                if x.saturating_add(hw).saturating_add(1) <= strip_right {
                    layout
                        .segments
                        .push(DrawSegment::Section { x, text: heading });
                    x = x.saturating_add(hw).saturating_add(1);
                }
            }
            let pill = format!(" {} ", item.label);
            let pw = display_width(&pill);
            if x.saturating_add(pw) > strip_right {
                break;
            }
            layout.segments.push(DrawSegment::Tab {
                x,
                index: idx,
                text: pill,
            });
            layout.hits.push(HitSpan {
                start_x: x,
                width: pw,
                hit: TabBarHit::Tab(idx),
            });
            x = x.saturating_add(pw).saturating_add(1);
        }
    }

    fn emit_overflow_strip(&self, start_x: u32, strip_right: u32, layout: &mut ComputedLayout) {
        let total = self.options.items.len();
        let selected = self.options.selected.min(total.saturating_sub(1));
        let strip_w = strip_right.saturating_sub(start_x);
        if strip_w < 3 {
            return;
        }

        // Reserve space for potential left and right overflow indicators.
        let inner_budget = strip_w.saturating_sub(4);
        let mut scroll = self.scroll_offset.min(selected);

        // Advance scroll until `selected` fits within `inner_budget`.
        while scroll < selected {
            let span_w = self.slice_width(scroll, selected);
            if span_w <= inner_budget {
                break;
            }
            scroll += 1;
        }

        let has_left = scroll > 0;
        let mut x = start_x;
        if has_left {
            layout.segments.push(DrawSegment::PrevOverflow { x });
            layout.hits.push(HitSpan {
                start_x: x,
                width: 1,
                hit: TabBarHit::PrevOverflow,
            });
            x = x.saturating_add(2);
        }

        let mut last_drawn = scroll;
        let mut drew_any = false;
        let right_arrow_x = strip_right.saturating_sub(1);
        for (idx, item) in self.options.items.iter().enumerate().skip(scroll) {
            let pill = format!(" {} ", item.label);
            let pw = display_width(&pill);
            let has_more_after = idx + 1 < total;
            let limit = if has_more_after {
                right_arrow_x.saturating_sub(1)
            } else {
                strip_right
            };
            if x.saturating_add(pw) > limit {
                if !drew_any && limit > x {
                    let avail = limit.saturating_sub(x) as usize;
                    let truncated: String = pill.chars().take(avail).collect();
                    let tw = display_width(&truncated);
                    layout.segments.push(DrawSegment::Tab {
                        x,
                        index: idx,
                        text: truncated,
                    });
                    layout.hits.push(HitSpan {
                        start_x: x,
                        width: tw,
                        hit: TabBarHit::Tab(idx),
                    });
                    last_drawn = idx;
                }
                break;
            }
            layout.segments.push(DrawSegment::Tab {
                x,
                index: idx,
                text: pill,
            });
            layout.hits.push(HitSpan {
                start_x: x,
                width: pw,
                hit: TabBarHit::Tab(idx),
            });
            x = x.saturating_add(pw).saturating_add(1);
            last_drawn = idx;
            drew_any = true;
        }

        if last_drawn + 1 < total {
            layout
                .segments
                .push(DrawSegment::NextOverflow { x: right_arrow_x });
            layout.hits.push(HitSpan {
                start_x: right_arrow_x,
                width: 1,
                hit: TabBarHit::NextOverflow,
            });
        }
        layout.effective_scroll = scroll;
    }

    fn slice_width(&self, from: usize, to_inclusive: usize) -> u32 {
        let mut total: u32 = 0;
        for (offset, item) in self.options.items[from..=to_inclusive].iter().enumerate() {
            if offset > 0 {
                total = total.saturating_add(1);
            }
            total = total.saturating_add(tab_pill_width(item));
        }
        total
    }
}

impl Renderable for TabBarRenderable {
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

    fn on_mouse_default(&mut self, event: &mut RenderableMouseEvent, ctx: &mut RenderContext) {
        if event.kind == RenderableMouseEventType::Down
            && event.button == MouseButton::Left
            && self.handle_click(event.x, event.y).is_some()
        {
            event.stop_propagation();
            event.prevent_default();
            ctx.request_render();
        }
    }

    fn render(&self, buffer: &mut OptimizedBuffer, _delta_time: f64) {
        if let Some((x, y, width)) = self.origin_and_width() {
            self.render_at(buffer, x, y, width);
        }
    }
}
