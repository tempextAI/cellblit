//! Text and rope performance benchmarks.

#![allow(clippy::semicolon_if_nothing_returned)]

use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use cellblit as opentui;
use opentui::{EditBuffer, Style, TextBuffer};
use std::hint::black_box;

fn text_buffer_creation(c: &mut Criterion) {
    c.bench_function("textbuffer_new", |b| {
        b.iter(TextBuffer::new);
    });

    c.bench_function("textbuffer_with_text_short", |b| {
        b.iter(|| TextBuffer::with_text(black_box("Hello, World!")));
    });

    let long_text = "x".repeat(10_000);
    c.bench_function("textbuffer_with_text_10k", |b| {
        b.iter(|| TextBuffer::with_text(black_box(&long_text)));
    });
}

fn text_buffer_ops(c: &mut Criterion) {
    let buffer = TextBuffer::with_text("Hello, World!\nLine 2\nLine 3\nLine 4");

    c.bench_function("textbuffer_len_chars", |b| {
        b.iter(|| black_box(&buffer).len_chars());
    });

    c.bench_function("textbuffer_len_lines", |b| {
        b.iter(|| black_box(&buffer).len_lines());
    });

    c.bench_function("textbuffer_line", |b| {
        b.iter(|| black_box(&buffer).line(black_box(1)));
    });

    c.bench_function("textbuffer_to_string", |b| {
        b.iter(|| black_box(&buffer).to_string());
    });
}

fn rope_insert(c: &mut Criterion) {
    // Expected: insert <10us for 10k-char buffers.
    let text = "x".repeat(10_000);
    let mut group = c.benchmark_group("rope_insert");

    group.bench_function("beginning", |b| {
        b.iter_batched(
            || TextBuffer::with_text(&text),
            |mut buffer| {
                buffer.rope_mut().insert(0, "abc");
            },
            BatchSize::SmallInput,
        );
    });

    group.bench_function("middle", |b| {
        b.iter_batched(
            || TextBuffer::with_text(&text),
            |mut buffer| {
                buffer.rope_mut().insert(5_000, "abc");
            },
            BatchSize::SmallInput,
        );
    });

    group.bench_function("end", |b| {
        b.iter_batched(
            || TextBuffer::with_text(&text),
            |mut buffer| {
                buffer.rope_mut().insert(10_000, "abc");
            },
            BatchSize::SmallInput,
        );
    });

    group.finish();
}

fn rope_delete(c: &mut Criterion) {
    // Expected: delete <10us for 10k-char buffers.
    let text = "x".repeat(10_000);
    let mut group = c.benchmark_group("rope_delete");

    group.bench_function("beginning_10", |b| {
        b.iter_batched(
            || TextBuffer::with_text(&text),
            |mut buffer| {
                buffer.rope_mut().remove(0..10);
            },
            BatchSize::SmallInput,
        );
    });

    group.bench_function("middle_10", |b| {
        b.iter_batched(
            || TextBuffer::with_text(&text),
            |mut buffer| {
                buffer.rope_mut().remove(5_000..5_010);
            },
            BatchSize::SmallInput,
        );
    });

    group.finish();
}

fn line_iteration(c: &mut Criterion) {
    let text = build_lines(1000);
    let buffer = TextBuffer::with_text(&text);

    c.bench_function("iterate_1000_lines", |b| {
        b.iter(|| {
            for line in buffer.lines() {
                black_box(line);
            }
        });
    });
}

fn line_access(c: &mut Criterion) {
    let text = build_lines(1000);
    let buffer = TextBuffer::with_text(&text);

    c.bench_function("random_line_access_100", |b| {
        b.iter(|| {
            for index in [0, 500, 999, 250, 750, 100, 900, 50, 950, 333] {
                black_box(buffer.line(index));
            }
        });
    });
}

fn style_at_transcript_lookup(c: &mut Criterion) {
    let mut text = String::new();
    for idx in 0..2_000usize {
        text.push_str(&format!(
            "message-{idx:04} renderer transcript line with styles\n"
        ));
    }

    let mut buffer = TextBuffer::with_text(&text);
    let positions: Vec<usize> = (0..buffer.len_bytes()).step_by(37).collect();

    for (i, pos) in positions.iter().copied().enumerate() {
        let end = (pos + 24).min(buffer.len_bytes());
        let style = match i % 4 {
            0 => Style::bold(),
            1 => Style::italic(),
            2 => Style::underline(),
            _ => Style::dim(),
        };
        buffer.add_highlight(pos..end, style, (i % 3) as u8);
    }

    c.bench_function("textbuffer_style_at_transcript_hotspot", |b| {
        b.iter(|| {
            for pos in &positions {
                black_box(buffer.style_at(black_box(*pos)));
            }
        });
    });
}

