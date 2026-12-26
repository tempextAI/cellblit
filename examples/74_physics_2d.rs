//! Demo 74: 2D Physics — deterministic rigid-body playground.
//!
//! Covers the upstream `physx-planck-2d-demo.ts` and `physx-rapier-2d-demo.ts`
//! demos (falling crates under gravity with restitution and friction) with a
//! small hand-rolled physics engine instead of a physics dependency: fixed
//! 1/60 timestep, gravity, circle and axis-aligned box bodies, floor and wall
//! bounces, and circle-circle impulse resolution. All spawn positions and
//! velocities derive from body indices, so every run is reproducible.
//!
//! Bodies render through half-block cells: each terminal cell holds two
//! vertical pixels ('▀' with foreground = top pixel, background = bottom).
//!
//! Run with: cargo run --example `74_physics_2d`

// Terminal coordinates are bounded, so the coordinate casts are safe. The
// flops lints would substitute fused or libm operations whose rounding can
// differ between platforms; plain ordered f64 arithmetic keeps the headless
// output byte-stable. Short paired names (vx/vy, nx/ny) are standard physics
// notation.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::similar_names,
    clippy::suboptimal_flops,
    clippy::imprecise_flops
)]

use cellblit as opentui;
use opentui::input::{Event, InputParser, KeyCode};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{Cell, OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

const HELP_TEXT: &str = "74_physics_2d - deterministic 2D physics demo

USAGE:
    74_physics_2d [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Headless simulation steps (default: 120)

KEYS (interactive):
    space   spawn a body at the next deterministic position
    r       reset the world to its initial arrangement
    q/Esc   exit
";

/// Fixed simulation timestep in seconds.
const DT: f64 = 1.0 / 60.0;
/// Downward gravity in pixels per second squared.
const GRAVITY: f64 = 50.0;
/// Bodies present after a world reset.
const INITIAL_BODIES: u32 = 10;
/// Hard cap so spawning cannot grow without bound.
const MAX_BODIES: usize = 64;
/// Fixed steps advanced per interactive input poll (~100 ms).
const STEPS_PER_TICK: u32 = 6;
/// Below this vertical speed a floor bounce comes to rest.
const REST_SPEED: f64 = 2.0;
/// Positional correction factor for overlapping circles.
const CORRECTION: f64 = 0.8;
/// Fraction of tangential speed removed per wall or floor contact.
const CONTACT_FRICTION_SCALE: f64 = 0.08;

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

/// Body shape. Boxes stay axis-aligned; no rotation is simulated.
#[derive(Clone, Copy, Debug)]
enum Shape {
    Circle { radius: f64 },
    BoxAab { half_w: f64, half_h: f64 },
}

/// One rigid body in pixel coordinates (x right, y down).
#[derive(Clone, Debug)]
struct Body {
    x: f64,
    y: f64,
    vx: f64,
    vy: f64,
    shape: Shape,
    mass: f64,
    restitution: f64,
    friction: f64,
    color: Rgba,
}

impl Body {
    /// Half extents of the bounding box, used for wall and floor contact.
    const fn half_extents(&self) -> (f64, f64) {
        match self.shape {
            Shape::Circle { radius } => (radius, radius),
            Shape::BoxAab { half_w, half_h } => (half_w, half_h),
        }
    }

    /// Kinetic energy of this body.
    fn kinetic_energy(&self) -> f64 {
        0.5 * self.mass * self.vx.mul_add(self.vx, self.vy * self.vy)
    }

    /// Short description used in the headless JSON snapshot.
    fn describe(&self) -> String {
        let shape = match self.shape {
            Shape::Circle { radius } => format!("circle r={radius:.1}"),
            Shape::BoxAab { half_w, half_h } => format!("box {half_w:.1}x{half_h:.1}"),
        };
        format!(
            "{shape} @ ({:.2},{:.2}) v=({:.2},{:.2})",
            self.x, self.y, self.vx, self.vy
        )
    }
}

/// Fixed color palette indexed by spawn order.
const fn body_color(index: u32) -> Rgba {
    match index % 6 {
        0 => Rgba::from_rgb_u8(255, 123, 114),
        1 => Rgba::from_rgb_u8(126, 231, 135),
        2 => Rgba::from_rgb_u8(121, 192, 255),
        3 => Rgba::from_rgb_u8(255, 216, 111),
        4 => Rgba::from_rgb_u8(210, 168, 255),
        _ => Rgba::from_rgb_u8(255, 166, 87),
    }
}

/// Build body number `index`. Every field derives from the index alone, so
/// the arrangement is identical on every run.
fn spawn_body(index: u32, world_w: f64) -> Body {
    let usable = (world_w - 12.0).max(1.0);
    let col = f64::from((index * 29) % 61) / 61.0;
    let x = usable.mul_add(col, 6.0);
    let y = 4.0 + f64::from((index * 5) % 3) * 2.5;
    let vx = (f64::from((index * 13) % 9) - 4.0) * 3.0;
    let restitution = 0.3 + f64::from(index % 4) * 0.12;
    let friction = 0.4 + f64::from(index % 3) * 0.15;
    let size = 2.0 + f64::from((index * 7) % 5) * 0.5;
    // Every third body is a box; the rest are circles.
    let (shape, area) = if index % 3 == 2 {
        let half_w = size;
        let half_h = size * 0.8;
        (Shape::BoxAab { half_w, half_h }, 4.0 * half_w * half_h)
    } else {
        (
            Shape::Circle { radius: size },
            std::f64::consts::PI * size * size,
        )
    };
    Body {
        x,
        y,
        vx,
        vy: 0.0,
        shape,
        mass: area * 0.1,
        restitution,
        friction,
        color: body_color(index),
    }
}

/// The simulation world in half-block pixel space.
struct World {
    /// World width in pixels (one pixel per cell column).
    width: f64,
    /// Top edge of the floor band in pixels.
    floor_y: f64,
    bodies: Vec<Body>,
    step_count: u64,
    /// Total bodies ever spawned; drives the next deterministic spawn.
    spawned_total: u32,
}

impl World {
    /// Create a world sized `width` x `height` pixels with the initial
    /// deterministic arrangement of bodies.
    fn new(width: f64, height: f64) -> Self {
        let mut world = Self {
            width,
            floor_y: (height - 2.0).max(1.0),
            bodies: Vec::new(),
            step_count: 0,
            spawned_total: 0,
        };
        for _ in 0..INITIAL_BODIES {
            world.spawn_next();
        }
        world
    }

    /// Spawn the next body in the deterministic sequence, up to the cap.
    fn spawn_next(&mut self) {
        if self.bodies.len() < MAX_BODIES {
            self.bodies.push(spawn_body(self.spawned_total, self.width));
            self.spawned_total += 1;
        }
    }

    /// Advance the simulation by one fixed timestep.
    fn step(&mut self) {
        // Integrate gravity and velocity.
        for body in &mut self.bodies {
            body.vy += GRAVITY * DT;
            body.x += body.vx * DT;
            body.y += body.vy * DT;
        }
        // Resolve wall, ceiling, and floor contacts.
        let width = self.width;
        let floor_y = self.floor_y;
        for body in &mut self.bodies {
            resolve_bounds(body, width, floor_y);
        }
        // Resolve circle-circle contacts with an impulse per pair.
        for i in 0..self.bodies.len() {
            for j in (i + 1)..self.bodies.len() {
                let (left, right) = self.bodies.split_at_mut(j);
                let a = &mut left[i];
                let b = &mut right[0];
                if let (Shape::Circle { radius: ra }, Shape::Circle { radius: rb }) =
                    (a.shape, b.shape)
                {
                    resolve_circle_pair(a, b, ra, rb);
                }
            }
        }
        self.step_count += 1;
    }

    /// Total kinetic energy across all bodies.
    fn kinetic_energy(&self) -> f64 {
        self.bodies.iter().map(Body::kinetic_energy).sum()
    }
}

/// Bounce `body` off the side walls (1 px thick), the ceiling, and the floor.
/// Restitution scales the normal rebound; friction removes a fraction of the
/// tangential speed at each contact.
fn resolve_bounds(body: &mut Body, width: f64, floor_y: f64) {
    let (half_w, half_h) = body.half_extents();
    let tangent_keep = (1.0 - body.friction * CONTACT_FRICTION_SCALE).max(0.0);

    // Left wall.
    if body.x - half_w < 1.0 {
        body.x = 1.0 + half_w;
        if body.vx < 0.0 {
            body.vx = -body.vx * body.restitution;
            body.vy *= tangent_keep;
        }
    }
    // Right wall.
    if body.x + half_w > width - 1.0 {
        body.x = (width - 1.0 - half_w).max(1.0 + half_w);
        if body.vx > 0.0 {
            body.vx = -body.vx * body.restitution;
            body.vy *= tangent_keep;
        }
    }
    // Ceiling.
    if body.y - half_h < 0.0 {
        body.y = half_h;
        if body.vy < 0.0 {
            body.vy = -body.vy * body.restitution;
            body.vx *= tangent_keep;
        }
    }
    // Floor.
    if body.y + half_h > floor_y {
        body.y = floor_y - half_h;
        if body.vy > 0.0 {
            body.vy = -body.vy * body.restitution;
            // Small rebounds come to rest instead of jittering forever.
            if body.vy.abs() < REST_SPEED {
                body.vy = 0.0;
            }
            body.vx *= tangent_keep;
        }
    }
}

/// Resolve one overlapping circle pair: push the circles apart in proportion
/// to inverse mass, then apply a normal impulse with restitution and a
/// Coulomb-clamped tangential friction impulse.
fn resolve_circle_pair(a: &mut Body, b: &mut Body, ra: f64, rb: f64) {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let dist_sq = dx.mul_add(dx, dy * dy);
    let min_dist = ra + rb;
    if dist_sq >= min_dist * min_dist {
        return;
    }
    let dist = dist_sq.sqrt();
    // Coincident centers get a fixed separation axis to stay deterministic.
    let (nx, ny) = if dist > 1e-9 {
        (dx / dist, dy / dist)
    } else {
        (1.0, 0.0)
    };
    let inv_a = 1.0 / a.mass;
    let inv_b = 1.0 / b.mass;
    let inv_sum = inv_a + inv_b;

    // Positional correction removes most of the overlap.
    let correction = (min_dist - dist) / inv_sum * CORRECTION;
    a.x -= nx * correction * inv_a;
    a.y -= ny * correction * inv_a;
    b.x += nx * correction * inv_b;
    b.y += ny * correction * inv_b;

    // Normal impulse, only when the circles approach each other.
    let rvx = b.vx - a.vx;
    let rvy = b.vy - a.vy;
    let vel_n = rvx.mul_add(nx, rvy * ny);
    if vel_n >= 0.0 {
        return;
    }
    let restitution = a.restitution.min(b.restitution);
    let impulse = -(1.0 + restitution) * vel_n / inv_sum;
    a.vx -= nx * impulse * inv_a;
    a.vy -= ny * impulse * inv_a;
    b.vx += nx * impulse * inv_b;
    b.vy += ny * impulse * inv_b;

    // Tangential friction impulse, clamped by the normal impulse.
    let tx = -ny;
    let ty = nx;
    let rvx2 = b.vx - a.vx;
    let rvy2 = b.vy - a.vy;
    let vel_t = rvx2.mul_add(tx, rvy2 * ty);
    let mu = a.friction.min(b.friction);
    let max_friction = impulse.abs() * mu;
    let jt = (-vel_t / inv_sum).clamp(-max_friction, max_friction);
    a.vx -= tx * jt * inv_a;
    a.vy -= ty * jt * inv_a;
    b.vx += tx * jt * inv_b;
    b.vy += ty * jt * inv_b;
}

/// Paint the world into a pixel grid sized `pw` x `ph` (two pixel rows per
/// terminal row). Returns the grid and the count of body-covered pixels.
fn rasterize(world: &World, pw: u32, ph: u32) -> (Vec<Rgba>, usize) {
    let background = Rgba::from_rgb_u8(13, 17, 23);
    let frame_color = Rgba::from_rgb_u8(88, 96, 105);
    let mut pixels = vec![background; (pw as usize) * (ph as usize)];
    let index_of = |px: u32, py: u32| (py as usize) * (pw as usize) + (px as usize);

    // Floor band and 1 px side walls.
    let floor_top = world.floor_y.max(0.0) as u32;
    for py in floor_top..ph {
        for px in 0..pw {
            pixels[index_of(px, py)] = frame_color;
        }
    }
    for py in 0..ph {
        pixels[index_of(0, py)] = frame_color;
        if pw > 1 {
            pixels[index_of(pw - 1, py)] = frame_color;
        }
    }

    // Bodies, clipped to the grid.
    let mut body_pixels = 0usize;
    for body in &world.bodies {
        let (half_w, half_h) = body.half_extents();
        let x_min = (body.x - half_w).floor().max(0.0) as u32;
        let x_max = ((body.x + half_w).ceil().max(0.0) as u32).min(pw.saturating_sub(1));
        let y_min = (body.y - half_h).floor().max(0.0) as u32;
        let y_max = ((body.y + half_h).ceil().max(0.0) as u32).min(ph.saturating_sub(1));
        for py in y_min..=y_max {
            for px in x_min..=x_max {
                // Sample at the pixel center.
                let cx = f64::from(px) + 0.5 - body.x;
                let cy = f64::from(py) + 0.5 - body.y;
                let inside = match body.shape {
                    Shape::Circle { radius } => cx.mul_add(cx, cy * cy) <= radius * radius,
                    Shape::BoxAab { half_w, half_h } => cx.abs() <= half_w && cy.abs() <= half_h,
                };
                if inside {
                    pixels[index_of(px, py)] = body.color;
                    body_pixels += 1;
                }
            }
        }
    }
    (pixels, body_pixels)
}

/// Render the world plus the HUD into `buffer` using half-block cells.
/// Returns the body pixel count for the headless snapshot.
fn render_world(buffer: &mut OptimizedBuffer, world: &World, width: u32, height: u32) -> usize {
    let ph = height * 2;
    let (pixels, body_pixels) = rasterize(world, width, ph);
    for cy in 0..height {
        for cx in 0..width {
            let top = pixels[((cy * 2) as usize) * (width as usize) + (cx as usize)];
            let bottom = pixels[((cy * 2 + 1) as usize) * (width as usize) + (cx as usize)];
            let style = Style::builder().fg(top).bg(bottom).build();
            buffer.set(cx, cy, Cell::new('▀', style));
        }
    }

    // HUD rows over the pixel field. Kinetic energy is rounded to one decimal
    // so the display (and headless snapshot) stays stable.
    let hud_fg = Rgba::from_rgb_u8(201, 209, 217);
    let hud_bg = Rgba::from_rgb_u8(13, 17, 23);
    let hud = Style::builder().fg(hud_fg).bg(hud_bg).build();
    buffer.draw_text(2, 0, "74_physics_2d - deterministic 2D physics", hud);
    let status = format!(
        "bodies={} step={} ke={:.1}",
        world.bodies.len(),
        world.step_count,
        world.kinetic_energy()
    );
    if height > 1 {
        buffer.draw_text(2, 1, &status, hud);
    }
    if height > 2 {
        buffer.draw_text(2, 2, "space spawn - r reset - q quit", hud);
    }
    body_pixels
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

    let (width, height) = renderer.size();
    let mut world = World::new(f64::from(width), f64::from(height * 2));

    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];

    loop {
        // Advance a fixed batch of steps per input poll. Raw mode reads time
        // out after about 100 ms, so this paces the animation without clocks.
        for _ in 0..STEPS_PER_TICK {
            world.step();
        }
        {
            let b = renderer.buffer();
            render_world(b, &world, width, height);
        }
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
        let mut off = 0;
        while off < input.len() {
            let Ok((event, used)) = parser.parse(&input[off..]) else {
                break;
            };
            off += used;
            if let Event::Key(key) = event {
                match key.code {
                    KeyCode::Char(' ') => world.spawn_next(),
                    KeyCode::Char('r') => {
                        world = World::new(f64::from(width), f64::from(height * 2));
                    }
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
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
    let steps = config.max_frames.unwrap_or(120).max(1);

    // Simulate a fixed number of steps, then render the resulting frame once.
    let mut world = World::new(f64::from(width), f64::from(height * 2));
    for _ in 0..steps {
        world.step();
    }
    let mut buffer = OptimizedBuffer::new(width, height);
    let body_pixels = render_world(&mut buffer, &world, width, height);

    let kinetic = format!("{:.1}", world.kinetic_energy());
    let bodies: Vec<String> = world.bodies.iter().map(Body::describe).collect();
    let samples = sample_points(&buffer, width, height);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {}\n  }},\n  \"headless_size\": {{\n    \"width\": {},\n    \"height\": {}\n  }},\n  \"steps_run\": {},\n  \"body_count\": {},\n  \"spawned_total\": {},\n  \"kinetic_energy\": \"{}\",\n  \"body_pixels\": {},\n  \"bodies\": {},\n  \"samples\": {}\n}}",
            steps,
            width,
            height,
            world.step_count,
            world.bodies.len(),
            world.spawned_total,
            escape_json(&kinetic),
            body_pixels,
            json_string_array(&bodies),
            json_string_array(&samples),
        );
    }

    Ok(())
}

/// Sample a fixed set of cells as "(x,y) 'ch' fg bg" strings.
fn sample_points(buffer: &OptimizedBuffer, width: u32, height: u32) -> Vec<String> {
    let points = [
        (0u32, 0u32),
        (width / 4, height / 2),
        (width / 2, height / 2),
        (3 * width / 4, height / 2),
        (width / 2, height.saturating_sub(2)),
        (width.saturating_sub(1), height.saturating_sub(1)),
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
