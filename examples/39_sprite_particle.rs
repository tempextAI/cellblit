//! Demo 39: Sprite Particle Generator, a port of the pinned upstream
//! `sprite-particle-generator-demo.ts` and its `SpriteParticleGenerator.ts`
//! (`anomalyco/opentui` `da5507e1`).
//!
//! Five generators of at most 3000 particles share one scene. A particle
//! starts near an origin, lives 2 to 5 seconds on `origin + v*t + g*t^2/2`,
//! fades over the last 30% of its life, and frees its slot when it expires.
//! Every generator advances each frame; `Particles: N` counts the current one.
//! Upstream draws textured sprites with three.js; this example projects each
//! particle's center through the same camera and draws one glyph there, so
//! sprite size, rotation, textures and the background image are not shown.
//!
//! Keys, as upstream: `g` burst of 100, `a`/`s` start/stop auto-spawn, `x`
//! clear, `1`-`5` switch generator, Ctrl+C quit; `q` and Esc also quit (local
//! addition). A terminal resize redraws at the new size.
//!
//! Run with: cargo run --example `39_sprite_particle`

use cellblit as opentui;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, KeyEvent, KeyEventType};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::collections::BTreeSet;
use std::env;
use std::io::ErrorKind::{Interrupted, InvalidInput, WouldBlock};
use std::io::{self, Read};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

const HELP_TEXT: &str = "39_sprite_particle - sprite particle generator demo (port of upstream sprite-particle-generator-demo.ts)

USAGE:
    39_sprite_particle [OPTIONS]

OPTIONS:
    -h, --help              Print this help message and exit
    --headless              Run deterministic headless mode
    --headless-size <WxH>   Force headless buffer size (default: 80x24)
    --headless-dump-json    Output JSON snapshot for regression testing
    --max-frames <N>        Timeline samples, 500 ms apart (default: 4)

KEYS:
    g                       Spawn a burst of 100 particles
    a / s                   Start / stop auto-spawn (30 particles a second)
    x                       Clear the current generator and stop its auto-spawn
    1-5                     3D Static, 2D Static, 3D Animated, Custom Gravity, 2D Animated
    Ctrl+C, q, Esc          Quit
";

// Scene values from the pinned demo and SpriteParticleGenerator.ts.
const BACKGROUND: Rgba = Rgba::from_rgb_hex(0x1A1A33); // RGBA.fromValues(0.1, 0.1, 0.2)
const TEXT: Rgba = Rgba::from_rgb_hex(0xFFFFFF);
const INSTRUCTIONS: &str = "'g'(burst), 'a'(auto), 's'(stop), 'x'(clear), '1'(3D Static), '2'(2D Static), '3'(3D Animated), '4'(Custom), '5'(2D Animated)";
const AUTO_SPAWN_RATE: f64 = 30.0;
const BURST: usize = 100;
const MAX_PARTICLES: usize = 3000;
const LIFETIME_S: (f64, f64) = (2.0, 5.0);
const SPAWN_RADIUS: [f64; 3] = [0.1, 0.1, 0.0];
const VELOCITY_MIN: [f64; 3] = [-0.5, 2.0, 0.0];
const VELOCITY_MAX: [f64; 3] = [0.5, 3.5, 0.0];
const GRAVITY: [f64; 3] = [0.0, -2.0, 0.0];
const GRAVITY_FACTOR: (f64, f64) = (0.8, 1.2);
/// Fraction of its life after which a particle fades linearly to nothing.
const FADE_START: f64 = 0.7;
/// The animated sheet has ten frames shown 80 ms each, looping.
const RUN_FRAME_S: f64 = 0.080;
// The perspective camera: at z = 3, looking at the origin, 75 degree vertical
// field of view, near plane 0.1.
const CAMERA_Z: f64 = 3.0;
const NEAR: f64 = 0.1;
const TAN_HALF_FOV: f64 = 0.767_326_987_978_960_3; // tan(37.5 degrees)
/// The upstream renderer targets 60 frames a second; headless uses that step.
const FRAME_MS: f64 = 1000.0 / 60.0;
const FRAME: Duration = Duration::from_micros(16_667);
const SEED: u64 = 0x0039_5EED;

