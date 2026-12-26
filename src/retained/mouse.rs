//! Mouse events and retained hit registration.

use crate::input::KeyModifiers;
use crate::renderer::{HitGrid, Rect};
use crate::retained::base::{Renderable, RenderableHandle};
use crate::terminal::{MouseButton, MouseEvent, MouseEventKind};
use std::collections::HashMap;

/// Mouse event kind delivered to a retained renderable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RenderableMouseEventType {
    /// A button press.
    Down,
    /// A button release.
    Up,
    /// Pointer motion with no button held.
    Move,
    /// Pointer motion with a button held, or after a press on a renderable with no release yet.
    Drag,
    /// Sent to the captured renderable when the button is released at the end of a drag.
    DragEnd,
    /// Sent to the renderable under the pointer when a drag ends on it; `source` names the dragged renderable.
    /// A drag that ends over its source, or over a node inside it, sends no drop.
    Drop,
    /// The pointer entered this renderable.
    Over,
    /// The pointer left this renderable.
    Out,
    /// A mouse-wheel step; `scroll` carries the direction.
    Scroll,
}

/// Direction of a mouse-wheel event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScrollDirection {
    /// Wheel moved up.
    Up,
    /// Wheel moved down.
    Down,
    /// Wheel tilted left.
    Left,
    /// Wheel tilted right.
    Right,
}

impl ScrollDirection {
    /// The direction a wheel step scrolls with `shift` held or not: Shift
    /// turns up to left, down to right, right to down and left to up
    /// (upstream `wheelDirection`, `scroll-chain.ts`).
    pub(crate) const fn turned_by_shift(self, shift: bool) -> Self {
        if !shift {
            return self;
        }
        match self {
            Self::Up => Self::Left,
            Self::Down => Self::Right,
            Self::Right => Self::Down,
            Self::Left => Self::Up,
        }
    }
}

/// Mouse-wheel direction and cell delta.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScrollInfo {
    /// Direction the wheel moved.
    pub direction: ScrollDirection,
    /// Step count in cells; the dispatcher sets 1 for each terminal wheel event.
    pub delta: u32,
}

/// Mouse event delivered through the retained renderable tree.
///
/// This is upstream's `MouseEvent` (`renderer.ts:610-654` at the stable pin
/// `da5507e1`, `renderer.ts:653-698` at the reviewed head `32d67005`).
/// Upstream `new MouseEvent(target, { type, button, x, y, modifiers, scroll,
/// source, isDragging })` is [`RenderableMouseEvent::new`] with `kind`,
/// `button`, `x` and `y`, followed by [`with_target`](Self::with_target),
/// [`with_modifiers`](Self::with_modifiers), [`with_scroll`](Self::with_scroll),
/// [`with_source`](Self::with_source) and
/// [`with_dragging`](Self::with_dragging) for the attributes that are set.
///
/// `target`, `current_target` and `source` are [`RenderableHandle`] values,
/// not references to renderables: the renderer owns the tree, so a handler
/// identifies a renderable by its handle. `button` is a [`MouseButton`] whose
/// discriminants are upstream's button numbers. `modifiers` holds the shift,
/// alt and ctrl flags, and an absent upstream `isDragging` is `false`.
///
/// [`CliRenderer::dispatch_mouse`](crate::retained::CliRenderer::dispatch_mouse)
/// delivers the event to the target and then to each parent up to the root,
/// as upstream's `Renderable.processMouseEvent` does.
/// [`stop_propagation`](Self::stop_propagation) ends that walk after the
/// current renderable's hooks. The dispatcher also sets `current_target` at
/// each step. That field is reviewed head only: `32d67005` has it, and the
/// stable pin `da5507e1` does not.
///
/// [`prevent_default`](Self::prevent_default) keeps a press from clearing the
/// selection. A press of any button clears it, as at `da5507e1`; the reviewed
/// head clears it on a left-button press only. Upstream's other default
/// action, focusing on a left-button press, does not exist here; see
/// [`CliRendererConfig::auto_focus`](crate::retained::CliRendererConfig::auto_focus).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderableMouseEvent {
    /// Event kind, which the dispatcher derives from the terminal event and the pointer state.
    pub kind: RenderableMouseEventType,
    /// Button pressed, released or held; [`MouseButton::None`] for motion with no button.
    pub button: MouseButton,
    /// Pointer column in screen cells, counted from 0 at the left edge.
    pub x: u32,
    /// Pointer row in screen cells, counted from 0; in split-footer mode it counts from the footer's top row.
    pub y: u32,
    /// Shift, alt and ctrl keys held during the event.
    pub modifiers: KeyModifiers,
    /// Wheel direction and delta for a scroll event; `None` for every other kind.
    pub scroll: Option<ScrollInfo>,
    /// Renderable the event was dispatched to; `None` until a dispatch or [`with_target`](Self::with_target) sets it.
    pub target: Option<RenderableHandle>,
    /// Renderable whose hooks run at the current step of the bubbling walk; `None` outside a dispatch.
    pub current_target: Option<RenderableHandle>,
    /// Renderable a drag started on, set on drop events and on over events during a drag; `None` otherwise.
    pub source: Option<RenderableHandle>,
    /// Whether the event belongs to a text-selection drag; `false` by default.
    pub is_dragging: bool,
    propagation_stopped: bool,
    default_prevented: bool,
    /// Offset from `current_target`'s coordinate space to screen cells.
    space_offset: (i64, i64),
    /// Renderable that took this wheel step; see [`take_scroll`](Self::take_scroll).
    scroll_taker: Option<RenderableHandle>,
}

