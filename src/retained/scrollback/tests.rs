use super::*;
use crate::ansi::AnsiWriter;
use crate::color::Rgba;
use crate::style::Style;

fn buffer_from_rows(rows: &[&str], width: u32) -> OptimizedBuffer {
    let mut buffer = OptimizedBuffer::new(width, rows.len() as u32);
    for (y, row) in rows.iter().enumerate() {
        buffer.draw_text(0, y as u32, row, Style::NONE);
    }
    buffer
}

fn commit_from_rows(rows: &[&str], width: u32) -> ScrollbackCommit {
    ScrollbackCommit::new(buffer_from_rows(rows, width), None, None, None)
}

#[test]
fn row_widths_trim_trailing_blanks() {
    let commit = commit_from_rows(&["ab", "abcd", ""], 8);
    assert_eq!(commit.row_widths(), vec![2, 4, 0]);
}

#[test]
fn row_widths_are_capped_by_row_columns() {
    let buffer = buffer_from_rows(&["abcdef"], 8);
    assert_eq!(snapshot_row_widths(&buffer, 3), vec![3]);
    assert_eq!(snapshot_row_widths(&buffer, 99), vec![6]);
}

#[test]
fn row_widths_count_a_trailing_continuation_cell() {
    // A row ending in a wide glyph measures both of its columns, as
    // upstream does since f813c7a1 (#1597).
    let mut buffer = OptimizedBuffer::new(6, 1);
    buffer.draw_text(0, 0, "a\u{4e16}", Style::NONE);
    assert_eq!(snapshot_row_widths(&buffer, 6), vec![3]);
}

#[test]
fn row_widths_keep_interior_blanks() {
    let commit = commit_from_rows(&["a c"], 8);
    assert_eq!(commit.row_widths(), vec![3]);
}

#[test]
fn advancing_zero_columns_leaves_the_tail_alone() {
    assert_eq!(advance_tail_column(5, 0, 10), 5);
}

#[test]
fn advancing_within_the_row_moves_the_tail() {
    assert_eq!(advance_tail_column(2, 3, 10), 5);
}

#[test]
fn a_write_that_exactly_fills_the_row_stops_at_the_edge() {
    assert_eq!(advance_tail_column(0, 10, 10), 10);
}

#[test]
fn a_write_past_the_edge_wraps_to_the_next_row() {
    assert_eq!(advance_tail_column(8, 4, 10), 2);
}

#[test]
fn a_write_from_a_full_row_wraps_before_it_starts() {
    assert_eq!(advance_tail_column(10, 3, 10), 3);
}

#[test]
fn a_write_spanning_several_rows_lands_on_the_remainder() {
    assert_eq!(advance_tail_column(0, 25, 10), 5);
}

#[test]
fn a_trailing_newline_resets_the_tail() {
    let commit = commit_from_rows(&["abc"], 8);
    assert_eq!(tail_column_after_commit(&commit, 0, 8), 0);
}

#[test]
fn without_a_trailing_newline_the_tail_holds_the_last_row() {
    let mut commit = commit_from_rows(&["abc"], 8);
    commit.trailing_newline = false;
    assert_eq!(tail_column_after_commit(&commit, 0, 8), 3);
}

#[test]
fn without_a_trailing_newline_a_later_commit_continues_the_row() {
    let mut first = commit_from_rows(&["abc"], 8);
    first.trailing_newline = false;
    let mut second = commit_from_rows(&["de"], 8);
    second.start_on_new_line = false;
    second.trailing_newline = false;

    let tail = tail_column_after_commit(&first, 0, 8);
    assert_eq!(tail_column_after_commit(&second, tail, 8), 5);
}

#[test]
fn start_on_new_line_discards_a_partial_row() {
    let mut commit = commit_from_rows(&["de"], 8);
    commit.trailing_newline = false;
    assert_eq!(tail_column_after_commit(&commit, 3, 8), 2);
}