// Glyph stand-ins for the two sprite images, colored after heart.png and the
// running character in main_char_run_loop.png.
const HEART: &str = "♥";
const HEART_COLOR: Rgba = Rgba::from_rgb_hex(0xE8483C);
const RUN_FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
const RUNNER_COLOR: Rgba = Rgba::from_rgb_hex(0xC0485A);

const FOUR: &[[f64; 3]] = &[
    [-1.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
];

/// The demo's `configs` table in key order, `1` through `5`: the mode name,
/// whether the sprite is animated, and the origins particles take in turn.
type Effect = (&'static str, bool, &'static [[f64; 3]]);
const EFFECTS: [Effect; 5] = [
    ("3D Static", false, FOUR),
    ("2D Static", false, &[[0.0, 0.0, 0.0]]),
    ("3D Animated", true, FOUR),
    ("Custom Gravity", false, FOUR),
    ("2D Animated", true, &[[0.0, 0.0, 0.1]]),
];
const CUSTOM: usize = 3;

#[derive(Clone, Debug, Default)]
struct Config {
    headless: bool,
    headless_size: Option<(u16, u16)>,
    headless_dump_json: bool,
    max_frames: Option<u64>,
}

/// `SplitMix64` with a fixed seed, so every run and the headless JSON repeat.
struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1_u64 << 53) as f64
    }

    /// `THREE.MathUtils.randFloat(low, high)`.
    fn range(&mut self, low: f64, high: f64) -> f64 {
        (high - low).mul_add(self.unit(), low)
    }
}

#[derive(Clone, Copy, Debug)]
struct Particle {
    start: [f64; 3],
    velocity: [f64; 3],
    gravity_factor: f64,
    spawn_time: f64,
    lifespan: f64,
}

/// One `SpriteParticleGenerator`: a fixed pool of slots, a clock, and the
/// auto-spawn accumulator (in ms) while auto-spawn is on.
struct Generator {
    effect: usize,
    gravity: [f64; 3],
    time: f64,
    slots: Vec<Option<Particle>>,
    free: BTreeSet<usize>,
    next_origin: usize,
    auto_spawn: Option<f64>,
}

impl Generator {
    fn new(effect: usize, gravity: [f64; 3]) -> Self {
        Self {
            effect,
            gravity,
            time: 0.0,
            slots: vec![None; MAX_PARTICLES],
            free: (0..MAX_PARTICLES).collect(),
            next_origin: 0,
            auto_spawn: None,
        }
    }

    fn active(&self) -> usize {
        MAX_PARTICLES - self.free.len()
    }

    /// `_spawnParticle`: a full pool skips the spawn. Slots are taken highest
    /// first, as the instance manager pops its sorted free list.
    fn spawn(&mut self, rng: &mut Rng) {
        let Some(index) = self.free.pop_last() else {
            return;
        };
        let (_, _, origins) = EFFECTS[self.effect];
        let origin = origins[self.next_origin % origins.len()];
        self.next_origin = (self.next_origin + 1) % origins.len();
        let mut start = origin;
        let mut velocity = [0.0; 3];
        for axis in 0..3 {
            start[axis] = (rng.unit() - 0.5).mul_add(2.0 * SPAWN_RADIUS[axis], origin[axis]);
            velocity[axis] = rng.range(VELOCITY_MIN[axis], VELOCITY_MAX[axis]);
        }
        let lifespan = rng.range(LIFETIME_S.0, LIFETIME_S.1);
        let gravity_factor = rng.range(GRAVITY_FACTOR.0, GRAVITY_FACTOR.1);
        self.slots[index] = Some(Particle {
            start,
            velocity,
            gravity_factor,
            spawn_time: self.time,
            lifespan,
        });
    }

