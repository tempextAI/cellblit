//! Byte-accurate throughput benchmarks across ASCII, UTF-8, CJK, and CSI-heavy
//! streams (`ghostty-gen`-style workload shapes, GH #26 and GH #30).
//!
//! Every benchmark processes every input or emitted byte without shortcuts:
//! - `ansi_emit_throughput`: full `Renderer::present` ANSI emission across
//!   ASCII, UTF-8, CJK, and CSI-heavy 80x24 frames.
//! - `input_parse_throughput`: `InputParser` byte-for-byte decoding.
//! - `kitty_encode_throughput`: `Encoder` Kitty `t=d` raw, `o=z` zlib (with
//!   `kitty-zlib`), and `t=f` file-medium APC framing.
//! - `vt_embed_throughput_1k_scrollback` (with `--features terminal-embed`):
//!   `TerminalRenderable` VT stream parsing with a 1,000-line scrollback limit
//!   matching the `libghostty-vt 1.0.1` comparison setup.

#![allow(clippy::semicolon_if_nothing_returned)]

use std::hint::black_box;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use cellblit::input::InputParser;
use cellblit::renderer::Renderer;
use cellblit::terminal::graphics::{
    CellPlacement, Encoder, ImageId, KittyMedium, KittyPayloadFormat, Protocol, Transport,
};
use cellblit::{Cell, OptimizedBuffer, Rgba, Style};

#[derive(Clone, Default)]
struct CountingWriter(Arc<AtomicUsize>);

impl CountingWriter {
    fn take(&self) -> usize {
        self.0.swap(0, Ordering::Relaxed)
    }
}

impl io::Write for CountingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.fetch_add(buf.len(), Ordering::Relaxed);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fill_ascii_buffer(buf: &mut OptimizedBuffer) {
    let (width, height) = buf.size();
    let style = Style::fg(Rgba::WHITE);
    for y in 0..height {
        for x in 0..width {
            let ch = char::from(b'!' + u8::try_from((x + y) % 90).unwrap_or(0));
            buf.set(x, y, Cell::new(ch, style));
        }
    }
}

fn fill_utf8_buffer(buf: &mut OptimizedBuffer) {
    const GLYPHS: [char; 8] = ['é', 'ñ', 'ü', 'Ω', 'π', '∑', '→', '✓'];
    let (width, height) = buf.size();
    let style = Style::fg(Rgba::WHITE);
    for y in 0..height {
        for x in 0..width {
            let ch = GLYPHS[((x + y) as usize) % GLYPHS.len()];
            buf.set(x, y, Cell::new(ch, style));
        }
    }
}

fn fill_cjk_buffer(buf: &mut OptimizedBuffer) {
    const CJK: [char; 8] = ['漢', '字', '東', '京', '端', '末', '描', '画'];
    let (width, height) = buf.size();
    let style = Style::fg(Rgba::WHITE);
    for y in 0..height {
        let mut x = 0;
        while x + 1 < width {
            let ch = CJK[((x / 2 + y) as usize) % CJK.len()];
            buf.set(x, y, Cell::new(ch, style));
            x += 2;
        }
    }
}

fn fill_csi_heavy_buffer(buf: &mut OptimizedBuffer) {
    let (width, height) = buf.size();
    for y in 0..height {
        for x in 0..width {
            let r = u8::try_from((x * 13 + y * 7) & 0xff).unwrap_or(0);
            let g = u8::try_from((x * 5 + y * 19) & 0xff).unwrap_or(0);
            let b = u8::try_from((x * 11 + y * 3) & 0xff).unwrap_or(0);
            let mut style = Style::builder()
                .fg(Rgba::from_rgb_u8(r, g, b))
                .bg(Rgba::from_rgb_u8(255 - r, 255 - g, 255 - b))
                .build();
            if (x + y) % 2 == 0 {
                style = style.with_bold();
            } else {
                style = style.with_italic();
            }
            let ch = char::from(b'A' + u8::try_from((x + y) % 26).unwrap_or(0));
            buf.set(x, y, Cell::new(ch, style));
        }
    }
}

type BufferFiller = fn(&mut OptimizedBuffer);