impl RenderableMouseEvent {
    /// Build an event for `target` from a terminal mouse event.
    ///
    /// `kind` may differ from the terminal event's own kind: the dispatcher
    /// derives drag, drag-end, drop, over and out from the pointer state.
    pub(crate) fn from_terminal(
        raw: &MouseEvent,
        kind: RenderableMouseEventType,
        target: RenderableHandle,
        source: Option<RenderableHandle>,
        is_dragging: bool,
    ) -> Self {
        Self {
            kind,
            button: raw.button,
            x: raw.x,
            y: raw.y,
            modifiers: mouse_modifiers(raw),
            scroll: scroll_info(raw),
            target: Some(target),
            current_target: None,
            source,
            is_dragging,
            propagation_stopped: false,
            default_prevented: false,
            space_offset: (0, 0),
            scroll_taker: None,
        }
    }

    /// Build an event outside a dispatch, for a test or a caller that drives
    /// a renderable's handlers itself.
    ///
    /// The event has no modifiers, scroll, target, current target or source,
    /// is not a drag, and has neither propagation nor the default action
    /// stopped. Set the rest with the `with_*` methods or the public fields.
    #[must_use]
    pub const fn new(kind: RenderableMouseEventType, button: MouseButton, x: u32, y: u32) -> Self {
        Self {
            kind,
            button,
            x,
            y,
            modifiers: KeyModifiers::empty(),
            scroll: None,
            target: None,
            current_target: None,
            source: None,
            is_dragging: false,
            propagation_stopped: false,
            default_prevented: false,
            space_offset: (0, 0),
            scroll_taker: None,
        }
    }