#[test]
fn interior_rows_always_end_their_row() {
    let mut commit = commit_from_rows(&["abc", "de"], 8);
    commit.trailing_newline = false;
    assert_eq!(tail_column_after_commit(&commit, 0, 8), 2);
}

#[test]
fn splitting_stdout_marks_newline_intent_per_row() {
    assert_eq!(
        split_stdout_rows("one\ntwo"),
        vec![
            StdoutRow {
                line: "one".into(),
                trailing_newline: true
            },
            StdoutRow {
                line: "two".into(),
                trailing_newline: false
            },
        ]
    );
}

#[test]
fn a_carriage_return_restarts_its_row() {
    assert_eq!(
        split_stdout_rows("50%\r100%\n"),
        vec![StdoutRow {
            line: "100%".into(),
            trailing_newline: true
        }]
    );
}

#[test]
fn a_bare_newline_is_still_a_row() {
    assert_eq!(
        split_stdout_rows("\n"),
        vec![StdoutRow {
            line: String::new(),
            trailing_newline: true
        }]
    );
}

#[test]
fn empty_stdout_produces_no_commits() {
    assert!(stdout_snapshot_commits("", 80).is_empty());
}

#[test]
fn a_stdout_row_becomes_one_commit_that_does_not_open_a_new_row() {
    let commits = stdout_snapshot_commits("hello\n", 80);
    assert_eq!(commits.len(), 1);
    assert!(!commits[0].start_on_new_line);
    assert!(commits[0].trailing_newline);
    assert_eq!(commits[0].row_widths(), vec![5]);
}

#[test]
fn a_row_longer_than_the_terminal_is_chunked() {
    let commits = stdout_snapshot_commits("abcdefgh\n", 3);
    assert_eq!(commits.len(), 3);
    assert_eq!(commits[0].row_widths(), vec![3]);
    assert_eq!(commits[2].row_widths(), vec![2]);
}

#[test]
fn only_the_last_chunk_of_a_wrapped_row_carries_the_newline() {
    let commits = stdout_snapshot_commits("abcdefgh\n", 3);
    assert_eq!(
        commits
            .iter()
            .map(|c| c.trailing_newline)
            .collect::<Vec<_>>(),
        vec![false, false, true]
    );
}

#[test]
fn a_bare_newline_still_produces_a_commit() {
    let commits = stdout_snapshot_commits("\n", 80);
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].row_widths(), vec![0]);
    assert!(commits[0].trailing_newline);
}

#[test]
fn queue_is_first_in_first_out() {
    let mut queue = ScrollbackQueue::new();
    assert!(queue.is_empty());
    queue.push(commit_from_rows(&["a"], 4));
    queue.push(commit_from_rows(&["b"], 4));
    assert_eq!(queue.len(), 2);

    let drained = queue.drain();
    assert_eq!(drained.len(), 2);
    assert_eq!(drained[0].row_widths(), vec![1]);
    assert!(queue.is_empty());
}

#[test]
fn row_columns_are_clamped_to_the_snapshot_width() {
    let commit = ScrollbackCommit::new(buffer_from_rows(&["ab"], 4), Some(99), None, None);
    assert_eq!(commit.row_columns, 4);
}

#[test]
fn commit_defaults_bracket_the_payload_with_newlines() {
    let commit = commit_from_rows(&["a"], 4);
    assert!(commit.start_on_new_line);
    assert!(commit.trailing_newline);
}

fn emit(commit: &ScrollbackCommit, tail: u32, width: u32) -> Result<(String, u32), String> {
    let mut writer = AnsiWriter::new(Vec::new());
    let next = write_commit(&mut writer, commit, tail, width);
    writer
        .flush()
        .map_err(|error| format!("writing to a Vec failed: {error}"))?;
    let text = String::from_utf8(writer.into_inner())
        .map_err(|error| format!("emitted scrollback bytes were not UTF-8: {error}"))?;
    Ok((text, next))
}

