//! Demo 70: Draggable Cube — CPU/software 3D supersampled terminal demo.
//!
//! Inspired by the upstream `OpenTUI` interactive 3D cube demo
//! (`draggable-three-demo.ts`), this CPU/software 3D demo grows the
//! rotating-cube math from demo 43 into a solid, face-shaded cube rasterized
//! with a depth buffer into half-block cells (two vertical pixels per cell).
//! Dragging with the mouse rotates the cube — the drag delta maps to yaw and
//! pitch — and a subtle idle spin plus bob runs off a frame counter, echoing
//! the upstream per-frame rotation callback.
//!
//! Headless mode applies a scripted drag delta, advances a fixed number of
//! idle frames, and prints a deterministic JSON snapshot of the result.
//!
//! Run with: cargo run --example `70_draggable_cube`

use cellblit as opentui;
use opentui::cell::{Cell, CellContent};
use opentui::input::{Event, InputParser, KeyCode, MouseEventKind};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, RendererOptions, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "70_draggable_cube - mouse-draggable solid cube with idle animation

USAGE:
    70_draggable_cube [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless idle frames (default: 1)

MOUSE / KEYS (interactive):
    drag      rotate the cube (horizontal = yaw, vertical = pitch)
    space     pause/resume the idle spin
    r         reset the orientation
    q / Esc   quit
";

/// Cube half-size in model units.
const HALF: f64 = 0.9;
/// Distance from the camera to the cube center.
const CAMERA_DIST: f64 = 4.0;
/// Drag sensitivity: radians per cell of mouse travel. Vertical cells are
/// twice as tall as they are wide, so pitch moves twice as fast.
const DRAG_YAW: f64 = 0.06;
const DRAG_PITCH: f64 = 0.12;
/// Idle spin per frame (~0.6/0.4/0.2 radians per second at 30 frames/s,
/// matching the upstream rotation speed vector).
const IDLE_YAW: f64 = 0.020;
const IDLE_PITCH: f64 = 0.013;
const IDLE_ROLL: f64 = 0.007;
/// Scripted drag delta used by headless mode (cells right, cells up).
const HEADLESS_DRAG_DX: i64 = 10;
const HEADLESS_DRAG_DY: i64 = -4;

#[derive(Clone, Debug)]
struct Config {
    headless: bool,
    headless_size: (u16, u16),
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            headless: false,
            headless_size: (80, 24),
            headless_dump_json: false,
            max_frames: None,
        }
    }
}

/// Minimal 3D vector used for geometry and linear-space color math.
#[derive(Clone, Copy, Debug)]
struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

impl Vec3 {
    const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    fn scale(self, k: f64) -> Self {
        Self::new(self.x * k, self.y * k, self.z * k)
    }

    fn dot(self, o: Self) -> f64 {
        self.x.mul_add(o.x, self.y.mul_add(o.y, self.z * o.z))
    }

    fn cross(self, o: Self) -> Self {
        Self::new(
            self.y.mul_add(o.z, -(self.z * o.y)),
            self.z.mul_add(o.x, -(self.x * o.z)),
            self.x.mul_add(o.y, -(self.y * o.x)),
        )
    }

    fn normalized(self) -> Self {
        let len = self.dot(self).sqrt();
        if len <= f64::EPSILON {
            Self::new(0.0, 0.0, 0.0)
        } else {
            self.scale(1.0 / len)
        }
    }
}

fn rotate_y(v: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    Vec3::new(v.x.mul_add(c, v.z * s), v.y, (-v.x).mul_add(s, v.z * c))
}

fn rotate_x(v: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    Vec3::new(v.x, v.y.mul_add(c, -(v.z * s)), v.y.mul_add(s, v.z * c))
}

fn rotate_z(v: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    Vec3::new(v.x.mul_add(c, -(v.y * s)), v.x.mul_add(s, v.y * c), v.z)
}

/// Cube orientation and animation state.
#[derive(Clone, Copy, Debug)]
struct CubeState {
    yaw: f64,
    pitch: f64,
    roll: f64,
    spinning: bool,
}