    /// Set the modifier keys held during the event.
    #[must_use]
    pub const fn with_modifiers(mut self, modifiers: KeyModifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    /// Set the renderable the event was dispatched to.
    #[must_use]
    pub const fn with_target(mut self, target: RenderableHandle) -> Self {
        self.target = Some(target);
        self
    }

    /// Set the wheel direction and delta of a scroll event.
    #[must_use]
    pub const fn with_scroll(mut self, scroll: ScrollInfo) -> Self {
        self.scroll = Some(scroll);
        self
    }

    /// Set the renderable a drag started on, as a drop event carries it.
    #[must_use]
    pub const fn with_source(mut self, source: RenderableHandle) -> Self {
        self.source = Some(source);
        self
    }

    /// Mark the event as part of a drag.
    #[must_use]
    pub const fn with_dragging(mut self, is_dragging: bool) -> Self {
        self.is_dragging = is_dragging;
        self
    }

    /// Prevent the renderer's post-dispatch default action.
    pub const fn prevent_default(&mut self) {
        self.default_prevented = true;
    }

    /// Stop this event from bubbling to another parent.
    pub const fn stop_propagation(&mut self) {
        self.propagation_stopped = true;
    }

    /// Whether a handler prevented the renderer's default action.
    #[must_use]
    pub const fn default_prevented(&self) -> bool {
        self.default_prevented
    }

    /// Whether a handler stopped parent propagation.
    #[must_use]
    pub const fn propagation_stopped(&self) -> bool {
        self.propagation_stopped
    }

    /// Mark this wheel step as taken by the current target, so scrollers
    /// further out leave it alone; upstream `scrollOnce` (`scroll-chain.ts`).
    ///
    /// A hook that scrolls calls this when its node takes the step. The event
    /// still bubbles, so outer hooks still see it; only scrolling stops.
    /// Outside a dispatch, with no current target, the taker is the target.
    pub const fn take_scroll(&mut self) {
        self.scroll_taker = match self.current_target {
            Some(handle) => Some(handle),
            None => self.target,
        };
    }

    /// The renderable that took this wheel step, or `None` when no node has.
    ///
    /// The walk runs from the target up to the root, so `Some` means a node
    /// inside the current target took the step: a scroller skips the step
    /// then. One wheel step moves only the innermost scroller that can move
    /// that way (upstream 6fff9169).
    #[must_use]
    pub const fn scroll_taker(&self) -> Option<RenderableHandle> {
        self.scroll_taker
    }

    /// Set the offset from the current target's coordinate space to screen
    /// cells. The dispatcher sets it at each step of the walk.
    pub(crate) const fn set_space_offset(&mut self, offset: (i64, i64)) {
        self.space_offset = offset;
    }

    /// The pointer in the current target's coordinate space, the space of its
    /// `left` and `top`. Inside a scroll box this is a content position; the
    /// screen position is `x` and `y`.
    pub(crate) fn local_position(&self) -> (i64, i64) {
        (
            i64::from(self.x).saturating_sub(self.space_offset.0),
            i64::from(self.y).saturating_sub(self.space_offset.1),
        )
    }
}

/// Result of dispatching one terminal mouse event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MouseDispatch {
    /// Primary renderable that received the terminal event.
    pub target: Option<RenderableHandle>,
    /// Whether at least one renderable mouse hook ran.
    pub handled: bool,
}

/// Where a visible renderable sits on screen before clipping.
///
/// Selection measures from a renderable's true origin, as upstream measures
/// from `renderable.x` and `renderable.y`. The hit grid's clipped rectangle
/// starts lower when a scroll box hides the renderable's first rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlacedRect {
    pub(crate) x: i64,
    pub(crate) y: i64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    /// Offset from the renderable's coordinate space to screen cells. It is
    /// nonzero inside a scroll box, whose children use content coordinates.
    pub(crate) space_offset: (i64, i64),
}

impl PlacedRect {
    /// Whether this rectangle shares a cell with `other`.
    pub(crate) fn overlaps(&self, other: Rect) -> bool {
        let right = self.x.saturating_add(i64::from(self.width));
        let bottom = self.y.saturating_add(i64::from(self.height));
        let other_right = i64::from(other.x).saturating_add(i64::from(other.width));
        let other_bottom = i64::from(other.y).saturating_add(i64::from(other.height));
        self.x < other_right
            && i64::from(other.x) < right
            && self.y < other_bottom
            && i64::from(other.y) < bottom
    }

