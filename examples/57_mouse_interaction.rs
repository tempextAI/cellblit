//! Demo 57: Mouse Interaction — trails, clickable cells, and draggable boxes
//!
//! Port of upstream `mouse-interaction-demo.ts` (anomalyco/opentui da5507e1)
//! with the mouse dispatch rules of its renderer (`processSingleMouseEvent`).
//! A canvas the size of the terminal at startup lies under four draggable boxes
//! and the title and instructions. Where nothing covers it, a move leaves a
//! turquoise trail cell and a drag an orange one, both fading over 3000 ms, a
//! press toggles a pink cell, and `+` marks a trail cell under 100 ms old. A
//! pressed box shows "drag"; the box under a dragged one shows "over <id>", "out",
//! and on release the dropped id and a bounce; a scroll shows its direction.
//!
//! Local differences (not exhaustive): `q` and Esc quit as well as Ctrl+C; the
//! text selection highlight and the keys of `lib/standalone-keys.ts` are not
//! ported; frames follow the 100 ms input timeout, not a 30 fps loop.
//! `--headless` replays a fixed script of SGR mouse reports through the
//! interactive input path on a simulated clock and reports the state and
//! changed cells after each step. Run with: cargo run --example `57_mouse_interaction`

use cellblit as opentui;
use opentui::buffer::{BoxStyle, ClipRect};
use opentui::input::{
    Event, InputBuffer, InputParser, KeyCode, MouseButton, MouseEvent, MouseEventKind,
};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use serde_json::json;
use std::env;
use std::io::{self, Read};
use std::time::Instant;

const HELP_TEXT: &str = "57_mouse_interaction - mouse trails, clickable cells, draggable boxes

USAGE: 57_mouse_interaction [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Frames before the replayed script (default: 1)
";

const BG: [u32; 3] = [15, 15, 35];
const BACKGROUND: Rgba = Rgba::from_rgb_u8(15, 15, 35);
const TRAIL_RGB: [u8; 3] = [64, 224, 208];
const DRAG_RGB: [u8; 3] = [255, 165, 0];
const TURQUOISE: Rgba = Rgba::from_rgb_u8(64, 224, 208);
const ACTIVATED: Rgba = Rgba::from_rgb_u8(255, 20, 147);
const WHITE: Rgba = Rgba::from_rgb_u8(255, 255, 255);
const TITLE_FG: Rgba = Rgba::from_rgb_u8(72, 209, 204);
const INSTRUCTIONS_FG: Rgba = Rgba::from_rgb_u8(176, 196, 222);
const GOT_FG: Rgba = Rgba::from_rgb_u8(255, 182, 193);
const GOT_TEXT_FG: Rgba = Rgba::from_rgb_u8(147, 226, 255);

const TRAIL_FADE_MS: u64 = 3000;
const CURSOR_MS: u64 = 100;
const SCROLL_FADE_MS: u64 = 2000;
const BOX_Z: u32 = 100;
/// Headless clock: one frame before the script, one mouse report in it.
const FRAME_MS: u64 = 33;
const REPORT_MS: u64 = 16;

const TITLE: &str = "Mouse Interaction Demo with Draggable Objects";
const INSTRUCTIONS: &str = "Drag boxes around • Move mouse: turquoise trails
Hold + move: orange drag trails • Click cells: toggle pink
Scroll on boxes: shows direction • Escape: menu";
/// Box 4's child text: 25 columns wide inside the 16 columns box 4 shows.
const CLIPPED_TEXT: &str = "This should be cut off to the right";
const CLIPPED_WIDTH: i64 = 25;
const CLIPPING_BOX: usize = 3;
/// Upstream text renderables are selectable.
const TEXT_NODES: [Node; 3] = [Node::Title, Node::Instructions, Node::ClippedText];

/// Upstream `DraggableBox` props: id, label, rectangle, and color.
const BOXES: [(&str, &str, Rect, [u8; 3]); 4] = [
    ("drag-box-1", "Box 1", rect(10, 8, 20, 10), [200, 100, 150]),
    ("drag-box-2", "Box 2", rect(30, 12, 18, 10), [100, 200, 150]),
    ("drag-box-3", "Box 3", rect(50, 15, 20, 11), [150, 150, 200]),
    ("drag-box-4", "O hidden", rect(15, 20, 18, 11), OLIVE),
];
const OLIVE: [u8; 3] = [200, 200, 100];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

const fn rect(x: i64, y: i64, w: i64, h: i64) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    /// The area inside a one-cell border, at most `limit` wide and high.
    fn inner(self, limit: i64) -> Self {
        let size = |side: i64| (side - 2).clamp(0, limit);
        rect(self.x + 1, self.y + 1, size(self.w), size(self.h))
    }
}