impl CubeState {
    const fn new() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            spinning: true,
        }
    }

    /// Map a drag delta (in cells) onto rotation angles.
    #[allow(clippy::suboptimal_flops)]
    const fn apply_drag(&mut self, dx: i64, dy: i64) {
        self.yaw += dx as f64 * DRAG_YAW;
        self.pitch += dy as f64 * DRAG_PITCH;
    }

    /// One idle-animation step, the CPU stand-in for the upstream
    /// per-frame rotation callback.
    fn idle_step(&mut self) {
        if self.spinning {
            self.yaw += IDLE_YAW;
            self.pitch += IDLE_PITCH;
            self.roll += IDLE_ROLL;
        }
    }
}

/// Pixel raster with a depth buffer; height is twice the cell height.
struct Raster {
    width: u32,
    height: u32,
    color: Vec<Rgba>,
    depth: Vec<f64>,
}

impl Raster {
    fn new(width: u32, height: u32) -> Self {
        let len = (width as usize) * (height as usize);
        Self {
            width,
            height,
            color: vec![Rgba::BLACK; len],
            depth: vec![f64::INFINITY; len],
        }
    }

    fn set(&mut self, x: u32, y: u32, z: f64, color: Rgba) {
        if x < self.width && y < self.height {
            let idx = (y as usize) * (self.width as usize) + (x as usize);
            if z < self.depth[idx] {
                self.depth[idx] = z;
                self.color[idx] = color;
            }
        }
    }

    /// Fill one screen-space triangle with flat `color`, depth-tested.
    /// Vertices are (pixel x, pixel y, view depth z).
    fn fill_triangle(
        &mut self,
        v0: (f64, f64, f64),
        v1: (f64, f64, f64),
        v2: (f64, f64, f64),
        color: Rgba,
    ) {
        let edge = |ax: f64, ay: f64, bx: f64, by: f64, px: f64, py: f64| -> f64 {
            (bx - ax).mul_add(py - ay, -((by - ay) * (px - ax)))
        };
        let area = edge(v0.0, v0.1, v1.0, v1.1, v2.0, v2.1);
        if area.abs() < 1e-9 {
            return;
        }
        let min_x = v0.0.min(v1.0).min(v2.0).floor().max(0.0) as u32;
        let max_x = (v0.0.max(v1.0).max(v2.0).ceil() as i64).clamp(0, i64::from(self.width)) as u32;
        let min_y = v0.1.min(v1.1).min(v2.1).floor().max(0.0) as u32;
        let max_y =
            (v0.1.max(v1.1).max(v2.1).ceil() as i64).clamp(0, i64::from(self.height)) as u32;

        for py in min_y..max_y {
            for px in min_x..max_x {
                let sx = f64::from(px) + 0.5;
                let sy = f64::from(py) + 0.5;
                let w0 = edge(v1.0, v1.1, v2.0, v2.1, sx, sy) / area;
                let w1 = edge(v2.0, v2.1, v0.0, v0.1, sx, sy) / area;
                let w2 = edge(v0.0, v0.1, v1.0, v1.1, sx, sy) / area;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    let z = w0.mul_add(v0.2, w1.mul_add(v1.2, w2 * v2.2));
                    self.set(px, py, z, color);
                }
            }
        }
    }

    /// Copy the raster into terminal cells: '▀' with the top pixel as the
    /// foreground color and the bottom pixel as the background color.
    fn blit(&self, buffer: &mut OptimizedBuffer) {
        for cy in 0..self.height / 2 {
            for cx in 0..self.width {
                let top = self.color[((cy * 2) as usize) * (self.width as usize) + cx as usize];
                let bottom =
                    self.color[((cy * 2 + 1) as usize) * (self.width as usize) + cx as usize];
                let style = Style::builder().fg(top).bg(bottom).build();
                buffer.set(cx, cy, Cell::new('▀', style));
            }
        }
    }
}

/// The 12 triangles of the cube (two per face), in model space.
fn cube_mesh() -> Vec<[Vec3; 3]> {
    let v = |x: f64, y: f64, z: f64| Vec3::new(x * HALF, y * HALF, z * HALF);
    let corners = [
        v(-1.0, -1.0, -1.0),
        v(1.0, -1.0, -1.0),
        v(1.0, 1.0, -1.0),
        v(-1.0, 1.0, -1.0),
        v(-1.0, -1.0, 1.0),
        v(1.0, -1.0, 1.0),
        v(1.0, 1.0, 1.0),
        v(-1.0, 1.0, 1.0),
    ];
    // Each face as a quad of corner indices.
    let faces: [[usize; 4]; 6] = [
        [0, 1, 2, 3], // front (-z)
        [5, 4, 7, 6], // back (+z)
        [4, 0, 3, 7], // left (-x)
        [1, 5, 6, 2], // right (+x)
        [3, 2, 6, 7], // top (+y)
        [4, 5, 1, 0], // bottom (-y)
    ];
    let mut tris = Vec::with_capacity(12);
    for face in faces {
        tris.push([corners[face[0]], corners[face[1]], corners[face[2]]]);
        tris.push([corners[face[0]], corners[face[2]], corners[face[3]]]);
    }
    tris
}

