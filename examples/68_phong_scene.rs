//! Demo 68: Phong Scene — CPU/software 3D supersampled terminal demo.
//!
//! Inspired by the upstream `OpenTUI` 3D lighting demo (`lights-phong-demo.ts`),
//! this CPU/software 3D demo implements a classic Phong lighting model
//! (ambient + diffuse + specular) from colored point lights over a reflective
//! scene. It ray-traces a sphere and checkered ground plane on the CPU and
//! rasterizes the result into half-block cells (two vertical pixels per cell),
//! the same supersampled technique as demos 43 and 55.
//!
//! Interactive keys move the blue key light; a warm fill light orbits the
//! scene driven by a frame counter. Headless mode renders a fixed frame and
//! prints a deterministic JSON snapshot.
//!
//! Run with: cargo run --example `68_phong_scene`

use cellblit as opentui;
use opentui::cell::{Cell, CellContent};
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "68_phong_scene - CPU Phong lighting demo (sphere + checkered ground)

USAGE:
    68_phong_scene [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Limit headless frames (default: 1)

KEYS (interactive):
    w/a/s/d   move the key light up/left/down/right
    z/x       move the key light away/closer in depth
    r         reset the key light
    q / Esc   quit
";

/// Scene constants: one sphere resting over a checkered ground plane.
const SPHERE_CENTER: Vec3 = Vec3::new(0.0, 0.1, 0.0);
const SPHERE_RADIUS: f64 = 1.05;
const PLANE_Y: f64 = -1.1;
/// Uniform ambient term applied to every surface.
const AMBIENT: f64 = 0.10;
/// Key-light travel per keypress and its allowed cube of positions.
const LIGHT_STEP: f64 = 0.35;
const LIGHT_RANGE: f64 = 6.0;
/// Default key-light position (echoes the upstream blue 0x0040ff light).
const LIGHT_START: Vec3 = Vec3::new(2.4, 2.8, -2.2);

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

/// Minimal 3D vector used for both geometry and linear-space color math.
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

    /// Component-wise product, used to tint a surface color by a light color.
    fn mul(self, o: Self) -> Self {
        Self::new(self.x * o.x, self.y * o.y, self.z * o.z)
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

    fn length(self) -> f64 {
        self.dot(self).sqrt()
    }

    fn normalized(self) -> Self {
        let len = self.length();
        if len <= f64::EPSILON {
            Self::new(0.0, 0.0, 0.0)
        } else {
            self.scale(1.0 / len)
        }
    }
}

/// A colored point light with quadratic distance falloff.
#[derive(Clone, Copy, Debug)]
struct Light {
    pos: Vec3,
    color: Vec3,
    intensity: f64,
}

/// Warm fill light orbiting the scene; its phase comes from the frame
/// counter so headless output stays byte-identical.
fn orbit_light(frame: u64) -> Light {
    let t = frame as f64 * 0.045;
    Light {
        pos: Vec3::new(
            3.1 * t.cos(),
            (0.7 * t).sin().mul_add(0.8, 2.2),
            3.1f64.mul_add(t.sin(), -0.4),
        ),
        color: Vec3::new(1.0, 0.72, 0.35),
        intensity: 7.0,
    }
}

/// The movable key light (blue, like the upstream 0x0040ff light).
const fn key_light(pos: Vec3) -> Light {
    Light {
        pos,
        color: Vec3::new(0.35, 0.55, 1.0),
        intensity: 9.0,
    }
}

/// Nearest ray/sphere hit distance, if any, within `(min_t, max_t)`.
fn hit_sphere(origin: Vec3, dir: Vec3, min_t: f64, max_t: f64) -> Option<f64> {
    let oc = origin.sub(SPHERE_CENTER);
    let b = oc.dot(dir);
    let c = SPHERE_RADIUS.mul_add(-SPHERE_RADIUS, oc.dot(oc));
    let disc = b.mul_add(b, -c);
    if disc < 0.0 {
        return None;
    }
    let sqrt_d = disc.sqrt();
    let near = -b - sqrt_d;
    if near > min_t && near < max_t {
        return Some(near);
    }
    let far = -b + sqrt_d;
    if far > min_t && far < max_t {
        return Some(far);
    }
    None
}

/// True when the sphere blocks the segment from `point` to the light.
fn shadowed(point: Vec3, light_pos: Vec3) -> bool {
    let to_light = light_pos.sub(point);
    let dist = to_light.length();
    if dist <= f64::EPSILON {
        return false;
    }
    hit_sphere(point, to_light.scale(1.0 / dist), 1e-4, dist).is_some()
}

/// Classic Phong shading: ambient + per-light diffuse + specular, with
/// distance attenuation and a hard shadow test against the sphere.
fn phong(
    point: Vec3,
    normal: Vec3,
    view_dir: Vec3,
    base: Vec3,
    shininess: f64,
    spec_strength: f64,
    lights: &[Light],
) -> Vec3 {
    let mut color = base.scale(AMBIENT);
    for light in lights {
        let to_light = light.pos.sub(point);
        let dist = to_light.length();
        if dist <= f64::EPSILON {
            continue;
        }
        let l_dir = to_light.scale(1.0 / dist);
        let n_dot_l = normal.dot(l_dir);
        if n_dot_l <= 0.0 || shadowed(point, light.pos) {
            continue;
        }
        let att = light.intensity / dist.mul_add(0.35 * dist, dist.mul_add(0.25, 1.0));
        // Diffuse term.
        color = color.add(light.color.mul(base).scale(n_dot_l * att));
        // Specular term: reflect the light direction about the normal.
        let reflect = normal.scale(2.0 * n_dot_l).sub(l_dir);
        let r_dot_v = reflect.dot(view_dir).max(0.0);
        let spec = r_dot_v.powf(shininess) * spec_strength * att;
        color = color.add(light.color.scale(spec));
    }
    color
}

/// Sky gradient with a faint magenta horizon glow (the upstream scene fogs
/// toward magenta).
fn background(dir: Vec3) -> Vec3 {
    let up = dir.y.clamp(0.0, 1.0);
    let horizon = (1.0 - dir.y.abs()).clamp(0.0, 1.0).powi(3);
    Vec3::new(
        horizon.mul_add(0.10, 0.010),
        up.mul_add(0.012, 0.008),
        horizon.mul_add(0.13, up.mul_add(0.03, 0.02)),
    )
}

/// Trace one primary ray and return a linear-space color.
fn trace(origin: Vec3, dir: Vec3, lights: &[Light]) -> Vec3 {
    let sphere_t = hit_sphere(origin, dir, 1e-4, f64::INFINITY);
    // Ray/plane intersection with the ground (only from above, going down).
    let plane_t = if dir.y < -1e-6 {
        let t = (PLANE_Y - origin.y) / dir.y;
        (t > 1e-4).then_some(t)
    } else {
        None
    };

    let (t, is_sphere) = match (sphere_t, plane_t) {
        (Some(s), Some(p)) if s <= p => (s, true),
        (Some(_) | None, Some(p)) => (p, false),
        (Some(s), None) => (s, true),
        (None, None) => return background(dir),
    };

    let point = origin.add(dir.scale(t));
    let view_dir = dir.scale(-1.0);
    let lit = if is_sphere {
        let normal = point.sub(SPHERE_CENTER).normalized();
        let base = Vec3::new(0.62, 0.65, 0.70);
        phong(point, normal, view_dir, base, 48.0, 0.9, lights)
    } else {
        // Checkerboard ground, echoing the upstream checker specular pattern.
        let checker = (point.x / 1.1).floor() + (point.z / 1.1).floor();
        let base = if checker.rem_euclid(2.0) < 1.0 {
            Vec3::new(0.55, 0.56, 0.60)
        } else {
            Vec3::new(0.16, 0.18, 0.24)
        };
        let normal = Vec3::new(0.0, 1.0, 0.0);
        phong(point, normal, view_dir, base, 12.0, 0.25, lights)
    };

    // Distance fog toward the background color keeps the far plane calm.
    let fog = ((t - 5.0) / 16.0).clamp(0.0, 1.0);
    lit.scale(1.0 - fog).add(background(dir).scale(fog))
}

/// Clamp a linear color into an sRGB-ish cell color (simple gamma 1/2.2).
fn to_rgba(color: Vec3) -> Rgba {
    let gamma = |v: f64| v.clamp(0.0, 1.0).powf(1.0 / 2.2) as f32;
    Rgba::new(gamma(color.x), gamma(color.y), gamma(color.z), 1.0)
}

/// Ray-trace the scene into `buffer` using half-block cells: each cell holds
/// two vertically stacked pixels ('▀' foreground on top, background below).
fn render_scene(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    light_pos: Vec3,
    frame: u64,
) {
    let lights = [key_light(light_pos), orbit_light(frame)];
    let pw = f64::from(width.max(1));
    let ph = f64::from(height.max(1) * 2);
    let aspect = pw / ph;
    let fov = 0.51; // tan(~27 degrees)

    // Fixed camera looking at the sphere from slightly above.
    let eye = Vec3::new(0.0, 1.0, -4.8);
    let forward = Vec3::new(0.0, -0.2, 1.0).normalized();
    let world_up = Vec3::new(0.0, 1.0, 0.0);
    let right = forward.cross(world_up).normalized();
    let up = right.cross(forward);

    for cy in 0..height {
        for cx in 0..width {
            let mut pixel = [Rgba::BLACK; 2];
            for (half, slot) in pixel.iter_mut().enumerate() {
                let py = f64::from(cy * 2 + half as u32);
                let ndc_x = (f64::from(cx) + 0.5).mul_add(2.0 / pw, -1.0);
                let ndc_y = (py + 0.5).mul_add(-2.0 / ph, 1.0);
                let dir = forward
                    .add(right.scale(ndc_x * aspect * fov))
                    .add(up.scale(ndc_y * fov))
                    .normalized();
                *slot = to_rgba(trace(eye, dir, &lights));
            }
            let style = Style::builder().fg(pixel[0]).bg(pixel[1]).build();
            buffer.set(cx, cy, Cell::new('▀', style));
        }
    }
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

    let mut light_pos = LIGHT_START;
    let mut frame: u64 = 0;

    loop {
        let (width, height) = renderer.size();
        {
            let b = renderer.buffer();
            b.clear(Rgba::BLACK);
            render_scene(b, width, height, light_pos, frame);
            b.draw_text(
                1,
                0,
                "Phong lighting — CPU half-block render",
                Style::fg(Rgba::from_rgb_hex(0xE2E8F0)),
            );
            let status = format!(
                "key light ({:+.1}, {:+.1}, {:+.1})",
                light_pos.x, light_pos.y, light_pos.z
            );
            b.draw_text(1, 1, &status, Style::fg(Rgba::from_rgb_hex(0x94A3B8)));
            let footer_y = height.saturating_sub(1);
            b.draw_text(
                1,
                footer_y,
                "w/a/s/d move light · z/x depth · r reset · q quit",
                Style::fg(Rgba::from_rgb_hex(0x8B949E)),
            );
        }
        renderer.present()?;
        frame = frame.wrapping_add(1);

        // Raw mode uses VMIN=0/VTIME=1, so this read returns within ~100ms
        // and the orbit light keeps animating between keypresses.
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
                    KeyCode::Char('a') | KeyCode::Left => light_pos.x -= LIGHT_STEP,
                    KeyCode::Char('d') | KeyCode::Right => light_pos.x += LIGHT_STEP,
                    KeyCode::Char('w') | KeyCode::Up => light_pos.y += LIGHT_STEP,
                    KeyCode::Char('s') | KeyCode::Down => light_pos.y -= LIGHT_STEP,
                    KeyCode::Char('z') => light_pos.z += LIGHT_STEP,
                    KeyCode::Char('x') => light_pos.z -= LIGHT_STEP,
                    KeyCode::Char('r') => light_pos = LIGHT_START,
                    _ if key.is_ctrl_c() => return Ok(()),
                    _ => {}
                }
                light_pos.x = light_pos.x.clamp(-LIGHT_RANGE, LIGHT_RANGE);
                light_pos.y = light_pos.y.clamp(-LIGHT_RANGE, LIGHT_RANGE);
                light_pos.z = light_pos.z.clamp(-LIGHT_RANGE, LIGHT_RANGE);
            }
        }
    }
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size;
    let width = u32::from(width);
    let height = u32::from(height);
    let frames = config.max_frames.unwrap_or(1).max(1);

    // Fixed key-light position; the orbit light phase advances with the
    // frame counter, so any given frame count is reproducible bit-for-bit.
    let light_pos = LIGHT_START;
    let mut buffer = OptimizedBuffer::new(width, height);
    let mut last_frame = 0u64;
    for frame in 0..frames {
        buffer.clear(Rgba::BLACK);
        render_scene(&mut buffer, width, height, light_pos, frame);
        last_frame = frame;
    }

    let non_empty_cells = buffer
        .iter_cells()
        .filter(|(_, _, cell)| {
            !matches!(cell.content, CellContent::Empty | CellContent::Continuation)
        })
        .count();
    let samples = sample_points(&buffer, width, height);
    let orbit = orbit_light(last_frame);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {frames}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {frames},\n  \"key_light\": {{\n    \"x\": {kx:.4},\n    \"y\": {ky:.4},\n    \"z\": {kz:.4}\n  }},\n  \"orbit_light\": {{\n    \"x\": {ox:.4},\n    \"y\": {oy:.4},\n    \"z\": {oz:.4}\n  }},\n  \"sample_points\": {samples},\n  \"non_empty_cells\": {non_empty_cells}\n}}",
            kx = light_pos.x,
            ky = light_pos.y,
            kz = light_pos.z,
            ox = orbit.pos.x,
            oy = orbit.pos.y,
            oz = orbit.pos.z,
            samples = json_string_array(&samples),
        );
    }

    Ok(())
}

/// Sample a handful of fixed cells: character plus fg/bg colors.
fn sample_points(buffer: &OptimizedBuffer, width: u32, height: u32) -> Vec<String> {
    let points = [
        (width / 2, height / 3),
        (width / 4, 2 * height / 3),
        (width / 2, 2 * height / 3),
        (3 * width / 4, 2 * height / 3),
        (width / 2, height.saturating_sub(1)),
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
