use super::Renderable;
use super::buffered::BufferedLayerCache;
use super::support::intersect_or_empty;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::buffer::OptimizedBuffer;
use crate::color::Rgba;
use crate::renderer::Rect;
use crate::terminal::Capabilities;

static NEXT_RENDERABLE_HANDLE: AtomicU64 = AtomicU64::new(1);
static NEXT_LISTENER_ID: AtomicU64 = AtomicU64::new(1);

type OnceListener = (ListenerId, Box<dyn FnOnce()>);
type OnListener = (ListenerId, Box<dyn FnMut()>);

/// Closure hook invoked before or after a renderable draws into the frame buffer.
pub type RenderHook = Box<dyn Fn(&mut OptimizedBuffer, f64)>;

/// Stable identity for a retained renderable.
///
/// Upstream OpenTUI removes children by object identity rather than by `id`.
/// Rust callers usually move renderables into the retained tree, so this handle
/// is the explicit object-identity token to keep duplicate-id trees safe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RenderableHandle(u64);

impl RenderableHandle {
    /// Return the raw numeric handle for diagnostics and snapshots.
    #[must_use]
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    #[must_use]
    pub(in crate::retained) fn next() -> Self {
        Self(NEXT_RENDERABLE_HANDLE.fetch_add(1, Ordering::Relaxed))
    }
}

impl fmt::Display for RenderableHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Event emitted by a retained renderable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RenderableEvent {
    /// The renderable began its one-time destruction cleanup.
    Destroyed,
    /// The width or height changed through `set_width` or `set_height` while
    /// the renderable was visible.
    Resized,
}

/// Stable identity for a registered renderable listener.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ListenerId(u64);

impl ListenerId {
    pub(in crate::retained) fn next() -> Self {
        Self(NEXT_LISTENER_ID.fetch_add(1, Ordering::Relaxed))
    }
}

/// Event listeners and per-instance draw hooks owned by one renderable.
#[derive(Default)]
pub struct RenderableListeners {
    once: HashMap<RenderableEvent, Vec<OnceListener>>,
    on: HashMap<RenderableEvent, Vec<OnListener>>,
    render_before: Option<RenderHook>,
    render_after: Option<RenderHook>,
    buffered: bool,
    buffered_cache: RefCell<Option<BufferedLayerCache>>,
    buffered_redraw_requested: Cell<bool>,
}

impl RenderableListeners {
    pub(super) fn once(
        &mut self,
        event: RenderableEvent,
        listener: Box<dyn FnOnce()>,
    ) -> ListenerId {
        let id = ListenerId::next();
        self.once.entry(event).or_default().push((id, listener));
        id
    }

    pub(super) fn on(&mut self, event: RenderableEvent, listener: Box<dyn FnMut()>) -> ListenerId {
        let id = ListenerId::next();
        self.on.entry(event).or_default().push((id, listener));
        id
    }

    pub(super) fn off(&mut self, id: ListenerId) -> bool {
        let mut removed = false;
        for listeners in self.once.values_mut() {
            let previous_len = listeners.len();
            listeners.retain(|(listener_id, _)| *listener_id != id);
            removed |= listeners.len() != previous_len;
        }
        for listeners in self.on.values_mut() {
            let previous_len = listeners.len();
            listeners.retain(|(listener_id, _)| *listener_id != id);
            removed |= listeners.len() != previous_len;
        }
        removed
    }

    /// Set or clear the closure invoked before the renderable draws.
    pub fn set_render_before(&mut self, hook: Option<RenderHook>) {
        self.render_before = hook;
    }

    /// Set or clear the closure invoked after the renderable draws.
    pub fn set_render_after(&mut self, hook: Option<RenderHook>) {
        self.render_after = hook;
    }

    /// Whether a `render_before` closure hook is installed.
    #[must_use]
    pub const fn has_render_before(&self) -> bool {
        self.render_before.is_some()
    }

    /// Whether a `render_after` closure hook is installed.
    #[must_use]
    pub const fn has_render_after(&self) -> bool {
        self.render_after.is_some()
    }

    /// Whether either draw closure hook is installed.
    #[must_use]
    pub(in crate::retained) const fn has_render_hooks(&self) -> bool {
        self.render_before.is_some() || self.render_after.is_some()
    }

