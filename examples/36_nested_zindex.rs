//! Demo 36: Nested Z-Index Demo — parent and child layer order
//!
//! Port of upstream `packages/examples/src/nested-zindex-demo.ts` (pinned at
//! `da5507e1`). Three parent groups, A, B and C, each hold two bordered boxes
//! and two text labels. A parent's z-index orders whole groups against each
//! other; a child's z-index orders items only inside its own group. Every
//! phase interval (2000 ms by default) the demo reassigns the three parent
//! z-indices, cycling through four phases, which changes which group covers
//! the others where they overlap.
//!
//! Controls, as upstream: `+` or `=` shortens the phase interval by 200 ms
//! (down to 500 ms), `-` or `_` lengthens it by 200 ms (up to 5000 ms), and
//! Ctrl+C exits. Esc and `q` also exit; they are the local exit convention
//! (upstream's launcher returns to its menu on Esc). Upstream's shared
//! `setupCommonDemoKeys` debug keys (console, debug overlay, hit-grid dump,
//! start/stop) belong to its example harness and are not ported.
//!
//! The headless path replaces the wall clock with a fixed clock, so its output
//! is deterministic.
//!
//! Run with: cargo run --example `36_nested_zindex`

use cellblit as opentui;
use opentui::buffer::BoxStyle;
use opentui::cell::CellContent;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::unicode::display_width;
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};
use std::time::{SystemTime, UNIX_EPOCH};
use support::{Config, escape_json, json_string_array, parse_args, row_text};

mod support;

const HELP_TEXT: &str = "36_nested_zindex - nested z-index demo
    (port of upstream nested-zindex-demo.ts)

USAGE:
    36_nested_zindex [OPTIONS]

KEYS:
    + or =                  Shorten the phase interval by 200 ms (minimum 500)
    - or _                  Lengthen the phase interval by 200 ms (maximum 5000)
    Ctrl+C, Esc, q          Exit

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)
";

/// Renderer background (upstream `renderer.setBackgroundColor`).
const BACKGROUND: Rgba = Rgba::from_rgb_hex(0x001122);

const DEFAULT_SPEED_MS: u64 = 2000;
const MIN_SPEED_MS: u64 = 500;
const MAX_SPEED_MS: u64 = 5000;
const SPEED_STEP_MS: u64 = 200;

const GROUP_NAMES: [char; 3] = ['A', 'B', 'C'];

/// Parent z-indices for groups A, B and C in each phase.
const PHASE_Z: [[i32; 3]; 4] = [[100, 50, 20], [50, 20, 100], [20, 100, 50], [60, 60, 60]];

const PHASE_NAMES: [&str; 4] = [
    "Original Hierarchy",
    "C Group on Top",
    "B Group on Top",
    "Equal Parents (Child z-index matters)",
];

/// Positions of the parent container's children, in the order upstream adds
/// them. Groups A, B and C sit at `GROUP_A + group`.
const GROUP_A: usize = 1;
const PHASE_INDICATOR: usize = 6;
const ZINDEX_DISPLAY: usize = 7;

/// A buffer large enough to hold the whole scene without clipping: the widest
/// line ends at column 107 and the lowest at row 29.
const SCENE_WIDTH: u32 = 110;
const SCENE_HEIGHT: u32 = 30;

/// Cells covered by two groups: A over B at the first two, B over C at the
/// last two. The background left in each cell names the group painted on top.
const OVERLAP_PROBES: [(u32, u32); 4] = [(35, 13), (33, 14), (50, 17), (48, 18)];

#[derive(Clone, Debug)]
struct BoxItem {
    id: &'static str,
    left: u32,
    top: u32,
    width: u32,
    height: u32,
    bg: Rgba,
    /// The border style for a border color.
    border: fn(Style) -> BoxStyle,
    border_color: Rgba,
    title: Option<String>,
}

