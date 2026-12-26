//! Demo 69: Golden Star — CPU/software 3D supersampled terminal demo.
//!
//! Inspired by the upstream `OpenTUI` 5000-star tribute (`golden-star-demo.ts`),
//! this CPU/software 3D demo rasterizes a rotating extruded five-point gold
//! star mesh with a depth buffer into half-block cells (two vertical pixels
//! per cell, as in demos 43 and 55), shaded with a gold Phong-style model,
//! with orbiting particle mini-stars whose state derives purely from their
//! index and the frame counter, plus a celebratory text banner.
//!
//! Headless mode uses a fixed rotation angle and particle phase (both come
//! from the frame counter) and prints a deterministic JSON snapshot.
//!
//! Run with: cargo run --example `69_golden_star`

use cellblit as opentui;
use opentui::cell::{Cell, CellContent};
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "69_golden_star - rotating gold star with particles (5000-star tribute)

USAGE:
    69_golden_star [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS (interactive):
    space     pause/resume the spin
    q / Esc   quit
";

/// Star outline: five points, radii matching the upstream shape.
const OUTER_RADIUS: f64 = 1.0;
const INNER_RADIUS: f64 = 0.4;
const STAR_POINTS: usize = 5;
/// Half-depth of the extrusion along z.
const EXTRUDE: f64 = 0.22;
/// Distance from the camera to the star center.
const CAMERA_DIST: f64 = 4.2;
/// Number of orbiting particles; each derives its state from its index.
const PARTICLE_COUNT: usize = 36;
/// Golden angle in radians spreads particle orbits evenly.
const GOLDEN_ANGLE: f64 = 2.399_963_229_728_653;
/// Base frame offset so frame 0 already shows a three-quarter pose.
const BASE_FRAME: f64 = 14.0;

/// Particle palette taken from the upstream "cyber" color list.
const PALETTE: [Vec3; 6] = [
    Vec3::new(0.0, 0.9, 1.0),
    Vec3::new(0.2, 0.7, 1.0),
    Vec3::new(0.6, 0.3, 1.0),
    Vec3::new(1.0, 0.2, 0.9),
    Vec3::new(1.0, 0.3, 0.7),
    Vec3::new(1.0, 0.85, 0.2),
];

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

    /// Blend `color` over the existing pixel without a depth write; used
    /// for soft particle halos.
    fn blend(&mut self, x: i64, y: i64, color: Rgba, amount: f32) {
        if x >= 0 && y >= 0 && x < i64::from(self.width) && y < i64::from(self.height) {
            let idx = (y as usize) * (self.width as usize) + (x as usize);
            self.color[idx] = self.color[idx].lerp(color, amount);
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

/// Build the extruded five-point star as a triangle list in model space.
/// Front cap, back cap, and side walls; the point of the star faces up.
fn star_mesh() -> Vec<[Vec3; 3]> {
    let outline: Vec<(f64, f64)> = (0..STAR_POINTS * 2)
        .map(|k| {
            let radius = if k % 2 == 0 {
                OUTER_RADIUS
            } else {
                INNER_RADIUS
            };
            let angle = (k as f64).mul_add(
                std::f64::consts::PI / STAR_POINTS as f64,
                std::f64::consts::FRAC_PI_2,
            );
            (radius * angle.cos(), radius * angle.sin())
        })
        .collect();

    let mut tris = Vec::new();
    let center_front = Vec3::new(0.0, 0.0, -EXTRUDE);
    let center_back = Vec3::new(0.0, 0.0, EXTRUDE);
    let n = outline.len();
    for k in 0..n {
        let (ax, ay) = outline[k];
        let (bx, by) = outline[(k + 1) % n];
        let af = Vec3::new(ax, ay, -EXTRUDE);
        let bf = Vec3::new(bx, by, -EXTRUDE);
        let ab = Vec3::new(ax, ay, EXTRUDE);
        let bb = Vec3::new(bx, by, EXTRUDE);
        // Front and back caps as fans around the centers.
        tris.push([center_front, af, bf]);
        tris.push([center_back, bb, ab]);
        // Extrusion wall as two triangles.
        tris.push([af, ab, bb]);
        tris.push([af, bb, bf]);
    }
    tris
}

/// Gold Phong-style flat shading for one face. `normal` and `centroid` are
/// in view space (camera at origin looking toward +z).
fn shade_face(normal: Vec3, centroid: Vec3) -> Rgba {
    // Two-sided shading: make the normal face the camera.
    let n = if normal.z > 0.0 {
        normal.scale(-1.0)
    } else {
        normal
    };
    let light = Vec3::new(-0.45, 0.65, -0.6).normalized();
    let view = centroid.scale(-1.0).normalized();

    let diff = n.dot(light).max(0.0);
    // Emissive floor keeps back-lit faces a warm dark bronze.
    let mut color = Vec3::new(0.30, 0.22, 0.06);
    color = color.add(Vec3::new(1.0, 0.84, 0.25).scale(diff * 0.95));
    let reflect = n.scale(2.0 * n.dot(light)).sub(light);
    let spec = reflect.dot(view).max(0.0).powi(24) * 0.8;
    color = color.add(Vec3::new(1.0, 0.95, 0.7).scale(spec));

    Rgba::new(
        color.x.clamp(0.0, 1.0) as f32,
        color.y.clamp(0.0, 1.0) as f32,
        color.z.clamp(0.0, 1.0) as f32,
        1.0,
    )
}

/// Star orientation for a frame: a steady spin plus a gentle nod.
fn star_orientation(frame: u64) -> (f64, f64) {
    let t = frame as f64 + BASE_FRAME;
    let yaw = t * 0.035;
    let tilt = (t * 0.02).sin().mul_add(0.25, 0.18);
    (yaw, tilt)
}

/// Render the star, particles, and background into `buffer`.
fn render_scene(buffer: &mut OptimizedBuffer, width: u32, height: u32, frame: u64) {
    let mut raster = Raster::new(width.max(1), height.max(1) * 2);
    let pw = f64::from(raster.width);
    let ph = f64::from(raster.height);
    let focal = ph * 0.72;
    let (yaw, tilt) = star_orientation(frame);

    // Faint vertical background glow so the star sits in a night scene.
    for py in 0..raster.height {
        let t = f64::from(py) / ph;
        let glow = (t - 0.55).abs().mul_add(-2.0, 1.0).clamp(0.0, 1.0).powi(2);
        let bg = Rgba::new(
            glow.mul_add(0.05, 0.01) as f32,
            glow.mul_add(0.03, 0.008) as f32,
            glow.mul_add(0.09, 0.03) as f32,
            1.0,
        );
        for px in 0..raster.width {
            raster.blend(i64::from(px), i64::from(py), bg, 1.0);
        }
    }

    let project = |v: Vec3| -> (f64, f64, f64) {
        let z = v.z + CAMERA_DIST;
        (
            (v.x * focal / z).mul_add(1.0, pw * 0.5),
            ph.mul_add(0.56, -(v.y * focal / z)),
            z,
        )
    };

    // Star mesh: rotate, project, and fill each face flat-shaded.
    for tri in star_mesh() {
        let rotated: Vec<Vec3> = tri
            .iter()
            .map(|v| rotate_x(rotate_y(*v, yaw), tilt))
            .collect();
        let normal = rotated[1]
            .sub(rotated[0])
            .cross(rotated[2].sub(rotated[0]))
            .normalized();
        let centroid = rotated[0]
            .add(rotated[1])
            .add(rotated[2])
            .scale(1.0 / 3.0)
            .add(Vec3::new(0.0, 0.0, CAMERA_DIST));
        let color = shade_face(normal, centroid);
        raster.fill_triangle(
            project(rotated[0]),
            project(rotated[1]),
            project(rotated[2]),
            color,
        );
    }

    // Orbiting particles: every value derives from the particle index and
    // the frame counter, so no randomness is involved.
    for i in 0..PARTICLE_COUNT {
        let fi = i as f64;
        let speed = (fi % 5.0).mul_add(0.08, 1.0);
        let angle = fi.mul_add(GOLDEN_ANGLE, (frame as f64 + BASE_FRAME) * 0.025 * speed);
        let radius = (fi % 9.0).mul_add(0.16, 1.7);
        let y = fi.mul_add(1.9, (frame as f64 + BASE_FRAME) * 0.04).sin() * 1.3;
        let pos = Vec3::new(radius * angle.cos(), y, radius * angle.sin());

        let twinkle = fi
            .mul_add(2.1, (frame as f64) * 0.12)
            .sin()
            .mul_add(0.35, 0.65);
        let tint = PALETTE[i % PALETTE.len()].scale(twinkle);
        let color = Rgba::new(
            tint.x.clamp(0.0, 1.0) as f32,
            tint.y.clamp(0.0, 1.0) as f32,
            tint.z.clamp(0.0, 1.0) as f32,
            1.0,
        );

        let (px, py, z) = project(pos);
        if px >= 0.0 && py >= 0.0 && z > 0.5 {
            let (ix, iy) = (px as i64, py as i64);
            if ix < i64::from(raster.width) && iy < i64::from(raster.height) {
                let idx = (iy as usize) * (raster.width as usize) + (ix as usize);
                if z < raster.depth[idx] {
                    raster.set(ix as u32, iy as u32, z, color);
                    // Soft halo around the particle core.
                    for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                        raster.blend(ix + dx, iy + dy, color, 0.35);
                    }
                }
            }
        }
    }

    raster.blit(buffer);
    draw_banner(buffer, width, frame);
}

/// Celebratory banner: gradient headline plus a dimmer second line, the
/// CPU stand-in for the upstream large ASCII-font "opentui 5000" overlay.
fn draw_banner(buffer: &mut OptimizedBuffer, width: u32, frame: u64) {
    let headline = "* opentui — 5000 GitHub stars *";
    let sub = "thank you!";

    let head_len = headline.chars().count() as u32;
    let head_x = width.saturating_sub(head_len) / 2;
    for (i, ch) in headline.chars().enumerate() {
        // Per-character gold-to-pink gradient wave driven by the frame counter.
        let t = (i as f64)
            .mul_add(0.35, (frame as f64) * 0.05)
            .sin()
            .mul_add(0.5, 0.5);
        let gold = Rgba::from_rgb_u8(255, 214, 64);
        let pink = Rgba::from_rgb_u8(255, 80, 160);
        let color = gold.lerp(pink, t as f32);
        buffer.draw_text(head_x + i as u32, 0, &ch.to_string(), Style::fg(color));
    }

    let sub_len = sub.chars().count() as u32;
    let sub_x = width.saturating_sub(sub_len) / 2;
    buffer.draw_text(sub_x, 1, sub, Style::fg(Rgba::from_rgb_u8(140, 220, 160)));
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
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    let mut frame: u64 = 0;
    let mut spinning = true;

    loop {
        let (width, height) = renderer.size();
        {
            let b = renderer.buffer();
            b.clear(Rgba::BLACK);
            render_scene(b, width, height, frame);
            let footer_y = height.saturating_sub(1);
            b.draw_text(
                1,
                footer_y,
                "space pause · q quit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
            );
        }
        renderer.present()?;
        if spinning {
            frame = frame.wrapping_add(1);
        }

        // Raw mode uses VMIN=0/VTIME=1, so this read returns within ~100ms
        // and the star keeps spinning between keypresses.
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
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Char(' ') => spinning = !spinning,
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                }
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    let mut buffer = OptimizedBuffer::new(width, height);
    let mut last_frame = 0u64;
    for frame in 0..frames {
        buffer.clear(Rgba::BLACK);
        render_scene(&mut buffer, width, height, frame);
        last_frame = frame;
    }

    let (yaw, tilt) = star_orientation(last_frame);
    let non_empty_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let samples = sample_points(&buffer, width, height);
    let banner_rows = sample_rows(&buffer, &[0, 1]);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"star\": {{\n    \"yaw\": {yaw:.4},\n    \"tilt\": {tilt:.4}\n  }},\n  \"particle_count\": {PARTICLE_COUNT},\n  \"banner_rows\": {banner},\n  \"sample_points\": {samples},\n  \"non_empty_cells\": {non_empty_cells}\n}}",
            banner = json_string_array(&banner_rows),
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

fn sample_rows(buffer: &OptimizedBuffer, rows: &[u32]) -> Vec<String> {
    rows.iter()
        .copied()
        .filter(|row| *row < buffer.height())
        .map(|row| {
            let mut out = String::with_capacity(buffer.width() as usize);
            for x in 0..buffer.width() {
                let ch = buffer
                    .get(x, row)
                    .and_then(|cell| cell.content.as_char())
                    .unwrap_or(' ');
                out.push(ch);
            }
            out.trim_end().to_string()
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