/// Upstream renderables that take part in hit testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    Group,
    Canvas,
    Title,
    Instructions,
    Box(usize),
    ClippedText,
}

impl Node {
    fn id(self) -> &'static str {
        match self {
            Self::Group => "mouse-demo-main-group",
            Self::Canvas => "mouse-demo-buffer",
            Self::Title => "mouse_demo_title",
            Self::Instructions => "mouse_demo_instructions",
            Self::Box(index) => BOXES.get(index).map_or("", |spec| spec.0),
            Self::ClippedText => "overflow-hidden-box",
        }
    }
}

#[derive(Clone, Debug, Default)]
struct DragBox {
    rect: Rect,
    z: u32,
    dragging: bool,
    offset: (i64, i64),
    got: String,
    scroll: String,
    scroll_at: u64,
    /// Start time and start scale of the drop bounce.
    bounce: Option<(u64, f64)>,
    scale: f64,
}

#[derive(Clone, Debug, Default)]
struct Demo {
    now: u64,
    size: (u32, u32),
    /// Upstream sizes the canvas once, from the terminal at startup.
    canvas: (u32, u32),
    /// Trail cells (x, y, time, drag); as in upstream's `Map`, a revisited cell keeps its place.
    trail: Vec<(i64, i64, u64, bool)>,
    active: Vec<(i64, i64)>,
    boxes: Vec<DragBox>,
    /// Render order: a stable sort by z-index, as upstream re-sorts children.
    order: Vec<Node>,
    next_z: u32,
    /// The hit grid recorded by the last frame.
    grid: Vec<Option<Node>>,
    captured: Option<Node>,
    last_over: Option<Node>,
    last_hit: Option<Node>,
    /// Every event of one report carries the report's position.
    pointer: Option<(i64, i64)>,
    direction: &'static str,
    pressed: bool,
    selecting: bool,
}

impl Demo {
    fn new(width: u32, height: u32) -> Self {
        let new_box = |spec: &(&str, &str, Rect, [u8; 3])| DragBox {
            rect: spec.2,
            z: BOX_Z,
            scale: 1.0,
            ..DragBox::default()
        };
        // Sorted by z-index: canvas 0, boxes 100, text 1000.
        let mut order = vec![Node::Canvas];
        order.extend((0..BOXES.len()).map(Node::Box));
        order.extend([Node::Title, Node::Instructions]);
        Self {
            size: (width, height),
            canvas: (width, height),
            boxes: BOXES.iter().map(new_box).collect(),
            order,
            next_z: BOX_Z + 1,
            ..Self::default()
        }
    }

    /// The title wraps at the screen width, the 3 instruction lines at the startup width less 4.
    fn text(&self, node: Node) -> String {
        let (text, width, rows) = match node {
            Node::Title => (TITLE, self.size.0, usize::MAX),
            _ => (INSTRUCTIONS, self.canvas.0.saturating_sub(4), 3),
        };
        let lines = wrap(text, width as usize).into_iter().take(rows);
        lines.collect::<Vec<_>>().join("\n")
    }

    fn handle(&mut self, event: &Event) -> bool {
        if let Event::Mouse(mouse) = event {
            self.mouse(mouse);
        }
        let quit = |code| matches!(code, KeyCode::Char('q') | KeyCode::Esc);
        matches!(event, Event::Key(key) if quit(key.code) || key.is_ctrl_c())
    }