    /// `update(deltaTimeMs)`: advance the clock, auto-spawn what the
    /// accumulator owes, then free every particle whose life is over.
    fn update(&mut self, dt_ms: f64, rng: &mut Rng) {
        self.time += dt_ms / 1000.0;
        if let Some(accumulator) = self.auto_spawn {
            let accumulator = accumulator + dt_ms;
            let due = (accumulator * AUTO_SPAWN_RATE / 1000.0).floor();
            // Spawns past the cap are skipped upstream, so stop at the free
            // count; the accumulator still pays for all of them.
            for _ in 0..(due as usize).min(self.free.len()) {
                self.spawn(rng);
            }
            self.auto_spawn = Some(accumulator - due * 1000.0 / AUTO_SPAWN_RATE);
        }
        let now = self.time;
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if matches!(slot, Some(p) if now - p.spawn_time >= p.lifespan) {
                *slot = None;
                self.free.insert(index);
            }
        }
    }

    /// `x`: upstream disposes the generator's mesh; here its particles are
    /// removed and its auto-spawn stops.
    fn clear(&mut self) {
        self.slots.fill(None);
        self.free = (0..MAX_PARTICLES).collect();
        self.auto_spawn = None;
    }
}

/// Everything the screen shows: the five generators, the current one, and
/// the mode line, which upstream sets only on `a`, `s` and a switch.
struct Demo {
    generators: Vec<Generator>,
    current: usize,
    status: String,
    rng: Rng,
}

impl Demo {
    fn new() -> Self {
        let mut rng = Rng(SEED);
        // The Custom Gravity config draws its gravity once, when the configs
        // are built; its generator keeps that value for the whole run.
        let custom = [0.0, rng.range(-9.8, 9.8), rng.range(-2.0, 2.0)];
        let generators = (0..EFFECTS.len())
            .map(|effect| Generator::new(effect, if effect == CUSTOM { custom } else { GRAVITY }))
            .collect();
        let mut demo = Self {
            generators,
            current: 0,
            status: String::new(),
            rng,
        };
        demo.generators[0].auto_spawn = Some(0.0);
        demo.status = demo.mode_line();
        demo
    }

    fn update(&mut self, dt_ms: f64) {
        for generator in &mut self.generators {
            generator.update(dt_ms, &mut self.rng);
        }
    }

    fn active(&self) -> usize {
        self.generators[self.current].active()
    }

    fn mode_line(&self) -> String {
        let state = if self.generators[self.current].auto_spawn.is_some() {
            "Auto-spawning"
        } else {
            "Idle"
        };
        format!("Mode: {} | {state}", EFFECTS[self.current].0)
    }

    /// The pinned input listener, one key name at a time.
    fn press(&mut self, key: char) {
        let current = self.current;
        match key {
            'g' => {
                for _ in 0..BURST {
                    self.generators[current].spawn(&mut self.rng);
                }
            }
            'a' | 's' => {
                self.generators[current].auto_spawn = (key == 'a').then_some(0.0);
                self.status = self.mode_line();
            }
            // Upstream leaves the mode line as it was on `x`.
            'x' => self.generators[current].clear(),
            '1'..='5' => self.switch(key as usize - '1' as usize),
            _ => {}
        }
    }

    /// `switchToGenerator`: stop the old generator's auto-spawn and start the
    /// new one's if the old one was spawning.
    fn switch(&mut self, index: usize) {
        let was_auto = self.generators[self.current].auto_spawn.take().is_some();
        self.current = index;
        if was_auto {
            self.generators[index].auto_spawn = Some(0.0);
        }
        self.status = self.mode_line();
    }
}

/// Apply one key; `true` when it quits.
fn handle_key(demo: &mut Demo, key: KeyEvent) -> bool {
    if key.event_type == KeyEventType::Release {
        return false;
    }
    if key.is_ctrl_c() || matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
        return true;
    }
    // Upstream matches key names, which are lower case for shifted letters.
    if let KeyCode::Char(ch) = key.code
        && !key.ctrl()
        && !key.alt()
    {
        demo.press(ch.to_ascii_lowercase());
    }
    false
}

