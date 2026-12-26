//! CPU shader primitives for portable terminal effects.
//!
//! Shaders are stateless: every pixel is derived from explicit uniforms such as
//! time, resolution, and cursor-change timestamps. This mirrors Ghostty-style
//! custom shader semantics while remaining portable to terminals that only
//! support ANSI cell output.

use crate::buffer::OptimizedBuffer;
use crate::cell::Cell;
use crate::color::Rgba;
use crate::style::Style;

const PI: f32 = std::f32::consts::PI;

/// Two-dimensional vector used by CPU shader math.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShaderVec2 {
    /// Horizontal component.
    pub x: f32,
    /// Vertical component.
    pub y: f32,
}

impl ShaderVec2 {
    /// Create a vector from components.
    #[must_use]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Euclidean vector length.
    #[must_use]
    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }

    /// Unit vector in the same direction, or zero for near-zero input.
    #[must_use]
    pub fn normalized(self) -> Self {
        let len = self.length();
        if len <= f32::EPSILON {
            return Self::new(0.0, 0.0);
        }
        Self::new(self.x / len, self.y / len)
    }

    /// Dot product.
    #[must_use]
    pub fn dot(self, other: Self) -> f32 {
        self.x.mul_add(other.x, self.y * other.y)
    }
}

/// Uniforms supplied to a stateless CPU shader for each frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaderUniforms {
    /// Monotonic time in seconds.
    pub time: f32,
    /// Pixel-space output resolution.
    pub resolution: ShaderVec2,
    /// Current cursor origin in pixel coordinates.
    pub cursor: ShaderVec2,
    /// Previous cursor origin in pixel coordinates.
    pub previous_cursor: ShaderVec2,
    /// Pixel-space cursor cell size.
    pub cursor_cell: ShaderVec2,
    /// Timestamp of the most recent cursor movement/change.
    pub cursor_changed_at: f32,
}

impl ShaderUniforms {
    /// Build uniforms for a terminal cell viewport. Pixel height is doubled
    /// because half-block rendering maps two vertical pixels into one cell.
    #[must_use]
    pub fn for_cells(width: u32, height: u32, time: f32) -> Self {
        Self {
            time,
            resolution: ShaderVec2::new(width.max(1) as f32, height.max(1) as f32 * 2.0),
            cursor: ShaderVec2::new(width.max(1) as f32 * 0.5, height.max(1) as f32),
            previous_cursor: ShaderVec2::new(width.max(1) as f32 * 0.5, height.max(1) as f32),
            cursor_cell: ShaderVec2::new(1.0, 2.0),
            cursor_changed_at: time,
        }
    }
}

/// Stateless CPU shader.
pub trait CpuShader {
    /// Return the color for a single pixel coordinate.
    fn shade(&self, x: u32, y: u32, uniforms: &ShaderUniforms) -> Rgba;
}

/// Renders CPU shader pixels into terminal cells using upper half-block glyphs.
pub struct HalfBlockShaderRenderer;

impl HalfBlockShaderRenderer {
    /// Render a shader into `buffer` at cell position `(x, y)` and cell size
    /// `width` x `height`.
    pub fn render<S: CpuShader>(
        buffer: &mut OptimizedBuffer,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        shader: &S,
        uniforms: &ShaderUniforms,
    ) {
        for cy in 0..height {
            let Some(dest_y) = y.checked_add(cy) else {
                break;
            };
            if dest_y >= buffer.height() {
                break;
            }
            for cx in 0..width {
                let Some(dest_x) = x.checked_add(cx) else {
                    break;
                };
                if dest_x >= buffer.width() {
                    break;
                }
                let px = cx;
                let py = cy.saturating_mul(2);
                let top = shader.shade(px, py, uniforms);
                let bottom = shader.shade(px, py.saturating_add(1), uniforms);
                let style = Style::builder().fg(top).bg(bottom).build();
                buffer.set(dest_x, dest_y, Cell::new('▀', style));
            }
        }
    }
}

