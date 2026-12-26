//! Four interactive graphics and renderer scenes for the WebAssembly browser demo.

use cellblit::buffer::{BoxStyle, OptimizedBuffer};
use cellblit::cell::Cell;
use cellblit::color::Rgba;
use cellblit::markdown::{MarkdownOptions, MarkdownRenderer, MarkdownStyle};
use cellblit::style::{Style, TextAttributes};
use cellblit::surface::{BlendMode, CellLayer, SurfaceStack};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scene {
    Phong3d,
    SurfaceCompositor,
    MarkdownWorkbench,
    TelemetryWaveform,
}

impl Scene {
    pub const fn from_index(idx: u32) -> Self {
        match idx % 4 {
            0 => Self::Phong3d,
            1 => Self::SurfaceCompositor,
            2 => Self::MarkdownWorkbench,
            _ => Self::TelemetryWaveform,
        }
    }

    pub const fn index(self) -> u32 {
        match self {
            Self::Phong3d => 0,
            Self::SurfaceCompositor => 1,
            Self::MarkdownWorkbench => 2,
            Self::TelemetryWaveform => 3,
        }
    }

    pub const fn next(self) -> Self {
        Self::from_index(self.index() + 1)
    }

    pub const fn prev(self) -> Self {
        Self::from_index(self.index() + 3)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Phong3d => "1:3D Phong",
            Self::SurfaceCompositor => "2:SurfaceStack",
            Self::MarkdownWorkbench => "3:Markdown",
            Self::TelemetryWaveform => "4:Telemetry",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Palette {
    DarkInk,
    LightPaper,
    Synthwave,
    HighContrast,
}

#[derive(Clone, Copy, Debug)]
pub struct PaletteColors {
    pub bg: Rgba,
    pub surface: Rgba,
    pub border: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub secondary: Rgba,
    pub warm: Rgba,
}

impl Palette {
    pub const fn index(self) -> u32 {
        match self {
            Self::DarkInk => 0,
            Self::LightPaper => 1,
            Self::Synthwave => 2,
            Self::HighContrast => 3,
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::DarkInk => Self::LightPaper,
            Self::LightPaper => Self::Synthwave,
            Self::Synthwave => Self::HighContrast,
            Self::HighContrast => Self::DarkInk,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::DarkInk => "Dark Ink",
            Self::LightPaper => "Light Paper",
            Self::Synthwave => "Synthwave",
            Self::HighContrast => "High Contrast",
        }
    }

    pub const fn colors(self) -> PaletteColors {
        match self {
            Self::DarkInk => PaletteColors {
                bg: Rgba::from_rgb_hex(0x100f0f),
                surface: Rgba::from_rgb_hex(0x171615),
                border: Rgba::from_rgb_hex(0x343331),
                text: Rgba::from_rgb_hex(0xecebe4),
                muted: Rgba::from_rgb_hex(0x9c9a93),
                accent: Rgba::from_rgb_hex(0x3aa99f),
                secondary: Rgba::from_rgb_hex(0x5dc4ba),
                warm: Rgba::from_rgb_hex(0xd0a215),
            },
            Self::LightPaper => PaletteColors {
                bg: Rgba::from_rgb_hex(0xf7f6f2),
                surface: Rgba::from_rgb_hex(0xefece5),
                border: Rgba::from_rgb_hex(0xd5d2c8),
                text: Rgba::from_rgb_hex(0x181817),
                muted: Rgba::from_rgb_hex(0x5b5954),
                accent: Rgba::from_rgb_hex(0x2a8f86),
                secondary: Rgba::from_rgb_hex(0x1f746c),
                warm: Rgba::from_rgb_hex(0xb87a0e),
            },
            Self::Synthwave => PaletteColors {
                bg: Rgba::from_rgb_hex(0x120d21),
                surface: Rgba::from_rgb_hex(0x1d1633),
                border: Rgba::from_rgb_hex(0x4b3b7a),
                text: Rgba::from_rgb_hex(0xf1eaff),
                muted: Rgba::from_rgb_hex(0xa89bc9),
                accent: Rgba::from_rgb_hex(0x36f9f6),
                secondary: Rgba::from_rgb_hex(0xff7edb),
                warm: Rgba::from_rgb_hex(0xfede5d),
            },
            Self::HighContrast => PaletteColors {
                bg: Rgba::from_rgb_hex(0x000000),
                surface: Rgba::from_rgb_hex(0x101010),
                border: Rgba::from_rgb_hex(0xffffff),
                text: Rgba::from_rgb_hex(0xffffff),
                muted: Rgba::from_rgb_hex(0xc8c8c8),
                accent: Rgba::from_rgb_hex(0x00ffff),
                secondary: Rgba::from_rgb_hex(0x00ff66),
                warm: Rgba::from_rgb_hex(0xffff00),
            },
        }
    }

    pub const fn diff_tint(self) -> Rgba {
        match self {
            Self::LightPaper => Rgba::from_rgba_u8(42, 143, 134, 96),
            _ => Rgba::from_rgba_u8(58, 169, 159, 96),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DemoState {
    pub scene: Scene,
    pub palette: Palette,
    pub elapsed_ms: f64,
    pub frame: u32,
    pub paused: bool,
    pub diff_overlay: bool,
    pub light_x: f64,
    pub light_y: f64,
    pub light_z: f64,
    pub panel_dx: i32,
    pub panel_dy: i32,
    pub markdown_scroll: u32,
    pub wave_gain: f64,
    pub wave_speed: f64,
}

impl Default for DemoState {
    fn default() -> Self {
        Self {
            scene: Scene::Phong3d,
            palette: Palette::DarkInk,
            elapsed_ms: 0.0,
            frame: 0,
            paused: false,
            diff_overlay: false,
            light_x: 2.4,
            light_y: 2.8,
            light_z: -2.2,
            panel_dx: 0,
            panel_dy: 0,
            markdown_scroll: 0,
            wave_gain: 1.0,
            wave_speed: 1.0,
        }
    }
}

impl DemoState {
    pub fn nudge_light(&mut self, dx: f64, dy: f64, dz: f64) {
        self.light_x = (self.light_x + dx).clamp(-6.0, 6.0);
        self.light_y = (self.light_y + dy).clamp(-2.5, 6.0);
        self.light_z = (self.light_z + dz).clamp(-6.0, 4.0);
    }

    pub fn nudge_panel(&mut self, dx: i32, dy: i32) {
        self.panel_dx = (self.panel_dx + dx).clamp(-24, 24);
        self.panel_dy = (self.panel_dy + dy).clamp(-8, 8);
    }
}

pub fn draw_chrome(
    buffer: &mut OptimizedBuffer,
    state: &DemoState,
    cols: u32,
    rows: u32,
    diff_cells: u32,
    ansi_bytes: u32,
) {
    let c = state.palette.colors();
    let bar_style = Style::fg(c.text).with_bg(c.surface);
    let active_tab = Style::fg(c.bg)
        .with_bg(c.accent)
        .with_attributes(TextAttributes::BOLD);
    let muted_style = Style::fg(c.muted).with_bg(c.surface);

    buffer.fill_rect(0, 0, cols, 1, c.surface);
    let title = " CellBlit WASM ";
    buffer.draw_text(
        0,
        0,
        title,
        Style::fg(c.accent)
            .with_bg(c.surface)
            .with_attributes(TextAttributes::BOLD),
    );
    let mut x = title.len() as u32 + 1;
    for scene in [
        Scene::Phong3d,
        Scene::SurfaceCompositor,
        Scene::MarkdownWorkbench,
        Scene::TelemetryWaveform,
    ] {
        let label = format!(" {} ", scene.label());
        let w = label.len() as u32;
        if x.saturating_add(w) < cols {
            let st = if state.scene == scene {
                active_tab
            } else {
                bar_style
            };
            buffer.draw_text(x, 0, &label, st);
            x = x.saturating_add(w + 1);
        }
    }

    if rows >= 2 {
        let foot_y = rows - 1;
        buffer.fill_rect(0, foot_y, cols, 1, c.surface);
        let state_tag = if state.paused { "PAUSED" } else { "LIVE" };
        let diff_tag = if state.diff_overlay {
            "DIFF:ON"
        } else {
            "DIFF:OFF"
        };
        let status = format!(
            " {state_tag} | Theme:{} | {diff_tag} | F:{} | Diff:{} cells | ANSI:{} B | [1-4/Tab] Scene [WASD/Mouse] Move [t] Theme [v] Diff [Space] Pause [r] Reset",
            state.palette.name(),
            state.frame,
            diff_cells,
            ansi_bytes,
        );
        let clipped: String = status.chars().take(cols as usize).collect();
        buffer.draw_text(0, foot_y, &clipped, muted_style);
    }
}

pub fn draw_scene(buffer: &mut OptimizedBuffer, state: &DemoState, cols: u32, rows: u32) {
    if rows <= 2 {
        return;
    }
    let body_top = 1;
    let body_h = rows - 2;
    match state.scene {
        Scene::Phong3d => draw_phong_scene(buffer, state, body_top, cols, body_h),
        Scene::SurfaceCompositor => draw_compositor_scene(buffer, state, body_top, cols, body_h),
        Scene::MarkdownWorkbench => draw_markdown_scene(buffer, state, body_top, cols, body_h),
        Scene::TelemetryWaveform => draw_telemetry_scene(buffer, state, body_top, cols, body_h),
    }
}

// ============================================================================
// Scene 1: 3D Phong Ray-Traced Scene (Half-Block Truecolor)
// ============================================================================

#[derive(Clone, Copy)]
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
    fn normalized(self) -> Self {
        let len = self.dot(self).sqrt();
        if len <= f64::EPSILON {
            Self::new(0.0, 0.0, 0.0)
        } else {
            self.scale(1.0 / len)
        }
    }
}

#[derive(Clone, Copy)]
struct Light {
    pos: Vec3,
    color: Vec3,
    intensity: f64,
}

const SPHERE_CENTER: Vec3 = Vec3::new(0.0, 0.12, 0.0);
const SPHERE_RADIUS: f64 = 1.05;
const PLANE_Y: f64 = -1.08;

fn hit_sphere(origin: Vec3, dir: Vec3, min_t: f64, max_t: f64) -> Option<f64> {
    let oc = origin.sub(SPHERE_CENTER);
    let b = oc.dot(dir);
    let c = SPHERE_RADIUS.mul_add(-SPHERE_RADIUS, oc.dot(oc));
    let disc = b.mul_add(b, -c);
    if disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let near = -b - root;
    if near > min_t && near < max_t {
        return Some(near);
    }
    let far = -b + root;
    if far > min_t && far < max_t {
        return Some(far);
    }
    None
}

fn shade_phong(
    point: Vec3,
    normal: Vec3,
    view: Vec3,
    base: Vec3,
    shininess: f64,
    lights: &[Light; 2],
) -> Vec3 {
    let mut out = base.scale(0.11);
    for light in lights {
        let to_l = light.pos.sub(point);
        let dist_sq = to_l.dot(to_l);
        let dist = dist_sq.sqrt();
        if dist <= f64::EPSILON {
            continue;
        }
        let dir = to_l.scale(1.0 / dist);
        if hit_sphere(point, dir, 1e-4, dist).is_some() {
            continue;
        }
        let atten = light.intensity / (1.0 + 0.14 * dist_sq);
        let ndotl = normal.dot(dir).max(0.0);
        if ndotl > 0.0 {
            out = out.add(base.mul(light.color).scale(ndotl * atten));
            let half_v = dir.add(view).normalized();
            let spec = normal.dot(half_v).max(0.0).powf(shininess);
            out = out.add(light.color.scale(spec * 0.68 * atten));
        }
    }
    out
}

fn to_rgba(v: Vec3) -> Rgba {
    let chan = |c: f64| -> u8 {
        let mapped = c.max(0.0) / (1.0 + c.max(0.0));
        (mapped.powf(1.0 / 2.2) * 255.0).round().clamp(0.0, 255.0) as u8
    };
    Rgba::from_rgb_u8(chan(v.x), chan(v.y), chan(v.z))
}

fn trace_pixel(
    cam: Vec3,
    dir: Vec3,
    lights: &[Light; 2],
    sky_top: Vec3,
    sky_bot: Vec3,
    sphere_base: Vec3,
) -> Rgba {
    let sphere_t = hit_sphere(cam, dir, 0.001, 50.0);
    let plane_t = if dir.y.abs() > 1e-6 {
        let t = (PLANE_Y - cam.y) / dir.y;
        (t > 0.001 && t < 40.0).then_some(t)
    } else {
        None
    };

    match (sphere_t, plane_t) {
        (Some(st), Some(pt)) if st < pt => {
            let hit = cam.add(dir.scale(st));
            let n = hit.sub(SPHERE_CENTER).normalized();
            to_rgba(shade_phong(
                hit,
                n,
                dir.scale(-1.0),
                sphere_base,
                64.0,
                lights,
            ))
        }
        (Some(st), None) => {
            let hit = cam.add(dir.scale(st));
            let n = hit.sub(SPHERE_CENTER).normalized();
            to_rgba(shade_phong(
                hit,
                n,
                dir.scale(-1.0),
                sphere_base,
                64.0,
                lights,
            ))
        }
        (_, Some(pt)) => {
            let hit = cam.add(dir.scale(pt));
            let check = ((hit.x.floor() as i64) + (hit.z.floor() as i64)) & 1 == 0;
            let base = if check {
                Vec3::new(0.72, 0.72, 0.70)
            } else {
                Vec3::new(0.16, 0.19, 0.24)
            };
            let lit = shade_phong(
                hit,
                Vec3::new(0.0, 1.0, 0.0),
                dir.scale(-1.0),
                base,
                20.0,
                lights,
            );
            let fog = (1.0 - (pt / 24.0).clamp(0.0, 1.0)).powf(1.5);
            let blended = sky_bot.scale(1.0 - fog).add(lit.scale(fog));
            to_rgba(blended)
        }
        _ => {
            let k = (dir.y * 0.5 + 0.5).clamp(0.0, 1.0);
            to_rgba(sky_bot.scale(1.0 - k).add(sky_top.scale(k)))
        }
    }
}

fn draw_phong_scene(
    buffer: &mut OptimizedBuffer,
    state: &DemoState,
    top: u32,
    cols: u32,
    rows: u32,
) {
    let t = state.elapsed_ms * 0.0014;
    let cam = Vec3::new(0.0, 0.9, -4.3);
    let forward = Vec3::new(0.0, -0.1, 0.0).sub(cam).normalized();
    let right = Vec3::new(0.0, 1.0, 0.0).cross(forward).normalized();
    let up = forward.cross(right).normalized();

    let (sky_top, sky_bot, sphere_base) = match state.palette {
        Palette::LightPaper => (
            Vec3::new(0.55, 0.72, 0.85),
            Vec3::new(0.88, 0.86, 0.80),
            Vec3::new(0.22, 0.62, 0.58),
        ),
        Palette::Synthwave => (
            Vec3::new(0.08, 0.03, 0.22),
            Vec3::new(0.32, 0.08, 0.34),
            Vec3::new(0.28, 0.78, 0.92),
        ),
        _ => (
            Vec3::new(0.04, 0.08, 0.14),
            Vec3::new(0.11, 0.14, 0.18),
            Vec3::new(0.26, 0.68, 0.64),
        ),
    };

    let lights = [
        Light {
            pos: Vec3::new(state.light_x, state.light_y, state.light_z),
            color: Vec3::new(0.30, 0.76, 1.0),
            intensity: 9.2,
        },
        Light {
            pos: Vec3::new(
                3.0 * t.cos(),
                2.2 + 0.7 * (0.7 * t).sin(),
                3.0 * t.sin() - 0.3,
            ),
            color: Vec3::new(1.0, 0.74, 0.32),
            intensity: 7.4,
        },
    ];

    let pixel_h = rows.saturating_mul(2).max(2);
    let aspect = f64::from(cols) / f64::from(pixel_h);
    let fov = 0.68;

    for row in 0..rows {
        let py_top = f64::from(row * 2);
        let py_bot = f64::from(row * 2 + 1);
        let ny_top = (1.0 - 2.0 * (py_top + 0.5) / f64::from(pixel_h)) * fov;
        let ny_bot = (1.0 - 2.0 * (py_bot + 0.5) / f64::from(pixel_h)) * fov;

        for col in 0..cols {
            let nx = (2.0 * (f64::from(col) + 0.5) / f64::from(cols) - 1.0) * aspect * fov;
            let dir_top = forward
                .add(right.scale(nx))
                .add(up.scale(ny_top))
                .normalized();
            let dir_bot = forward
                .add(right.scale(nx))
                .add(up.scale(ny_bot))
                .normalized();
            let top_c = trace_pixel(cam, dir_top, &lights, sky_top, sky_bot, sphere_base);
            let bot_c = trace_pixel(cam, dir_bot, &lights, sky_top, sky_bot, sphere_base);
            buffer.set(
                col,
                top + row,
                Cell::new('▀', Style::fg(top_c).with_bg(bot_c)),
            );
        }
    }

    let c = state.palette.colors();
    let badge = format!(
        " 3D Phong Half-Block ({}x{} px) | Key Light ({:+.1}, {:+.1}, {:+.1}) ",
        cols,
        rows * 2,
        state.light_x,
        state.light_y,
        state.light_z,
    );
    let badge_clip: String = badge
        .chars()
        .take(cols.saturating_sub(2) as usize)
        .collect();
    buffer.draw_text(
        1,
        top,
        &badge_clip,
        Style::fg(c.text).with_bg(Rgba::from_rgba_u8(16, 15, 15, 210)),
    );
}

// ============================================================================
// Scene 2: Multi-Layer SurfaceStack Alpha Compositor
// ============================================================================

fn draw_compositor_scene(
    buffer: &mut OptimizedBuffer,
    state: &DemoState,
    top: u32,
    cols: u32,
    rows: u32,
) {
    let w = u16::try_from(cols).unwrap_or(u16::MAX);
    let h = u16::try_from(rows).unwrap_or(u16::MAX);
    let mut base = CellLayer::new(w, h);
    let t = state.elapsed_ms * 0.002;
    let c = state.palette.colors();

    // Animated wave interference backdrop on base layer.
    for y in 0..h {
        for x in 0..w {
            let fx = f64::from(x) * 0.16;
            let fy = f64::from(y) * 0.34;
            let wave = (fx + t).sin() + (fy - t * 0.8).cos() + ((fx + fy) * 0.6 + t * 0.5).sin();
            let norm = ((wave + 3.0) / 6.0).clamp(0.0, 1.0);
            let bg = Rgba::from_rgb_u8(
                (16.0 + norm * 38.0) as u8,
                (22.0 + norm * 68.0) as u8,
                (30.0 + (1.0 - norm) * 74.0) as u8,
            );
            let ch = match ((norm * 5.0) as u8).min(4) {
                0 => ' ',
                1 => '·',
                2 => '░',
                3 => '▒',
                _ => '▓',
            };
            let fg = Rgba::from_rgb_u8(
                (58.0 + norm * 90.0) as u8,
                (140.0 + norm * 80.0) as u8,
                (150.0 + (1.0 - norm) * 70.0) as u8,
            );
            base.set_cell(x, y, Cell::new(ch, Style::fg(fg).with_bg(bg)));
        }
    }

    let mut stack = SurfaceStack::new(base);

    // Translucent teal glass panel (Alpha blend).
    let mut panel1 = CellLayer::new(w, h);
    panel1.set_blend_mode(BlendMode::Alpha);
    panel1.set_opacity(0.84);
    let pw = (cols / 2).clamp(16, 44).min(cols.saturating_sub(2).max(1));
    let ph = (rows / 2).clamp(6, 13).min(rows.saturating_sub(1).max(1));
    let max_px = cols.saturating_sub(pw) as i32;
    let max_py = rows.saturating_sub(ph) as i32;
    let px = ((cols.saturating_sub(pw) / 2) as i32 + state.panel_dx - 6).clamp(0, max_px) as u32;
    let py = ((rows.saturating_sub(ph) / 2) as i32 + state.panel_dy - 2).clamp(0, max_py) as u32;
    paint_glass_card(
        &mut panel1,
        px,
        py,
        pw,
        ph,
        Rgba::from_rgba_u8(20, 44, 48, 215),
        c.accent,
        c.text,
        " SurfaceStack Layer 1 (Alpha 0.84) ",
        &[
            "Porter-Duff over blending",
            "Per-layer opacity & scissor",
            "Use WASD / arrows / mouse",
        ],
    );
    stack.set_diorama_layer(panel1);

    // Second overlapping amber/indigo glass overlay.
    let mut panel2 = CellLayer::new(w, h);
    panel2.set_blend_mode(BlendMode::Alpha);
    panel2.set_opacity(0.78);
    let p2x = px.saturating_add(12).min(cols.saturating_sub(pw));
    let p2y = py.saturating_add(3).min(rows.saturating_sub(ph));
    paint_glass_card(
        &mut panel2,
        p2x,
        p2y,
        pw,
        ph,
        Rgba::from_rgba_u8(46, 34, 18, 205),
        c.warm,
        c.text,
        " Overlay Layer 2 (Alpha 0.78) ",
        &[
            "Compositor blends overlap live",
            "Zero DOM overlays: pure cells",
            "Encoded by AnsiWriter -> xterm",
        ],
    );
    stack.push_overlay_layer(panel2);

    let mut stage = OptimizedBuffer::new(cols, rows);
    stack.composite_to_buffer(&mut stage);
    for y in 0..rows {
        for x in 0..cols {
            if let Some(&cell) = stage.get(x, y) {
                buffer.set(x, top + y, cell);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_glass_card(
    layer: &mut CellLayer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    bg: Rgba,
    border_fg: Rgba,
    text_fg: Rgba,
    title: &str,
    lines: &[&str],
) {
    let mut tmp = OptimizedBuffer::new(w, h);
    tmp.fill_rect(0, 0, w, h, bg);
    tmp.draw_box(
        0,
        0,
        w,
        h,
        BoxStyle::rounded(Style::fg(border_fg).with_bg(bg)),
    );
    let title_clip: String = title.chars().take(w.saturating_sub(4) as usize).collect();
    tmp.draw_text(
        2,
        0,
        &title_clip,
        Style::fg(border_fg)
            .with_bg(bg)
            .with_attributes(TextAttributes::BOLD),
    );
    for (idx, line) in lines.iter().enumerate() {
        let ly = 2 + idx as u32;
        if ly + 1 >= h {
            break;
        }
        let clipped: String = line.chars().take(w.saturating_sub(4) as usize).collect();
        tmp.draw_text(2, ly, &clipped, Style::fg(text_fg).with_bg(bg));
    }

    for row in 0..h {
        for col in 0..w {
            if let Some(&cell) = tmp.get(col, row)
                && let (Ok(lx), Ok(ly)) = (u16::try_from(x + col), u16::try_from(y + row))
            {
                layer.set_cell(lx, ly, cell);
            }
        }
    }
}

// ============================================================================
// Scene 3: Live Markdown & Syntax-Highlighted Code Workbench
// ============================================================================

const SAMPLE_MARKDOWN: &str = r"# CellBlit — Live Markdown Renderer

> **Renderer first, framework second.** Every character, color, border,
> and syntax token below is rendered inside WebAssembly by `MarkdownRenderer`
> and emitted as minimal ANSI diffs into a vendored `xterm.js` terminal.

## Core Pipeline

| Stage | Module | Role |
| --- | --- | --- |
| 1. Draw | `OptimizedBuffer` | Cell grid, box drawing, half-block graphics |
| 2. Composite | `SurfaceStack` | Porter-Duff alpha layers and scissor clips |
| 3. Diff | `BufferDiff` | Detects changed cells per frame |
| 4. Encode | `AnsiWriter` | Delta SGR colors, cursor planning, sync output |

## Highlighted Rust Code (`Theme::dark_ink` / `Theme::light_paper`)

```rust
use cellblit::{AnsiWriter, BufferDiff, OptimizedBuffer, Rgba, Style};

pub fn present_diff(front: &OptimizedBuffer, back: &OptimizedBuffer) -> Vec<u8> {
    let diff = BufferDiff::compute(front, back).unwrap_or_else(|_| BufferDiff::with_capacity(0));
    let mut out = Vec::new();
    let mut writer = AnsiWriter::new(&mut out);
    for &(x, y) in &diff.changed_cells {
        if let Some(cell) = back.get(x, y) {
            writer.write_cell_at(y, x, cell);
        }
    }
    let _ = writer.flush();
    out
}
```

## Verified Capabilities

- [x] Double-buffered cell diffing with zero steady-state allocations
- [x] Unicode 17 grapheme clustering, CJK width, and bidi ordering
- [x] Streaming CommonMark + GFM tables, quote bars, and syntax fences
- [x] Zero-CDN offline WebAssembly playback over vendored xterm.js

Use **Up/Down**, **j/k**, or the **mouse wheel** to scroll this document, and press **t** to toggle themes live.
";

fn draw_markdown_scene(
    buffer: &mut OptimizedBuffer,
    state: &DemoState,
    top: u32,
    cols: u32,
    rows: u32,
) {
    let mut md_style = match state.palette {
        Palette::LightPaper => MarkdownStyle::light_paper(),
        _ => MarkdownStyle::dark_ink(),
    };
    md_style.margin = 2;
    let c = state.palette.colors();
    md_style.background = c.bg;

    let options = MarkdownOptions {
        block_spacing: true,
        upstream_block_layout: true,
        table_outer_border: true,
        table_cell_padding: true,
        quote_bar: true,
        wrap_code_blocks: true,
        task_list_glyphs: true,
        ..MarkdownOptions::default()
    };

    let mut scratch = OptimizedBuffer::new(cols, 120);
    scratch.clear(c.bg);
    let mut renderer =
        MarkdownRenderer::with_options(md_style, options).with_code_block_panel(true);
    let total_rows = renderer.render_to(&mut scratch, 0, 1, SAMPLE_MARKDOWN);
    let max_scroll = total_rows.saturating_sub(rows);
    let scroll = state.markdown_scroll.min(max_scroll);

    for y in 0..rows {
        let src_y = scroll.saturating_add(y);
        for x in 0..cols {
            if let Some(&cell) = scratch.get(x, src_y) {
                buffer.set(x, top + y, cell);
            }
        }
    }
}

// ============================================================================
// Scene 4: Renderer Telemetry & Animated Waveform / Spectrum (`demo_wow` style)
// ============================================================================

fn draw_telemetry_scene(
    buffer: &mut OptimizedBuffer,
    state: &DemoState,
    top: u32,
    cols: u32,
    rows: u32,
) {
    let c = state.palette.colors();
    let t = state.elapsed_ms * 0.003 * state.wave_speed;

    let header = " Renderer Telemetry & Harmonic Waveform — Live BufferDiff Inspector ";
    let hdr_clip: String = header
        .chars()
        .take(cols.saturating_sub(2) as usize)
        .collect();
    buffer.draw_text(
        1,
        top,
        &hdr_clip,
        Style::fg(c.accent)
            .with_bg(c.bg)
            .with_attributes(TextAttributes::BOLD),
    );

    // Row top+2: moving pulse band + beacon.
    if rows >= 4 && cols >= 10 {
        let track_w = cols.saturating_sub(4);
        let beacon = ((t.sin() * 0.5 + 0.5) * f64::from(track_w.saturating_sub(1))) as u32;
        for i in 0..track_w {
            let dist = i.abs_diff(beacon);
            let intensity = (1.0 - (f64::from(dist) / 14.0).min(1.0)).powf(1.8);
            let ch = if dist == 0 {
                '◆'
            } else if intensity > 0.45 {
                '━'
            } else {
                '─'
            };
            let fg = if dist == 0 {
                c.warm
            } else if intensity > 0.2 {
                c.accent
            } else {
                c.border
            };
            buffer.set(2 + i, top + 2, Cell::new(ch, Style::fg(fg).with_bg(c.bg)));
        }
    }

    // Harmonic equalizer bars in the center region.
    let bar_top = top + 4;
    let bar_bottom = top + rows.saturating_sub(4);
    if bar_bottom > bar_top + 2 && cols >= 16 {
        let chart_h = bar_bottom - bar_top;
        let inner_w = cols.saturating_sub(4);
        let bar_count = (inner_w / 3).clamp(4, 36);
        let start_x = 2 + (inner_w.saturating_sub(bar_count * 3)) / 2;

        for idx in 0..bar_count {
            let phase = f64::from(idx) * 0.42;
            let amp = (((phase + t).sin() * 0.5 + 0.5) * 0.65
                + ((phase * 1.9 - t * 1.4).cos() * 0.5 + 0.5) * 0.35)
                * state.wave_gain;
            let frac = amp.clamp(0.08, 1.0);
            let filled = (frac * f64::from(chart_h)).round() as u32;
            let bx = start_x + idx * 3;
            for step in 0..chart_h {
                let y = bar_bottom - 1 - step;
                if step < filled {
                    let ratio = f64::from(step) / f64::from(chart_h.max(1));
                    let color = if ratio > 0.78 {
                        c.warm
                    } else if ratio > 0.42 {
                        c.secondary
                    } else {
                        c.accent
                    };
                    let cell = Cell::new('█', Style::fg(color).with_bg(c.bg));
                    buffer.set(bx, y, cell);
                    buffer.set(bx + 1, y, cell);
                } else {
                    let dot = Cell::new('·', Style::fg(c.border).with_bg(c.bg));
                    buffer.set(bx, y, dot);
                    buffer.set(bx + 1, y, dot);
                }
            }
        }
    }

    // Truecolor spectrum gradient strip at bottom of scene.
    if rows >= 6 && cols >= 8 {
        let strip_y = top + rows - 2;
        let strip_w = cols.saturating_sub(4);
        for i in 0..strip_w {
            let hue = ((f64::from(i) / f64::from(strip_w.max(1))) * 360.0 + t * 24.0) % 360.0;
            let top_rgb = hsv_to_rgba(hue, 0.78, 0.92);
            let bot_rgb = hsv_to_rgba((hue + 28.0) % 360.0, 0.85, 0.55);
            buffer.set(
                2 + i,
                strip_y,
                Cell::new('▀', Style::fg(top_rgb).with_bg(bot_rgb)),
            );
        }
    }
}

fn hsv_to_rgba(h: f64, s: f64, v: f64) -> Rgba {
    let c = v * s;
    let x = c * (1.0 - (((h / 60.0) % 2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h as u32) / 60 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Rgba::from_rgb_u8(
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
    )
}