#[derive(Clone, Debug)]
struct TextItem {
    id: &'static str,
    content: String,
    left: u32,
    top: u32,
    fg: Rgba,
    bold: bool,
    underline: bool,
}

/// `(left, top, width, height)` in cells.
type CellRect = (u32, u32, u32, u32);

#[derive(Clone, Debug)]
enum Item {
    Box(BoxItem),
    Text(TextItem),
}

impl Item {
    const fn id(&self) -> &'static str {
        match self {
            Self::Box(item) => item.id,
            Self::Text(item) => item.id,
        }
    }

    /// The cells this item covers, before clipping.
    fn rect(&self) -> CellRect {
        match self {
            Self::Box(item) => (item.left, item.top, item.width, item.height),
            Self::Text(item) => (item.left, item.top, text_width(&item.content), 1),
        }
    }
}

/// A child of a container with its own z-index.
#[derive(Clone, Debug)]
struct Child<T> {
    z: i32,
    node: T,
}

impl<T> Child<T> {
    const fn new(z: i32, node: T) -> Self {
        Self { z, node }
    }
}

/// A container's children and the order they are painted in.
///
/// Upstream keeps a separate paint-order array for each renderable and, after
/// a child's z-index changes, re-sorts that array in place with a stable sort
/// at the next render. Children with equal z-indices therefore keep the order
/// of the previous sort, not the order they were added. Sorting `order` in
/// place at every render reproduces that: re-sorting an already sorted array
/// changes nothing.
#[derive(Clone, Debug)]
struct Container<T> {
    children: Vec<Child<T>>,
    order: Vec<usize>,
}

impl<T> Container<T> {
    fn new(children: Vec<Child<T>>) -> Self {
        let order = (0..children.len()).collect();
        Self { children, order }
    }

    fn sort_paint_order(&mut self) {
        let children = &self.children;
        self.order
            .sort_by_key(|&index| children.get(index).map_or(0, |child| child.z));
    }

    /// Children from back to front.
    fn painted(&self) -> impl Iterator<Item = &Child<T>> {
        self.order
            .iter()
            .filter_map(|&index| self.children.get(index))
    }
}

/// A parent group: a container with no drawing of its own.
#[derive(Clone, Debug)]
struct Group {
    name: char,
    items: Container<Item>,
}

#[derive(Clone, Debug)]
enum RootNode {
    Text(TextItem),
    Group(Group),
}

/// The upstream scene: one parent container holding the title, the three
/// groups, two explanation lines, the phase indicator and the z-index line.
struct Scene {
    root: Container<RootNode>,
    phase: usize,
    speed_ms: u64,
}

impl Scene {
    fn new() -> Self {
        let text_child = |&(id, top, fg, style, content): &RootText| {
            let item = text(id, content, (10, top), fg, style);
            Child::new(1000, RootNode::Text(item))
        };
        let (title, notes) = ROOT_TEXTS.split_at(1);
        let root = title
            .iter()
            .map(text_child)
            .chain(GROUPS.iter().map(group))
            .chain(notes.iter().map(text_child))
            .collect();
        Self {
            root: Container::new(root),
            phase: 0,
            speed_ms: DEFAULT_SPEED_MS,
        }
    }

    /// Upstream's frame callback: derive the phase from the clock and, when it
    /// changes, reassign the parent z-indices, box titles and status lines.
    fn frame_update(&mut self, clock_ms: u64) {
        let speed = self.speed_ms.max(1);
        let new_phase = usize::try_from((clock_ms % (speed * 4)) / speed).unwrap_or(0);
        if new_phase == self.phase {
            return;
        }
        self.phase = new_phase;
        let z = PHASE_Z.get(new_phase).copied().unwrap_or(PHASE_Z[0]);
        for (index, (&name, &group_z)) in GROUP_NAMES.iter().zip(z.iter()).enumerate() {
            let Some(child) = self.root.children.get_mut(GROUP_A + index) else {
                continue;
            };
            child.z = group_z;
            if let RootNode::Group(group) = &mut child.node
                && let Some(first) = group.items.children.first_mut()
                && let Item::Box(first_box) = &mut first.node
            {
                first_box.title = Some(format!("Parent {name} (z={group_z})"));
            }
        }
        let name = PHASE_NAMES.get(new_phase).copied().unwrap_or_default();
        let [a, b, c] = z;
        let indicator = format!("Animation Phase: {}/4 - {name}", new_phase + 1);
        let display = format!("Current Z-Indices - A:{a}, B:{b}, C:{c}");
        self.set_text(PHASE_INDICATOR, indicator);
        self.set_text(ZINDEX_DISPLAY, display);
    }