fn build_lines(count: usize) -> String {
    use std::fmt::Write;

    let mut text = String::with_capacity(count.saturating_mul(12));
    for i in 0..count {
        let _ = writeln!(&mut text, "Line {i}");
    }
    text
}

fn edit_buffer_creation(c: &mut Criterion) {
    c.bench_function("editbuffer_new", |b| {
        b.iter(EditBuffer::new);
    });

    c.bench_function("editbuffer_with_text", |b| {
        b.iter(|| EditBuffer::with_text(black_box("Hello, World!")));
    });

    let long_text = "x".repeat(10_000);
    c.bench_function("editbuffer_with_text_10k", |b| {
        b.iter(|| EditBuffer::with_text(black_box(&long_text)));
    });
}

fn edit_buffer_typing(c: &mut Criterion) {
    let sentence = "The quick brown fox jumps over the lazy dog. ";
    c.bench_function("type_sentence", |b| {
        b.iter_batched(
            EditBuffer::new,
            |mut editor| {
                for ch in sentence.chars() {
                    let mut buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut buf);
                    editor.insert(s);
                }
                black_box(editor);
            },
            BatchSize::SmallInput,
        );
    });
}

fn edit_buffer_insertion(c: &mut Criterion) {
    c.bench_function("editbuffer_insert_char", |b| {
        let mut editor = EditBuffer::new();
        b.iter(|| {
            editor.insert(black_box("x"));
        });
    });

    c.bench_function("editbuffer_insert_word", |b| {
        let mut editor = EditBuffer::new();
        b.iter(|| {
            editor.insert(black_box("hello "));
        });
    });

    c.bench_function("editbuffer_insert_line", |b| {
        let mut editor = EditBuffer::new();
        b.iter(|| {
            editor.insert(black_box("This is a complete line of text.\n"));
        });
    });
}

fn edit_buffer_cursor_movement(c: &mut Criterion) {
    let mut text = String::with_capacity(4000);
    for i in 0..100 {
        use std::fmt::Write;
        writeln!(text, "Line number {i} with some content").unwrap();
    }
    let mut editor = EditBuffer::with_text(&text);
    editor.move_to(50, 10);

    let mut group = c.benchmark_group("cursor_movement");
    group.bench_function("move_right_1000", |b| {
        b.iter(|| {
            editor.goto_line(0);
            for _ in 0..1000 {
                editor.move_right();
            }
            black_box(editor.cursor());
        });
    });

    group.bench_function("move_down_100", |b| {
        b.iter(|| {
            editor.goto_line(0);
            for _ in 0..100 {
                editor.move_down();
            }
            black_box(editor.cursor());
        });
    });

    group.finish();
}

fn edit_buffer_undo_redo(c: &mut Criterion) {
    let mut group = c.benchmark_group("undo_redo");

    group.bench_function("undo_10_operations", |b| {
        b.iter_batched(
            || {
                let mut editor = EditBuffer::new();
                for i in 0..10 {
                    editor.insert(&format!("text{i}"));
                    editor.commit();
                }
                editor
            },
            |mut editor| {
                for _ in 0..10 {
                    editor.undo();
                }
                black_box(editor);
            },
            BatchSize::SmallInput,
        );
    });

    group.bench_function("redo_10_operations", |b| {
        b.iter_batched(
            || {
                let mut editor = EditBuffer::new();
                for i in 0..10 {
                    editor.insert(&format!("text{i}"));
                    editor.commit();
                }
                for _ in 0..10 {
                    editor.undo();
                }
                editor
            },
            |mut editor| {
                for _ in 0..10 {
                    editor.redo();
                }
                black_box(editor);
            },
            BatchSize::SmallInput,
        );
    });

    group.finish();
}

