use std::cell::RefCell;
use std::rc::Rc;

use cellblit::buffer::OptimizedBuffer;
use cellblit::input::{MouseButton, MouseEvent, MouseEventKind};
use cellblit::retained::{
    CliRenderer, CodeOptions, CodeRenderable, Renderable, RenderableOptions, TextBufferRenderable,
    TextOptions, TextRenderable, create_headless_renderer,
};
use cellblit::text::WrapMode;

// ============================================================================
// Gap #15 — Upstream PR #2081 (965a226a): TextRenderable & CodeRenderable
// reapply mouse selection when content changes; CliRenderer collects touched
// ============================================================================

fn triple_click(renderer: &mut CliRenderer, x: u32, y: u32) {
    for _ in 0..3 {
        renderer.dispatch_mouse(&MouseEvent::new(
            x,
            y,
            MouseButton::Left,
            MouseEventKind::Press,
        ));
        renderer.dispatch_mouse(&MouseEvent::new(
            x,
            y,
            MouseButton::Left,
            MouseEventKind::Release,
        ));
    }
}

type TextOps = Rc<RefCell<Vec<Box<dyn FnOnce(&mut TextRenderable)>>>>;
type CodeOps = Rc<RefCell<Vec<Box<dyn FnOnce(&mut CodeRenderable)>>>>;

struct DrivenText {
    inner: TextRenderable,
    ops: TextOps,
}

impl std::fmt::Debug for DrivenText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrivenText")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl Renderable for DrivenText {
    fn state(&self) -> &cellblit::retained::RenderableState {
        self.inner.state()
    }
    fn state_mut(&mut self) -> &mut cellblit::retained::RenderableState {
        self.inner.state_mut()
    }
    fn on_lifecycle_pass(&mut self, pass: cellblit::retained::LifecyclePass) {
        for op in self.ops.borrow_mut().drain(..) {
            op(&mut self.inner);
        }
        self.inner.on_lifecycle_pass(pass);
    }
    fn selectable(&self) -> bool {
        self.inner.selectable()
    }
    fn should_start_selection(&self, x: i32, y: i32) -> bool {
        self.inner.should_start_selection(x, y)
    }
    fn on_selection_changed(
        &mut self,
        sel: Option<&cellblit::retained::LocalSelectionBounds>,
    ) -> bool {
        self.inner.on_selection_changed(sel)
    }
    fn selection_text(&self) -> Option<String> {
        self.inner.selection_text()
    }
    fn has_selection(&self) -> bool {
        self.inner.has_selection()
    }
    fn clear_selection(&mut self) {
        self.inner.clear_selection();
    }
    fn hit_rect(&self, w: u32, h: u32) -> Option<cellblit::renderer::Rect> {
        self.inner.hit_rect(w, h)
    }
    fn render(&self, buf: &mut OptimizedBuffer, dt: f64) {
        self.inner.render(buf, dt);
    }
}

struct DrivenCode {
    inner: CodeRenderable,
    ops: CodeOps,
}

impl std::fmt::Debug for DrivenCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DrivenCode")
            .field("inner", &self.inner)
            .finish_non_exhaustive()
    }
}

impl Renderable for DrivenCode {
    fn state(&self) -> &cellblit::retained::RenderableState {
        self.inner.state()
    }
    fn state_mut(&mut self) -> &mut cellblit::retained::RenderableState {
        self.inner.state_mut()
    }
    fn on_lifecycle_pass(&mut self, pass: cellblit::retained::LifecyclePass) {
        for op in self.ops.borrow_mut().drain(..) {
            op(&mut self.inner);
        }
        self.inner.on_lifecycle_pass(pass);
    }
    fn selectable(&self) -> bool {
        self.inner.selectable()
    }
    fn should_start_selection(&self, x: i32, y: i32) -> bool {
        self.inner.should_start_selection(x, y)
    }
    fn on_selection_changed(
        &mut self,
        sel: Option<&cellblit::retained::LocalSelectionBounds>,
    ) -> bool {
        self.inner.on_selection_changed(sel)
    }
    fn selection_text(&self) -> Option<String> {
        self.inner.selection_text()
    }
    fn has_selection(&self) -> bool {
        self.inner.has_selection()
    }
    fn clear_selection(&mut self) {
        self.inner.clear_selection();
    }
    fn hit_rect(&self, w: u32, h: u32) -> Option<cellblit::renderer::Rect> {
        self.inner.hit_rect(w, h)
    }
    fn render(&self, buf: &mut OptimizedBuffer, dt: f64) {
        self.inner.render(buf, dt);
    }
}