/// Phong-style flat shading for one cube face, mirroring the upstream
/// material: cyan-blue base, warm key light, cool fill light, ambient, and
/// a tight specular highlight. `normal` and `centroid` are in view space
/// (camera at origin looking toward +z).
fn shade_face(normal: Vec3, centroid: Vec3) -> Rgba {
    // Two-sided shading: make the normal face the camera.
    let n = if normal.z > 0.0 {
        normal.scale(-1.0)
    } else {
        normal
    };
    let base = Vec3::new(0.25, 0.8, 1.0);
    let view = centroid.scale(-1.0).normalized();

    // Ambient matches the upstream AmbientLight(0.35).
    let mut color = base.scale(0.35);
    let lights = [
        // Key light: warm, from the upper right toward the viewer.
        (Vec3::new(2.5, 2.0, -3.0), Vec3::new(1.0, 0.95, 0.9), 1.2),
        // Fill light: cool, from the lower left.
        (Vec3::new(-2.0, -1.5, -2.5), Vec3::new(0.5, 0.7, 1.0), 0.6),
    ];
    for (dir, tint, strength) in lights {
        let l = dir.normalized();
        let diff = n.dot(l).max(0.0) * strength;
        color = color.add(Vec3::new(
            tint.x * base.x * diff,
            tint.y * base.y * diff,
            tint.z * base.z * diff,
        ));
        // Specular: shininess 80 like the upstream material.
        let reflect = n.scale(2.0 * n.dot(l)).sub(l);
        let spec = reflect.dot(view).max(0.0).powi(80) * 0.9 * strength;
        color = color.add(Vec3::new(0.9, 0.9, 1.0).scale(spec));
    }

    Rgba::new(
        color.x.clamp(0.0, 1.0) as f32,
        color.y.clamp(0.0, 1.0) as f32,
        color.z.clamp(0.0, 1.0) as f32,
        1.0,
    )
}