    /// Upstream `processSingleMouseEvent` for one parsed report. Event kinds
    /// are upstream's type names, such as "down", "drag-end", or "drop".
    fn mouse(&mut self, mouse: &MouseEvent) {
        // Upstream's parser reports a drag only after it saw a press.
        let dragging = self.pressed && mouse.button != MouseButton::None;
        let (kind, direction) = match mouse.kind {
            MouseEventKind::Press => ("down", ""),
            MouseEventKind::Release => ("up", ""),
            MouseEventKind::Move if dragging => ("drag", ""),
            MouseEventKind::Move => ("move", ""),
            MouseEventKind::ScrollUp => ("scroll", "up"),
            MouseEventKind::ScrollDown => ("scroll", "down"),
            MouseEventKind::ScrollLeft => ("scroll", "left"),
            MouseEventKind::ScrollRight => ("scroll", "right"),
        };
        let left = mouse.button == MouseButton::Left;
        self.pointer = Some((i64::from(mouse.x), i64::from(mouse.y)));
        self.direction = direction;
        let hit = self.hit();
        if kind == "scroll" {
            self.deliver(hit, kind, None);
            return;
        }
        self.pressed = kind == "down" || (self.pressed && kind != "up");
        let same = hit == self.last_hit;
        self.last_hit = hit;
        // Text is selectable: a left press on it starts a selection, whose
        // drags and release go to whatever is under the pointer.
        let on_text = hit.is_some_and(|node| TEXT_NODES.contains(&node));
        let starts = kind == "down" && left && !mouse.ctrl && on_text && !self.selecting;
        if starts || (self.selecting && matches!(kind, "drag" | "up")) {
            self.deliver(hit, kind, None);
            self.selecting = kind != "up";
            return;
        }
        if !same && matches!(kind, "move" | "drag") {
            let out = self.last_over.filter(|&node| Some(node) != self.captured);
            self.deliver(out, "out", None);
            self.last_over = hit;
            self.deliver(hit, "over", self.captured);
        }
        if let Some(captured) = self.captured {
            if kind != "up" {
                self.deliver(Some(captured), kind, None);
                return;
            }
            self.deliver(Some(captured), "drag-end", None);
            self.deliver(Some(captured), kind, None);
            self.deliver(hit, "drop", Some(captured));
            self.last_over = Some(captured);
            self.last_hit = Some(captured);
        }
        self.captured = hit.filter(|_| kind == "drag" && left);
        self.last_over = self.last_over.filter(|_| hit.is_some());
        self.deliver(hit, kind, None);
        // Any other press clears the selection.
        self.selecting &= kind != "down";
    }

    fn hit(&self) -> Option<Node> {
        let (x, y) = self.pointer?;
        let width = i64::from(self.size.0);
        let index = usize::try_from(y * width + x).ok().filter(|_| x < width)?;
        self.grid.get(index).copied().flatten()
    }

    /// Deliver an event to a node; box 4's text passes it on to box 4.
    fn deliver(&mut self, node: Option<Node>, kind: &str, source: Option<Node>) {
        match node {
            Some(Node::Canvas) => self.canvas_event(kind),
            Some(Node::Box(index)) => self.box_event(index, kind, source),
            Some(Node::ClippedText) => self.box_event(CLIPPING_BOX, kind, source),
            _ => {}
        }
    }

    /// Upstream `MouseInteractionFrameBuffer.onMouseEvent`.
    fn canvas_event(&mut self, kind: &str) {
        let (x, y) = self.pointer.unwrap_or_default();
        if matches!(kind, "move" | "drag") {
            let cell = (x, y, self.now, kind == "drag");
            let mut cells = self.trail.iter_mut();
            match cells.find(|old| (old.0, old.1) == (x, y)) {
                Some(old) => *old = cell,
                None => self.trail.push(cell),
            }
        } else if kind == "down" {
            let before = self.active.len();
            self.active.retain(|&cell| cell != (x, y));
            if self.active.len() == before {
                self.active.push((x, y));
            }
        }
    }

