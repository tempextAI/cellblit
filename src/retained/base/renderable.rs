use super::support::{for_each_in_z_order, render_children};
use super::{
    EditorKind, LifecyclePass, ListenerId, PositionMode, RenderHook, RenderableEvent,
    RenderableHandle, RenderableState, SidebandPass, rect_from_box, setters, tree,
};

use crate::buffer::{ClipRect, OptimizedBuffer};
use crate::renderer::{FrameSideband, Rect};
use crate::retained::context::RenderContext;
use crate::retained::mouse::{HitRegistration, RenderableMouseEvent};
use crate::retained::render_command::{
    RenderCommand, buffered_layer_bounds, collect_render_commands,
};
use crate::retained::selection::LocalSelectionBounds;
/// The core trait for all renderables. Provides tree management,
/// dirty tracking, and the render hook.
pub trait Renderable: std::fmt::Debug {
    /// The shared state that the default methods read.
    fn state(&self) -> &RenderableState;
    /// The shared state that the default methods write. A direct write does
    /// not mark the renderable dirty or raise any event.
    fn state_mut(&mut self) -> &mut RenderableState;

    /// Return `self` as `&dyn std::any::Any` for typed downcasting, or `None`
    /// when an external implementation does not opt in.
    ///
    /// All built-in concrete renderables in this crate override this to return
    /// `Some(self)`.
    fn as_any(&self) -> Option<&dyn std::any::Any> {
        None
    }