    /// Invoke the stored `render_before` closure hook, if one is installed.
    pub(super) fn run_render_before(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        if let Some(hook) = self.render_before.as_deref() {
            hook(buffer, delta_time);
        }
    }

    /// Invoke the stored `render_after` closure hook, if one is installed.
    pub(super) fn run_render_after(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        if let Some(hook) = self.render_after.as_deref() {
            hook(buffer, delta_time);
        }
    }

    /// Run the listeners registered for `event`: `once` listeners first, which
    /// are then removed, then `on` listeners, in registration order.
    pub fn emit(&mut self, event: RenderableEvent) {
        if let Some(listeners) = self.once.remove(&event) {
            for (_, listener) in listeners {
                listener();
            }
        }
        if let Some(listeners) = self.on.get_mut(&event) {
            for (_, listener) in listeners {
                listener();
            }
        }
    }
}

impl fmt::Debug for RenderableListeners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let once_count = self.once.values().map(Vec::len).sum::<usize>();
        let on_count = self.on.values().map(Vec::len).sum::<usize>();
        let has_buffered_cache = self
            .buffered_cache
            .try_borrow()
            .is_ok_and(|slot| slot.is_some());
        f.debug_struct("RenderableListeners")
            .field("once_count", &once_count)
            .field("on_count", &on_count)
            .field("has_render_before", &self.render_before.is_some())
            .field("has_render_after", &self.render_after.is_some())
            .field("buffered", &self.buffered)
            .field("has_buffered_cache", &has_buffered_cache)
            .field(
                "buffered_redraw_requested",
                &self.buffered_redraw_requested.get(),
            )
            .finish()
    }
}

/// Position mode for layout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PositionMode {
    /// Absolute positioning relative to parent.
    #[default]
    Absolute,
    /// Relative to previous sibling (future flexbox support).
    Relative,
}

/// Options for creating a renderable. Mirrors upstream `RenderableOptions`.
#[derive(Clone, Debug)]
pub struct RenderableOptions {
    /// The renderable's ID. This is upstream's `BaseRenderableOptions.id`.
    ///
    /// `None` gives `renderable-<handle>`, where `<handle>` is the new
    /// renderable's [`RenderableHandle`], as upstream gives
    /// `renderable-<num>`. A constructor that takes an explicit ID uses that
    /// ID instead of this field.
    pub id: Option<String>,
    /// Position mode; default [`PositionMode::Absolute`]. Stored only: the
    /// retained tree runs no layout step and the draw walk does not apply it.
    pub position: PositionMode,
    /// Column of the left edge, in frame cells; default 0. It is not an
    /// offset from the parent; a child that a container draws into its own
    /// buffer is placed in that container's content cells.
    pub left: i32,
    /// Row of the top edge, in frame cells; default 0. It is not an offset
    /// from the parent; a child that a container draws into its own buffer is
    /// placed in that container's content cells.
    pub top: i32,
    /// Width in cells; `None` (the default) lets the renderable type choose,
    /// for example by reaching to the frame's right edge.
    pub width: Option<u32>,
    /// Height in cells; `None` (the default) lets the renderable type choose,
    /// for example by reaching to the frame's bottom edge.
    pub height: Option<u32>,
    /// Inset from the parent's right edge, in cells; default `None`. Stored
    /// only: the draw walk does not apply it.
    pub right: Option<i32>,
    /// Inset from the parent's bottom edge, in cells; default `None`. Stored
    /// only: the draw walk does not apply it.
    pub bottom: Option<i32>,
    /// Space above this renderable when a parent stacks its children.
    pub margin_top: i32,
    /// Space to the right when a parent lays out or sizes this renderable.
    pub margin_right: i32,
    /// Space below this renderable when a parent stacks its children.
    pub margin_bottom: i32,
    /// Space to the left when a parent lays out or positions this renderable.
    ///
    /// The retained tree does not lay out siblings on its own. Containers that
    /// stack children decide whether to read these margins; markdown-hosted
    /// blocks are the first such container.
    pub margin_left: i32,
    /// Order among siblings; default 0. Siblings draw in ascending `z_index`,
    /// so a higher value draws on top; equal values keep insertion order.
    pub z_index: i32,
    /// Whether the renderable and its subtree draw and take mouse hits;
    /// default `true`.
    pub visible: bool,
    /// Default foreground color; `None` (the default) lets the renderable
    /// type choose. Types that draw text read it; the tree does not apply it.
    pub fg: Option<Rgba>,
    /// Default background color; `None` (the default) lets the renderable
    /// type choose. Types that draw text read it; the tree does not apply it.
    pub bg: Option<Rgba>,
    /// Bold text; default `false`. Read by types that draw text.
    pub bold: bool,
    /// Italic text; default `false`. Read by types that draw text.
    pub italic: bool,
    /// Underlined text; default `false`. Read by types that draw text.
    pub underline: bool,
    /// Struck-through text; default `false`. Read by types that draw text.
    pub strikethrough: bool,
    /// Dim text; default `false`. Read by types that draw text.
    pub dim: bool,
    /// Blinking text; default `false`. Read by types that draw text.
    pub blink: bool,
    /// Opacity of the renderable and its descendants, from 0.0 (transparent)
    /// to 1.0 (opaque); default 1.0. Construction clamps values outside
    /// `0.0..=1.0` and maps `NaN` to `1.0`.
    pub opacity: f32,
}