    /// Whether this rectangle shares a cell with an inclusive signed screen
    /// rectangle `(min_x, min_y, max_x, max_y)`.
    pub(crate) fn overlaps_signed(
        &self,
        (min_x, min_y, max_x, max_y): (i64, i64, i64, i64),
    ) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let right = self.x.saturating_add(i64::from(self.width));
        let bottom = self.y.saturating_add(i64::from(self.height));
        let other_right = max_x.saturating_add(1);
        let other_bottom = max_y.saturating_add(1);
        self.x < other_right && min_x < right && self.y < other_bottom && min_y < bottom
    }

    /// A screen cell relative to this rectangle's origin.
    pub(crate) fn local(&self, x: i64, y: i64) -> (i32, i32) {
        let clamp = |value: i64| {
            i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
        };
        (
            clamp(x.saturating_sub(self.x)),
            clamp(y.saturating_sub(self.y)),
        )
    }
}

/// Per-frame registration state used by [`Renderable::register_hits`].
pub struct HitRegistration<'a> {
    grid: &'a mut HitGrid,
    handles: &'a mut Vec<RenderableHandle>,
    rects: &'a mut HashMap<RenderableHandle, PlacedRect>,
    frame_width: u32,
    frame_height: u32,
    captured: Option<RenderableHandle>,
    offset_x: i64,
    offset_y: i64,
    clip: Option<Rect>,
    fill_grid: bool,
    record_offscreen_rects: bool,
}

impl<'a> HitRegistration<'a> {
    pub(crate) fn new(
        grid: &'a mut HitGrid,
        handles: &'a mut Vec<RenderableHandle>,
        rects: &'a mut HashMap<RenderableHandle, PlacedRect>,
        frame_width: u32,
        frame_height: u32,
        captured: Option<RenderableHandle>,
    ) -> Self {
        Self {
            grid,
            handles,
            rects,
            frame_width,
            frame_height,
            captured,
            offset_x: 0,
            offset_y: 0,
            clip: Some(Rect::new(0, 0, frame_width, frame_height)),
            fill_grid: true,
            record_offscreen_rects: false,
        }
    }

    /// Record placements without filling the hit grid, for a renderer whose
    /// mouse tracking is off. Selection still measures from the placements.
    pub(crate) const fn without_hit_grid(mut self) -> Self {
        self.fill_grid = false;
        self
    }

    /// Keep unclipped placement rectangles for scrolled-off nodes while
    /// preserving clipped pointer hit-testing (used while a selection is
    /// active so multi-screen scroll selections retain scrolled-off rows).
    pub(crate) const fn with_offscreen_rects(mut self, enabled: bool) -> Self {
        self.record_offscreen_rects = enabled;
        self
    }

    /// Register one renderable rectangle in the current coordinate space.
    pub fn register(&mut self, handle: RenderableHandle, rect: Rect) {
        let placed = PlacedRect {
            x: i64::from(rect.x).saturating_add(self.offset_x),
            y: i64::from(rect.y).saturating_add(self.offset_y),
            width: rect.width,
            height: rect.height,
            space_offset: (self.offset_x, self.offset_y),
        };
        if self.record_offscreen_rects {
            self.rects.insert(handle, placed);
        }
        let Some(rect) = self.resolve_rect(rect) else {
            return;
        };
        if !self.record_offscreen_rects {
            self.rects.insert(handle, placed);
        }
        if !self.fill_grid || Some(handle) == self.captured {
            return;
        }
        let Ok(id) = u32::try_from(self.handles.len()) else {
            return;
        };
        self.handles.push(handle);
        self.grid
            .register(rect.x, rect.y, rect.width, rect.height, id);
    }

    /// Convert a rectangle in the current coordinate space to its clipped frame rectangle.
    #[must_use]
    pub fn resolve_rect(&self, rect: Rect) -> Option<Rect> {
        let left = i64::from(rect.x).saturating_add(self.offset_x);
        let top = i64::from(rect.y).saturating_add(self.offset_y);
        let right = left.saturating_add(i64::from(rect.width));
        let bottom = top.saturating_add(i64::from(rect.height));
        let frame_right = i64::from(self.frame_width);
        let frame_bottom = i64::from(self.frame_height);
        let clip = self.clip?;
        let clip_right = i64::from(clip.x.saturating_add(clip.width));
        let clip_bottom = i64::from(clip.y.saturating_add(clip.height));
        let clipped_left = left.max(0).max(i64::from(clip.x));
        let clipped_top = top.max(0).max(i64::from(clip.y));
        let clipped_right = right.min(frame_right).min(clip_right);
        let clipped_bottom = bottom.min(frame_bottom).min(clip_bottom);
        if clipped_right <= clipped_left || clipped_bottom <= clipped_top {
            return None;
        }
        Some(Rect::new(
            u32::try_from(clipped_left).ok()?,
            u32::try_from(clipped_top).ok()?,
            u32::try_from(clipped_right - clipped_left).ok()?,
            u32::try_from(clipped_bottom - clipped_top).ok()?,
        ))
    }