#[test]
fn emitting_writes_trimmed_rows_and_returns_the_new_tail() -> Result<(), String> {
    let (out, tail) = emit(&commit_from_rows(&["ab", "cd"], 8), 0, 8)?;
    assert_eq!(crate::ansi::strip_ansi_sequences(&out), "ab\r\ncd\r\n");
    assert_eq!(tail, 0);

    let mut partial = commit_from_rows(&["ab", "cde"], 8);
    partial.trailing_newline = false;
    let (partial_out, partial_tail) = emit(&partial, 0, 8)?;
    assert_eq!(crate::ansi::strip_ansi_sequences(&partial_out), "ab\r\ncde");
    assert_eq!(partial_tail, 3);
    assert_ne!(out, partial_out);
    Ok(())
}

#[test]
fn emitting_does_not_open_a_row_when_the_previous_one_ended_clean() -> Result<(), String> {
    let (out, _) = emit(&commit_from_rows(&["ab"], 8), 0, 8)?;
    assert!(!out.starts_with("\r\n"), "{out:?}");
    Ok(())
}

#[test]
fn emitting_carries_the_cell_colors_into_scrollback() -> Result<(), String> {
    let mut buffer = OptimizedBuffer::new(8, 1);
    buffer.draw_text(0, 0, "hi", Style::fg(Rgba::from_rgb_u8(255, 0, 0)));
    let commit = ScrollbackCommit::new(buffer, None, None, None);
    let (out, _) = emit(&commit, 0, 8)?;
    assert!(out.contains("255;0;0"), "{out:?}");
    Ok(())
}

#[test]
fn emitting_resets_style_so_the_footer_starts_clean() -> Result<(), String> {
    let mut buffer = OptimizedBuffer::new(8, 1);
    buffer.draw_text(0, 0, "hi", Style::fg(Rgba::from_rgb_u8(255, 0, 0)));
    let commit = ScrollbackCommit::new(buffer, None, None, None);
    let (out, tail) = emit(&commit, 0, 8)?;
    assert_eq!(tail, 0);
    assert_eq!(crate::ansi::strip_ansi_sequences(&out), "hi\r\n");
    assert!(out.contains("\u{1b}[38;2;255;0;0m"), "{out:?}");
    assert!(out.ends_with("\u{1b}[0m"), "{out:?}");

    let (plain_out, plain_tail) = emit(&commit_from_rows(&["hi"], 8), 0, 8)?;
    assert_eq!(plain_tail, 0);
    assert!(plain_out.ends_with("\u{1b}[0m"), "{plain_out:?}");
    assert_ne!(out, plain_out);
    Ok(())
}

#[test]
fn emitting_agrees_with_the_computed_tail_column() -> Result<(), String> {
    let mut commit = commit_from_rows(&["abcdefg"], 8);
    commit.trailing_newline = false;
    let (_, emitted) = emit(&commit, 0, 8)?;
    assert_eq!(emitted, tail_column_after_commit(&commit, 0, 8));
    Ok(())
}

#[test]
fn surface_options_default_to_a_fresh_row_and_the_builder_overrides_it() {
    assert!(ScrollbackSurfaceOptions::default().start_on_new_line);
    assert!(ScrollbackSurfaceOptions::new().start_on_new_line);
    let options = ScrollbackSurfaceOptions::new().with_start_on_new_line(false);
    assert!(!options.start_on_new_line);
    assert_eq!(
        options.with_start_on_new_line(true),
        ScrollbackSurfaceOptions::default()
    );
}

#[test]
fn commit_options_default_to_full_rows_and_a_trailing_newline() {
    let defaults = ScrollbackSurfaceCommitOptions::default();
    assert_eq!(defaults.row_columns, None);
    assert!(defaults.trailing_newline);
    assert_eq!(ScrollbackSurfaceCommitOptions::new(), defaults);
    let options = ScrollbackSurfaceCommitOptions::new()
        .with_row_columns(7)
        .with_trailing_newline(false);
    assert_eq!(options.row_columns, Some(7));
    assert!(!options.trailing_newline);
}