    /// Mutable counterpart to [`Renderable::as_any`].
    ///
    /// All built-in concrete renderables in this crate override this to return
    /// `Some(self)`.
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        None
    }

    /// The renderable's ID, from [`RenderableState::id`].
    fn id(&self) -> &str {
        &self.state().id
    }

    /// The renderable's handle, from [`RenderableState::handle`].
    fn handle(&self) -> RenderableHandle {
        self.state().handle
    }

    /// The parent's handle, or `None` when the renderable is not a child.
    fn parent_handle(&self) -> Option<RenderableHandle> {
        self.state().parent_handle
    }

    /// Store the parent's handle. The tree methods call this on attach and
    /// detach; it does not move the renderable in any tree.
    fn set_parent_handle(&mut self, parent: Option<RenderableHandle>) {
        self.state_mut().parent_handle = parent;
    }

    /// Called when this renderable is detached from its parent.
    ///
    /// This mirrors upstream OpenTUI's `onRemove` lifecycle hook. It is a
    /// no-op by default so renderables only override it when they own cleanup
    /// work such as unregistering external state.
    fn on_remove(&mut self) {}

    /// Whether this renderable is a boxless [`FragmentRenderable`](crate::retained::FragmentRenderable).
    ///
    /// Fragments own no geometry, paint, clip, opacity, or hit area; their
    /// children participate directly in the parent's rendering, hit testing,
    /// and scroll resolution (`anomalyco/opentui` PR `#2201`).
    fn is_fragment(&self) -> bool {
        false
    }

    /// Whether [`Renderable::destroy`] has run on this renderable.
    ///
    /// A destroyed renderable is not removed from memory and its methods still
    /// work; this reports that its children were released and that whoever
    /// owns it is finished with it. It becomes true exactly once, on the first
    /// `destroy`, and never returns to false.
    fn is_destroyed(&self) -> bool {
        self.state().destroyed
    }

    /// Called once per retained render pass, before anything is drawn.
    ///
    /// This is the hook upstream calls `onLifecyclePass`. It takes `&mut self`
    /// where [`Renderable::render`] takes `&self`, so a renderable can advance
    /// its own state here — a cursor blink, an animation step, a queue drained
    /// into the tree — instead of reaching for interior mutability inside a
    /// draw. It runs on the whole tree, visible or not, because a hidden
    /// renderable still ages.
    ///
    /// It is a no-op by default, so no existing implementation is affected.
    /// This is a notification, not a frame loop: the crate still prescribes
    /// none, and the pass happens when the application renders.
    fn on_lifecycle_pass(&mut self, _pass: LifecyclePass) {}

    /// Called once per retained render pass with renderer state and requests.
    ///
    /// The default preserves existing [`Renderable::on_lifecycle_pass`]
    /// overrides. New renderables can override this method when they need the
    /// context.
    fn on_lifecycle_pass_with_context(&mut self, pass: LifecyclePass, _ctx: &mut RenderContext) {
        self.on_lifecycle_pass(pass);
    }

    /// Called once per retained render pass, after the lifecycle pass and
    /// before anything is drawn, to append protocol-neutral terminal output
    /// that must travel around this frame's cell ANSI.
    ///
    /// This is the hook a renderable such as
    /// [`SurfaceRenderable`](crate::retained::SurfaceRenderable) uses to
    /// transfer a Kitty graphics image before the frame's cells are written.
    /// It runs on the whole tree, visible or not — a hidden renderable's
    /// image still needs its lifecycle honored — and takes `&mut self`
    /// because a renderable tracks what it has already transmitted.
    ///
    /// A no-op by default, so no existing implementation is affected.
    fn emit_sideband(&mut self, _pass: SidebandPass<'_>, _out: &mut FrameSideband) {}

    /// The sideband pass this renderable's children receive.
    ///
    /// A container that draws its children at content coordinates returns
    /// `pass` moved by its content offset and clipped to its viewport, with
    /// [`SidebandPass::within`], as it does for their cells and hits. The
    /// default returns `pass` unchanged.
    fn child_sideband_pass<'a>(&self, pass: SidebandPass<'a>) -> SidebandPass<'a> {
        pass
    }

    /// The bytes that clear what this renderable has on screen if it
    /// vanished now, or `None` when it has nothing to clear.
    ///
    /// The retained renderer records this after each
    /// [`Renderable::emit_sideband`] call and sends the recorded bytes once,
    /// in the frame after the renderable leaves the tree, before that frame's
    /// other sideband output. It sends them only for a renderable that left
    /// the tree. A renderable that stays in the tree must send its own
    /// take-down bytes from [`Renderable::emit_sideband`], for example when
    /// it is hidden, destroyed, or loses its image; a change of this value to
    /// `None` sends nothing.
    ///
    /// `None` by default, so no existing implementation is affected.
    fn teardown_sideband(&self) -> Option<FrameSideband> {
        None
    }

    /// Whether this renderable renders its subtree into a cached offscreen
    /// buffer before compositing onto the parent buffer.
    fn is_buffered(&self) -> bool {
        self.state().is_buffered()
    }

    /// Enable or disable offscreen buffered compositing for this renderable.
    ///
    /// When enabled on a node with explicit non-zero `width` and `height`,
    /// `RenderCommand` execution renders the node and its subtree at full
    /// opacity into an isolated cached offscreen buffer (reused while the
    /// subtree remains clean and unchanged in geometry) and composites the
    /// flattened layer onto the parent buffer in one pass.
    fn set_buffered(&mut self, buffered: bool) {
        self.state_mut().set_buffered(buffered);
    }

    /// Invalidate an existing offscreen cache and request a redraw.
    fn invalidate_buffered_cache(&self) {
        self.state().invalidate_buffered_cache();
    }

    /// Which kind of text editor this renderable is, or `None` for the
    /// renderables that are not editors — which is nearly all of them, hence
    /// the default.
    fn editor_kind(&self) -> Option<EditorKind> {
        None
    }

    /// Whether this renderable holds secret/masked content that redacted frame
    /// exports must mask even while revealed on screen (`anomalyco/rune` #6044).
    fn is_secure_redacted(&self) -> bool {
        false
    }

    /// Whether this renderable currently owns a selection.
    fn has_selection(&self) -> bool {
        false
    }

    /// Clear this renderable's selection, if it has one.
    fn clear_selection(&mut self) {}

    /// Whether this renderable participates in renderer-level selection.
    fn selectable(&self) -> bool {
        false
    }

    /// Whether a local cell may begin renderer-level selection.
    fn should_start_selection(&self, _local_x: i32, _local_y: i32) -> bool {
        false
    }

    /// Apply or clear renderer-level selection and report whether text is selected.
    fn on_selection_changed(&mut self, _selection: Option<&LocalSelectionBounds>) -> bool {
        false
    }

    /// Text currently selected by the renderer-level selection.
    fn selection_text(&self) -> Option<String> {
        None
    }

    /// Handle caller-defined mouse behavior for this renderable.
    fn on_mouse_event(&mut self, _event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {}

    /// Handle built-in mouse behavior after the caller-defined handler.
    fn on_mouse_default(&mut self, _event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {}

    /// Rectangle this renderable occupies in frame or parent-content cells.
    fn hit_rect(&self, _frame_width: u32, _frame_height: u32) -> Option<Rect> {
        rect_from_box(
            self.state().left,
            self.state().top,
            self.state().width?,
            self.state().height?,
        )
    }

    /// Register this renderable and its descendants for mouse hit testing.
    ///
    /// When rendered into an offscreen layer, the renderable and its children
    /// are clipped to the layer's bounds. A [`Renderable::scissor_rect`] clip
    /// further clips only the children. A clip with a zero width or height
    /// registers no children.
    /// Upstream applies the clip's size to its hit grid. At `da5507e1` it
    /// places that hit clip at the renderable's own position, so an inset clip
    /// is offset from the drawn clip. This method places it at the clip's own
    /// position: reviewed head behavior (upstream fix `010c07df`, #1441).
    fn register_hits(
        &self,
        registration: &mut HitRegistration<'_>,
        frame_width: u32,
        frame_height: u32,
    ) {
        if !self.visible() {
            return;
        }
        let register = |registration: &mut HitRegistration<'_>| {
            let state = self.state();
            let zero_sized = state.width == Some(0) || state.height == Some(0);
            if !zero_sized && let Some(rect) = self.hit_rect(frame_width, frame_height) {
                registration.register(self.handle(), rect);
            }
            let children = &state.children;
            let Some(clip) = self.scissor_rect() else {
                registration.register_children(children, frame_width, frame_height);
                return;
            };
            if let Some(frame_clip) = rect_from_box(clip.x, clip.y, clip.width, clip.height)
                .and_then(|rect| registration.resolve_rect(rect))
            {
                registration.with_space(0, 0, Some(frame_clip), |registration| {
                    registration.register_children(children, frame_width, frame_height);
                });
            }
        };
        if self.is_buffered()
            && !self.is_fragment()
            && let Some(bounds) = buffered_layer_bounds(self)
        {
            if let Some(frame_clip) = rect_from_box(bounds.x, bounds.y, bounds.width, bounds.height)
                .and_then(|rect| registration.resolve_rect(rect))
            {
                registration.with_space(0, 0, Some(frame_clip), register);
            }
        } else {
            register(registration);
        }
    }

    /// Register a listener that runs once for `event`.
    fn once(&mut self, event: RenderableEvent, listener: Box<dyn FnOnce()>) -> ListenerId {
        self.state_mut().listeners.once(event, listener)
    }

    /// Register a listener that runs each time `event` is emitted.
    fn on(&mut self, event: RenderableEvent, listener: Box<dyn FnMut()>) -> ListenerId {
        self.state_mut().listeners.on(event, listener)
    }

    /// Remove a listener by identity.
    fn off(&mut self, id: ListenerId) -> bool {
        self.state_mut().listeners.off(id)
    }

    /// Whether this renderable itself changed or requested a buffered redraw.
    fn is_dirty(&self) -> bool {
        self.state().is_dirty()
    }

    /// Mark this renderable as changed since the last drawn frame.
    fn mark_dirty(&mut self) {
        self.state_mut().dirty = true;
    }

    /// Whether this renderable or any descendant is dirty.
    ///
    /// Upstream #1147 / PR #1173: a dirty mark reached the renderer only by
    /// walking *up* the parent chain, so a node detached mid-update — the
    /// normal state during a list re-key — marked itself and told nobody, and
    /// the screen froze while the data kept changing. This walk goes downward
    /// from wherever it is asked, so a mark cannot be stranded behind a broken
    /// link: re-attach the subtree and the mark comes back with it.
    ///
    /// `CliRenderer` uses this flag for damaged-row band repainting on
    /// small-change frames (disable with `CliRenderer::set_band_repaint(false)`
    /// for custom renderables that mutate visuals from `delta_time` without
    /// marking dirty) and, when `CliRenderer::set_reuse_clean_frames(true)` is
    /// enabled, to skip unchanged frames entirely. Applications can also read
    /// it to skip work when nothing changed.
    fn is_subtree_dirty(&self) -> bool {
        self.is_dirty()
            || self
                .state()
                .children
                .iter()
                .any(|child| child.is_subtree_dirty())
    }

    /// Clear this renderable's dirty flag and redraw request; its children
    /// keep theirs. The retained renderer calls this on the whole tree after
    /// it draws a frame.
    fn mark_clean(&mut self) {
        self.state_mut().mark_clean();
    }

    /// Whether this renderable and its subtree draw and take mouse hits.
    fn visible(&self) -> bool {
        self.state().visible
    }

    /// Show or hide this renderable and its subtree. Marks it dirty only when
    /// the value changes.
    fn set_visible(&mut self, v: bool) {
        if self.state().visible != v {
            self.state_mut().visible = v;
            self.mark_dirty();
        }
    }

    /// Column of the left edge, in frame cells; not an offset from the
    /// parent.
    fn left(&self) -> i32 {
        self.state().left
    }

    /// Row of the top edge, in frame cells; not an offset from the parent.
    fn top(&self) -> i32 {
        self.state().top
    }

    /// The stored position mode. The draw walk does not apply it.
    fn position_mode(&self) -> PositionMode {
        self.state().position
    }

    /// The stored inset from the parent's right edge, in cells. The draw
    /// walk does not apply it.
    fn right(&self) -> Option<i32> {
        self.state().right
    }

    /// The stored inset from the parent's bottom edge, in cells. The draw
    /// walk does not apply it.
    fn bottom(&self) -> Option<i32> {
        self.state().bottom
    }

    /// Set the left column and top row, in frame cells. Marks the renderable
    /// dirty only when either value changes; it does not call
    /// [`Renderable::on_resize`] or move the children.
    fn set_position(&mut self, left: i32, top: i32) {
        let state = self.state_mut();
        if state.left != left || state.top != top {
            state.left = left;
            state.top = top;
            self.mark_dirty();
        }
    }

    /// Set the opacity, clamped to `0.0..=1.0`.
    ///
    /// Upstream `set opacity` (`Renderable.ts`) clamps the value and requests
    /// a render only when it differs. Here a change calls
    /// [`Renderable::mark_dirty`]. A NaN argument changes nothing, where
    /// upstream stores it. Initial opacity passed through
    /// [`RenderableOptions`](super::RenderableOptions) is also clamped to
    /// `0.0..=1.0`, mapping NaN to `1.0`.
    fn set_opacity(&mut self, opacity: f32) {
        setters::set_opacity(self, opacity);
    }

    /// Set the z-index that orders this renderable among its siblings.
    ///
    /// Upstream `set zIndex` stores the value and requests a render only on a
    /// change. Here a change calls [`Renderable::mark_dirty`]; the draw walk
    /// orders the children by z-index on every frame.
    fn set_z_index(&mut self, z_index: i32) {
        setters::set_z_index(self, z_index);
    }

    /// Set the stored width.
    ///
    /// Upstream `set width` returns early when the value is unchanged. A
    /// change calls [`Renderable::mark_dirty`] and, while the renderable is
    /// visible, calls [`Renderable::on_resize`] and emits
    /// [`RenderableEvent::Resized`].
    fn set_width(&mut self, width: Option<u32>) {
        setters::set_width(self, width);
    }

    /// Set the stored height.
    ///
    /// Upstream `set height` returns early when the value is unchanged. A
    /// change calls [`Renderable::mark_dirty`] and, while the renderable is
    /// visible, calls [`Renderable::on_resize`] and emits
    /// [`RenderableEvent::Resized`].
    fn set_height(&mut self, height: Option<u32>) {
        setters::set_height(self, height);
    }

    /// Set the ID.
    ///
    /// Upstream `set id` stores the ID and does not request a render, so this
    /// method leaves the dirty flag as it is.
    fn set_id(&mut self, id: &str) {
        setters::set_id(self, id);
    }

    /// Hook called with the stored width and height after a resize.
    ///
    /// The default does nothing; nodes override it. This is the Rust form of
    /// upstream `onResize`. Upstream raises `onResize` from `updateFromLayout`
    /// when the computed size changes while the node is visible. The retained
    /// tree has no layout step, so the stored size is both the request and the
    /// result, and the notice comes from [`Renderable::set_width`] and
    /// [`Renderable::set_height`] instead. Writes through
    /// [`Renderable::state_mut`] raise nothing; for example,
    /// [`LineNumberRenderable`](crate::retained::LineNumberRenderable) placing
    /// its target does not call this hook.
    fn on_resize(&mut self, _width: Option<u32>, _height: Option<u32>) {}

    /// The order among siblings; higher values draw on top.
    fn z_index(&self) -> i32 {
        self.state().z_index
    }

    /// The stored width in cells, or `None` when the renderable type
    /// chooses its own.
    fn width(&self) -> Option<u32> {
        self.state().width
    }

    /// The stored height in cells, or `None` when the renderable type
    /// chooses its own.
    fn height(&self) -> Option<u32> {
        self.state().height
    }

    // Tree management

    /// Append `child` as the last direct child and return its index in
    /// [`Renderable::children`]. Sets the child's parent handle and marks
    /// this renderable dirty. Unlike [`Renderable::add_at`], it does not
    /// refuse a destroyed child.
    fn add(&mut self, mut child: Box<dyn Renderable>) -> usize {
        child.set_parent_handle(Some(self.handle()));
        let idx = self.state_mut().children.len();
        self.state_mut().children.push(child);
        self.mark_dirty();
        idx
    }

    /// Append `child` as [`Renderable::add`] does and return the child's
    /// handle instead of its index.
    fn add_with_handle(&mut self, child: Box<dyn Renderable>) -> RenderableHandle {
        let handle = child.handle();
        self.add(child);
        handle
    }

    /// Detach and drop the first direct child whose ID is `id`. The child
    /// gets [`Renderable::on_remove`] but not [`Renderable::destroy`]. Does
    /// nothing when no direct child has that ID.
    fn remove(&mut self, id: &str) {
        let position = self
            .state()
            .children
            .iter()
            .position(|child| child.id() == id);
        if let Some(position) = position {
            drop(self.detach_child_at(position));
        }
    }

    /// Detach and drop the direct child whose handle is `handle`, as
    /// [`Renderable::remove`] does. Returns `false` when no direct child has
    /// that handle.
    fn remove_handle(&mut self, handle: RenderableHandle) -> bool {
        tree::find_handle_from_ends(&self.state().children, handle).is_some_and(|position| {
            drop(self.detach_child_at(position));
            true
        })
    }

    /// Detach the direct child whose handle is `handle` and return it to the
    /// caller, or `None` when no direct child has that handle.
    fn detach_handle(&mut self, handle: RenderableHandle) -> Option<Box<dyn Renderable>> {
        let position = tree::find_handle_from_ends(&self.state().children, handle)?;
        Some(self.detach_child_at(position))
    }

    /// Detach and return the direct child at `position` in
    /// [`Renderable::children`]. Clears its parent handle, calls its
    /// [`Renderable::on_remove`], and marks this renderable dirty.
    ///
    /// # Panics
    ///
    /// Panics if `position` is not less than [`Renderable::children_count`].
    fn detach_child_at(&mut self, position: usize) -> Box<dyn Renderable> {
        tree::detach_child_at(self, position)
    }

    /// Detach and drop every direct child in one O(n) pass, returning the
    /// count removed. Detaches all children before calling each child's
    /// [`Renderable::on_remove`] hook in insertion order, so hooks observe an
    /// empty parent list. Keeps an already-empty parent clean.
    fn clear_children(&mut self) -> usize {
        tree::clear_children(self)
    }

    /// The first direct child whose ID is `id`, or `None`. Deeper
    /// descendants are not searched; see [`Renderable::find_descendant`].
    fn get_renderable(&self, id: &str) -> Option<&(dyn Renderable + '_)> {
        self.state()
            .children
            .iter()
            .find(|child| child.id() == id)
            .map(std::convert::AsRef::as_ref)
    }

    /// Mutable form of [`Renderable::get_renderable`].
    fn get_renderable_mut(&mut self, id: &str) -> Option<&mut (dyn Renderable + '_)> {
        for child in &mut self.state_mut().children {
            if child.id() == id {
                return Some(child.as_mut());
            }
        }
        None
    }

    /// The direct child whose handle is `handle`, or `None`. Deeper
    /// descendants are not searched.
    fn get_renderable_by_handle(&self, handle: RenderableHandle) -> Option<&(dyn Renderable + '_)> {
        self.state()
            .children
            .iter()
            .find(|child| child.handle() == handle)
            .map(std::convert::AsRef::as_ref)
    }

    /// Mutable form of [`Renderable::get_renderable_by_handle`].
    fn get_renderable_by_handle_mut(
        &mut self,
        handle: RenderableHandle,
    ) -> Option<&mut (dyn Renderable + '_)> {
        for child in &mut self.state_mut().children {
            if child.handle() == handle {
                return Some(child.as_mut());
            }
        }
        None
    }

    /// For the upstream `insertBefore(obj, anchor)` form, which refuses rather
    /// than appends, see [`Renderable::insert_before_handle`].
    fn insert_before(&mut self, child: Box<dyn Renderable>, anchor_id: &str) {
        let mut child = child;
        child.set_parent_handle(Some(self.handle()));
        let pos = self
            .state_mut()
            .children
            .iter()
            .position(|c| c.id() == anchor_id);
        if let Some(pos) = pos {
            self.state_mut().children.insert(pos, child);
        } else {
            self.state_mut().children.push(child);
        }
        self.mark_dirty();
    }

    /// Insert `child` at `index` in [`children`](Renderable::children), the
    /// form of upstream `add(obj, index)`.
    ///
    /// A destroyed `child` is refused. When `index` names an existing child,
    /// that child is the anchor and the call behaves as
    /// [`insert_before_handle`](Renderable::insert_before_handle), so a
    /// destroyed anchor is refused too. Any larger `index` appends.
    ///
    /// `Ok` carries the child's new position in `children()`; this node then
    /// becomes the child's parent and is marked dirty. `Err` hands the child
    /// back unchanged and leaves this node untouched, where upstream returns
    /// -1.
    fn add_at(
        &mut self,
        child: Box<dyn Renderable>,
        index: usize,
    ) -> Result<usize, Box<dyn Renderable>> {
        tree::add_at(self, child, index)
    }

    /// Insert `child` before the direct child whose handle is `anchor`, the
    /// form of upstream `insertBefore(obj, anchor)`.
    ///
    /// Refused, in upstream order: a destroyed `child`; a destroyed anchor;
    /// an `anchor` that is not the handle of a direct child; a `child` whose
    /// own handle is `anchor`. Unlike [`insert_before`](Renderable::insert_before),
    /// a missing anchor never appends.
    ///
    /// `Ok` carries the child's new position in `children()`, which is the
    /// anchor's old position; this node then becomes the child's parent and is
    /// marked dirty. `Err` hands the child back unchanged and leaves this node
    /// untouched, where upstream returns -1.
    fn insert_before_handle(
        &mut self,
        child: Box<dyn Renderable>,
        anchor: RenderableHandle,
    ) -> Result<usize, Box<dyn Renderable>> {
        tree::insert_before_handle(self, child, anchor)
    }

    /// The direct children in insertion order, not draw order.
    fn children(&self) -> &[Box<dyn Renderable>] {
        &self.state().children
    }

    /// The number of direct children.
    fn children_count(&self) -> usize {
        self.state().children.len()
    }

    /// The first descendant whose ID is `id`, searched depth-first with each
    /// child before its own children, or `None`. This renderable itself is
    /// not checked.
    fn find_descendant(&self, id: &str) -> Option<&dyn Renderable> {
        for child in &self.state().children {
            if child.id() == id {
                return Some(child.as_ref());
            }
            if let Some(found) = child.find_descendant(id) {
                return Some(found);
            }
        }
        None
    }

    /// Mutable form of [`Renderable::find_descendant`].
    fn find_descendant_mut(&mut self, id: &str) -> Option<&mut dyn Renderable> {
        for child in &mut self.state_mut().children {
            if child.id() == id {
                return Some(child.as_mut());
            }
            if let Some(found) = child.find_descendant_mut(id) {
                return Some(found);
            }
        }
        None
    }

    /// Clear [`RenderableState::parent`] to `None`. The tree tracks parents
    /// through [`RenderableState::parent_handle`] rather than raw parent
    /// pointers.
    fn set_parent(&mut self) {
        self.state_mut().parent = None;
    }

    /// Destroy this renderable once; later calls do nothing.
    ///
    /// The default marks it destroyed and dirty, emits
    /// [`RenderableEvent::Destroyed`] to its listeners, then detaches every
    /// child with [`Renderable::on_remove`] and drops them without destroying
    /// them. Use [`Renderable::destroy_recursive`] to destroy the subtree.
    fn destroy(&mut self) {
        let Some(mut listeners) = self.state_mut().begin_destroy() else {
            return;
        };
        listeners.emit(RenderableEvent::Destroyed);
        for child in &mut self.state_mut().children {
            child.set_parent_handle(None);
            child.on_remove();
        }
        self.state_mut().children.clear();
    }

    /// Destroy every descendant, each one after its own children, then this
    /// renderable.
    fn destroy_recursive(&mut self) {
        for child in &mut self.state_mut().children {
            child.destroy_recursive();
        }
        self.destroy();
    }

    // Rendering

    /// Draw this renderable into `buffer`.
    ///
    /// # Why this is infallible
    ///
    /// A fallible signature was considered and declined (the attribution half
    /// of upstream PR #1313/#1314). Drawing is a total operation here: every
    /// write goes through [`OptimizedBuffer`], which clips to its own bounds
    /// rather than failing, so no implementation has anything to report. A
    /// `Result` would add an error type with no producer that every implementer
    /// would close with `Ok(())`.
    ///
    /// It would also give up what this signature guarantees: a child that
    /// cannot fail can never abort a frame or blank the screen, which is the
    /// symptom the upstream change exists to contain. Fallibility in this crate
    /// stays where the I/O is — [`Renderer::try_present`](crate::Renderer::try_present)
    /// reports a frame error to the caller with the terminal error intact. An
    /// implementation that does fallible work of its own resolves it before the
    /// frame and draws a fallback here.
    fn render(&self, buffer: &mut OptimizedBuffer, delta_time: f64);

    /// Draw before [`Renderable::render`], into the same buffer.
    ///
    /// This is upstream's `renderBefore` hook. The default invokes any closure
    /// attached via [`Renderable::set_render_before`] or
    /// [`Renderable::on_render_before`], so built-in renderables support
    /// per-instance draw hooks without subclassing. Custom [`Renderable`]
    /// implementations may also override this method directly. It runs in
    /// [`Renderable::render_recursive`] and for each [`RenderCommand::Render`].
    /// Like `render`, it may only draw.
    fn render_before(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.state().listeners.run_render_before(buffer, delta_time);
    }

    /// Draw after [`Renderable::render`], into the same buffer.
    ///
    /// This is upstream's `renderAfter` hook. The default invokes any closure
    /// attached via [`Renderable::set_render_after`] or
    /// [`Renderable::on_render_after`]. It runs where
    /// [`Renderable::render_before`] runs.
    fn render_after(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        self.state().listeners.run_render_after(buffer, delta_time);
    }

    /// Set or clear a per-instance closure hook invoked before
    /// [`Renderable::render`] draws, marking the renderable dirty.
    ///
    /// Stored in [`RenderableState::listeners`] so built-in renderables can
    /// attach draw hooks and trait objects (`&mut dyn Renderable`) remain
    /// supported. Pass `None` to clear the hook.
    fn set_render_before(&mut self, hook: Option<RenderHook>) {
        self.state_mut().listeners.set_render_before(hook);
        self.mark_dirty();
    }

    /// Set or clear a per-instance closure hook invoked after
    /// [`Renderable::render`] draws, marking the renderable dirty.
    ///
    /// Stored in [`RenderableState::listeners`] so built-in renderables can
    /// attach draw hooks and trait objects (`&mut dyn Renderable`) remain
    /// supported. Pass `None` to clear the hook.
    fn set_render_after(&mut self, hook: Option<RenderHook>) {
        self.state_mut().listeners.set_render_after(hook);
        self.mark_dirty();
    }

    /// Install a per-instance closure hook invoked before
    /// [`Renderable::render`] draws, marking the renderable dirty.
    fn on_render_before(&mut self, hook: impl Fn(&mut OptimizedBuffer, f64) + 'static)
    where
        Self: Sized,
    {
        self.set_render_before(Some(Box::new(hook)));
    }

    /// Install a per-instance closure hook invoked after
    /// [`Renderable::render`] draws, marking the renderable dirty.
    fn on_render_after(&mut self, hook: impl Fn(&mut OptimizedBuffer, f64) + 'static)
    where
        Self: Sized,
    {
        self.set_render_after(Some(Box::new(hook)));
    }

    /// The rectangle that clips this renderable's children, or `None` when
    /// children may draw outside it.
    ///
    /// `None` is upstream's `overflow: "visible"`, the default. A renderable
    /// whose upstream counterpart hides overflow returns its clip rectangle,
    /// in the coordinates its parent draws in; upstream's `getScissorRect`
    /// returns the renderable's own position and size. Every returned
    /// rectangle is applied as it is. A rectangle with a zero width or height
    /// hides every child, as upstream's zero-area clip does. Upstream pushes
    /// no clip when the renderable itself has a zero width or height
    /// (`Renderable.ts:1423`), so a type returns `None` in that case. The
    /// renderable itself is not clipped by its own rectangle. The clip
    /// applies to drawing in [`Renderable::render_recursive`] and in the
    /// render commands, and to hit testing in [`Renderable::register_hits`].
    fn scissor_rect(&self) -> Option<ClipRect> {
        None
    }

    /// The opacity that the render commands apply to this renderable and its
    /// descendants.
    ///
    /// The default is [`RenderableState::opacity`], which upstream pushes in
    /// the same place. A type that applies its own opacity in
    /// [`Renderable::render`] returns 1.0, so the render commands do not
    /// apply it a second time. Its descendants then get none of its opacity,
    /// where upstream's push covers the whole subtree.
    fn render_command_opacity(&self) -> f32 {
        self.state().opacity
    }

    /// Append the render commands for this renderable's children.
    ///
    /// The default appends each child's commands with
    /// [`collect_render_commands`], in the stable z-order that
    /// [`Renderable::render_recursive`] uses. A type that draws its children
    /// itself must draw them from [`Renderable::render`] and override this
    /// method to append nothing, as
    /// [`ScrollBoxRenderable`](crate::retained::ScrollBoxRenderable) does.
    /// Upstream's counterpart is the child walk of `updateLayout` together
    /// with `_getVisibleChildren`.
    fn collect_child_render_commands<'a>(&'a self, commands: &mut Vec<RenderCommand<'a>>) {
        for_each_in_z_order(&self.state().children, |child| {
            collect_render_commands(child, commands);
        });
    }

    /// Draw this renderable and its visible descendants into `buffer`.
    ///
    /// The default draws [`Renderable::render_before`],
    /// [`Renderable::render`], and [`Renderable::render_after`], then the
    /// children in stable z-order, inside [`Renderable::scissor_rect`] when it
    /// returns a clip. It does not apply
    /// [`Renderable::render_command_opacity`]; the render commands do. A type
    /// that overrides this method must call the draw hooks itself.
    fn render_recursive(&self, buffer: &mut OptimizedBuffer, delta_time: f64) {
        if !self.visible() {
            return;
        }
        let state = self.state();
        if state.width != Some(0) && state.height != Some(0) {
            self.render_before(buffer, delta_time);
            self.render(buffer, delta_time);
            self.render_after(buffer, delta_time);
        }
        let children = &state.children;
        if let Some(clip) = self.scissor_rect() {
            buffer.push_scissor(clip);
            render_children(children, buffer, delta_time);
            buffer.pop_scissor();
        } else {
            render_children(children, buffer, delta_time);
        }
    }

    /// The rows this renderable draws at `width` cells when its height is
    /// automatic, or `None` when it cannot say.
    ///
    /// A container that reserves rows for a node of automatic height, such
    /// as a Markdown block hosted by a render-node hook, reads this when
    /// [`Renderable::height`] is `None`. The default returns `None`.
    fn measured_height(&self, _width: u32) -> Option<u32> {
        None
    }

    /// Re-measure cached text layouts when the session's width method changes (GH #83).
    fn on_width_method_changed(&mut self, _method: crate::unicode::WidthMethod) {}

    /// Find the first direct child with ID `id` and downcast it to `T`.
    fn get_as<T: 'static>(&self, id: &str) -> Option<&T>
    where
        Self: Sized,
    {
        self.get_renderable(id)?.downcast_ref::<T>()
    }

    /// Find the first direct child with ID `id` and mutably downcast it to `T`.
    fn get_as_mut<T: 'static>(&mut self, id: &str) -> Option<&mut T>
    where
        Self: Sized,
    {
        self.get_renderable_mut(id)?.downcast_mut::<T>()
    }

    /// Find the direct child with `handle` and downcast it to `T`.
    fn get_by_handle_as<T: 'static>(&self, handle: RenderableHandle) -> Option<&T>
    where
        Self: Sized,
    {
        self.get_renderable_by_handle(handle)?.downcast_ref::<T>()
    }

    /// Find the direct child with `handle` and mutably downcast it to `T`.
    fn get_by_handle_as_mut<T: 'static>(&mut self, handle: RenderableHandle) -> Option<&mut T>
    where
        Self: Sized,
    {
        self.get_renderable_by_handle_mut(handle)?
            .downcast_mut::<T>()
    }

    /// Search descendants depth-first for ID `id` and downcast the match to `T`.
    fn find_descendant_as<T: 'static>(&self, id: &str) -> Option<&T>
    where
        Self: Sized,
    {
        self.find_descendant(id)?.downcast_ref::<T>()
    }

    /// Search descendants depth-first for ID `id` and mutably downcast the match to `T`.
    fn find_descendant_as_mut<T: 'static>(&mut self, id: &str) -> Option<&mut T>
    where
        Self: Sized,
    {
        self.find_descendant_mut(id)?.downcast_mut::<T>()
    }

    /// Bounds in content cells that this renderable itself may paint into,
    /// used by viewport culling (GH #39).
    ///
    /// Returns `Some(Rect)` when known (with a zero-area rect meaning nothing
    /// is painted), or `None` when unbounded so culling keeps the node
    /// conservatively. Renderables whose [`render`](Self::render) method can
    /// paint beyond explicit `width`/`height` override this.
    fn paint_bounds(&self, frame_width: u32, frame_height: u32) -> Option<Rect> {
        let state = self.state();
        if let (Some(w), Some(h)) = (state.width, state.height) {
            if w == 0 || h == 0 {
                return Some(Rect::new(0, 0, 0, 0));
            }
            return Some(
                super::rect_from_box(state.left, state.top, w, h)
                    .unwrap_or_else(|| Rect::new(0, 0, 0, 0)),
            );
        }
        self.hit_rect(frame_width, frame_height)
    }
}

impl dyn Renderable + '_ {
    /// Downcast this renderable to concrete type `T`, or `None` if it is a
    /// different type or does not implement [`Renderable::as_any`].
    #[must_use]
    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.as_any()?.downcast_ref::<T>()
    }

    /// Mutably downcast this renderable to concrete type `T`, or `None` if it
    /// is a different type or does not implement [`Renderable::as_any_mut`].
    #[must_use]
    pub fn downcast_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.as_any_mut()?.downcast_mut::<T>()
    }
}