    /// Upstream `DraggableBox` `onMouse`.
    fn box_event(&mut self, index: usize, kind: &str, source: Option<Node>) {
        let (width, height) = (i64::from(self.size.0), i64::from(self.size.1));
        let ((x, y), now, next_z) = (self.pointer.unwrap_or_default(), self.now, self.next_z);
        let (source, direction) = (source.map_or("", Node::id), self.direction);
        let item = &mut self.boxes[index];
        let mut restack = None;
        match kind {
            "down" => {
                item.got.clear();
                item.dragging = true;
                item.offset = (x - item.rect.x, y - item.rect.y);
                restack = Some(next_z);
            }
            "drag-end" if item.dragging => {
                item.dragging = false;
                restack = Some(BOX_Z);
            }
            "drag" if item.dragging => {
                item.rect.x = (x - item.offset.0).min(width - item.rect.w).max(0);
                item.rect.y = (y - item.offset.1).min(height - item.rect.h).max(4);
            }
            "over" => item.got = format!("over {source}"),
            "out" => item.got = "out".to_string(),
            "drop" => (item.got, item.bounce) = (source.to_string(), Some((now, item.scale))),
            "scroll" => (item.scroll, item.scroll_at) = (format!("scroll {direction}"), now),
            _ => {}
        }
        if let Some(z) = restack {
            item.z = z;
            self.next_z += u32::from(z == next_z);
        }
    }

    /// Advance the clock: drop faded trail cells, expire scroll text, and step the bounce
    /// (upstream's timeline: 200 ms out to 1.5 times the size, 400 ms back, `outExpo`).
    fn tick(&mut self, now: u64) {
        self.now = now;
        self.trail
            .retain(|cell| now.saturating_sub(cell.2) <= TRAIL_FADE_MS);
        let out_expo = |t: f64| 1.0 - (-10.0 * t).exp2();
        for (item, spec) in self.boxes.iter_mut().zip(&BOXES) {
            if now.saturating_sub(item.scroll_at) > SCROLL_FADE_MS {
                item.scroll.clear();
            }
            let Some((start, from)) = item.bounce else {
                continue;
            };
            let t = now.saturating_sub(start) as f64;
            item.scale = if t < 200.0 {
                (1.5 - from).mul_add(out_expo(t / 200.0), from)
            } else if t < 600.0 {
                (-0.5f64).mul_add(out_expo((t - 200.0) / 400.0), 1.5)
            } else {
                item.bounce = None;
                1.0
            };
            item.rect.w = (spec.2.w as f64 * item.scale).round() as i64;
            item.rect.h = (spec.2.h as f64 * item.scale).round() as i64;
        }
    }

    /// One frame: clock, drawing, and hit grid. As upstream's `recheckHoverState`, when the
    /// hit grid changed, the element last under the pointer gets "out", the new one "over".
    fn frame(&mut self, buffer: &mut OptimizedBuffer, now: u64) {
        self.tick(now);
        // Upstream sorts children by z-index when it draws, not when the
        // z-index changes: canvas 0, boxes 100 or raised, text 1000.
        let boxes = &self.boxes;
        self.order.sort_by_key(|&node| match node {
            Node::Canvas => 0,
            Node::Box(index) => boxes[index].z,
            _ => 1000,
        });
        self.render(buffer);
        let grid = self.build_grid();
        let changed = grid != self.grid;
        self.grid = grid;
        if !changed || self.pointer.is_none() || self.captured.is_some() {
            return;
        }
        let (last, hit) = (self.last_over, self.hit());
        (self.last_over, self.last_hit) = (hit, hit);
        if last != hit {
            self.deliver(last, "out", None);
            self.deliver(hit, "over", None);
        }
    }

    /// Upstream's hit grid: the topmost element at each screen cell, drawn in
    /// render order and leaving out the captured element.
    fn build_grid(&self) -> Vec<Option<Node>> {
        let (width, height) = (i64::from(self.size.0), i64::from(self.size.1));
        let (canvas_w, canvas_h) = (i64::from(self.canvas.0), i64::from(self.canvas.1));
        let mut areas = vec![(Node::Group, rect(0, 0, width, canvas_h))];
        for &node in &self.order {
            let area = match node {
                Node::Canvas => rect(0, 0, canvas_w, canvas_h),
                Node::Box(index) => self.boxes[index].rect,
                Node::Title => rect(2, 1, width, self.text(node).lines().count() as i64),
                Node::Instructions => rect(2, 2, canvas_w - 4, 3),
                Node::Group | Node::ClippedText => continue,
            };
            areas.push((node, area));
            if node == Node::Box(CLIPPING_BOX) {
                areas.push((Node::ClippedText, area.inner(CLIPPED_WIDTH)));
            }
        }
        let mut grid = vec![None; (width * height) as usize];
        for (node, area) in areas
            .into_iter()
            .filter(|area| Some(area.0) != self.captured)
        {
            for y in area.y.max(0)..(area.y + area.h).min(height) {
                for x in area.x.max(0)..(area.x + area.w).min(width) {
                    grid[(y * width + x) as usize] = Some(node);
                }
            }
        }
        grid
    }