#[test]
fn text_and_code_reapply_mouse_selection_on_content_change() {
    // 1. TextRenderable: triple-click on row 1 ("cd"), then append ("cde") -> selects "cde".
    {
        let mut renderer = create_headless_renderer(10, 4);
        let ops: TextOps = Rc::new(RefCell::new(Vec::new()));
        let text = TextRenderable::with_options(
            "t",
            TextOptions {
                content: "ab cd\ncd".into(),
                wrap_mode: WrapMode::None,
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(4),
                    height: Some(2),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        renderer.root().add(Box::new(DrivenText {
            inner: text,
            ops: Rc::clone(&ops),
        }));
        let _ = renderer.render_frame_headless();

        triple_click(&mut renderer, 1, 1);
        assert_eq!(renderer.selected_text().as_deref(), Some("cd"));

        ops.borrow_mut()
            .push(Box::new(|t| t.set_content("ab cd\ncde")));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some("cde"));

        // Wrap change + equal-text set_content reapplies against wrapped layout:
        // "ab cd" wraps across rows 0 ("ab ") and 1 ("cd"), so triple-click on row 1
        // selects the full logical line "ab cd" (matching upstream PR #2081).
        ops.borrow_mut().push(Box::new(|t| {
            t.set_content("ab cd\ncd");
            t.set_wrap_mode(WrapMode::Word);
            t.set_content("ab cd\ncd");
        }));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some("ab cd"));

        // Negative control: after clear_selection, content change does NOT re-select.
        renderer.clear_selection();
        ops.borrow_mut()
            .push(Box::new(|t| t.set_content("ab cd\ncdef")));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text(), None);
    }

    // 2. CodeRenderable: triple-click on row 0 ("xyz"), then append_content("w") -> selects "xyzw".
    {
        let mut renderer = create_headless_renderer(10, 4);
        let ops: CodeOps = Rc::new(RefCell::new(Vec::new()));
        let mut code = CodeRenderable::new(
            "c",
            CodeOptions {
                content: "xyz".to_string(),
                show_line_numbers: false,
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(8),
                    height: Some(2),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        code.set_selectable(true);
        renderer.root().add(Box::new(DrivenCode {
            inner: code,
            ops: Rc::clone(&ops),
        }));
        let _ = renderer.render_frame_headless();

        triple_click(&mut renderer, 1, 0);
        assert_eq!(renderer.selected_text().as_deref(), Some("xyz"));

        ops.borrow_mut().push(Box::new(|c| c.append_content("w")));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some("xyzw"));
    }

    // 3. Touched-widget recovery: drag on empty row 1 of "old" selects nothing at release,
    // then setting "old\nnew stuff" makes CliRenderer::selected_text() return the newly covered text!
    {
        let mut renderer = create_headless_renderer(10, 4);
        let ops: CodeOps = Rc::new(RefCell::new(Vec::new()));
        let mut code = CodeRenderable::new(
            "c2",
            CodeOptions {
                content: "old".to_string(),
                show_line_numbers: false,
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(6),
                    height: Some(2),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        code.set_selectable(true);
        renderer.root().add(Box::new(DrivenCode {
            inner: code,
            ops: Rc::clone(&ops),
        }));
        let _ = renderer.render_frame_headless();

        renderer.dispatch_mouse(&MouseEvent::new(
            1,
            1,
            MouseButton::Left,
            MouseEventKind::Press,
        ));
        renderer.dispatch_mouse(&MouseEvent::new(
            5,
            1,
            MouseButton::Left,
            MouseEventKind::Move,
        ));
        renderer.dispatch_mouse(&MouseEvent::new(
            5,
            1,
            MouseButton::Left,
            MouseEventKind::Release,
        ));
        assert_eq!(renderer.selected_text().as_deref(), Some(""));

        ops.borrow_mut()
            .push(Box::new(|c| c.set_content("old\nnew stuff")));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some("ew s"));
    }

    // 4. CodeRenderable shrink & regrow + clear_content Cell selection invariant:
    // shrinking past a selected row clears selection (never clamps onto the last line),
    // and regrowing restores it; clear_content on a Cell selection leaves has_selection == false.
    {
        let mut renderer = create_headless_renderer(10, 4);
        let ops: CodeOps = Rc::new(RefCell::new(Vec::new()));
        let mut code = CodeRenderable::new(
            "c3",
            CodeOptions {
                content: "ab\ncd".to_string(),
                show_line_numbers: false,
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(8),
                    height: Some(2),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        code.set_selectable(true);
        renderer.root().add(Box::new(DrivenCode {
            inner: code,
            ops: Rc::clone(&ops),
        }));
        let _ = renderer.render_frame_headless();

        triple_click(&mut renderer, 0, 1);
        assert_eq!(renderer.selected_text().as_deref(), Some("cd"));

        ops.borrow_mut().push(Box::new(|c| {
            c.set_content("ab");
            assert!(
                !c.has_selection(),
                "shrinking past row 1 must clear selection rather than clamping to row 0"
            );
        }));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some(""));

        ops.borrow_mut().push(Box::new(|c| c.set_content("ab\ncd")));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some("cd"));

        // Cell drag + clear_content must not leave has_selection() == true.
        renderer.dispatch_mouse(&MouseEvent::new(
            0,
            0,
            MouseButton::Left,
            MouseEventKind::Press,
        ));
        renderer.dispatch_mouse(&MouseEvent::new(
            2,
            0,
            MouseButton::Left,
            MouseEventKind::Move,
        ));
        renderer.dispatch_mouse(&MouseEvent::new(
            2,
            0,
            MouseButton::Left,
            MouseEventKind::Release,
        ));
        assert_eq!(renderer.selected_text().as_deref(), Some("ab"));
        ops.borrow_mut().push(Box::new(|c| {
            c.clear_content();
            assert!(
                !c.has_selection(),
                "clear_content must leave has_selection() == false for Cell selection"
            );
        }));
        let _ = renderer.render_frame_headless();
    }

    // 5. Scrolled TextRenderable shrink via set_content clamps scroll before reapplying selection.
    {
        let mut renderer = create_headless_renderer(10, 4);
        let ops: TextOps = Rc::new(RefCell::new(Vec::new()));
        let mut text = TextRenderable::with_options(
            "t_scroll",
            TextOptions {
                content: "l0\nl1\nl2\nl3".into(),
                wrap_mode: WrapMode::None,
                renderable: RenderableOptions {
                    left: 0,
                    top: 0,
                    width: Some(8),
                    height: Some(2),
                    ..Default::default()
                },
                ..Default::default()
            },
        );
        text.set_scroll_y(2);
        renderer.root().add(Box::new(DrivenText {
            inner: text,
            ops: Rc::clone(&ops),
        }));
        let _ = renderer.render_frame_headless();

        triple_click(&mut renderer, 0, 0);
        assert_eq!(renderer.selected_text().as_deref(), Some("l2"));

        ops.borrow_mut().push(Box::new(|t| {
            t.set_content("only");
            assert_eq!(t.scroll_y(), 0, "set_content must clamp stale scroll_y");
        }));
        let _ = renderer.render_frame_headless();
        assert_eq!(renderer.selected_text().as_deref(), Some("only"));
    }
}