    fn set_text(&mut self, index: usize, content: String) {
        if let Some(child) = self.root.children.get_mut(index)
            && let RootNode::Text(item) = &mut child.node
        {
            item.content = content;
        }
    }

    fn text_of(&self, index: usize) -> String {
        match self.root.children.get(index).map(|child| &child.node) {
            Some(RootNode::Text(item)) => item.content.clone(),
            _ => String::new(),
        }
    }

    fn groups(&self) -> impl Iterator<Item = &Group> {
        self.root
            .children
            .iter()
            .filter_map(|child| match &child.node {
                RootNode::Group(group) => Some(group),
                RootNode::Text(_) => None,
            })
    }

    fn titles(&self) -> Vec<String> {
        self.groups()
            .filter_map(|group| group.items.children.first())
            .filter_map(|first| match &first.node {
                Item::Box(first_box) => first_box.title.clone(),
                Item::Text(_) => None,
            })
            .collect()
    }

    /// Group names from back to front, as of the last render.
    fn paint_order(&self) -> String {
        let names: Vec<String> = self
            .root
            .painted()
            .filter_map(|child| match &child.node {
                RootNode::Group(group) => Some(group.name.to_string()),
                RootNode::Text(_) => None,
            })
            .collect();
        names.join(", ")
    }

    /// Paint the scene into `target`, sorting each container first as
    /// upstream does at render time.
    fn render(&mut self, target: &mut OptimizedBuffer) {
        target.clear(BACKGROUND);
        self.root.sort_paint_order();
        for child in &mut self.root.children {
            if let RootNode::Group(group) = &mut child.node {
                group.items.sort_paint_order();
            }
        }
        for child in self.root.painted() {
            match &child.node {
                RootNode::Text(item) => draw_text_item(target, item),
                RootNode::Group(group) => {
                    for item in group.items.painted() {
                        match &item.node {
                            Item::Box(box_item) => draw_box_item(target, box_item),
                            Item::Text(text_item) => draw_text_item(target, text_item),
                        }
                    }
                }
            }
        }
    }
}