/// The particle's world position, as the vertex shader computes it.
fn position(particle: &Particle, gravity: [f64; 3], time: f64) -> [f64; 3] {
    let age = time - particle.spawn_time;
    let mut out = [0.0; 3];
    for axis in 0..3 {
        let half_accel = 0.5 * gravity[axis] * particle.gravity_factor;
        let moved = particle.velocity[axis].mul_add(age, particle.start[axis]);
        out[axis] = (half_accel * age).mul_add(age, moved);
    }
    out
}

/// The cell a world point projects to, or `None` behind the near plane or off
/// the screen. With aspect `width / (2 * height)` (upstream's value when the
/// terminal reports no pixel size, and the pixel ratio of 1:2 cells), one
/// world unit at distance `d` is `height / (d * tan)` columns and half as many
/// rows.
fn project(point: [f64; 3], width: u32, height: u32) -> Option<(u32, u32)> {
    let depth = CAMERA_Z - point[2];
    if depth < NEAR {
        return None;
    }
    let unit = f64::from(height) / (depth * TAN_HALF_FOV);
    let col = point[0].mul_add(unit, f64::from(width) / 2.0);
    let row = (-point[1]).mul_add(unit / 2.0, f64::from(height) / 2.0);
    let on_screen =
        (0.0..f64::from(width)).contains(&col) && (0.0..f64::from(height)).contains(&row);
    on_screen.then_some((col as u32, row as u32))
}

/// Glyph and color at `time`: the animation frame for its age, and the fade
/// over the last 30% of its life, drawn as a blend toward the background.
fn appearance(particle: &Particle, animated: bool, time: f64) -> (&'static str, Rgba, bool) {
    let age = time - particle.spawn_time;
    let fade = ((age / particle.lifespan - FADE_START) / (1.0 - FADE_START)).clamp(0.0, 1.0);
    let (glyph, color) = if animated {
        let frame = (age / RUN_FRAME_S).floor() as usize % RUN_FRAMES.len();
        (RUN_FRAMES[frame], RUNNER_COLOR)
    } else {
        (HEART, HEART_COLOR)
    };
    (glyph, color.lerp(BACKGROUND, fade as f32), fade > 0.0)
}