/// Render the cube for one frame. The frame counter drives the subtle
/// vertical bob; the orientation comes from `state`.
fn render_scene(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    state: CubeState,
    frame: u64,
) {
    let mut raster = Raster::new(width.max(1), height.max(1) * 2);
    let pw = f64::from(raster.width);
    let ph = f64::from(raster.height);
    let focal = ph * 0.8;
    // Subtle idle bob driven by the frame counter.
    let bob = (frame as f64 * 0.08).sin() * 0.08;

    let project = |v: Vec3| -> (f64, f64, f64) {
        let z = v.z + CAMERA_DIST;
        (
            (v.x * focal / z).mul_add(1.0, pw * 0.5),
            ph.mul_add(0.52, -((v.y + bob) * focal / z)),
            z,
        )
    };

    for tri in cube_mesh() {
        let rotated: Vec<Vec3> = tri
            .iter()
            .map(|v| rotate_z(rotate_x(rotate_y(*v, state.yaw), state.pitch), state.roll))
            .collect();
        let normal = rotated[1]
            .sub(rotated[0])
            .cross(rotated[2].sub(rotated[0]))
            .normalized();
        let centroid = rotated[0]
            .add(rotated[1])
            .add(rotated[2])
            .scale(1.0 / 3.0)
            .add(Vec3::new(0.0, bob, CAMERA_DIST));
        let color = shade_face(normal, centroid);
        raster.fill_triangle(
            project(rotated[0]),
            project(rotated[1]),
            project(rotated[2]),
            color,
        );
    }

    raster.blit(buffer);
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
    let options = RendererOptions {
        enable_mouse: true,
        ..RendererOptions::default()
    };
    let mut renderer = Renderer::new_with_options(u32::from(term_w), u32::from(term_h), options)?;
    let _raw_guard = enable_raw_mode()?;
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    let mut state = CubeState::new();
    let mut frame: u64 = 0;
    let mut dragging = false;
    let mut last_mouse: (i64, i64) = (0, 0);

    loop {
        let (width, height) = renderer.size();
        {
            let b = renderer.buffer();
            b.clear(Rgba::BLACK);
            render_scene(b, width, height, state, frame);
            b.draw_text(
                1,
                0,
                "Draggable cube — drag with the mouse to rotate",
                Style::fg(Rgba::from_rgb_hex(0xE2E8F0)),
            );
            let footer_y = height.saturating_sub(1);
            b.draw_text(
                1,
                footer_y,
                "drag rotate · space pause · r reset · q quit",
                Style::fg(Rgba::from_rgb_hex(0x94A3B8)),
            );
        }
        renderer.present()?;
        frame = frame.wrapping_add(1);
        if !dragging {
            state.idle_step();
        }

        // Raw mode uses VMIN=0/VTIME=1, so this read returns within ~100ms
        // and the idle spin keeps running between input events.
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
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            match event {
                Event::Key(key) => match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Char(' ') => state.spinning = !state.spinning,
                    KeyCode::Char('r') => {
                        let spinning = state.spinning;
                        state = CubeState::new();
                        state.spinning = spinning;
                    }
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                },
                Event::Mouse(mouse) => {
                    let pos = (i64::from(mouse.x), i64::from(mouse.y));
                    match mouse.kind {
                        MouseEventKind::Press => {
                            dragging = true;
                            last_mouse = pos;
                        }
                        MouseEventKind::Move if dragging => {
                            state.apply_drag(pos.0 - last_mouse.0, pos.1 - last_mouse.1);
                            last_mouse = pos;
                        }
                        MouseEventKind::Release => dragging = false,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Scripted drag, then a fixed number of idle frames: the same code path
    // the interactive mode uses, with deterministic inputs.
    let mut state = CubeState::new();
    state.apply_drag(HEADLESS_DRAG_DX, HEADLESS_DRAG_DY);

    let mut buffer = OptimizedBuffer::new(width, height);
    let mut last_frame = 0u64;
    for frame in 0..frames {
        state.idle_step();
        buffer.clear(Rgba::BLACK);
        render_scene(&mut buffer, width, height, state, frame);
        last_frame = frame;
    }

    let non_empty_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let samples = sample_points(&buffer, width, height);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"last_frame\": {last_frame},\n  \"scripted_drag\": {{\n    \"dx\": {HEADLESS_DRAG_DX},\n    \"dy\": {HEADLESS_DRAG_DY}\n  }},\n  \"orientation\": {{\n    \"yaw\": {yaw:.4},\n    \"pitch\": {pitch:.4},\n    \"roll\": {roll:.4}\n  }},\n  \"sample_points\": {samples},\n  \"non_empty_cells\": {non_empty_cells}\n}}",
            yaw = state.yaw,
            pitch = state.pitch,
            roll = state.roll,
            samples = json_string_array(&samples),
        );
    }

    Ok(())
}

/// Sample a handful of fixed cells: character plus fg/bg colors.
fn sample_points(buffer: &OptimizedBuffer, width: u32, height: u32) -> Vec<String> {
    let points = [
        (width / 2, height / 2),
        (width / 4, height / 2),
        (3 * width / 4, height / 2),
        (width / 2, height / 4),
        (width / 2, 3 * height / 4),
    ];
    points
        .iter()
        .filter_map(|&(x, y)| {
            let sx = x.min(width.saturating_sub(1));
            let sy = y.min(height.saturating_sub(1));
            buffer.get(sx, sy).map(|cell| {
                let ch = cell.content.as_char().unwrap_or(' ');
                format!("({sx},{sy}) '{ch}' fg={} bg={}", cell.fg, cell.bg)
            })
        })
        .collect()
}

fn json_string_array(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| format!("\"{}\"", escape_json(value)))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn escape_json(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn parse_args(args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();
    let mut args = args.peekable();

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --max-frames",
                    )
                })?;
                config.max_frames = Some(value.parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "invalid --max-frames value")
                })?);
            }
            "--headless-size" => {
                let value = args.next().ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "missing value for --headless-size",
                    )
                })?;
                config.headless_size = parse_size(&value)?;
            }
            other => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown argument: {other}"),
                ));
            }
        }
    }

    Ok(config)
}

fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let (w, h) = value.split_once('x').ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "expected size in WxH format")
    })?;
    let width = w
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid width"))?;
    let height = h
        .parse::<u16>()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid height"))?;
    Ok((width.max(1), height.max(1)))
}