/// The layout of one upstream group.
#[derive(Clone, Copy, Debug)]
struct GroupSpec {
    name: char,
    parent_z: i32,
    /// The titled box's border; the other box has a single border.
    border: fn(Style) -> BoxStyle,
    /// Box and label ids, the titled box first.
    ids: [[&'static str; 2]; 2],
    /// `(left, top, background, colour, z-index)` of each box, the titled
    /// box first.
    boxes: [(u32, u32, u32, u32, i32); 2],
}

/// The three upstream groups, in the order the parent container adds them.
#[rustfmt::skip]
const GROUPS: [GroupSpec; 3] = [
    GroupSpec { name: 'A', parent_z: 100, border: BoxStyle::single,
        ids: [["box-a1", "text-a1"], ["box-a2", "text-a2"]],
        boxes: [(15, 8, 0x220044, 0xFF44FF, 10), (20, 11, 0x440044, 0xFF88FF, 5)] },
    GroupSpec { name: 'B', parent_z: 50, border: BoxStyle::double,
        ids: [["box-b1", "text-b1"], ["box-b2", "text-b2"]],
        boxes: [(30, 12, 0x004422, 0x44FF44, 20), (35, 15, 0x004400, 0x88FF88, 15)] },
    GroupSpec { name: 'C', parent_z: 20, border: BoxStyle::rounded,
        ids: [["box-c1", "text-c1"], ["box-c2", "text-c2"]],
        boxes: [(45, 16, 0x442200, 0xFFFF44, 30), (50, 19, 0x444400, 0xFFFF88, 25)] },
];

/// A text child of the parent container: id, row, colour, `(bold,
/// underline)`, and content. Each starts at column 10 with z-index 1000.
type RootText = (&'static str, u32, u32, (bool, bool), &'static str);

/// The title, then the lines below the groups, in upstream order.
#[rustfmt::skip]
const ROOT_TEXTS: [RootText; 5] = [
    ("main-title", 2, 0xFFFF00, (true, true), "Nested Render Objects & Z-Index Demo"),
    ("explanation1", 25, 0xAAAAAA, (false, false),
        "Key Concept: Parent z-index determines group layering, child z-index determines order within group"),
    ("explanation2", 26, 0xAAAAAA, (false, false),
        "Even if Child C1 has z=30, it renders behind Parent A & B because Parent C has z=20"),
    ("phase-indicator", 28, 0xFFFFFF, (true, false), "Animation Phase: 1/4"),
    ("zindex-display", 29, 0xFFFFFF, (false, false), "Current Z-Indices - A:100, B:50, C:20"),
];

fn text(
    id: &'static str,
    content: &str,
    (left, top): (u32, u32),
    fg: u32,
    (bold, underline): (bool, bool),
) -> TextItem {
    TextItem {
        id,
        content: content.to_string(),
        left,
        top,
        fg: Rgba::from_rgb_hex(fg),
        bold,
        underline,
    }
}

/// One upstream group: a titled 25x6 box with its bold label, then an
/// untitled 15x4 single-border box with its label. Each label shares its
/// box's z-index and color and sits two columns in from the box's left edge.
fn group(spec: &GroupSpec) -> Child<RootNode> {
    let (name, parent_z) = (spec.name, spec.parent_z);
    let mut items = Vec::with_capacity(4);
    for (n, ([box_id, label_id], (left, top, bg, color, z))) in
        (1..).zip(spec.ids.into_iter().zip(spec.boxes))
    {
        let first = n == 1;
        let (width, height, label_row) = if first { (25, 6, 2) } else { (15, 4, 1) };
        let border = if first { spec.border } else { BoxStyle::single };
        let title = first.then(|| format!("Parent {name} (z={parent_z})"));
        let (bg, border_color) = (Rgba::from_rgb_hex(bg), Rgba::from_rgb_hex(color));
        let boxed = BoxItem {
            id: box_id,
            left,
            top,
            width,
            height,
            bg,
            border,
            border_color,
            title,
        };
        items.push(Child::new(z, Item::Box(boxed)));
        let content = format!("Child {name}{n} (z={z})");
        let at = (left + 2, top + label_row);
        let label = text(label_id, &content, at, color, (first, false));
        items.push(Child::new(z, Item::Text(label)));
    }
    let items = Container::new(items);
    Child::new(parent_z, RootNode::Group(Group { name, items }))
}

fn text_width(text: &str) -> u32 {
    u32::try_from(display_width(text)).unwrap_or(u32::MAX)
}

fn draw_text_item(target: &mut OptimizedBuffer, item: &TextItem) {
    let mut style = Style::fg(item.fg);
    if item.bold {
        style = style.with_bold();
    }
    if item.underline {
        style = style.with_underline();
    }
    // No background: the text keeps the background of the cells beneath it.
    target.draw_text(item.left, item.top, &item.content, style);
}

/// Draw a filled, bordered box the way upstream `drawBox` does: background
/// over the whole box, border in the border color, and the title in the
/// border color on the top edge.
fn draw_box_item(target: &mut OptimizedBuffer, item: &BoxItem) {
    target.fill_rect(item.left, item.top, item.width, item.height, item.bg);
    let style = Style::fg(item.border_color);
    let box_style = (item.border)(style);
    target.draw_box(item.left, item.top, item.width, item.height, box_style);
    if let Some(title) = &item.title
        && let Some(x) = title_x(item.left, item.width, text_width(title), target.width())
    {
        target.draw_text(x, item.top, title, style);
    }
}

/// Upstream's centered title column (`computeBoxTitleLayout`). The title needs
/// two cells of border on each side. When the screen cuts the box's right
/// edge, the title moves left to stay inside the visible part, but never
/// closer than two cells to the box's left edge.
fn title_x(left: u32, width: u32, title_width: u32, screen_width: u32) -> Option<u32> {
    if left >= screen_width || title_width == 0 || width < title_width.saturating_add(4) {
        return None;
    }
    let visible_right = left
        .saturating_add(width.saturating_sub(1))
        .min(screen_width.saturating_sub(1));
    let centered = left + ((width - title_width) / 2).max(2);
    Some(
        centered
            .min(visible_right.saturating_sub(title_width))
            .max(left + 2),
    )
}

/// Upstream's speed keys: `+`/`=` shorten the phase interval, `-`/`_`
/// lengthen it, both clamped.
fn apply_speed_key(speed_ms: u64, key: char) -> u64 {
    match key {
        '+' | '=' => speed_ms.saturating_sub(SPEED_STEP_MS).max(MIN_SPEED_MS),
        '-' | '_' => speed_ms.saturating_add(SPEED_STEP_MS).min(MAX_SPEED_MS),
        _ => speed_ms,
    }
}

fn wall_clock_ms() -> u64 {
    let now = SystemTime::now();
    let elapsed = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1), HELP_TEXT)?;

