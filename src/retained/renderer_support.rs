use super::{
    BTreeMap, CliRenderer, CliRendererConfig, FrameSideband, HashMap, LifecyclePass,
    LocalSelectionBounds, MouseButton, MouseEvent, MouseEventKind, PlacedRect, RenderContext,
    Renderable, RenderableHandle, RenderableMouseEventType, Selection, SidebandPass, io,
};

pub fn create_cli_renderer(width: u32, height: u32) -> io::Result<CliRenderer> {
    CliRenderer::with_terminal(width, height)
}

/// Create a terminal-backed renderer from a Rust-native config object.
///
/// The size is used as given. Upstream `createCliRenderer` takes the
/// terminal's size first; [`create_cli_renderer_sized_to_terminal`] does the
/// same.
///
/// # Errors
///
/// Propagates the terminal setup error from the primitive renderer.
pub fn create_cli_renderer_with_config(config: CliRendererConfig) -> io::Result<CliRenderer> {
    CliRenderer::with_terminal_config(config)
}

/// Create a terminal-backed renderer sized as upstream `createCliRenderer`
/// sizes one.
///
/// Each dimension comes from the size stdout's terminal reports, then from
/// `config`, then from 80 by 24; see [`CliRendererConfig::sized_to_terminal`].
/// When stdout is not a terminal, neither dimension comes from the terminal,
/// as in upstream. When the terminal reports one zero dimension,
/// [`terminal_size`](crate::terminal::terminal_size) returns an error, so
/// neither dimension comes from it either; upstream would still use the
/// nonzero one. Construction then continues as in
/// [`create_cli_renderer_with_config`], so [`CliRenderer::config`] reports
/// the chosen size.
///
/// Upstream returns a `Promise` that resolves once terminal setup is done.
/// This function is synchronous: the setup writes are done when it returns,
/// and the `Err` it returns takes the place of a rejected promise. Upstream's
/// `--delay-start` command-line flag is not read; the frame scheduler and
/// other asynchronous behavior belong to the TypeScript compatibility layer.
///
/// # Errors
///
/// Propagates the terminal setup error from the primitive renderer. As
/// upstream destroys a partly set-up renderer before it rethrows, the
/// terminal dropped on the error path restores what the earlier setup
/// writes changed.
pub fn create_cli_renderer_sized_to_terminal(config: CliRendererConfig) -> io::Result<CliRenderer> {
    let terminal = crate::terminal::terminal_size().ok();
    CliRenderer::with_terminal_config(config.sized_to_terminal(terminal))
}

/// Create a renderer with no terminal I/O, `width` by `height` cells, and every other option at its [`CliRendererConfig`] default.
///
/// Each axis is clamped to 1 through 65535 cells, and the cell count is capped to keep the buffer allocation bounded.
#[must_use]
pub fn create_headless_renderer(width: u32, height: u32) -> CliRenderer {
    CliRenderer::new(width, height)
}

/// Create a terminal-backed renderer from a config object and a separate
/// option set.
///
/// # Errors
///
/// Propagates the terminal setup error from the primitive renderer.
#[deprecated(
    since = "0.9.0",
    note = "the two structs were folded into one; use create_cli_renderer_with_config"
)]
pub fn create_cli_renderer_with_options(
    config: CliRendererConfig,
    options: CliRendererConfig,
) -> io::Result<CliRenderer> {
    #[expect(
        deprecated,
        reason = "deprecated forwarder for a deprecated entry point"
    )]
    CliRenderer::with_terminal_config_and_options(config, options)
}

/// Create a renderer with no terminal I/O from `config`, as [`CliRenderer::from_config_headless`] does.
///
/// The size and background color are applied; the other options are carried, not applied, and read back with [`CliRenderer::config`].
#[must_use]
pub fn create_headless_renderer_with_config(config: CliRendererConfig) -> CliRenderer {
    CliRenderer::from_config_headless(config)
}

/// Create a headless renderer from a config object and a separate option set.
#[deprecated(
    since = "0.9.0",
    note = "the two structs were folded into one; use create_headless_renderer_with_config"
)]
#[must_use]
pub fn create_headless_renderer_with_options(
    config: CliRendererConfig,
    options: CliRendererConfig,
) -> CliRenderer {
    #[expect(
        deprecated,
        reason = "deprecated forwarder for a deprecated entry point"
    )]
    CliRenderer::from_config_headless_with_options(config, options)
}

pub(super) fn propagate_width_method_recursive(
    renderable: &mut dyn Renderable,
    method: crate::unicode::WidthMethod,
) {
    renderable.on_width_method_changed(method);
    for child in &mut renderable.state_mut().children {
        propagate_width_method_recursive(child.as_mut(), method);
    }
}