/// Tunable stateless water-ripple shader.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WaterRippleShader {
    /// Seconds before cursor ripple fully calms.
    pub ripple_life: f32,
    /// Cursor ripple height amplitude.
    pub pebble_amp: f32,
    /// Spatial wave number; higher values produce tighter rings.
    pub wave_number: f32,
    /// Temporal wave frequency.
    pub omega: f32,
    /// Disturbance front speed in UV units per second.
    pub front_speed: f32,
    /// Soft causal-front width.
    pub front_width: f32,
    /// Radial falloff scale.
    pub falloff_scale: f32,
    /// Temporal decay rate.
    pub decay_rate: f32,
    /// Ambient wave strength.
    pub ambient_strength: f32,
    /// Refraction displacement strength.
    pub refraction: f32,
    /// Always-on water tint amount.
    pub baseline_tint: f32,
    /// Directional sheen gain.
    pub sheen_gain: f32,
    /// Vignette strength.
    pub vignette: f32,
}

impl Default for WaterRippleShader {
    fn default() -> Self {
        Self {
            ripple_life: 1.8,
            pebble_amp: 1.6,
            wave_number: 33.0,
            omega: 22.0,
            front_speed: 0.67,
            front_width: 0.08,
            falloff_scale: 6.0,
            decay_rate: 1.35,
            ambient_strength: 0.18,
            refraction: 0.030,
            baseline_tint: 0.22,
            sheen_gain: 4.0,
            vignette: 0.22,
        }
    }
}

impl CpuShader for WaterRippleShader {
    fn shade(&self, x: u32, y: u32, uniforms: &ShaderUniforms) -> Rgba {
        let res = safe_resolution(uniforms.resolution);
        let uv = ShaderVec2::new(x as f32 / res.x, y as f32 / res.y);
        let center = ShaderVec2::new(
            (uniforms.cursor.x + uniforms.cursor_cell.x * 0.5) / res.x,
            (uniforms.cursor.y + uniforms.cursor_cell.y * 0.5) / res.y,
        );
        let age = (uniforms.time - uniforms.cursor_changed_at).max(0.0);
        let aspect = res.x / res.y;
        let step_gain = typing_step_gain(uniforms);
        let eps = ShaderVec2::new(1.0 / res.x, 1.0 / res.y);

        let h = self.height_field(uv, center, aspect, age, step_gain, uniforms.time);
        let hx = self.height_field(
            ShaderVec2::new(uv.x + eps.x, uv.y),
            center,
            aspect,
            age,
            step_gain,
            uniforms.time,
        );
        let hy = self.height_field(
            ShaderVec2::new(uv.x, uv.y + eps.y),
            center,
            aspect,
            age,
            step_gain,
            uniforms.time,
        );
        let tilt = ShaderVec2::new(h - hx, h - hy);
        let refracted_uv = ShaderVec2::new(
            (uv.x + tilt.x * self.refraction).clamp(0.0, 1.0),
            (uv.y + tilt.y * self.refraction).clamp(0.0, 1.0),
        );

        let mut color = sample_terminal_texture(refracted_uv, uniforms.time);
        color = mix_color(
            color,
            multiply_rgb(color, 0.55, 0.92, 1.10),
            self.baseline_tint,
        );

        let light_dir = ShaderVec2::new(0.4, 0.7).normalized();
        let slope_mag = tilt.length();
        let align = tilt.normalized().dot(light_dir).clamp(0.0, 1.0);
        let sheen = align * slope_mag * self.sheen_gain;
        color.r = (color.r + 0.38 * sheen).clamp(0.0, 1.0);
        color.g = (color.g + 0.58 * sheen).clamp(0.0, 1.0);
        color.b = (color.b + 0.70 * sheen).clamp(0.0, 1.0);

        if self.vignette > 0.0 {
            let vig = smoothstep(0.0, 0.30, uv.y) * smoothstep(1.0, 0.70, uv.y);
            let edge = mix_scalar(0.90, 1.03, vig);
            let factor = mix_scalar(1.0, edge, self.vignette);
            color.r *= factor;
            color.g *= factor;
            color.b *= factor;
        }

        color
    }
}

