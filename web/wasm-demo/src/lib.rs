//! Playable WebAssembly browser demonstration for `cellblit`.
//!
//! Renders four interactive terminal graphics scenes through the real
//! `cellblit` pipeline (`OptimizedBuffer` -> `BufferDiff` -> `AnsiWriter`)
//! and decodes keyboard and SGR mouse events through `InputParser`.

#![allow(clippy::suboptimal_flops)]

#[cfg(target_arch = "wasm32")]
use std::sync::Mutex;

use cellblit::ansi::AnsiWriter;
use cellblit::buffer::OptimizedBuffer;
use cellblit::cell::Cell;
use cellblit::grapheme_pool::GraphemePool;
use cellblit::input::{Event, InputParser, KeyCode, MouseEventKind};
use cellblit::renderer::BufferDiff;

mod scenes;

use scenes::{DemoState, Scene, draw_chrome, draw_scene};

const MIN_COLS: u32 = 20;
const MAX_COLS: u32 = 240;
const MIN_ROWS: u32 = 10;
const MAX_ROWS: u32 = 100;
#[cfg(target_arch = "wasm32")]
const INPUT_BUF_CAP: usize = 4096;

/// Interactive browser demo session backed by `cellblit`.
pub struct WebDemo {
    cols: u32,
    rows: u32,
    front: OptimizedBuffer,
    back: OptimizedBuffer,
    diff: BufferDiff,
    pool: GraphemePool,
    ansi: Vec<u8>,
    #[cfg(target_arch = "wasm32")]
    input_buf: Box<[u8; INPUT_BUF_CAP]>,
    parser: InputParser,
    state: DemoState,
    need_full_redraw: bool,
    last_diff_cells: u32,
    last_ansi_bytes: u32,
}

impl WebDemo {
    /// Create a new demo session sized to `(cols, rows)` and render frame 0.
    #[must_use]
    pub fn new(cols: u32, rows: u32) -> Self {
        let cols = cols.clamp(MIN_COLS, MAX_COLS);
        let rows = rows.clamp(MIN_ROWS, MAX_ROWS);
        let mut demo = Self {
            cols,
            rows,
            front: OptimizedBuffer::new(cols, rows),
            back: OptimizedBuffer::new(cols, rows),
            diff: BufferDiff::with_capacity((cols * rows) as usize),
            pool: GraphemePool::new(),
            ansi: Vec::with_capacity(16 * 1024),
            #[cfg(target_arch = "wasm32")]
            input_buf: Box::new([0u8; INPUT_BUF_CAP]),
            parser: InputParser::new(),
            state: DemoState::default(),
            need_full_redraw: true,
            last_diff_cells: 0,
            last_ansi_bytes: 0,
        };
        demo.render_frame();
        demo
    }

    /// Resize the viewport and force a full redraw.
    pub fn resize(&mut self, cols: u32, rows: u32) {
        let cols = cols.clamp(MIN_COLS, MAX_COLS);
        let rows = rows.clamp(MIN_ROWS, MAX_ROWS);
        if cols != self.cols || rows != self.rows {
            self.cols = cols;
            self.rows = rows;
            self.front = OptimizedBuffer::new(cols, rows);
            self.back = OptimizedBuffer::new(cols, rows);
        }
        self.need_full_redraw = true;
        self.render_frame();
    }

    /// Advance animation by `dt_ms` milliseconds and emit the ANSI diff.
    pub fn tick(&mut self, dt_ms: f64) {
        if self.state.paused && !self.need_full_redraw {
            self.reset_ansi();
            self.last_diff_cells = 0;
            self.last_ansi_bytes = 0;
            return;
        }
        let clamped_dt = if dt_ms.is_finite() && dt_ms > 0.0 {
            dt_ms.min(250.0)
        } else {
            0.0
        };
        if !self.state.paused && clamped_dt > 0.0 {
            self.state.elapsed_ms += clamped_dt;
            self.state.frame = self.state.frame.saturating_add(1);
        }
        self.render_frame();
    }

    /// Decode raw terminal input bytes (keyboard and SGR mouse) and re-render.
    pub fn submit_input(&mut self, bytes: &[u8]) {
        let mut offset = 0;
        let mut changed = false;
        while offset < bytes.len() {
            let slice = bytes.get(offset..).unwrap_or_default();
            match self.parser.parse(slice) {
                Ok((event, consumed)) => {
                    offset = offset.saturating_add(consumed.max(1));
                    if self.handle_event(&event) {
                        changed = true;
                    }
                }
                Err(_) => {
                    offset = offset.saturating_add(1);
                }
            }
        }
        if changed || self.need_full_redraw {
            self.render_frame();
        } else {
            self.reset_ansi();
            self.last_diff_cells = 0;
            self.last_ansi_bytes = 0;
        }
    }