    /// Register children in the same stable z-order used for rendering.
    pub fn register_children(
        &mut self,
        children: &[Box<dyn Renderable>],
        frame_width: u32,
        frame_height: u32,
    ) {
        crate::retained::base::for_each_in_z_order(children, |child| {
            child.register_hits(self, frame_width, frame_height);
        });
    }

    /// Register only the children whose content-space bounds intersect
    /// `[vx0, vx1) x [vy0, vy1)`, preserving stable z-order.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::retained) fn register_children_culled(
        &mut self,
        children: &[Box<dyn Renderable>],
        frame_width: u32,
        frame_height: u32,
        content_width: u32,
        content_height: u32,
        vx0: u32,
        vy0: u32,
        vx1: u32,
        vy1: u32,
    ) {
        if self.record_offscreen_rects {
            self.register_children(children, frame_width, frame_height);
            return;
        }
        crate::retained::base::for_each_in_z_order(children, |child| {
            if crate::retained::base::subtree_intersects_viewport(
                child,
                vx0,
                vy0,
                vx1,
                vy1,
                content_width,
                content_height,
            ) {
                child.register_hits(self, frame_width, frame_height);
            }
        });
    }

    /// Run a child registration walk with an added coordinate offset and frame-space clip.
    pub fn with_space(
        &mut self,
        offset_x: i64,
        offset_y: i64,
        clip: Option<Rect>,
        register: impl FnOnce(&mut Self),
    ) {
        let previous_offset_x = self.offset_x;
        let previous_offset_y = self.offset_y;
        let previous_clip = self.clip;
        self.offset_x = self.offset_x.saturating_add(offset_x);
        self.offset_y = self.offset_y.saturating_add(offset_y);
        self.clip = match (self.clip, clip) {
            (Some(current), Some(next)) => intersect_rect(current, next),
            _ => None,
        };
        register(self);
        self.offset_x = previous_offset_x;
        self.offset_y = previous_offset_y;
        self.clip = previous_clip;
    }
}

fn intersect_rect(left: Rect, right: Rect) -> Option<Rect> {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let max_x = left
        .x
        .saturating_add(left.width)
        .min(right.x.saturating_add(right.width));
    let max_y = left
        .y
        .saturating_add(left.height)
        .min(right.y.saturating_add(right.height));
    (max_x > x && max_y > y).then(|| Rect::new(x, y, max_x - x, max_y - y))
}

pub(crate) fn scroll_info(event: &MouseEvent) -> Option<ScrollInfo> {
    let direction = match event.kind {
        MouseEventKind::ScrollUp => ScrollDirection::Up,
        MouseEventKind::ScrollDown => ScrollDirection::Down,
        MouseEventKind::ScrollLeft => ScrollDirection::Left,
        MouseEventKind::ScrollRight => ScrollDirection::Right,
        MouseEventKind::Press | MouseEventKind::Release | MouseEventKind::Move => return None,
    };
    Some(ScrollInfo {
        direction,
        delta: 1,
    })
}

pub(crate) fn mouse_modifiers(event: &MouseEvent) -> KeyModifiers {
    let mut modifiers = KeyModifiers::empty();
    modifiers.set(KeyModifiers::SHIFT, event.shift);
    modifiers.set(KeyModifiers::ALT, event.alt);
    modifiers.set(KeyModifiers::CTRL, event.ctrl);
    modifiers
}