#[test]
fn surface_errors_wrap_scrollback_errors_and_expose_them_as_the_source() {
    use std::error::Error as _;
    let wrapped = ScrollbackSurfaceError::from(ScrollbackError::NotCapturingStdout);
    assert_eq!(
        wrapped,
        ScrollbackSurfaceError::Scrollback(ScrollbackError::NotCapturingStdout)
    );
    assert_eq!(
        wrapped.source().map(ToString::to_string),
        Some(ScrollbackError::NotCapturingStdout.to_string())
    );
    assert!(ScrollbackSurfaceError::Destroyed.source().is_none());
    assert_eq!(
        ScrollbackSurfaceError::RowRange {
            start: 2,
            end: 5,
            height: 3
        }
        .to_string(),
        "scrollback surface row range 2..5 is outside the rendered height 3"
    );
}

#[test]
fn scrollback_render_context_carries_width_method_and_is_copy() {
    let default_ctx = ScrollbackRenderContext::default();
    assert_eq!(default_ctx.width_method, WidthMethod::WcWidth);

    let configured = ScrollbackRenderContext::new(80, 24, 5).with_width_method(WidthMethod::NoZwj);
    let copied = configured;
    assert_eq!(configured, copied);
    assert_eq!(copied.width, 80);
    assert_eq!(copied.height, 24);
    assert_eq!(copied.tail_column, 5);
    assert_eq!(copied.width_method, WidthMethod::NoZwj);
    // Negative control: configured width method differs from the default.
    assert_ne!(copied.width_method, default_ctx.width_method);
}