    fn render(&self, buffer: &mut OptimizedBuffer) {
        buffer.clear(BACKGROUND);
        let (title, instructions) = (Style::fg(TITLE_FG).with_bold(), Style::fg(INSTRUCTIONS_FG));
        for &node in &self.order {
            match node {
                Node::Canvas => self.draw_canvas(buffer),
                Node::Box(index) => self.draw_box(buffer, index),
                Node::Title => draw_label(buffer, 2, 1, &self.text(node), title),
                Node::Instructions => draw_label(buffer, 2, 2, &self.text(node), instructions),
                Node::Group | Node::ClippedText => {}
            }
        }
    }

    /// Upstream `renderSelf`: fading trail cells, then pink cells, then the
    /// cursor on the newest trail cell (the first of equal times).
    fn draw_canvas(&self, buffer: &mut OptimizedBuffer) {
        buffer.push_scissor(ClipRect::new(0, 0, self.canvas.0, self.canvas.1));
        let opaque = |fg| Style::fg(fg).with_bg(BACKGROUND);
        let mut newest: Option<(i64, i64, u64, bool)> = None;
        for &(x, y, at, drag) in &self.trail {
            let age = self.now.saturating_sub(at);
            if age < TRAIL_FADE_MS {
                // Upstream `blendColors` of the faded color over the background.
                let alpha = ((1.0 - age as f64 / TRAIL_FADE_MS as f64) * 255.0).round() as u32;
                let rgb = if drag { DRAG_RGB } else { TRAIL_RGB };
                let mix =
                    |i: usize| (u32::from(rgb[i]) * alpha + BG[i] * (255 - alpha) + 127) / 255;
                let fg = Rgba::from_rgb_u8(mix(0) as u8, mix(1) as u8, mix(2) as u8);
                draw_text(buffer, x, y, "█", opaque(fg));
            }
            if age < CURSOR_MS && newest.is_none_or(|best| at > best.2) {
                newest = Some((x, y, at, drag));
            }
        }
        for &(x, y) in &self.active {
            draw_text(buffer, x, y, "█", opaque(ACTIVATED));
        }
        if let Some((x, y, _, _)) = newest {
            draw_text(buffer, x, y, "+", opaque(WHITE));
        }
        buffer.pop_scissor();
    }

