//! `SurfaceStack` compositing benchmarks.

use criterion::{Criterion, criterion_group, criterion_main};
use cellblit as opentui;
use opentui::Cell;
use opentui::Rgba;
use opentui::style::Style;
use opentui::surface::{BlendMode, CellLayer, ScissorRect, SurfaceStack};
use std::hint::black_box;

fn composite_base_only(c: &mut Criterion) {
    let mut base = CellLayer::new(80, 24);
    for y in 0..24u16 {
        for x in 0..80u16 {
            base.set_cell(x, y, Cell::new('X', Style::fg(Rgba::WHITE)));
        }
    }
    let stack = SurfaceStack::new(base);

    c.bench_function("surface_composite_base_only_80x24", |b| {
        b.iter(|| black_box(stack.composite()));
    });

    let mut base_large = CellLayer::new(200, 50);
    for y in 0..50u16 {
        for x in 0..200u16 {
            base_large.set_cell(x, y, Cell::new('X', Style::fg(Rgba::WHITE)));
        }
    }
    let stack_large = SurfaceStack::new(base_large);

    c.bench_function("surface_composite_base_only_200x50", |b| {
        b.iter(|| black_box(stack_large.composite()));
    });
}

fn composite_with_overlay(c: &mut Criterion) {
    let mut base = CellLayer::new(80, 24);
    for y in 0..24u16 {
        for x in 0..80u16 {
            base.set_cell(x, y, Cell::new('X', Style::fg(Rgba::WHITE)));
        }
    }

    let mut overlay = CellLayer::new(80, 24)
        .with_blend_mode(BlendMode::Alpha)
        .with_opacity(0.5);
    for y in 10..20u16 {
        for x in 20..60u16 {
            overlay.set_cell(x, y, Cell::new('O', Style::fg(Rgba::BLUE.with_alpha(0.5))));
        }
    }

    let mut stack = SurfaceStack::new(base);
    stack.push_overlay_layer(overlay);

    c.bench_function("surface_composite_one_overlay_80x24", |b| {
        b.iter(|| black_box(stack.composite()));
    });
}

fn composite_three_layers(c: &mut Criterion) {
    let mut base = CellLayer::new(80, 24);
    for y in 0..24u16 {
        for x in 0..80u16 {
            base.set_cell(x, y, Cell::new('X', Style::fg(Rgba::WHITE)));
        }
    }

    let mut diorama = CellLayer::new(80, 24)
        .with_blend_mode(BlendMode::Alpha)
        .with_opacity(0.68)
        .with_scissor(Some(ScissorRect::new(20, 8, 40, 8)));
    for y in 8..16u16 {
        for x in 20..60u16 {
            diorama.set_cell(x, y, Cell::new('D', Style::fg(Rgba::GREEN.with_alpha(0.5))));
        }
    }

    let mut hud = CellLayer::new(80, 24)
        .with_blend_mode(BlendMode::Add)
        .with_opacity(0.55);
    hud.set_cell(60, 1, Cell::new('H', Style::fg(Rgba::rgb(1.0, 0.88, 0.3))));

    let mut stack = SurfaceStack::new(base);
    stack.set_diorama_layer(diorama);
    stack.push_overlay_layer(hud);

    c.bench_function("surface_composite_three_layers_80x24", |b| {
        b.iter(|| black_box(stack.composite()));
    });
}

criterion_group!(
    benches,
    composite_base_only,
    composite_with_overlay,
    composite_three_layers
);
criterion_main!(benches);