    /// Select a scene by index (`0..=3`) and redraw.
    pub fn set_scene(&mut self, scene: u32) {
        let next = Scene::from_index(scene);
        if self.state.scene != next {
            self.state.scene = next;
            self.need_full_redraw = true;
        }
        self.render_frame();
    }

    /// Cycle through built-in palettes and redraw.
    pub fn cycle_theme(&mut self) {
        self.state.palette = self.state.palette.next();
        self.need_full_redraw = true;
        self.render_frame();
    }

    /// Toggle animation pause state and redraw HUD.
    pub fn toggle_pause(&mut self) {
        self.state.paused = !self.state.paused;
        self.render_frame();
    }

    /// Toggle diff-cell highlight overlay and redraw.
    pub fn toggle_diff_overlay(&mut self) {
        self.state.diff_overlay = !self.state.diff_overlay;
        self.need_full_redraw = true;
        self.render_frame();
    }

    /// Reset interactive camera, light, scroll, and animation state.
    pub fn reset(&mut self) {
        let scene = self.state.scene;
        let palette = self.state.palette;
        self.state = DemoState {
            scene,
            palette,
            ..DemoState::default()
        };
        self.need_full_redraw = true;
        self.render_frame();
    }

    /// Latest ANSI byte stream produced by `AnsiWriter`.
    #[must_use]
    pub fn ansi_output(&self) -> &[u8] {
        &self.ansi
    }

    /// Active viewport dimensions `(cols, rows)`.
    #[must_use]
    pub const fn size(&self) -> (u32, u32) {
        (self.cols, self.rows)
    }

    /// Active scene index (`0..=3`).
    #[must_use]
    pub const fn scene_index(&self) -> u32 {
        self.state.scene.index()
    }

    /// Active theme index (`0..=3`).
    #[must_use]
    pub const fn theme_index(&self) -> u32 {
        self.state.palette.index()
    }

    /// Rendered frame counter.
    #[must_use]
    pub const fn frame_count(&self) -> u32 {
        self.state.frame
    }

    /// Changed cells in the last diff.
    #[must_use]
    pub const fn last_diff_cells(&self) -> u32 {
        self.last_diff_cells
    }

    /// Byte count of the last emitted ANSI stream.
    #[must_use]
    pub const fn last_ansi_bytes(&self) -> u32 {
        self.last_ansi_bytes
    }