impl WaterRippleShader {
    fn height_field(
        self,
        uv: ShaderVec2,
        center: ShaderVec2,
        aspect: f32,
        age: f32,
        step_gain: f32,
        time: f32,
    ) -> f32 {
        self.ambient_strength * ambient_height(uv, time)
            + self.pebble_amp * self.pebble_height(uv, center, aspect, age, step_gain)
    }

    fn pebble_height(
        self,
        uv: ShaderVec2,
        center: ShaderVec2,
        aspect: f32,
        age: f32,
        step_gain: f32,
    ) -> f32 {
        if age >= self.ripple_life {
            return 0.0;
        }

        let d = ShaderVec2::new((uv.x - center.x) * aspect, uv.y - center.y);
        let r = d.length();
        let wave = (r * self.wave_number - age * self.omega).sin();
        let falloff = 1.0 / (1.0 + r * self.falloff_scale);
        let decay = (-age * self.decay_rate).exp();
        let life_t = age / self.ripple_life;
        let life_fade = (1.0 - life_t).max(0.0).powf(0.8);
        let front = self.front_speed * age;
        let causal = 1.0 - smoothstep(front - self.front_width, front + self.front_width, r);

        wave * falloff * decay * life_fade * causal * step_gain
    }
}

fn safe_resolution(resolution: ShaderVec2) -> ShaderVec2 {
    ShaderVec2::new(resolution.x.max(1.0), resolution.y.max(1.0))
}

fn ambient_height(uv: ShaderVec2, time: f32) -> f32 {
    let h1 = (uv.x * 3.1 + uv.y * 2.3 + time * 0.30).sin();
    let h2 = (uv.x * 2.7 - uv.y * 3.7 + time * 0.23 + 1.7).sin();
    let h3 = ((uv.x + uv.y) * 4.1 - time * 0.19 + 0.9).sin();
    (h1 + h2 + h3) / 3.0
}

fn typing_step_gain(uniforms: &ShaderUniforms) -> f32 {
    let cell = uniforms.cursor_cell.x.max(1.0);
    let dx = uniforms.cursor.x - uniforms.previous_cursor.x;
    let dy = uniforms.cursor.y - uniforms.previous_cursor.y;
    let cells = ShaderVec2::new(dx, dy).length() / cell;
    let is_typing_step = smoothstep(0.5, 1.5, cells) * (1.0 - smoothstep(1.5, 6.0, cells));
    mix_scalar(0.35, 1.0, is_typing_step)
}

fn sample_terminal_texture(uv: ShaderVec2, time: f32) -> Rgba {
    let scanline = if ((uv.y * 48.0).floor() as i32).rem_euclid(2) == 0 {
        0.055
    } else {
        0.0
    };
    let cursor_glow = (1.0 - (uv.x - 0.68).hypot(uv.y - 0.42) * 3.0).clamp(0.0, 1.0);
    let code_rhythm = ((uv.x * 36.0 + (uv.y * 11.0).floor() * PI).sin() * 0.5 + 0.5) * 0.08;
    let pulse = (time * 0.8).sin() * 0.015;
    Rgba::rgb(
        (0.03 + code_rhythm + cursor_glow * 0.08 + pulse).clamp(0.0, 1.0),
        (0.09 + scanline + cursor_glow * 0.18).clamp(0.0, 1.0),
        (0.13 + code_rhythm * 0.7 + cursor_glow * 0.24).clamp(0.0, 1.0),
    )
}