impl RenderableOptions {
    /// Set `(left, top)` coordinates in frame (or scroll content) cells.
    #[must_use]
    pub const fn with_position(mut self, left: i32, top: i32) -> Self {
        self.left = left;
        self.top = top;
        self
    }

    /// Set explicit `(width, height)` dimensions in cells.
    #[must_use]
    pub const fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = Some(width);
        self.height = Some(height);
        self
    }

    /// Set explicit width in cells.
    #[must_use]
    pub const fn with_width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    /// Set explicit height in cells.
    #[must_use]
    pub const fn with_height(mut self, height: u32) -> Self {
        self.height = Some(height);
        self
    }

    /// Set sibling z-order (higher draws on top).
    #[must_use]
    pub const fn with_z_index(mut self, z_index: i32) -> Self {
        self.z_index = z_index;
        self
    }

    /// Set initial visibility.
    #[must_use]
    pub const fn with_visible(mut self, visible: bool) -> Self {
        self.visible = visible;
        self
    }

    /// Set default foreground color.
    #[must_use]
    pub const fn with_fg(mut self, fg: Rgba) -> Self {
        self.fg = Some(fg);
        self
    }

    /// Set default background color.
    #[must_use]
    pub const fn with_bg(mut self, bg: Rgba) -> Self {
        self.bg = Some(bg);
        self
    }

    /// Set bold text attribute.
    #[must_use]
    pub const fn with_bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    /// Set italic text attribute.
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Set underline text attribute.
    #[must_use]
    pub const fn with_underline(mut self, underline: bool) -> Self {
        self.underline = underline;
        self
    }

    /// Set dim text attribute.
    #[must_use]
    pub const fn with_dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    /// Set opacity in `0.0..=1.0`.
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

impl Default for RenderableOptions {
    fn default() -> Self {
        Self {
            id: None,
            position: PositionMode::default(),
            left: 0,
            top: 0,
            width: None,
            height: None,
            right: None,
            bottom: None,
            margin_top: 0,
            margin_right: 0,
            margin_bottom: 0,
            margin_left: 0,
            z_index: 0,
            visible: true,
            fg: None,
            bg: None,
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
            dim: false,
            blink: false,
            opacity: 1.0,
        }
    }
}