fn bench_ansi_emit_throughput(c: &mut Criterion) {
    let mut group = c.benchmark_group("ansi_emit_throughput");
    let cases: [(&str, BufferFiller); 4] = [
        ("ascii_80x24", fill_ascii_buffer),
        ("utf8_80x24", fill_utf8_buffer),
        ("cjk_80x24", fill_cjk_buffer),
        ("csi_heavy_80x24", fill_csi_heavy_buffer),
    ];

    for (name, fill) in cases {
        let mut template = OptimizedBuffer::new(80, 24);
        fill(&mut template);
        let counter = CountingWriter::default();
        let Ok(mut renderer) =
            Renderer::new_unmanaged_with_writer(80, 24, Box::new(counter.clone()))
        else {
            continue;
        };
        renderer.capabilities_mut().sync_output = false;

        let present_template = |r: &mut Renderer, tpl: &OptimizedBuffer, c: &CountingWriter| {
            r.buffer().draw_buffer(0, 0, tpl);
            r.invalidate();
            if r.present().is_err() {
                return 0;
            }
            c.take()
        };

        if present_template(&mut renderer, &template, &counter) == 0 {
            continue;
        }
        let emitted_bytes = present_template(&mut renderer, &template, &counter);
        let verify_bytes = present_template(&mut renderer, &template, &counter);
        if emitted_bytes == 0 || verify_bytes != emitted_bytes {
            continue;
        }
        group.throughput(Throughput::Bytes(emitted_bytes as u64));
        group.bench_function(name, |b| {
            b.iter(|| {
                black_box(present_template(
                    &mut renderer,
                    black_box(&template),
                    &counter,
                ))
            });
        });
    }
    group.finish();
}

fn repeat_to_bytes(pattern: &[u8], target_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(target_len + pattern.len());
    while out.len() < target_len {
        out.extend_from_slice(pattern);
    }
    out.truncate(target_len);
    out
}

fn generate_ascii_stream(target_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(target_len);
    let mut state: u32 = 0x9E37_79B9;
    let mut col = 0usize;
    while out.len() < target_len {
        if col == 78 && out.len() + 2 <= target_len {
            out.push(b'\r');
            out.push(b'\n');
            col = 0;
            continue;
        }
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let byte = b' ' + u8::try_from((state >> 24) % 95).unwrap_or(0);
        out.push(byte);
        col += 1;
    }
    out
}

fn bench_input_parse_throughput(c: &mut Criterion) {
    let mut group = c.benchmark_group("input_parse_throughput");
    let ascii = generate_ascii_stream(65_536);
    let utf8 = repeat_to_bytes("café naïve Ωπ∑→✓ résumé\r\n".as_bytes(), 65_536);
    let csi = repeat_to_bytes(b"\x1b[A\x1b[1;5C\x1b[<0;12;8M\x1b[<0;12;8m", 65_536);

    for (name, stream) in [
        ("ascii_64k", &ascii),
        ("utf8_64k", &utf8),
        ("csi_heavy_64k", &csi),
    ] {
        group.throughput(Throughput::Bytes(stream.len() as u64));
        group.bench_function(name, |b| {
            let mut parser = InputParser::new();
            b.iter(|| {
                let mut slice = black_box(stream.as_slice());
                let mut events = 0usize;
                while !slice.is_empty() {
                    match parser.parse(slice) {
                        Ok((_, consumed)) if consumed > 0 => {
                            slice = &slice[consumed..];
                            events += 1;
                        }
                        _ => {
                            slice = &slice[1..];
                        }
                    }
                }
                black_box(events)
            });
        });
    }
    group.finish();
}