    /// Upstream `BoxRenderable` drawing plus the `renderAfter` text, then
    /// box 4's child text inside its clipped interior.
    fn draw_box(&self, buffer: &mut OptimizedBuffer, index: usize) {
        let ((_, label, _, rgb), item) = (BOXES[index], &self.boxes[index]);
        let Rect { x, y, w, h } = item.rect;
        let [r, g, b] = rgb.map(|c| (f64::from(c) * 1.2).round().min(255.0) as u8);
        let (fill_alpha, border_alpha) = if item.dragging { (77, 128) } else { (204, 255) };
        let fill = Rgba::from_rgba_u8(rgb[0], rgb[1], rgb[2], fill_alpha);
        let border = Style::fg(Rgba::from_rgba_u8(r, g, b, border_alpha));
        let (left, top, width, height) = (x as u32, y as u32, w as u32, h as u32);
        // Upstream `computeBoxTitleLayout`: centered, 2 border cells each side, on screen.
        let (title_w, right) = (label.len() as u32, (left + width).min(buffer.width()) - 1);
        let titled = width >= title_w + 4 && left < buffer.width();
        let centered = left + (width.saturating_sub(title_w) / 2).max(2);
        let start = centered.min(right.saturating_sub(title_w)).max(left + 2);
        buffer.fill_rect(left, top, width, height, fill);
        // Upstream draws no border under the title, and a title space over a
        // glyph keeps it, blended by the fill: keep those cells as filled.
        let keep = |c: &&Cell| titled && c.content.as_char().is_some_and(|ch| ch != ' ');
        let mut kept = Vec::new();
        for column in label.match_indices(' ').map(|(i, _)| start + i as u32) {
            kept.extend(buffer.get(column, top).filter(keep).map(|&c| (column, c)));
        }
        buffer.draw_box(left, top, width, height, BoxStyle::rounded(border));
        if titled {
            buffer.draw_text(start, top, label, border);
        }
        for (column, cell) in kept {
            buffer.set(column, top, cell);
        }
        let (center_x, center_y) = (x + w / 2, y + h / 2);
        let (scrolling, got) = (!item.scroll.is_empty(), !item.got.is_empty());
        let lines = i64::from(item.dragging) + i64::from(scrolling) + 2 * i64::from(got);
        let mut row = center_y - if lines > 1 { lines / 2 } else { 0 };
        if item.dragging {
            draw_text(buffer, center_x - 2, row, "drag", Style::fg(TURQUOISE));
            row += 1;
        }
        if scrolling {
            // Upstream's drawText keeps the fading alpha in the cells unblended:
            // the text shows full yellow, and a box drawn over it blends with that alpha.
            let age = self.now.saturating_sub(item.scroll_at) as f64;
            let alpha = ((1.0 - age / SCROLL_FADE_MS as f64).max(0.0) * 255.0).round() as u8;
            let yellow = Style::fg(Rgba::from_rgba_u8(255, 255, 0, alpha));
            let x = u32::try_from(center_x - item.scroll.len() as i64 / 2);
            if let (Ok(x), Ok(y), true) = (x, u32::try_from(row), alpha > 0) {
                for (column, ch) in (x..).zip(item.scroll.chars()) {
                    if let Some(&Cell { bg, .. }) = buffer.get(column, y) {
                        buffer.set(column, y, Cell::new(ch, yellow.with_bg(bg)));
                    }
                }
            }
            row += 1;
        }
        if got {
            draw_text(buffer, center_x - 2, row, "got", Style::fg(GOT_FG));
            let got_x = center_x - item.got.len() as i64 / 2;
            draw_text(buffer, got_x, row + 1, &item.got, Style::fg(GOT_TEXT_FG));
        }
        if index == CLIPPING_BOX {
            let inner = item.rect.inner(i64::MAX);
            let (ix, iy) = (inner.x as i32, inner.y as i32);
            buffer.push_scissor(ClipRect::new(ix, iy, inner.w as u32, inner.h as u32));
            let text = wrap(CLIPPED_TEXT, CLIPPED_WIDTH as usize).join("\n");
            draw_label(buffer, inner.x, inner.y, &text, Style::fg(WHITE));
            buffer.pop_scissor();
        }
    }
}

/// Upstream `drawText` with no background: the cells take the text's color
/// and keep their background; text starting left of the screen is dropped.
fn draw_text(buffer: &mut OptimizedBuffer, x: i64, y: i64, text: &str, style: Style) {
    if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) {
        buffer.draw_text(x, y, text, style);
    }
}

/// Upstream text renderables blend onto a transparent background, where a
/// space keeps a glyph beneath it; such a space is skipped.
fn draw_label(buffer: &mut OptimizedBuffer, x: i64, y: i64, text: &str, style: Style) {
    let mut glyph = [0u8; 4];
    for (row, line) in (y.max(0) as u32..).zip(text.lines()) {
        for (column, ch) in (x.max(0) as u32..).zip(line.chars()) {
            let below = buffer
                .get(column, row)
                .and_then(|cell| cell.content.as_char());
            if ch != ' ' || below.is_none_or(|below| below == ' ') {
                buffer.draw_text(column, row, ch.encode_utf8(&mut glyph), style);
            }
        }
    }
}