/// Mutable state shared across the renderable tree.
#[derive(Debug)]
pub struct RenderableState {
    /// Identity of this renderable, unique for the life of the process.
    pub handle: RenderableHandle,
    /// The renderable's ID. IDs need not be unique; lookups by ID take the
    /// first match.
    pub id: String,
    /// How this renderable participates in its parent's layout.
    pub position: PositionMode,
    /// Column of the left edge, in frame cells. It is not an offset from the
    /// parent; a child that a container draws into its own buffer is placed
    /// in that container's content cells.
    pub left: i32,
    /// Row of the top edge, in frame cells. It is not an offset from the
    /// parent; a child that a container draws into its own buffer is placed
    /// in that container's content cells.
    pub top: i32,
    /// Width in cells; `None` lets the renderable type choose, and the default
    /// [`Renderable::hit_rect`] then registers no hit area.
    pub width: Option<u32>,
    /// Height in cells; `None` lets the renderable type choose, and the
    /// default [`Renderable::hit_rect`] then registers no hit area.
    pub height: Option<u32>,
    /// Optional inset from the parent's right edge. Stored for layout engines;
    /// the retained tree does not resolve it on its own.
    pub right: Option<i32>,
    /// Optional inset from the parent's bottom edge. Stored for layout engines;
    /// the retained tree does not resolve it on its own.
    pub bottom: Option<i32>,
    /// Space above, in cells. The draw walk does not apply it; a container
    /// that stacks its children, such as a markdown-hosted block, may read it.
    pub margin_top: i32,
    /// Space to the right, in cells. The draw walk does not apply it; a
    /// container that stacks its children may read it.
    pub margin_right: i32,
    /// Space below, in cells. The draw walk does not apply it; a container
    /// that stacks its children may read it.
    pub margin_bottom: i32,
    /// Space to the left, in cells. The draw walk does not apply it; a
    /// container that stacks its children may read it.
    pub margin_left: i32,
    /// Order among siblings. Siblings draw in ascending `z_index` on every
    /// frame, so a higher value draws on top; equal values keep insertion
    /// order.
    pub z_index: i32,
    /// Whether the renderable and its subtree draw and take mouse hits. The
    /// lifecycle and sideband passes still visit a hidden renderable.
    pub visible: bool,
    /// Default foreground color; `None` lets the renderable type choose.
    /// Types that draw text read it; the tree does not apply it.
    pub fg: Option<Rgba>,
    /// Default background color; `None` lets the renderable type choose.
    /// Types that draw text read it; the tree does not apply it.
    pub bg: Option<Rgba>,
    /// Bold text, read by types that draw text.
    pub bold: bool,
    /// Italic text, read by types that draw text.
    pub italic: bool,
    /// Underlined text, read by types that draw text.
    pub underline: bool,
    /// Struck-through text, read by types that draw text.
    pub strikethrough: bool,
    /// Dim text, read by types that draw text.
    pub dim: bool,
    /// Blinking text, read by types that draw text.
    pub blink: bool,
    /// Opacity from 0.0 (transparent) to 1.0 (opaque). Render commands and
    /// [`CliRenderer`](crate::retained::CliRenderer) apply it through
    /// [`Renderable::render_command_opacity`];
    /// [`Renderable::render_recursive`] does not.
    pub opacity: f32,
    /// Whether the renderable changed since the last drawn frame. It starts
    /// `false`, matching upstream. [`Renderable::mark_dirty`] and the setters
    /// that change what is drawn set it; the retained renderer always paints
    /// its initial frame and clears `dirty` on the whole tree after each
    /// drawn frame.
    pub dirty: bool,
    /// Direct children in insertion order. Each child draws after this
    /// renderable, sorted by `z_index`.
    pub children: Vec<Box<dyn Renderable>>,
    /// Handle of the parent. Adding a child sets it and detaching clears it;
    /// writing it does not move the renderable in any tree.
    pub parent_handle: Option<RenderableHandle>,
    /// Informational only and always `None`: nothing in the crate sets it,
    /// and [`Renderable::set_parent`] does nothing. The parent owns its
    /// children, so use [`RenderableState::parent_handle`] instead.
    pub parent: Option<*mut dyn Renderable>,
    /// Whether [`Renderable::destroy`] has run on this renderable.
    pub destroyed: bool,
    /// Event listeners registered on this renderable.
    pub listeners: RenderableListeners,
}

impl RenderableState {
    /// Start a renderable's one-time destruction.
    ///
    /// Returns `None` if the renderable was already destroyed. Otherwise it
    /// marks the renderable destroyed and hands back its listeners, so the
    /// caller can emit [`RenderableEvent::Destroyed`] before releasing
    /// children, as upstream does. A custom [`Renderable::destroy`] should
    /// start with this call:
    ///
    /// ```ignore
    /// fn destroy(&mut self) {
    ///     let Some(mut listeners) = self.state.begin_destroy() else {
    ///         return;
    ///     };
    ///     listeners.emit(RenderableEvent::Destroyed);
    ///     // release children and other resources here
    /// }
    /// ```
    pub fn begin_destroy(&mut self) -> Option<RenderableListeners> {
        if self.destroyed {
            return None;
        }
        self.destroyed = true;
        self.dirty = true;
        Some(std::mem::take(&mut self.listeners))
    }