fn bench_kitty_encode_throughput(c: &mut Criterion) {
    let mut group = c.benchmark_group("kitty_encode_throughput");
    let width = 64_u32;
    let height = 64_u32;
    let rgba = vec![0x42_u8; (width * height * 4) as usize];
    let Ok(id) = ImageId::new(101) else {
        return;
    };
    let Ok(placement) = CellPlacement::new(0, 0, 16, 8) else {
        return;
    };
    let raw_enc = Encoder::new(Protocol::Kitty, Transport::Direct);
    group.throughput(Throughput::Bytes(rgba.len() as u64));
    group.bench_function("kitty_virtual_rgba_raw_64x64", |b| {
        b.iter(|| {
            let frame = raw_enc.encode_kitty_virtual_rgba(
                black_box(id),
                width,
                height,
                black_box(&rgba),
                placement,
            );
            black_box(frame.map_or(0, |f| f.byte_len()))
        });
    });

    #[cfg(feature = "kitty-zlib")]
    {
        use cellblit::terminal::graphics::KittyCompression;
        let zlib_enc = raw_enc.with_kitty_compression(KittyCompression::Zlib);
        group.bench_function("kitty_virtual_rgba_zlib_64x64", |b| {
            b.iter(|| {
                let frame = zlib_enc.encode_kitty_virtual_rgba(
                    black_box(id),
                    width,
                    height,
                    black_box(&rgba),
                    placement,
                );
                black_box(frame.map_or(0, |f| f.byte_len()))
            });
        });
    }

    let path = ["/tmp", "cellblit-kitty-bench-101.bin"].join("/");
    let path_bytes = path.as_bytes();
    group.bench_function("kitty_virtual_file_medium_64x64", |b| {
        b.iter(|| {
            let frame = raw_enc.encode_kitty_virtual_medium(
                black_box(id),
                KittyPayloadFormat::Rgba { width, height },
                KittyMedium::File {
                    path: black_box(path_bytes),
                },
                false,
                placement,
            );
            black_box(frame.map_or(0, |f| f.byte_len()))
        });
    });
    group.finish();
}

#[cfg(feature = "terminal-embed")]
fn generate_csi_stream(target_len: usize) -> Vec<u8> {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(target_len + 80);
    let mut step = 0u32;
    while out.len() < target_len {
        let r = (step.wrapping_mul(37) + 17) & 0xff;
        let g = (step.wrapping_mul(73) + 53) & 0xff;
        let b = (step.wrapping_mul(131) + 97) & 0xff;
        let bg_r = 255 - r;
        let bg_g = 255 - g;
        let bg_b = 255 - b;
        let _ = write!(
            out,
            "\x1b[38;2;{r};{g};{b};48;2;{bg_r};{bg_g};{bg_b};1mStyled{step}\x1b[0m \x1b[32mOK\x1b[K\r\n"
        );
        step = step.wrapping_add(1);
    }
    let mut bytes = out.into_bytes();
    bytes.truncate(target_len);
    bytes
}

#[cfg(feature = "terminal-embed")]
fn bench_vt_embed_throughput(c: &mut Criterion) {
    use cellblit::retained::{TerminalOptions, TerminalRenderable};

    let mut group = c.benchmark_group("vt_embed_throughput_1k_scrollback");
    let ascii = generate_ascii_stream(65_536);
    let utf8 = repeat_to_bytes(
        "café naïve résumé Ωπ∑→✓ — UTF-8 terminal throughput line\r\n".as_bytes(),
        65_536,
    );
    let cjk = repeat_to_bytes(
        "漢字東京端末描画速度計測文字列日本語出力試験行\r\n".as_bytes(),
        65_536,
    );
    let csi = generate_csi_stream(65_536);

    for (name, stream) in [
        ("ascii_64k", &ascii),
        ("utf8_64k", &utf8),
        ("cjk_64k", &cjk),
        ("csi_heavy_64k", &csi),
    ] {
        group.throughput(Throughput::Bytes(stream.len() as u64));
        group.bench_function(name, |b| {
            let opts = TerminalOptions {
                cols: Some(80),
                rows: Some(24),
                max_scrollback: 1_000,
                ..TerminalOptions::default()
            };
            let Ok(mut term) = TerminalRenderable::new("bench-vt", opts) else {
                return;
            };
            b.iter(|| {
                term.write(black_box(stream.as_slice()));
                black_box(term.scroll_state().total)
            });
        });
    }
    group.finish();
}

#[cfg(feature = "terminal-embed")]
criterion_group!(
    benches,
    bench_ansi_emit_throughput,
    bench_input_parse_throughput,
    bench_kitty_encode_throughput,
    bench_vt_embed_throughput
);

#[cfg(not(feature = "terminal-embed"))]
criterion_group!(
    benches,
    bench_ansi_emit_throughput,
    bench_input_parse_throughput,
    bench_kitty_encode_throughput
);
criterion_main!(benches);