/// Run the lifecycle hook on a renderable and then on its children, parent
/// first, in child order. The whole tree is walked whether or not a renderable
/// is visible: a hidden renderable still ages.
pub(super) fn lifecycle_pass_recursive(
    renderable: &mut dyn Renderable,
    pass: LifecyclePass,
    context: &mut RenderContext,
) {
    renderable.on_width_method_changed(context.width_method());
    renderable.on_lifecycle_pass_with_context(pass, context);
    let state = renderable.state_mut();
    for child in &mut state.children {
        lifecycle_pass_recursive(child.as_mut(), pass, context);
    }
}

pub(super) fn has_selection_recursive(renderable: &dyn Renderable) -> bool {
    renderable.has_selection()
        || renderable
            .state()
            .children
            .iter()
            .any(|child| has_selection_recursive(child.as_ref()))
}

pub(super) fn clear_selection_recursive(renderable: &mut dyn Renderable) {
    renderable.clear_selection();
    for child in &mut renderable.state_mut().children {
        clear_selection_recursive(child.as_mut());
    }
}

pub(super) fn raw_event_kind(event: &MouseEvent, button_pressed: bool) -> RenderableMouseEventType {
    match event.kind {
        MouseEventKind::Press => RenderableMouseEventType::Down,
        MouseEventKind::Release => RenderableMouseEventType::Up,
        MouseEventKind::Move if event.button != MouseButton::None || button_pressed => {
            RenderableMouseEventType::Drag
        }
        MouseEventKind::Move => RenderableMouseEventType::Move,
        MouseEventKind::ScrollUp
        | MouseEventKind::ScrollDown
        | MouseEventKind::ScrollLeft
        | MouseEventKind::ScrollRight => RenderableMouseEventType::Scroll,
    }
}

pub(super) fn mouse_bubble_chain(
    root: &dyn Renderable,
    target: RenderableHandle,
) -> Vec<RenderableHandle> {
    fn path_to(
        renderable: &dyn Renderable,
        target: RenderableHandle,
        path: &mut Vec<RenderableHandle>,
    ) -> bool {
        path.push(renderable.handle());
        if renderable.handle() == target {
            return true;
        }
        for child in &renderable.state().children {
            if path_to(child.as_ref(), target, path) {
                return true;
            }
        }
        path.truncate(path.len().saturating_sub(1));
        false
    }

    let mut path = Vec::new();
    if path_to(root, target, &mut path) {
        path.reverse();
        path
    } else {
        Vec::new()
    }
}

pub(super) fn find_renderable_by_handle_mut(
    renderable: &mut dyn Renderable,
    target: RenderableHandle,
) -> Option<&mut dyn Renderable> {
    if renderable.handle() == target {
        return Some(renderable);
    }
    for child in &mut renderable.state_mut().children {
        if let Some(found) = find_renderable_by_handle_mut(child.as_mut(), target) {
            return Some(found);
        }
    }
    None
}

pub(super) fn find_renderable_by_handle(
    renderable: &dyn Renderable,
    target: RenderableHandle,
) -> Option<&dyn Renderable> {
    if renderable.handle() == target {
        return Some(renderable);
    }
    for child in &renderable.state().children {
        if let Some(found) = find_renderable_by_handle(child.as_ref(), target) {
            return Some(found);
        }
    }
    None
}

pub(super) fn renderable_path(
    root: &dyn Renderable,
    target: RenderableHandle,
) -> Vec<RenderableHandle> {
    fn visit(
        renderable: &dyn Renderable,
        target: RenderableHandle,
        path: &mut Vec<RenderableHandle>,
    ) -> bool {
        path.push(renderable.handle());
        if renderable.handle() == target {
            return true;
        }
        for child in &renderable.state().children {
            if visit(child.as_ref(), target, path) {
                return true;
            }
        }
        path.truncate(path.len().saturating_sub(1));
        false
    }

    let mut path = Vec::new();
    visit(root, target, &mut path);
    path
}