    /// Set or clear a closure hook invoked before [`Renderable::render`] draws.
    pub fn set_render_before(&mut self, hook: Option<RenderHook>) {
        self.listeners.set_render_before(hook);
    }

    /// Set or clear a closure hook invoked after [`Renderable::render`] draws.
    pub fn set_render_after(&mut self, hook: Option<RenderHook>) {
        self.listeners.set_render_after(hook);
    }

    /// Install a closure hook invoked before [`Renderable::render`] draws.
    pub fn on_render_before(&mut self, hook: impl Fn(&mut OptimizedBuffer, f64) + 'static) {
        self.listeners.set_render_before(Some(Box::new(hook)));
    }

    /// Install a closure hook invoked after [`Renderable::render`] draws.
    pub fn on_render_after(&mut self, hook: impl Fn(&mut OptimizedBuffer, f64) + 'static) {
        self.listeners.set_render_after(Some(Box::new(hook)));
    }

    pub(in crate::retained) fn is_dirty(&self) -> bool {
        self.dirty || self.listeners.buffered_redraw_requested.get()
    }

    pub(in crate::retained) fn mark_clean(&mut self) {
        self.dirty = false;
        self.listeners.buffered_redraw_requested.set(false);
    }

    /// Whether this renderable renders its subtree into a cached offscreen
    /// buffer before compositing onto the target buffer.
    #[must_use]
    pub const fn is_buffered(&self) -> bool {
        self.listeners.buffered
    }

    /// Enable or disable offscreen buffered compositing for this renderable.
    ///
    /// Disabling buffered mode releases any cached offscreen buffer immediately.
    pub fn set_buffered(&mut self, buffered: bool) {
        if self.listeners.buffered != buffered {
            self.listeners.buffered = buffered;
            if !buffered {
                *self.listeners.buffered_cache.borrow_mut() = None;
                self.listeners.buffered_redraw_requested.set(false);
            } else if let Some(cache) = self.listeners.buffered_cache.borrow_mut().as_mut() {
                cache.valid = false;
            }
            self.dirty = true;
        }
    }

    /// Invalidate an existing offscreen cache and request a redraw.
    pub fn invalidate_buffered_cache(&self) {
        if let Some(cache) = self.listeners.buffered_cache.borrow_mut().as_mut() {
            cache.valid = false;
            self.listeners.buffered_redraw_requested.set(true);
        }
    }

    // A hidden or offscreen layer may miss the requested draw. Its cache
    // must still be invalid when next composited, even after mark_clean.
    pub(in crate::retained) fn has_invalid_buffered_cache(&self) -> bool {
        self.listeners.buffered
            && self
                .listeners
                .buffered_cache
                .try_borrow()
                .is_ok_and(|slot| slot.as_ref().is_some_and(|cache| !cache.valid))
    }

    pub(in crate::retained) fn with_buffered_cache<R>(
        &self,
        f: impl FnOnce(&mut Option<BufferedLayerCache>) -> R,
    ) -> R {
        let mut slot = self.listeners.buffered_cache.borrow_mut();
        f(&mut slot)
    }
}

/// Which kind of text editor a renderable is.
///
/// Reported by [`Renderable::editor_kind`] so a caller can branch on the two
/// editable renderables without downcasting. Key handling genuinely differs
/// between them — Enter submits a single-line input and inserts a newline in a
/// text area — so the distinction has to be askable at runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorKind {
    /// A single-line [`InputRenderable`](crate::retained::InputRenderable).
    Input,
    /// A multi-line [`TextareaRenderable`](crate::retained::TextareaRenderable).
    Textarea,
}

/// What a renderable is told at the start of a retained render pass.
///
/// Passed to [`Renderable::on_lifecycle_pass`]. It carries the frame counter
/// so a renderable can tell one pass from the next — which is the whole point
/// of a per-frame hook that does not also get a clock — and the time since the
/// previous pass, which [`Renderable::render`] already receives.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LifecyclePass {
    /// A monotonic counter, incremented once per retained render pass. The
    /// first pass a renderer runs is frame 1.
    pub frame_id: u64,
    /// Seconds since the previous pass.
    pub delta_time: f64,
}