#[test]
fn scrollback_surface_populates_and_applies_renderer_width_method()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::retained::{
        CliRenderer, CliRendererConfig, ExternalOutputMode, RenderableOptions, TextRenderable,
    };
    use crate::terminal::Capabilities;

    let make_renderer = |method: WidthMethod| {
        let mut renderer = CliRenderer::from_config_headless(CliRendererConfig {
            width: 20,
            height: 6,
            external_output_mode: ExternalOutputMode::CaptureStdout,
            ..CliRendererConfig::default()
        });
        let caps = Capabilities {
            width_method: method,
            ..Capabilities::default()
        };
        renderer.set_headless_capabilities(caps);
        renderer
    };

    let unicode_renderer = make_renderer(WidthMethod::Unicode);
    let mut unicode_surface =
        unicode_renderer.create_scrollback_surface(ScrollbackSurfaceOptions::default())?;
    assert_eq!(
        unicode_surface
            .render_context(&unicode_renderer)
            .width_method,
        WidthMethod::Unicode
    );
    unicode_surface.root_mut().add(Box::new(TextRenderable::new(
        "ambiguous-unicode",
        "\u{2460}x",
        RenderableOptions {
            width: Some(10),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));
    unicode_surface.render(&unicode_renderer)?;
    assert_eq!(unicode_surface.width_method(), WidthMethod::Unicode);
    assert_eq!(
        unicode_surface
            .render_context(&unicode_renderer)
            .width_method,
        WidthMethod::Unicode
    );
    let unicode_buf = unicode_surface
        .buffer()
        .ok_or("unicode surface buffer missing after render")?;
    let unicode_widths = snapshot_row_widths(unicode_buf, 20);
    assert_eq!(unicode_widths, vec![3]);

    // Negative control: WcWidth measures U+2460 (①) as 1 column instead of 2.
    let wcwidth_renderer = make_renderer(WidthMethod::WcWidth);
    let mut wcwidth_surface =
        wcwidth_renderer.create_scrollback_surface(ScrollbackSurfaceOptions::default())?;
    wcwidth_surface.root_mut().add(Box::new(TextRenderable::new(
        "ambiguous-wcwidth",
        "\u{2460}x",
        RenderableOptions {
            width: Some(10),
            height: Some(1),
            ..RenderableOptions::default()
        },
    )));
    wcwidth_surface.render(&wcwidth_renderer)?;
    assert_eq!(wcwidth_surface.width_method(), WidthMethod::WcWidth);
    assert_eq!(
        wcwidth_surface
            .render_context(&wcwidth_renderer)
            .width_method,
        WidthMethod::WcWidth
    );
    let wcwidth_buf = wcwidth_surface
        .buffer()
        .ok_or("wcwidth surface buffer missing after render")?;
    let wcwidth_widths = snapshot_row_widths(wcwidth_buf, 20);
    assert_eq!(wcwidth_widths, vec![2]);
    assert_ne!(unicode_widths, wcwidth_widths);

    // Negative control: destroyed surface refuses render.
    wcwidth_surface.destroy();
    assert_eq!(
        wcwidth_surface.render(&wcwidth_renderer),
        Err(ScrollbackSurfaceError::Destroyed)
    );
    Ok(())
}

#[test]
fn scrollback_snapshot_teardown_runs_once_on_explicit_call_or_drop() {
    use std::cell::Cell;
    use std::rc::Rc;

    use crate::retained::{RenderableOptions, TextRenderable};

    let make_snapshot = || {
        ScrollbackSnapshot::new(Box::new(TextRenderable::new(
            "snap",
            "row",
            RenderableOptions::default(),
        )))
    };

    // Automatic teardown on drop.
    let drop_runs = Rc::new(Cell::new(0_u32));
    let drop_runs_hook = Rc::clone(&drop_runs);
    {
        let snapshot = make_snapshot().with_teardown(move || {
            drop_runs_hook.set(drop_runs_hook.get() + 1);
        });
        assert!(snapshot.has_teardown());
        assert_eq!(drop_runs.get(), 0);
    }
    assert_eq!(drop_runs.get(), 1);

    // Explicit run_teardown runs once and prevents a duplicate run on drop.
    let explicit_runs = Rc::new(Cell::new(0_u32));
    let explicit_runs_hook = Rc::clone(&explicit_runs);
    {
        let mut snapshot = make_snapshot().with_teardown(move || {
            explicit_runs_hook.set(explicit_runs_hook.get() + 1);
        });
        assert!(snapshot.has_teardown());
        snapshot.run_teardown();
        assert!(!snapshot.has_teardown());
        assert_eq!(explicit_runs.get(), 1);
        snapshot.run_teardown();
        assert_eq!(explicit_runs.get(), 1);
    }
    assert_eq!(explicit_runs.get(), 1);

    // Partial move of `root` (as `write_to_scrollback` performs) still runs teardown on drop.
    let moved_runs = Rc::new(Cell::new(0_u32));
    let moved_runs_hook = Rc::clone(&moved_runs);
    {
        let snapshot = make_snapshot().with_teardown(move || {
            moved_runs_hook.set(moved_runs_hook.get() + 1);
        });
        let moved_root = snapshot.root;
        assert_eq!(moved_runs.get(), 0);
        drop(moved_root);
        assert_eq!(moved_runs.get(), 0);
    }
    assert_eq!(moved_runs.get(), 1);

    // Negative control: snapshot without teardown is a no-op, and replacing a
    // teardown discards the previous callback without running it.
    let mut plain = make_snapshot();
    assert!(!plain.has_teardown());
    plain.run_teardown();
    assert!(!plain.has_teardown());

    let discarded = Rc::new(Cell::new(0_u32));
    let discarded_hook = Rc::clone(&discarded);
    let active = Rc::new(Cell::new(0_u32));
    let active_hook = Rc::clone(&active);
    let replaced = make_snapshot()
        .with_teardown(move || {
            discarded_hook.set(discarded_hook.get() + 1);
        })
        .with_teardown(move || {
            active_hook.set(active_hook.get() + 1);
        });
    assert!(replaced.has_teardown());
    drop(replaced);
    assert_eq!(discarded.get(), 0);
    assert_eq!(active.get(), 1);
}