/// What one frame's particles did: the cells they were drawn in, and how many
/// live particles were off the screen or fading.
#[derive(Default)]
struct Drawn {
    cells: Vec<(u32, u32, &'static str)>,
    offscreen: usize,
    fading: usize,
}

/// Draw the whole screen: background, particles, then the text overlay.
fn render(buffer: &mut OptimizedBuffer, demo: &Demo) -> Drawn {
    let (width, height) = buffer.size();
    buffer.clear(BACKGROUND);
    let mut drawn = Drawn::default();
    // Generators draw in the order their meshes joined the scene, each in
    // slot order.
    for generator in &demo.generators {
        let (_, animated, _) = EFFECTS[generator.effect];
        for particle in generator.slots.iter().flatten() {
            let point = position(particle, generator.gravity, generator.time);
            let Some((x, y)) = project(point, width, height) else {
                drawn.offscreen += 1;
                continue;
            };
            let (glyph, color, fading) = appearance(particle, animated, generator.time);
            buffer.draw_text(x, y, glyph, Style::fg(color));
            drawn.cells.push((x, y, glyph));
            drawn.fading += usize::from(fading);
        }
    }
    draw_overlay(buffer, demo);
    drawn
}

/// The three white text lines at column 1, rows 1-3. The instructions wrap at
/// the screen width, so below 126 columns their second line sits under the
/// count, as upstream.
fn draw_overlay(buffer: &mut OptimizedBuffer, demo: &Demo) {
    let width = buffer.width().max(1) as usize;
    let mut start = 0;
    let mut row = 1;
    while INSTRUCTIONS.len() - start > width {
        // Upstream's word wrap (utf8.zig `isAsciiWrapBreak`) may break after
        // a space or after one of these characters; the crate's word wrap
        // breaks only at spaces. With no break in reach the line is cut at
        // the width.
        let window = &INSTRUCTIONS.as_bytes()[start..start + width];
        let end = window
            .iter()
            .rposition(|b| b" \t-/\\.,;:!?()[]{}".contains(b))
            .map_or(start + width, |at| start + at + 1);
        draw_transparent(buffer, row, &INSTRUCTIONS[start..end]);
        start = end;
        row += 1;
    }
    draw_transparent(buffer, row, &INSTRUCTIONS[start..]);
    draw_transparent(buffer, 2, &format!("Particles: {}", demo.active()));
    draw_transparent(buffer, 3, &demo.status);
}

/// Text with a transparent background from column 1: as in upstream's text
/// renderables, a space leaves the cell under it unchanged. All text is ASCII.
fn draw_transparent(buffer: &mut OptimizedBuffer, y: u32, text: &str) {
    let mut x = 1;
    for word in text.split(' ') {
        buffer.draw_text(x, y, word, Style::fg(TEXT));
        x += word.len() as u32 + 1;
    }
}

fn main() -> io::Result<()> {
    let config = parse_args(env::args().skip(1))?;
    if config.headless {
        return run_headless(&config);
    }
    run_interactive()
}

/// Read stdin on its own thread so the scene can advance at 60 frames a second
/// while no key is pressed. A zero-length read is the raw-mode timeout
/// (100 ms); it is passed on as an empty chunk so a lone ESC is released. The
/// thread stops at its first send after the receiver is gone.
fn read_input(sender: &Sender<Vec<u8>>) {
    let mut stdin = io::stdin();
    let mut buf = [0u8; 64];
    loop {
        let chunk = match stdin.read(&mut buf) {
            Ok(n) => buf[..n].to_vec(),
            Err(err) if matches!(err.kind(), Interrupted | WouldBlock) => continue,
            Err(_) => return,
        };
        if sender.send(chunk).is_err() {
            return;
        }
    }
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    renderer.set_background(BACKGROUND);
    let _raw_guard = enable_raw_mode()?;
    let (sender, chunks) = mpsc::channel();
    let reader = thread::spawn(move || read_input(&sender));
    let result = drive(&mut renderer, &chunks, (term_w, term_h));
    // Join while raw mode still bounds each read to 100 ms. A reader that
    // panicked has nothing left to release.
    drop(chunks);
    let _ = reader.join();
    result
}

/// Advance every generator by the real time since the last frame, draw, then
/// take input until the next frame is due. Terminal probe replies are taken
/// out before the parser sees them (upstream anomalyco/opentui #1034).
fn drive(
    renderer: &mut Renderer,
    chunks: &Receiver<Vec<u8>>,
    mut terminal: (u16, u16),
) -> io::Result<()> {
    let mut parser = InputParser::new();
    let mut input = InputBuffer::new();
    let mut demo = Demo::new();
    let mut last = Instant::now();
    loop {
        // The crate does not turn on in-band resize reports, so poll the size.
        if let Ok(size) = terminal_size()
            && size != terminal
        {
            terminal = size;
            renderer.resize(u32::from(size.0), u32::from(size.1))?;
        }
        let now = Instant::now();
        demo.update(now.duration_since(last).as_secs_f64() * 1000.0);
        last = now;
        render(renderer.buffer(), &demo);
        renderer.present()?;

        let due = now + FRAME;
        while let Some(wait) = due.checked_duration_since(Instant::now()) {
            let chunk = match chunks.recv_timeout(wait) {
                Ok(chunk) => chunk,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            };
            // An empty chunk is the read timeout: release what the filter
            // holds, then feed nothing so a held lone ESC is the Escape key.
            let bytes = renderer.ingest(&chunk);
            let mut events = input.feed(&bytes, &mut parser);
            if chunk.is_empty() {
                events.extend(input.feed(&[], &mut parser));
            }
            for event in events {
                match event {
                    Event::Key(key) => {
                        if handle_key(&mut demo, key) {
                            return Ok(());
                        }
                    }
                    Event::Resize(resize) => {
                        terminal = (resize.width, resize.height);
                        renderer.resize(u32::from(resize.width), u32::from(resize.height))?;
                    }
                    _ => {}
                }
            }
        }
    }
}

/// One step of the headless script: press a key this many times, advance this
/// many 60 Hz frames, or change the screen size.
#[derive(Clone, Copy, Debug)]
enum Step {
    Key(char, u32),
    Frames(u32),
    Resize(u32, u32),
}

/// Every control, a run to steady state, full expiry, the pool limit, all
/// five modes, two resizes, and expiry of every generator at the end.
const SCRIPT: &[(&str, Step)] = &[
    ("start", Step::Frames(0)),
    ("1 s", Step::Frames(60)),
    ("4 s", Step::Frames(240)),
    ("s", Step::Key('s', 1)),
    ("5 s", Step::Frames(300)),
    ("g", Step::Key('g', 1)),
    ("1 s", Step::Frames(60)),
    ("x", Step::Key('x', 1)),
    ("2", Step::Key('2', 1)),
    ("a", Step::Key('a', 1)),
    ("1 s", Step::Frames(60)),
    ("3", Step::Key('3', 1)),
    ("1 s", Step::Frames(60)),
    ("4", Step::Key('4', 1)),
    ("1 s", Step::Frames(60)),
    ("5", Step::Key('5', 1)),
    ("1 s", Step::Frames(60)),
    ("resize 40x12", Step::Resize(40, 12)),
    ("g x31", Step::Key('g', 31)),
    ("x", Step::Key('x', 1)),
    ("1", Step::Key('1', 1)),
    ("resize 120x40", Step::Resize(120, 40)),
    ("5 s", Step::Frames(300)),
];

/// One rendered frame compared with an empty scene under the same text:
/// `cells` hold a particle, `changed` differ from the empty scene, and `stray`
/// changed cells hold no particle, which is 0 when particles touch only their
/// own cells.
struct Measure {
    drawn: Drawn,
    cells: usize,
    changed: usize,
    stray: usize,
    scene: OptimizedBuffer,
}

fn measure(demo: &Demo, width: u32, height: u32) -> Measure {
    let mut scene = OptimizedBuffer::new(width, height);
    let drawn = render(&mut scene, demo);
    let mut empty = OptimizedBuffer::new(width, height);
    empty.clear(BACKGROUND);
    draw_overlay(&mut empty, demo);
    let cells: BTreeSet<(u32, u32)> = drawn.cells.iter().map(|&(x, y, _)| (x, y)).collect();
    let mut changed = 0;
    let mut stray = 0;
    for (x, y, cell) in scene.iter_cells() {
        if empty.get(x, y) != Some(cell) {
            changed += 1;
            stray += usize::from(!cells.contains(&(x, y)));
        }
    }
    Measure {
        drawn,
        cells: cells.len(),
        changed,
        stray,
        scene,
    }
}

fn run_script(width: u32, height: u32) -> Vec<String> {
    let mut demo = Demo::new();
    let (mut width, mut height) = (width, height);
    let mut lines = Vec::new();
    for &(label, step) in SCRIPT {
        match step {
            Step::Key(key, times) => {
                for _ in 0..times {
                    handle_key(&mut demo, KeyEvent::key(KeyCode::Char(key)));
                }
            }
            Step::Frames(frames) => {
                for _ in 0..frames {
                    demo.update(FRAME_MS);
                }
            }
            Step::Resize(w, h) => (width, height) = (w, h),
        }
        let frame = measure(&demo, width, height);
        lines.push(format!(
            "{label}: {} | Particles: {} | all={} cells={} offscreen={} fading={} changed={} stray={}",
            demo.status,
            demo.active(),
            demo.generators.iter().map(Generator::active).sum::<usize>(),
            frame.cells,
            frame.drawn.offscreen,
            frame.drawn.fading,
            frame.changed,
            frame.stray,
        ));
    }
    let quits = [
        ("q", KeyEvent::key(KeyCode::Char('q'))),
        ("Esc", KeyEvent::key(KeyCode::Esc)),
        ("Ctrl+C", KeyEvent::with_ctrl(KeyCode::Char('c'))),
    ]
    .iter()
    .filter(|(_, key)| handle_key(&mut demo, *key))
    .map(|(name, _)| *name)
    .collect::<Vec<_>>();
    lines.push(format!("quit keys: {}", quits.join(", ")));
    lines
}

fn run_headless(config: &Config) -> io::Result<()> {
    let (width, height) = config.headless_size.unwrap_or((80, 24));
    let (width, height) = (u32::from(width), u32::from(height));
    let samples = config.max_frames.unwrap_or(4).max(1);

    // The opening scene, sampled every 30 frames (500 ms) from frame 0.
    let mut demo = Demo::new();
    let mut frames_json = Vec::new();
    let mut last = OptimizedBuffer::new(width, height);
    for sample in 0..samples {
        if sample > 0 {
            for _ in 0..30 {
                demo.update(FRAME_MS);
            }
        }
        let frame = measure(&demo, width, height);
        let positions: Vec<String> = frame
            .drawn
            .cells
            .iter()
            .map(|(x, y, glyph)| format!("{glyph}@{x},{y}"))
            .collect();
        // `non_space_cells` counts the cells particles occupy.
        frames_json.push(format!(
            "{{\n      \"frame\": {},\n      \"active\": {},\n      \"non_space_cells\": {},\n      \"stray\": {},\n      \"particle_positions\": {}\n    }}",
            sample * 30,
            demo.active(),
            frame.cells,
            frame.stray,
            json_string_array(&positions),
        ));
        last = frame.scene;
    }

    let sample_rows = screen_rows(&last);
    let non_space_cells = sample_rows
        .iter()
        .flat_map(|row| row.chars())
        .filter(|ch| *ch != ' ')
        .count();
    let script = run_script(width, height);

    if config.headless_dump_json {
        println!(
            "{{\n  \"config\": {{\n    \"max_frames\": {samples}\n  }},\n  \"headless_size\": {{\n    \"width\": {width},\n    \"height\": {height}\n  }},\n  \"frames_rendered\": {samples},\n  \"frames\": [\n    {}\n  ],\n  \"non_space_cells\": {non_space_cells},\n  \"sample_rows\": {},\n  \"script\": {}\n}}",
            frames_json.join(",\n    "),
            json_string_array(&sample_rows),
            json_string_array(&script),
        );
    }

    Ok(())
}

fn invalid(message: String) -> io::Error {
    io::Error::new(InvalidInput, message)
}

fn parse_args(mut args: impl Iterator<Item = String>) -> io::Result<Config> {
    let mut config = Config::default();
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| invalid(format!("missing value for {arg}")))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                println!("{HELP_TEXT}");
                std::process::exit(0);
            }
            "--headless" => config.headless = true,
            "--headless-dump-json" => config.headless_dump_json = true,
            "--max-frames" => {
                let frames = value()?.parse();
                config.max_frames =
                    Some(frames.map_err(|_| invalid("invalid --max-frames value".into()))?);
            }
            "--headless-size" => config.headless_size = Some(parse_size(&value()?)?),
            other => return Err(invalid(format!("unknown argument: {other}"))),
        }
    }
    Ok(config)
}

fn parse_size(value: &str) -> io::Result<(u16, u16)> {
    let (w, h) = value
        .split_once('x')
        .ok_or_else(|| invalid("expected size in WxH format".into()))?;
    let width = w
        .parse::<u16>()
        .map_err(|_| invalid("invalid width".into()))?;
    let height = h
        .parse::<u16>()
        .map_err(|_| invalid("invalid height".into()))?;
    Ok((width.max(1), height.max(1)))
}

/// Every row of `buffer` as text, trailing spaces trimmed.
fn screen_rows(buffer: &OptimizedBuffer) -> Vec<String> {
    (0..buffer.height())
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