    /// Whether animation is paused.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.state.paused
    }

    /// Whether diff-cell highlight overlay is enabled.
    #[must_use]
    pub const fn diff_overlay(&self) -> bool {
        self.state.diff_overlay
    }

    fn handle_event(&mut self, event: &Event) -> bool {
        match event {
            Event::Key(key) => self.handle_key(key.code),
            Event::Mouse(mouse) => self.handle_mouse(mouse.kind, mouse.x, mouse.y),
            Event::Resize(resize) => {
                self.cols = u32::from(resize.width).clamp(MIN_COLS, MAX_COLS);
                self.rows = u32::from(resize.height).clamp(MIN_ROWS, MAX_ROWS);
                self.front = OptimizedBuffer::new(self.cols, self.rows);
                self.back = OptimizedBuffer::new(self.cols, self.rows);
                self.need_full_redraw = true;
                true
            }
            _ => false,
        }
    }

    fn handle_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('1') => {
                self.state.scene = Scene::Phong3d;
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char('2') => {
                self.state.scene = Scene::SurfaceCompositor;
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char('3') => {
                self.state.scene = Scene::MarkdownWorkbench;
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char('4') => {
                self.state.scene = Scene::TelemetryWaveform;
                self.need_full_redraw = true;
                true
            }
            KeyCode::Tab => {
                self.state.scene = self.state.scene.next();
                self.need_full_redraw = true;
                true
            }
            KeyCode::BackTab => {
                self.state.scene = self.state.scene.prev();
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char('t' | 'T') => {
                self.state.palette = self.state.palette.next();
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char('v' | 'V') => {
                self.state.diff_overlay = !self.state.diff_overlay;
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char(' ') => {
                self.state.paused = !self.state.paused;
                true
            }
            KeyCode::Char('r' | 'R') => {
                let scene = self.state.scene;
                let palette = self.state.palette;
                self.state = DemoState {
                    scene,
                    palette,
                    ..DemoState::default()
                };
                self.need_full_redraw = true;
                true
            }
            KeyCode::Char('w' | 'W') | KeyCode::Up => {
                match self.state.scene {
                    Scene::Phong3d => self.state.nudge_light(0.0, 0.35, 0.0),
                    Scene::SurfaceCompositor => self.state.nudge_panel(0, -1),
                    Scene::MarkdownWorkbench => {
                        self.state.markdown_scroll = self.state.markdown_scroll.saturating_sub(1);
                    }
                    Scene::TelemetryWaveform => {
                        self.state.wave_gain = (self.state.wave_gain + 0.1).min(2.0);
                    }
                }
                true
            }
            KeyCode::Char('s' | 'S') | KeyCode::Down => {
                match self.state.scene {
                    Scene::Phong3d => self.state.nudge_light(0.0, -0.35, 0.0),
                    Scene::SurfaceCompositor => self.state.nudge_panel(0, 1),
                    Scene::MarkdownWorkbench => {
                        self.state.markdown_scroll = self.state.markdown_scroll.saturating_add(1);
                    }
                    Scene::TelemetryWaveform => {
                        self.state.wave_gain = (self.state.wave_gain - 0.1).max(0.4);
                    }
                }
                true
            }
            KeyCode::Char('a' | 'A') | KeyCode::Left => {
                match self.state.scene {
                    Scene::Phong3d => self.state.nudge_light(-0.35, 0.0, 0.0),
                    Scene::SurfaceCompositor => self.state.nudge_panel(-2, 0),
                    Scene::MarkdownWorkbench => {
                        self.state.markdown_scroll = self.state.markdown_scroll.saturating_sub(3);
                    }
                    Scene::TelemetryWaveform => {
                        self.state.wave_speed = (self.state.wave_speed - 0.2).max(0.2);
                    }
                }
                true
            }
            KeyCode::Char('d' | 'D') | KeyCode::Right => {
                match self.state.scene {
                    Scene::Phong3d => self.state.nudge_light(0.35, 0.0, 0.0),
                    Scene::SurfaceCompositor => self.state.nudge_panel(2, 0),
                    Scene::MarkdownWorkbench => {
                        self.state.markdown_scroll = self.state.markdown_scroll.saturating_add(3);
                    }
                    Scene::TelemetryWaveform => {
                        self.state.wave_speed = (self.state.wave_speed + 0.2).min(3.0);
                    }
                }
                true
            }
            KeyCode::Char('j' | 'J') => {
                self.state.markdown_scroll = self.state.markdown_scroll.saturating_add(1);
                true
            }
            KeyCode::Char('k' | 'K') => {
                self.state.markdown_scroll = self.state.markdown_scroll.saturating_sub(1);
                true
            }
            KeyCode::Char('z' | 'Z') => {
                self.state.nudge_light(0.0, 0.0, -0.35);
                true
            }
            KeyCode::Char('x' | 'X') => {
                self.state.nudge_light(0.0, 0.0, 0.35);
                true
            }
            _ => false,
        }
    }

    fn handle_mouse(&mut self, kind: MouseEventKind, x: u32, y: u32) -> bool {
        match kind {
            MouseEventKind::Press | MouseEventKind::Move => {
                let norm_x = (f64::from(x) / f64::from(self.cols.max(1))) * 2.0 - 1.0;
                let norm_y = 1.0 - (f64::from(y) / f64::from(self.rows.max(1))) * 2.0;
                match self.state.scene {
                    Scene::Phong3d => {
                        self.state.light_x = (norm_x * 4.2).clamp(-5.5, 5.5);
                        self.state.light_y = (norm_y * 3.2 + 1.2).clamp(-2.5, 5.5);
                    }
                    Scene::SurfaceCompositor => {
                        let cx = (self.cols / 2) as i32;
                        let cy = (self.rows / 2) as i32;
                        self.state.panel_dx = (x as i32 - cx).clamp(-24, 24);
                        self.state.panel_dy = (y as i32 - cy).clamp(-8, 8);
                    }
                    Scene::MarkdownWorkbench => {
                        if y < self.rows / 2 {
                            self.state.markdown_scroll =
                                self.state.markdown_scroll.saturating_sub(2);
                        } else {
                            self.state.markdown_scroll =
                                self.state.markdown_scroll.saturating_add(2);
                        }
                    }
                    Scene::TelemetryWaveform => {
                        self.state.wave_gain = (0.5 + (norm_y + 1.0) * 0.75).clamp(0.4, 2.0);
                    }
                }
                true
            }
            MouseEventKind::ScrollUp => {
                self.state.markdown_scroll = self.state.markdown_scroll.saturating_sub(2);
                true
            }
            MouseEventKind::ScrollDown => {
                self.state.markdown_scroll = self.state.markdown_scroll.saturating_add(2);
                true
            }
            _ => false,
        }
    }

    fn reset_ansi(&mut self) {
        const ANSI_SOFT_CAP: usize = 65_536;
        self.ansi.clear();
        if self.ansi.capacity() > ANSI_SOFT_CAP {
            self.ansi.shrink_to(ANSI_SOFT_CAP);
        }
    }

    fn reset_diff(&mut self) {
        const DIFF_SOFT_CAP: usize = 8_192;
        self.diff.changed_cells.clear();
        self.diff.change_count = 0;
        if self.diff.changed_cells.capacity() > DIFF_SOFT_CAP {
            self.diff.changed_cells.shrink_to(DIFF_SOFT_CAP);
        }
    }

    fn render_frame(&mut self) {
        let colors = self.state.palette.colors();
        self.back.clear(colors.bg);
        draw_scene(&mut self.back, &self.state, self.cols, self.rows);
        draw_chrome(
            &mut self.back,
            &self.state,
            self.cols,
            self.rows,
            self.last_diff_cells,
            self.last_ansi_bytes,
        );

        self.reset_ansi();

        if self.need_full_redraw {
            self.need_full_redraw = false;
            self.emit_full_frame();
            self.last_diff_cells = self.cols.saturating_mul(self.rows);
        } else {
            self.reset_diff();
            let diff_ok = self.diff.compute_into(&self.front, &self.back).is_ok();
            if !diff_ok {
                self.emit_full_frame();
                self.last_diff_cells = self.cols.saturating_mul(self.rows);
            } else if self.diff.change_count == 0 {
                self.last_diff_cells = 0;
                self.last_ansi_bytes = 0;
                return;
            } else {
                self.emit_diff_frame();
                self.last_diff_cells = u32::try_from(self.diff.change_count).unwrap_or(u32::MAX);
            }
        }

        std::mem::swap(&mut self.front, &mut self.back);
        self.last_ansi_bytes = u32::try_from(self.ansi.len()).unwrap_or(u32::MAX);
    }

    fn emit_full_frame(&mut self) {
        let mut writer = AnsiWriter::new(&mut self.ansi);
        writer.write_str("\x1b[?2026h\x1b[?25l\x1b[H");
        for y in 0..self.rows {
            writer.move_cursor_absolute(y, 0);
            for x in 0..self.cols {
                if let Some(cell) = self.back.get(x, y) {
                    writer.write_cell_with_pool(cell, &self.pool);
                }
            }
        }
        writer.reset();
        writer.write_str("\x1b[?2026l");
        if writer.flush().is_err() {
            self.reset_ansi();
        }
    }

    fn emit_diff_frame(&mut self) {
        let tint = self.state.palette.diff_tint();
        let highlight = self.state.diff_overlay;
        let mut writer = AnsiWriter::new(&mut self.ansi);
        writer.write_str("\x1b[?2026h\x1b[?25l");
        for &(x, y) in &self.diff.changed_cells {
            if let Some(&cell) = self.back.get(x, y) {
                let painted = if highlight && y > 0 && y + 1 < self.rows {
                    Cell {
                        bg: tint.blend_over(cell.bg),
                        ..cell
                    }
                } else {
                    cell
                };
                writer.move_cursor(y, x);
                writer.write_cell_with_pool(&painted, &self.pool);
            }
        }
        writer.reset();
        writer.write_str("\x1b[?2026l");
        if writer.flush().is_err() {
            self.reset_ansi();
        }
    }
}

// ============================================================================
// C / WebAssembly ABI exports (zero wasm-bindgen dependency, wasm32 only)
// ============================================================================
//
// In the single-threaded wasm32 browser module, pointers returned by
// `demo_input_ptr` and `demo_ansi_ptr` remain valid until the next wasm call.
// Native hosts use the safe `WebDemo` API directly and do not export these
// raw-pointer shims.
#[cfg(target_arch = "wasm32")]
mod wasm_abi {
    use super::{INPUT_BUF_CAP, Mutex, WebDemo};

    static DEMO: Mutex<Option<WebDemo>> = Mutex::new(None);

    fn with_demo<R>(f: impl FnOnce(&mut WebDemo) -> R, default: R) -> R {
        if let Ok(mut guard) = DEMO.lock()
            && let Some(demo) = guard.as_mut()
        {
            return f(demo);
        }
        default
    }

    /// Initialize or re-initialize the global demo instance for `(cols, rows)`.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_init(cols: u32, rows: u32) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Ok(mut guard) = DEMO.lock() {
                *guard = Some(WebDemo::new(cols, rows));
            }
        }))
        .unwrap_or_default();
    }

    /// Resize the active demo viewport.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_resize(cols: u32, rows: u32) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.resize(cols, rows), ());
        }))
        .unwrap_or_default();
    }

    /// Advance animation by `dt_ms` milliseconds and render the next diff frame.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_tick(dt_ms: f64) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.tick(dt_ms), ());
        }))
        .unwrap_or_default();
    }

    /// Return a writable pointer to the fixed input staging buffer in linear memory.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_input_ptr() -> *mut u8 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(
                |demo| std::ptr::addr_of_mut!(*demo.input_buf).cast::<u8>(),
                std::ptr::null_mut(),
            )
        }))
        .unwrap_or(std::ptr::null_mut())
    }

    /// Return the byte capacity of the input staging buffer.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_input_cap() -> usize {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.input_buf.len(), 0)
        }))
        .unwrap_or(0)
    }

    /// Process the first `len` bytes written into the input staging buffer.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_submit_input(len: usize) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(
                |demo| {
                    let count = len.min(demo.input_buf.len());
                    let mut copy = [0u8; INPUT_BUF_CAP];
                    if let (Some(src), Some(dst)) =
                        (demo.input_buf.get(..count), copy.get_mut(..count))
                    {
                        dst.copy_from_slice(src);
                        demo.submit_input(dst);
                    }
                },
                (),
            );
        }))
        .unwrap_or_default();
    }

    /// Switch directly to scene `0..=3`.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_set_scene(scene: u32) {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.set_scene(scene), ());
        }))
        .unwrap_or_default();
    }

    /// Cycle the active palette.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_cycle_theme() {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(WebDemo::cycle_theme, ());
        }))
        .unwrap_or_default();
    }

    /// Toggle pause/resume on animation.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_toggle_pause() {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(WebDemo::toggle_pause, ());
        }))
        .unwrap_or_default();
    }

    /// Toggle live diff-cell highlight overlay.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_toggle_diff_overlay() {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(WebDemo::toggle_diff_overlay, ());
        }))
        .unwrap_or_default();
    }

    /// Reset scene interaction state.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_reset() {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(WebDemo::reset, ());
        }))
        .unwrap_or_default();
    }

    /// Pointer to the latest ANSI output buffer in linear memory.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_ansi_ptr() -> *const u8 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.ansi.as_ptr(), std::ptr::null())
        }))
        .unwrap_or(std::ptr::null())
    }

    /// Byte length of the latest ANSI output buffer.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_ansi_len() -> usize {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.ansi.len(), 0)
        }))
        .unwrap_or(0)
    }

    /// Active scene index (`0..=3`).
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_scene() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.scene_index(), 0)
        }))
        .unwrap_or(0)
    }

    /// Active theme index (`0..=3`).
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_theme() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.theme_index(), 0)
        }))
        .unwrap_or(0)
    }

    /// Rendered frame counter.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_frame() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.frame_count(), 0)
        }))
        .unwrap_or(0)
    }

    /// Changed cells emitted in the last diff frame.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_diff_cells() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.last_diff_cells(), 0)
        }))
        .unwrap_or(0)
    }

    /// Byte length of the last ANSI frame.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_ansi_bytes() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| demo.last_ansi_bytes(), 0)
        }))
        .unwrap_or(0)
    }

    /// `1` if animation is paused, `0` otherwise.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_is_paused() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| u32::from(demo.is_paused()), 0)
        }))
        .unwrap_or(0)
    }

    /// `1` if diff-cell highlight overlay is enabled, `0` otherwise.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn demo_diff_overlay() -> u32 {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_demo(|demo| u32::from(demo.diff_overlay()), 0)
        }))
        .unwrap_or(0)
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm_abi::*;
