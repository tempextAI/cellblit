//! Demo 43: Shader Cube Demo — Wireframe 3D Rotating Cube
//!
//! Projects a rotating 3D wireframe cube onto 2D terminal space using
//! perspective projection and box-drawing characters for edges.
//!
//! Run with: cargo run --example `43_shader_cube`

#![allow(clippy::cast_possible_truncation)]

use cellblit as opentui;
use opentui::{OptimizedBuffer, Rgba, Style};

struct Vec3 {
    x: f64,
    y: f64,
    z: f64,
}

fn rotate_y(v: &Vec3, angle: f64) -> Vec3 {
    let c = angle.cos();
    let s = angle.sin();
    Vec3 {
        x: v.x.mul_add(c, v.z * s),
        y: v.y,
        z: (-v.x).mul_add(s, v.z * c),
    }
}

fn rotate_x(v: &Vec3, angle: f64) -> Vec3 {
    let c = angle.cos();
    let s = angle.sin();
    Vec3 {
        x: v.x,
        y: v.y.mul_add(c, -(v.z * s)),
        z: v.y.mul_add(s, v.z * c),
    }
}

fn project(v: &Vec3, w: f64, h: f64) -> (u32, u32) {
    let scale = 12.0;
    let d = 3.5;
    let px = (v.x * scale / (v.z + d) + w / 2.0) as u32;
    let py = ((-v.y * scale / (v.z + d)) + h / 2.0) as u32;
    (px.min(w as u32 - 1), py.min(h as u32 - 1))
}

fn draw_line(buffer: &mut OptimizedBuffer, x1: u32, y1: u32, x2: u32, y2: u32, style: Style) {
    let dx = (x2 as i32 - x1 as i32).abs();
    let dy = -(y2 as i32 - y1 as i32).abs();
    let sx = if x1 < x2 { 1i32 } else { -1 };
    let sy = if y1 < y2 { 1i32 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x1 as i32, y1 as i32);

    loop {
        let ch = if (x + y) % 2 == 0 { "·" } else { ":" };
        buffer.draw_text(x as u32, y as u32, ch, style);
        if x == x2 as i32 && y == y2 as i32 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

fn main() {
    println!("Demo 43: Shader Cube — Wireframe 3D");
    println!("====================================");
    println!();

    let w = 50u32;
    let h = 20u32;
    let style = Style::fg(Rgba::from_rgb_hex(0x4ECDC4));

    let vertices = [
        Vec3 {
            x: -1.0,
            y: -1.0,
            z: -1.0,
        },
        Vec3 {
            x: 1.0,
            y: -1.0,
            z: -1.0,
        },
        Vec3 {
            x: 1.0,
            y: 1.0,
            z: -1.0,
        },
        Vec3 {
            x: -1.0,
            y: 1.0,
            z: -1.0,
        },
        Vec3 {
            x: -1.0,
            y: -1.0,
            z: 1.0,
        },
        Vec3 {
            x: 1.0,
            y: -1.0,
            z: 1.0,
        },
        Vec3 {
            x: 1.0,
            y: 1.0,
            z: 1.0,
        },
        Vec3 {
            x: -1.0,
            y: 1.0,
            z: 1.0,
        },
    ];
    let edges = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];

    for frame in 0..4 {
        let angle = f64::from(frame) * 0.4;
        println!("--- Frame {frame} ---");

        let mut buffer = OptimizedBuffer::new(w, h);
        buffer.clear(Rgba::from_rgb_hex(0x0D1117));

        let projected: Vec<(u32, u32)> = vertices
            .iter()
            .map(|v| rotate_x(&rotate_y(v, angle), angle * 0.7))
            .map(|v| project(&v, f64::from(w), f64::from(h)))
            .collect();

        for (a, b) in edges {
            draw_line(
                &mut buffer,
                projected[a].0,
                projected[a].1,
                projected[b].0,
                projected[b].1,
                style,
            );
        }

        for y in 0..h {
            let line: String = (0..w)
                .filter_map(|col| buffer.get(col, y).and_then(|c| c.content.as_char()))
                .collect();
            println!("{line}");
        }
        println!();
    }

    println!("Demo 43 complete. Rotating wireframe cube rendered.");
}