/// Upstream's default word wrap: a line breaks before the word that does not
/// fit, and a word longer than the width breaks anywhere.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_inclusive(' ') {
            let used = line.chars().count();
            if used > 0 && used + word.trim_end().chars().count() > width {
                lines.push(std::mem::take(&mut line));
            }
            for ch in word.chars() {
                if ch != ' ' && line.chars().count() >= width {
                    lines.push(std::mem::take(&mut line));
                }
                line.push(ch);
            }
        }
        lines.push(line);
    }
    lines
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        return run_headless(&config);
    }
    run_interactive()
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;
    let (mut parser, mut input_buffer) = (InputParser::new(), InputBuffer::new());
    let (mut stdin, mut buf) = (io::stdin(), [0u8; 256]);
    let mut demo = Demo::new(u32::from(term_w), u32::from(term_h));
    let started = Instant::now();
    let clock = || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

    loop {
        // Follow terminal resizes; the canvas keeps its startup size.
        if let Ok((w, h)) = terminal_size() {
            let size = (u32::from(w), u32::from(h));
            if size != renderer.size() {
                renderer.resize(size.0, size.1)?;
                demo.size = size;
            }
        }
        demo.frame(renderer.buffer(), clock());
        renderer.present()?;
        // A zero-length read is the 100 ms raw-mode timeout: it paces the
        // fading, and a second, empty feed turns a lone ESC into Escape.
        let n = stdin.read(&mut buf)?;
        let input = renderer.ingest(&buf[..n]);
        let mut events = input_buffer.feed(&input, &mut parser);
        if n == 0 {
            events.extend(input_buffer.feed(&[], &mut parser));
        }
        demo.now = clock();
        if events.iter().any(|event| demo.handle(event)) {
            return Ok(());
        }
    }
}

/// SGR mouse reports at zero-based cells: `code` 0 presses, 32 drags, 35 moves, 64 scrolls.
fn sgr(code: u32, points: &[(u32, u32)], release: bool) -> String {
    let end = if release { 'm' } else { 'M' };
    let report = |&(x, y): &(u32, u32)| format!("\x1b[<{code};{};{}{end}", x + 1, y + 1);
    points.iter().map(report).collect()
}

/// Press at the first point, drag through the rest, and release at the last.
fn drag(points: &[(u32, u32)], release: bool) -> String {
    let Some((first, rest)) = points.split_first() else {
        return String::new();
    };
    let last = points.last().filter(|_| release).map(std::slice::from_ref);
    sgr(0, &[*first], false) + &sgr(32, rest, false) + &sgr(0, last.unwrap_or(&[]), true)
}

/// Replay SGR reports through the interactive input path. A step's reports arrive 16 ms
/// apart within one frame; the clock then moves on by the step's wait.
fn replay_script(demo: &mut Demo, buffer: &mut OptimizedBuffer) -> Vec<String> {
    let click = |point| sgr(0, &[point], false) + &sgr(0, &[point], true);
    let canvas_move = sgr(35, &[4, 5, 6, 7, 8, 9].map(|x| (x, 6)), false);
    let canvas_drag = drag(&[(30, 6), (31, 6), (32, 6), (33, 6)], true);
    let box_2 = [(35, 14), (36, 14), (29, 13), (19, 11)];
    let box_2_drag = sgr(35, &box_2[..1], false) + &drag(&box_2, false);
    let box_4_drag = drag(&[(15, 20), (16, 20), (79, 23)], true);
    let malformed = "\x1b[<0;5M\x1b[<0;5;5;5M\x1b[<;5;5M".to_string();
    let beyond = format!("click {},5 beyond the canvas", demo.canvas.0 + 10);
    let script: Vec<(&str, String, u64)> = vec![
        ("move 4..9,6", canvas_move, 50),
        ("click 20,6", click((20, 6)), 0),
        ("drag 30..33,6", canvas_drag, 0),
        ("click 20,6 again", click((20, 6)), 0),
        (&beyond, click((demo.canvas.0 + 10, 5)), 0),
        ("click the title at 10,1", click((10, 1)), 0),
        ("click box 3 at 55,18", click((55, 18)), 0),
        ("drag box 2 over box 1", box_2_drag, 0),
        ("release box 2 on box 1", sgr(0, &[(19, 11)], true), 100),
        ("bounce after 100 ms", String::new(), 500),
        ("bounce after 600 ms", String::new(), 0),
        ("scroll up on box 3", sgr(64, &[(60, 20)], false), 1000),
        ("scroll text after 1000 ms", String::new(), 1100),
        ("scroll text after 2100 ms", String::new(), 0),
        ("malformed reports", malformed, 0),
        ("drag box 4 to 79,23", box_4_drag, 3100),
        ("after 3100 ms", String::new(), 0),
    ];

    let (mut parser, mut input) = (InputParser::new(), InputBuffer::new());
    let mut before = buffer.clone();
    let mut steps = Vec::with_capacity(script.len());
    for (label, bytes, wait) in script {
        for event in input.feed(bytes.as_bytes(), &mut parser) {
            demo.now += REPORT_MS;
            demo.handle(&event);
        }
        demo.frame(buffer, demo.now);
        // Each box as `bN=x,y,WxH,zZ,` then `pressed`, its "got" and scroll text.
        let (on, trail) = (demo.active.len(), demo.trail.len());
        let mut step = format!("{label}: on={on} trail={trail}");
        for (number, item) in (1..).zip(&demo.boxes) {
            let (Rect { x, y, w, h }, z) = (item.rect, item.z);
            let (got, scroll) = (&item.got, &item.scroll);
            let state = if item.dragging { "pressed" } else { "" };
            step += &format!(" b{number}={x},{y},{w}x{h},z{z},{state},'{got}','{scroll}'");
        }
        steps.push(format!("{step} {}", changed_cells(&before, buffer)));
        before.clone_from(buffer);
        demo.now += wait;
    }
    steps
}