    if config.headless {
        return run_headless(&config);
    }

    run_interactive()
}

fn run_interactive() -> io::Result<()> {
    let mut size = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(size.0), u32::from(size.1))?;
    renderer.set_background(BACKGROUND);
    let _raw_guard = enable_raw_mode()?;

    let mut scene = Scene::new();
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        // The raw-mode read below returns at least every 100 ms, so this loop
        // also serves as the frame clock and the resize poll. The scene keeps
        // its coordinates; a new size only changes what the screen clips.
        if let Ok(current) = terminal_size()
            && current != size
        {
            size = current;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
        }
        scene.frame_update(wall_clock_ms());
        scene.render(renderer.buffer());
        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        // Take terminal probe replies out before the parser sees them, otherwise
        // they are typed into the demo and, after teardown, into the shell
        // (upstream anomalyco/opentui #1034). A zero-length read is the raw-mode
        // timeout, so release the bytes the filter is holding mid-sequence, or a
        // lone ESC never reaches the parser.
        let input = if n > 0 {
            renderer.filter_input(&buf[..n])
        } else {
            renderer.take_pending_input()
        };
        if input.is_empty() {
            continue;
        }
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                // The parser reports a lone ESC as incomplete, because more
                // bytes could follow it. Once the read has timed out, none
                // will: it is the Esc key.
                if n == 0 && input[off..] == [0x1b] {
                    return Ok(());
                }
                break;
            };
            off += used;
            if let Event::Key(key) = event {
                if key.is_ctrl_c() {
                    return Ok(());
                }
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Char(ch) => scene.speed_ms = apply_speed_key(scene.speed_ms, ch),
                    _ => {}
                }
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.size();
    let frames = config.frames();

    // Frame `f` runs the frame update at `f` phase intervals on a fixed clock,
    // so each frame advances one phase, as the wall clock does every interval.
    let mut scene = Scene::new();
    let mut buffer = OptimizedBuffer::new(width, height);
    for frame in 0..frames {
        scene.frame_update(frame.saturating_mul(scene.speed_ms));
        scene.render(&mut buffer);
    }
    let final_phase_indicator = scene.text_of(PHASE_INDICATOR);
    let non_space_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
                && cell.content.as_char() != Some(' ')
        })
        .count();

    let (phase_walk, _) = phase_walk(width, height);

    if config.headless_dump_json {
        let indicator = escape_json(&final_phase_indicator);
        let speed_keys = json_string_array(&speed_key_walk());
        let clipping = json_string_array(&clipping_report(&Scene::new(), width, height));
        let walk = phase_walk.join(",\n");
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"final_phase_indicator\": \"{indicator}\",\n  \"non_space_cells\": {non_space_cells},\n  \"speed_ms\": {DEFAULT_SPEED_MS},\n  \"speed_keys\": {speed_keys},\n  \"clipping\": {clipping},\n  \"phase_walk\": [\n{walk}\n  ]\n}}"
        );
    }

    Ok(())
}