/// Per-frame sideband byte budget shared across the tree walk so oversized
/// multi-image scenes emit what fits and defer remaining Kitty uploads to
/// subsequent frames (GH #51 / upstream PR #1890).
#[derive(Debug)]
pub struct SidebandBudget {
    /// Maximum wire bytes any single image upload may occupy in one frame.
    single_frame_limit: usize,
    /// Remaining sideband bytes available in the current frame.
    remaining: AtomicUsize,
    /// Set to `true` when at least one upload is deferred to a later frame.
    uploads_deferred: AtomicBool,
}

impl SidebandBudget {
    /// Create a frame sideband budget from the total frame limit and cell reserve.
    pub const fn new(frame_limit: usize, cell_reserve: usize) -> Self {
        let sideband_cap = frame_limit.saturating_sub(cell_reserve);
        Self {
            single_frame_limit: sideband_cap,
            remaining: AtomicUsize::new(sideband_cap),
            uploads_deferred: AtomicBool::new(false),
        }
    }

    /// Maximum wire bytes available to a single image upload in one frame.
    pub const fn single_frame_limit(&self) -> usize {
        self.single_frame_limit
    }

    /// Reserve `bytes` from the current frame's remaining sideband budget.
    pub fn try_reserve(&self, bytes: usize) -> bool {
        let current = self.remaining.load(Ordering::Relaxed);
        if bytes <= current {
            self.remaining.store(current - bytes, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// Deduct mandatory non-deferrable bytes (such as teardowns) from remaining budget.
    pub fn deduct_saturating(&self, bytes: usize) {
        let current = self.remaining.load(Ordering::Relaxed);
        self.remaining
            .store(current.saturating_sub(bytes), Ordering::Relaxed);
    }

    /// Record that an image upload was deferred to a later frame.
    pub fn mark_deferred(&self) {
        self.uploads_deferred.store(true, Ordering::Relaxed);
    }

    /// Whether any upload was deferred during this pass.
    pub fn uploads_deferred(&self) -> bool {
        self.uploads_deferred.load(Ordering::Relaxed)
    }
}

/// What a renderable is told during the per-frame sideband walk.
///
/// Passed to [`Renderable::emit_sideband`]. It runs after
/// [`LifecyclePass`] and shares its frame counter, but carries the frame's
/// terminal capabilities instead of a delta time: protocol-neutral output —
/// a Kitty graphics transfer, for example — must check what the presenting
/// terminal supports before it emits anything.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct SidebandPass<'a> {
    /// The retained render pass this walk runs inside. Same counter as
    /// [`LifecyclePass::frame_id`].
    pub frame_id: u64,
    /// What the presenting terminal (or, headless, the configured
    /// stand-in) supports this frame.
    pub capabilities: &'a Capabilities,
    /// Exact terminal cell size in pixels, when a correlated pixel-size reply
    /// and the text grid make it known.
    pub cell_pixel_size: Option<(u32, u32)>,
    /// The render area's size in cells (width, height), when the renderer
    /// supplies it. A change tells a renderable that the renderer resized,
    /// and a resize clears the screen: a Kitty direct placement must be sent
    /// again after it. `None` from [`SidebandPass::new`].
    pub render_size: Option<(u32, u32)>,
    /// Whether every ancestor of the renderable is visible. The sideband walk
    /// visits hidden subtrees too, so a renderable whose output the terminal
    /// draws apart from cells (a Kitty direct placement) must treat a hidden
    /// ancestor as hiding itself. `true` from [`SidebandPass::new`].
    pub ancestors_visible: bool,
    /// Screen cells added to the renderable's own position. A container that
    /// draws its children at content coordinates, such as a scroll box, sets
    /// it through [`Renderable::child_sideband_pass`]. `(0, 0)` from
    /// [`SidebandPass::new`].
    pub origin: (i32, i32),
    /// The screen cells output drawn apart from cells may cover, or `None`
    /// for the whole screen. `None` from [`SidebandPass::new`].
    pub clip: Option<Rect>,
    /// How many times this process has resumed from a suspend (an explicit
    /// [`CliRenderer::resume`](crate::retained::CliRenderer::resume) or a
    /// job-control `SIGCONT`), as last seen by the renderer. A terminal may
    /// drop every Kitty image while another program has it, and entering the
    /// alternate screen again clears them, so a renderable that sends Kitty
    /// bytes keeps the count of its last transfer and, when this one
    /// differs, transfers and places its picture again. Compare it only for
    /// inequality: it may wrap. `0` from [`SidebandPass::new`].
    pub resume_count: usize,
    /// Shared per-frame sideband byte budget when the renderer enforces a
    /// single-frame output limit (GH #51 / upstream PR #1890).
    pub(crate) budget: Option<&'a SidebandBudget>,
    /// Requested Kitty payload compression policy for this frame's sideband
    /// walk (`o=z` when smaller). Defaults to
    /// [`crate::terminal::graphics::KittyCompression::None`].
    pub kitty_compression: crate::terminal::graphics::KittyCompression,
    /// Shared local-pane Kitty file transfer (`t=f`) staging handle when
    /// `KittyImageTransport::File` is active.
    pub(crate) kitty_file_transport:
        Option<&'a RefCell<crate::retained::kitty_file_transport::KittyFileTransport>>,
    /// Records image placements skipped while the split footer's rows are unknown.
    pub(crate) deferred_image_placement: Option<&'a Cell<bool>>,
}

impl<'a> SidebandPass<'a> {
    /// Construct a sideband pass.
    ///
    /// Both fields are public and read directly; this constructor exists
    /// because `#[non_exhaustive]` blocks the struct literal from outside
    /// this crate, including a renderable's own tests that drive
    /// [`Renderable::emit_sideband`] without a full [`CliRenderer`](crate::retained::CliRenderer) pass.
    #[must_use]
    pub const fn new(frame_id: u64, capabilities: &'a Capabilities) -> Self {
        Self {
            frame_id,
            capabilities,
            cell_pixel_size: None,
            render_size: None,
            ancestors_visible: true,
            origin: (0, 0),
            clip: None,
            resume_count: 0,
            budget: None,
            kitty_compression: crate::terminal::graphics::KittyCompression::None,
            kitty_file_transport: None,
            deferred_image_placement: None,
        }
    }

    /// Record a placement waiting for footer rows, if they are not known yet.
    pub(crate) fn defer_image_placement(&self) -> bool {
        self.deferred_image_placement.is_some_and(|deferred| {
            deferred.set(true);
            true
        })
    }

    /// Attach a shared per-frame sideband byte budget.
    #[must_use]
    pub(crate) const fn with_budget(mut self, budget: Option<&'a SidebandBudget>) -> Self {
        self.budget = budget;
        self
    }

    /// Attach the Kitty payload compression policy for this sideband walk.
    #[must_use]
    pub const fn with_kitty_compression(
        mut self,
        compression: crate::terminal::graphics::KittyCompression,
    ) -> Self {
        self.kitty_compression = compression;
        self
    }

    /// Attach the local-pane Kitty file transfer (`t=f`) staging handle.
    #[must_use]
    pub(crate) const fn with_kitty_file_transport(
        mut self,
        file_transport: Option<
            &'a RefCell<crate::retained::kitty_file_transport::KittyFileTransport>,
        >,
    ) -> Self {
        self.kitty_file_transport = file_transport;
        self
    }

    /// Add a screen offset and narrow the clip, for a container's children.
    ///
    /// The offsets add to [`SidebandPass::origin`]. The clip is in screen
    /// cells and is intersected with the current one as given, as
    /// [`HitRegistration::with_space`](crate::retained::HitRegistration::with_space) does; a `None` clip keeps the current
    /// one. Clips that do not overlap give an empty clip, which hides all
    /// output drawn apart from cells.
    #[must_use]
    pub fn within(mut self, dx: i32, dy: i32, clip: Option<Rect>) -> Self {
        self.origin = (
            self.origin.0.saturating_add(dx),
            self.origin.1.saturating_add(dy),
        );
        self.clip = match (self.clip, clip) {
            (Some(current), Some(next)) => Some(intersect_or_empty(current, next)),
            (current, None) => current,
            (None, next) => next,
        };
        self
    }

    /// Attach whether every ancestor of the renderable is visible.
    #[must_use]
    pub const fn with_ancestors_visible(mut self, visible: bool) -> Self {
        self.ancestors_visible = visible;
        self
    }

    /// Attach the render area's size in cells.
    #[must_use]
    pub const fn with_render_size(mut self, size: Option<(u32, u32)>) -> Self {
        self.render_size = size;
        self
    }

    /// Attach an exact terminal cell pixel size.
    #[must_use]
    pub const fn with_cell_pixel_size(mut self, size: Option<(u32, u32)>) -> Self {
        self.cell_pixel_size = size;
        self
    }
}