/// Count and bounding box of the cells that differ between two frames.
fn changed_cells(before: &OptimizedBuffer, after: &OptimizedBuffer) -> String {
    let (mut count, mut x0, mut y0, mut x1, mut y1) = (0, u32::MAX, u32::MAX, 0, 0);
    for (x, y, cell) in after.iter_cells() {
        if before.get(x, y) != Some(cell) {
            count += 1;
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    let area = format!("{count} in {x0},{y0}..{x1},{y1}");
    format!("changed={}", if count == 0 { "none" } else { &area })
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = (u32::from(config.size.0), u32::from(config.size.1));
    let frames = config.max_frames.unwrap_or(1).max(1);
    let mut demo = Demo::new(width, height);
    let mut buffer = OptimizedBuffer::new(width, height);
    for frame in 0..frames {
        demo.frame(&mut buffer, frame * FRAME_MS);
    }
    let script = replay_script(&mut demo, &mut buffer);

    let at = |(x, y): &(i64, i64)| format!("{x},{y}");
    let toggled: Vec<_> = demo.active.iter().map(at).collect();
    let glyph = |x, y| buffer.get(x, y).and_then(|cell| cell.content.as_char());
    let mut sample_rows = Vec::new();
    for y in [1, 2, 3, 4, 6, 8, 11, 12, 13, 14, 16, 18, 20, 21, 23] {
        let text: String = (0..width).map(|x| glyph(x, y).unwrap_or(' ')).collect();
        sample_rows.extend((y < height).then(|| text.trim_end().to_string()));
    }
    let visible = |cell: &(u32, u32, &Cell)| cell.2.content.as_char().is_some_and(|c| c != ' ');
    let non_space_cells = buffer.iter_cells().filter(visible).count();

    if config.dump_json {
        let snapshot = json!({
            "config": { "max_frames": frames },
            "headless_size": { "width": width, "height": height },
            "frames_rendered": frames,
            "toggled_cells": toggled,
            "non_space_cells": non_space_cells,
            "sample_rows": sample_rows,
            "script": script,
        });
        let text = serde_json::to_string_pretty(&snapshot).map_err(io::Error::other)?;
        println!("{text}");
    }
    Ok(())
}

#[derive(Clone, Debug, Default)]
struct Config {
    headless: bool,
    size: (u16, u16),
    dump_json: bool,
    max_frames: Option<u64>,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_string())
}

fn number<T: std::str::FromStr>(text: &str) -> io::Result<T> {
    text.parse().map_err(|_| invalid("invalid number"))
}

fn parse_args(mut args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config {
        size: (80, 24),
        ..Config::default()
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| invalid("missing option value"));
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.dump_json = true,
            "--max-frames" => config.max_frames = Some(number(&value()?)?),
            "--headless-size" => {
                let size = value()?;
                let (w, h) = size
                    .split_once('x')
                    .ok_or_else(|| invalid("bad WxH size"))?;
                config.size = (number::<u16>(w)?.max(1), number::<u16>(h)?.max(1));
            }
            other => return Err(invalid(&format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
}