/// Render the initial state, then one full cycle (phases 2, 3, 4, then 1
/// again), so the equal-z phase is reached from the "B on top" phase as in a
/// running demo. Each state is rendered at the full scene size, for the
/// overlap probes and the changed-cell counts, and at the configured size,
/// for the screen rows. Returns each state as a JSON object, and the number
/// of changed cells outside the expected areas over the whole walk.
fn phase_walk(width: u32, height: u32) -> (Vec<String>, usize) {
    let mut scene = Scene::new();
    let expected = expected_change_mask();
    let mut previous: Option<OptimizedBuffer> = None;
    let (mut states, mut outside_total) = (Vec::new(), 0);
    for step in 0..=4u64 {
        let clock_ms = step * scene.speed_ms;
        scene.frame_update(clock_ms);
        let mut full = OptimizedBuffer::new(SCENE_WIDTH, SCENE_HEIGHT);
        scene.render(&mut full);
        let mut screen = OptimizedBuffer::new(width, height);
        scene.render(&mut screen);

        let (changed, outside) = previous
            .as_ref()
            .map_or((0, 0), |before| count_changes(before, &full, &expected));
        outside_total += outside;
        let probes: Vec<String> = OVERLAP_PROBES
            .iter()
            .map(|&(x, y)| describe_cell(&scene, &full, x, y))
            .collect();
        let rows: Vec<String> = (0..screen.height())
            .map(|row| row_text(&screen, row))
            .collect();
        let indicator = escape_json(&scene.text_of(PHASE_INDICATOR));
        let display = escape_json(&scene.text_of(ZINDEX_DISPLAY));
        let titles = json_string_array(&scene.titles());
        let order = escape_json(&scene.paint_order());
        let (probes, rows) = (json_string_array(&probes), json_string_array(&rows));
        states.push(format!(
            "    {{\n      \"clock_ms\": {clock_ms},\n      \"phase_indicator\": \"{indicator}\",\n      \"zindex_display\": \"{display}\",\n      \"titles\": {titles},\n      \"paint_order\": \"{order}\",\n      \"top_cells\": {probes},\n      \"changed_cells\": {changed},\n      \"changed_outside_overlaps\": {outside},\n      \"rows\": {rows}\n    }}"
        ));
        previous = Some(full);
    }
    (states, outside_total)
}