fn edit_buffer_deletion(c: &mut Criterion) {
    c.bench_function("editbuffer_delete_backward", |b| {
        let text = "x".repeat(10_000);
        let mut editor = EditBuffer::with_text(&text);
        editor.move_to_line_end();
        b.iter(|| {
            if editor.cursor().col > 0 {
                editor.delete_backward();
            } else {
                editor.move_to_line_end();
            }
            black_box(editor.cursor());
        });
    });

    c.bench_function("editbuffer_delete_forward", |b| {
        let text = "x".repeat(10_000);
        let mut editor = EditBuffer::with_text(&text);
        b.iter(|| {
            if editor.cursor().col < 9999 {
                editor.delete_forward();
            } else {
                editor.move_to_line_start();
            }
            black_box(editor.cursor());
        });
    });
}

criterion_group!(
    benches,
    text_buffer_creation,
    text_buffer_ops,
    rope_insert,
    rope_delete,
    line_iteration,
    line_access,
    style_at_transcript_lookup,
    edit_buffer_creation,
    edit_buffer_typing,
    edit_buffer_insertion,
    edit_buffer_cursor_movement,
    edit_buffer_undo_redo,
    edit_buffer_deletion,
    editor_frames,
    wrapped_131k_last_30_rows
);
criterion_main!(benches);

/// GH #38: Draw the last 30 rows of a highlighted 131,072-column line with
/// wrapping enabled (comparing against upstream #1781 / #1796).
fn wrapped_131k_last_30_rows(c: &mut Criterion) {
    use opentui::text::{TextBufferView, WrapMode};
    use opentui::{OptimizedBuffer, Rgba};

    let cols = 131_072usize;
    let long_line = "a".repeat(cols);
    let mut buf = TextBuffer::with_text(&long_line);
    let red = Style::fg(Rgba::RED);
    let blue = Style::fg(Rgba::BLUE);
    for start in (0..cols).step_by(64) {
        let style = if (start / 64).is_multiple_of(2) {
            red
        } else {
            blue
        };
        buf.add_highlight(start..start + 64, style, 0);
    }

    let view = TextBufferView::new(&buf)
        .viewport(0, 0, 80, 30)
        .wrap_mode(WrapMode::Char);
    let total_rows = view.virtual_line_count();
    let view = view.scroll(0, total_rows.saturating_sub(30) as u32);
    let mut out = OptimizedBuffer::new(80, 30);
    // Warm caches once before measuring steady-state tail rendering.
    view.render_to(&mut out, 0, 0);

    let mut group = c.benchmark_group("wrapped_131k_tail");
    group.bench_function("render_last_30_rows_80x30", |b| {
        b.iter(|| {
            view.render_to(&mut out, 0, 0);
            black_box(&out);
        });
    });
    group.bench_function("visual_position_at_tail", |b| {
        b.iter(|| black_box(view.visual_position_for_offset(black_box(cols - 17))));
    });
    group.finish();
}

/// Editor frames at 120x40 over documents of growing length. Before the
/// layout cache was kept across frames, an idle frame cost the whole
/// document (12.8 ms at 4000 lines); it must cost the viewport
///.
fn editor_frames(c: &mut Criterion) {
    use opentui::OptimizedBuffer;
    use opentui::text::EditorView;

    let mut group = c.benchmark_group("editor_frame_120x40");
    for lines in [200usize, 1_000, 4_000] {
        let text = (0..lines)
            .map(|i| format!("fn line_{i}() {{ let value = {i} * 2; value + 1 }}"))
            .collect::<Vec<_>>()
            .join("\n");
        group.bench_function(format!("idle_{lines}_lines"), |b| {
            let mut view = EditorView::new(EditBuffer::with_text(&text));
            let mut out = OptimizedBuffer::new(120, 40);
            view.render_to(&mut out, 0, 0, 120, 40); // warm the cache once
            b.iter(|| {
                view.render_to(&mut out, 0, 0, 120, 40);
                black_box(&out);
            });
        });
        group.bench_function(format!("keystroke_{lines}_lines"), |b| {
            let mut view = EditorView::new(EditBuffer::with_text(&text));
            let mut out = OptimizedBuffer::new(120, 40);
            b.iter(|| {
                view.edit_buffer_mut().insert("x");
                view.render_to(&mut out, 0, 0, 120, 40);
                black_box(&out);
            });
        });
    }
    group.finish();
}
