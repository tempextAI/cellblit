//! Markdown rendering benchmarks.

use criterion::{Criterion, criterion_group, criterion_main};
use cellblit as opentui;
use opentui::OptimizedBuffer;
use opentui::markdown::{MarkdownStyle, render_markdown_to_buffer};
use std::hint::black_box;

const SIMPLE_MD: &str =
    "# Hello\n\nThis is a simple paragraph with some text.\n\n- Item one\n- Item two\n- Item three";

const COMPLEX_MD: &str = "# Genesis Markdown Renderer\n\n**Bold text** and *italic text* and `inline code` all render.\n\n## Features\n\n- Double-buffered diff rendering\n- Alpha compositing with Porter-Duff blending\n- Multi-layer SurfaceStack\n- Syntax highlighting\n\n### Code Example\n\n```rust\nfn main() {\n    println!(\"Hello from Genesis!\");\n}\n```\n\n> Blockquote: Genesis outperforms on every front.\n\n---\n\n- [x] Core renderer\n- [x] Markdown module\n- [ ] Framework adapters";

fn render_simple(c: &mut Criterion) {
    let style = MarkdownStyle::default();

    c.bench_function("markdown_render_simple_80wide", |b| {
        b.iter(|| {
            let mut buffer = OptimizedBuffer::new(80, 24);
            render_markdown_to_buffer(&mut buffer, 0, 0, black_box(SIMPLE_MD), &style);
        });
    });
}

fn render_complex(c: &mut Criterion) {
    let style = MarkdownStyle::default();

    c.bench_function("markdown_render_complex_80wide", |b| {
        b.iter(|| {
            let mut buffer = OptimizedBuffer::new(80, 30);
            render_markdown_to_buffer(&mut buffer, 0, 0, black_box(COMPLEX_MD), &style);
        });
    });
}

fn render_wide(c: &mut Criterion) {
    let style = MarkdownStyle::default();

    c.bench_function("markdown_render_complex_120wide", |b| {
        b.iter(|| {
            let mut buffer = OptimizedBuffer::new(120, 30);
            render_markdown_to_buffer(&mut buffer, 0, 0, black_box(COMPLEX_MD), &style);
        });
    });
}

criterion_group!(benches, render_simple, render_complex, render_wide);
criterion_main!(benches);