/// Cells a phase change may alter: cells covered by more than one group, the
/// top edges of the titled boxes, and the two status rows. Every other cell
/// must stay the same from phase to phase.
fn expected_change_mask() -> Vec<bool> {
    let scene = Scene::new();
    let cells = (SCENE_WIDTH * SCENE_HEIGHT) as usize;
    let mut owners = vec![0u8; cells];
    let mut expected = vec![false; cells];
    for (bit, group) in scene.groups().enumerate() {
        for child in &group.items.children {
            let (left, top, w, h) = child.node.rect();
            let titled = h > 1 && matches!(&child.node, Item::Box(b) if b.title.is_some());
            for y in top..(top + h).min(SCENE_HEIGHT) {
                let title_row = titled && y == top;
                for x in left..(left + w).min(SCENE_WIDTH) {
                    let index = (y * SCENE_WIDTH + x) as usize;
                    if let Some(owner) = owners.get_mut(index) {
                        *owner |= 1 << bit;
                    }
                    if title_row && let Some(cell) = expected.get_mut(index) {
                        *cell = true;
                    }
                }
            }
        }
    }
    for (cell, mask) in expected.iter_mut().zip(&owners) {
        if mask.count_ones() > 1 {
            *cell = true;
        }
    }
    for row in [PHASE_INDICATOR, ZINDEX_DISPLAY] {
        if let Some(RootNode::Text(item)) = scene.root.children.get(row).map(|child| &child.node)
            && item.top < SCENE_HEIGHT
        {
            let start = (item.top * SCENE_WIDTH) as usize;
            for cell in expected.iter_mut().skip(start).take(SCENE_WIDTH as usize) {
                *cell = true;
            }
        }
    }
    expected
}

/// Cells that differ between two frames, in total and outside the expected
/// change `mask`.
fn count_changes(from: &OptimizedBuffer, to: &OptimizedBuffer, mask: &[bool]) -> (usize, usize) {
    let (mut changed, mut outside) = (0, 0);
    for (x, y, cell) in to.iter_cells() {
        if from.get(x, y) != Some(cell) {
            changed += 1;
            let index = (y * to.width() + x) as usize;
            if !mask.get(index).copied().unwrap_or(false) {
                outside += 1;
            }
        }
    }
    (changed, outside)
}

/// `(x,y) owner 'glyph' fg on bg`, where the owner is the group whose box
/// background shows in the cell.
fn describe_cell(scene: &Scene, buffer: &OptimizedBuffer, x: u32, y: u32) -> String {
    let Some(cell) = buffer.get(x, y) else {
        return format!("({x},{y}) outside");
    };
    let has_bg = |child: &Child<Item>| matches!(&child.node, Item::Box(b) if b.bg == cell.bg);
    let owner = scene
        .groups()
        .find(|group| group.items.children.iter().any(&has_bg))
        .map_or('-', |group| group.name);
    let (glyph, fg, bg) = (cell.content.as_char().unwrap_or(' '), cell.fg, cell.bg);
    format!("({x},{y}) {owner} '{glyph}' {fg} on {bg}")
}

/// Every item's visibility at the configured size: whole, cut at the right or
/// bottom edge, or entirely off screen.
fn clipping_report(scene: &Scene, width: u32, height: u32) -> Vec<String> {
    let mut items: Vec<(&'static str, CellRect)> = Vec::new();
    for child in &scene.root.children {
        match &child.node {
            RootNode::Text(item) => {
                items.push((item.id, (item.left, item.top, text_width(&item.content), 1)));
            }
            RootNode::Group(group) => {
                for item in &group.items.children {
                    items.push((item.node.id(), item.node.rect()));
                }
            }
        }
    }
    items
        .into_iter()
        .map(|(id, (left, top, w, h))| {
            let status = if left >= width || top >= height {
                "hidden"
            } else {
                match (left + w > width, top + h > height) {
                    (false, false) => "whole",
                    (true, false) => "cut right",
                    (false, true) => "cut bottom",
                    (true, true) => "cut right and bottom",
                }
            };
            format!("{id} {status}")
        })
        .collect()
}

/// Drive the speed keys past both limits.
fn speed_key_walk() -> Vec<String> {
    let mut speed = DEFAULT_SPEED_MS;
    let mut out = vec![format!("start {speed}")];
    for (key, presses) in [('+', 10), ('=', 1), ('-', 30), ('_', 1)] {
        for _ in 0..presses {
            speed = apply_speed_key(speed, key);
        }
        out.push(format!("{key} x{presses} -> {speed}"));
    }
    out
}