fn multiply_rgb(color: Rgba, r: f32, g: f32, b: f32) -> Rgba {
    Rgba::new(
        (color.r * r).clamp(0.0, 1.0),
        (color.g * g).clamp(0.0, 1.0),
        (color.b * b).clamp(0.0, 1.0),
        color.a,
    )
}

fn mix_color(a: Rgba, b: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba::new(
        mix_scalar(a.r, b.r, t),
        mix_scalar(a.g, b.g, t),
        mix_scalar(a.b, b.b, t),
        mix_scalar(a.a, b.a, t),
    )
}

fn mix_scalar(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() <= f32::EPSILON {
        return if x < edge0 { 0.0 } else { 1.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cell::CellContent;

    #[test]
    fn water_ripple_changes_after_cursor_event() {
        let shader = WaterRippleShader::default();
        let fresh = ShaderUniforms {
            time: 1.05,
            resolution: ShaderVec2::new(80.0, 48.0),
            cursor: ShaderVec2::new(40.0, 24.0),
            previous_cursor: ShaderVec2::new(39.0, 24.0),
            cursor_cell: ShaderVec2::new(1.0, 2.0),
            cursor_changed_at: 1.0,
        };
        let calm = ShaderUniforms { time: 4.0, ..fresh };

        assert_ne!(shader.shade(41, 24, &fresh), shader.shade(41, 24, &calm));
    }

    struct TwoToneShader;

    impl CpuShader for TwoToneShader {
        fn shade(&self, _x: u32, y: u32, _uniforms: &ShaderUniforms) -> Rgba {
            if y.is_multiple_of(2) {
                Rgba::RED
            } else {
                Rgba::BLUE
            }
        }
    }

    #[test]
    fn half_block_renderer_maps_two_shader_pixels_to_one_cell() {
        let shader = WaterRippleShader::default();
        let uniforms = ShaderUniforms::for_cells(12, 6, 0.5);
        let mut buffer = OptimizedBuffer::new(12, 6);

        HalfBlockShaderRenderer::render(&mut buffer, 0, 0, 12, 6, &shader, &uniforms);

        assert_eq!(
            buffer.get(0, 0).map(|cell| cell.content),
            Some(CellContent::Char('▀'))
        );
        assert!(buffer.get(0, 0).is_some_and(|cell| cell.fg != cell.bg));
    }

    #[test]
    fn half_block_renderer_clips_near_u32_max_without_wrapping() -> Result<(), &'static str> {
        let shader = TwoToneShader;
        let uniforms = ShaderUniforms::for_cells(4, 4, 0.0);
        let blank = Cell::clear(Rgba::TRANSPARENT);

        let mut clipped = OptimizedBuffer::new(4, 4);
        for (x, y) in [
            (u32::MAX, 0),
            (u32::MAX - 1, 0),
            (0, u32::MAX),
            (0, u32::MAX - 1),
            (u32::MAX, u32::MAX),
            (u32::MAX - 1, u32::MAX - 1),
        ] {
            HalfBlockShaderRenderer::render(&mut clipped, x, y, 4, 4, &shader, &uniforms);
        }
        for row in 0..clipped.height() {
            for col in 0..clipped.width() {
                let cell = clipped.get(col, row).ok_or("missing clipped shader cell")?;
                assert_eq!(cell, &blank);
            }
        }

        // Negative control: an in-bounds render writes half-blocks with the shader colors.
        let mut visible = OptimizedBuffer::new(4, 4);
        HalfBlockShaderRenderer::render(&mut visible, 1, 1, 2, 2, &shader, &uniforms);
        for row in 1..=2 {
            for col in 1..=2 {
                let cell = visible.get(col, row).ok_or("missing visible shader cell")?;
                assert_eq!(cell.content, CellContent::Char('▀'));
                assert_eq!(cell.fg, Rgba::RED);
                assert_eq!(cell.bg, Rgba::BLUE);
            }
        }
        assert_eq!(
            visible.get(0, 0).ok_or("missing origin shader cell")?,
            &blank
        );
        Ok(())
    }
}