pub(super) fn notify_selection_recursive(
    renderable: &mut dyn Renderable,
    rects: &HashMap<RenderableHandle, PlacedRect>,
    bounds: (i64, i64, i64, i64),
    selection: &Selection,
    selected: &mut Vec<RenderableHandle>,
    touched: &mut Vec<RenderableHandle>,
) {
    let handle = renderable.handle();
    let placed = rects
        .get(&handle)
        .copied()
        .filter(|rect| rect.overlaps_signed(bounds));
    let overlaps = placed.is_some();
    if let Some(rect) = placed
        && renderable.selectable()
    {
        let (anchor_x, anchor_y) = rect.local(
            i64::from(selection.anchor_screen.0),
            i64::from(selection.anchor_screen.1),
        );
        let (focus_x, focus_y) =
            rect.local(i64::from(selection.focus.0), i64::from(selection.focus.1));
        let local = LocalSelectionBounds {
            anchor_x,
            anchor_y,
            focus_x,
            focus_y,
            is_start: selection.is_start,
            is_dragging: selection.is_dragging,
            behavior: selection.behavior,
        };
        if renderable.on_selection_changed(Some(&local)) {
            selected.push(handle);
        }
        touched.push(handle);
    }
    if overlaps || renderable.parent_handle().is_none() {
        // Keep the scrolled-off anchor, but don't select unseen children
        // beyond the opposite edge just because the pointer left the box.
        let bounds = if let Some(rect) = placed
            && let Some(scroll) = renderable.downcast_ref::<crate::retained::ScrollBoxRenderable>()
        {
            let (ax, ay) = selection.anchor_screen;
            let right = rect
                .x
                .saturating_add(i64::from(scroll.viewport_width()) - 1);
            let bottom = rect
                .y
                .saturating_add(i64::from(scroll.viewport_height()) - 1);
            (
                bounds.0.max(rect.x.min(i64::from(ax))),
                bounds.1.max(rect.y.min(i64::from(ay))),
                bounds.2.min(right.max(i64::from(ax))),
                bounds.3.min(bottom.max(i64::from(ay))),
            )
        } else {
            bounds
        };
        for child in &mut renderable.state_mut().children {
            notify_selection_recursive(child.as_mut(), rects, bounds, selection, selected, touched);
        }
    }
}

/// Walk the tree for this frame's sideband and prepend the teardown bytes of
/// every node that left the tree since the previous walk.
///
/// `teardowns` holds the previous walk's teardown record and `fresh` is
/// scratch space; on return `teardowns` holds this walk's record. The walk
/// drops the previous entry of every node it visits, so what remains belongs
/// to nodes that left the tree. A node still in the tree never has its stored
/// bytes sent, even when its teardown became `None`: it sends its own
/// take-down bytes from [`Renderable::emit_sideband`]. Teardown bytes go
/// before the tree's own output so a stale delete never clears a new image
/// that reuses the same caller id in this frame. Returns the combined
/// sideband and whether any node in the tree is dirty.
pub(super) fn collect_frame_sideband(
    root: &mut dyn Renderable,
    pass: SidebandPass<'_>,
    teardowns: &mut BTreeMap<RenderableHandle, FrameSideband>,
    fresh: &mut BTreeMap<RenderableHandle, FrameSideband>,
) -> (FrameSideband, bool) {
    fresh.clear();
    // Deduct teardowns for nodes that left the tree BEFORE walking the live
    // tree so newly uploaded images see the true remaining frame budget.
    if let Some(budget) = pass.budget
        && !teardowns.is_empty()
    {
        let mut removed_bytes = 0_usize;
        for (handle, bytes) in teardowns.iter() {
            if find_renderable_by_handle(root, *handle).is_none() {
                removed_bytes = removed_bytes.saturating_add(bytes.byte_len());
            }
        }
        budget.deduct_saturating(removed_bytes);
    }
    let mut tree = FrameSideband::default();
    let dirty = emit_sideband_recursive(root, pass, &mut tree, teardowns, fresh);
    let mut leading = FrameSideband::default();
    while let Some((_, bytes)) = teardowns.pop_first() {
        leading.append(bytes);
    }
    std::mem::swap(teardowns, fresh);
    let sideband = if leading.is_empty() {
        tree
    } else {
        leading.append(tree);
        leading
    };
    (sideband, dirty)
}

/// Run the sideband hook on a renderable and then on its children, parent
/// first, in child order, returning whether any node in the subtree is dirty.
/// Mirrors [`lifecycle_pass_recursive`]: the whole tree is walked whether or
/// not a renderable is visible. Below a hidden renderable the pass reports
/// [`SidebandPass::ancestors_visible`] as false. Each visited node's entry in
/// `previous` is dropped, and its [`Renderable::teardown_sideband`], hidden
/// or not, is recorded in `fresh` after its sideband hook runs.
pub(super) fn emit_sideband_recursive(
    renderable: &mut dyn Renderable,
    pass: SidebandPass<'_>,
    out: &mut FrameSideband,
    previous: &mut BTreeMap<RenderableHandle, FrameSideband>,
    fresh: &mut BTreeMap<RenderableHandle, FrameSideband>,
) -> bool {
    renderable.emit_sideband(pass, out);
    let handle = renderable.handle();
    previous.remove(&handle);
    if let Some(bytes) = renderable.teardown_sideband() {
        fresh.insert(handle, bytes);
    }
    let visible = renderable.state().visible;
    let child_pass = renderable
        .child_sideband_pass(pass.with_ancestors_visible(pass.ancestors_visible && visible));
    let state = renderable.state_mut();
    let mut dirty = state.is_dirty();
    for child in &mut state.children {
        dirty |= emit_sideband_recursive(child.as_mut(), child_pass, out, previous, fresh);
    }
    dirty
}

pub(super) fn clean_recursive(renderable: &mut dyn Renderable) {
    renderable.mark_clean();
    let state = renderable.state_mut();
    for child in &mut state.children {
        clean_recursive(child.as_mut());
    }
}
