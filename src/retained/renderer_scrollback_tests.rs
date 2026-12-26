use super::*;
use crate::cell::CellContent;
use crate::retained::{
    RenderableEvent, RenderableOptions, ScrollbackSnapshot, ScrollbackSurface,
    ScrollbackSurfaceCommitOptions, ScrollbackSurfaceError, ScrollbackSurfaceOptions,
    TextRenderable,
};

type TestResult = Result<(), ScrollbackSurfaceError>;

fn capturing(width: u32, height: u32) -> CliRenderer {
    CliRenderer::from_config_headless(CliRendererConfig {
        width,
        height,
        external_output_mode: ExternalOutputMode::CaptureStdout,
        ..CliRendererConfig::default()
    })
}

fn text_snapshot(content: &str) -> ScrollbackSnapshot {
    ScrollbackSnapshot::new(Box::new(TextRenderable::new(
        "line",
        content,
        RenderableOptions::default(),
    )))
}

#[test]
fn passthrough_mode_refuses_a_scrollback_write() {
    let mut renderer = CliRenderer::new(40, 10);
    let result = renderer.write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("hello"));
    assert_eq!(result, Err(ScrollbackError::NotCapturingStdout));
    assert_eq!(renderer.scrollback_queue().len(), 0);
}

#[test]
fn a_destroyed_renderer_refuses_a_scrollback_write() {
    let mut renderer = capturing(40, 10);
    renderer.destroy();
    let result = renderer.write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("hello"));
    assert_eq!(result, Err(ScrollbackError::Destroyed));
}

#[test]
fn passthrough_mode_refuses_captured_stdout() {
    let mut renderer = CliRenderer::new(40, 10);
    assert_eq!(
        renderer.capture_stdout_to_scrollback("hello\n"),
        Err(ScrollbackError::NotCapturingStdout)
    );
}

#[test]
fn a_write_queues_one_rendered_commit() -> TestResult {
    let mut renderer = capturing(40, 10);
    renderer
        .write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("hello").with_height(1))?;

    assert_eq!(renderer.scrollback_queue().len(), 1);
    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].row_widths(), vec![5]);
    assert_eq!(row_text(&commits[0].snapshot, 0), "hello");
    assert_eq!(renderer.scrollback_queue().len(), 0);
    Ok(())
}

#[test]
fn a_snapshot_wider_than_the_terminal_is_clamped() -> TestResult {
    let mut renderer = capturing(10, 4);
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        text_snapshot("x").with_width(999).with_height(1)
    })?;

    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].snapshot.width(), 10);
    assert_eq!(commits[0].snapshot.height(), 1);
    Ok(())
}

#[test]
fn a_snapshot_taller_than_the_terminal_is_not_clamped() -> TestResult {
    // A commit taller than the screen is a legitimate append: it scrolls.
    let mut renderer = capturing(10, 4);
    renderer
        .write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("x").with_height(40))?;

    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].snapshot.width(), 10);
    assert_eq!(commits[0].snapshot.height(), 40);
    Ok(())
}

#[test]
fn the_writer_is_told_the_terminal_size() -> TestResult {
    let mut renderer = capturing(37, 9);
    let mut seen = None;
    renderer.write_to_scrollback(|context: &ScrollbackRenderContext| {
        seen = Some((context.width, context.height));
        text_snapshot("x").with_height(1)
    })?;

    assert_eq!(seen, Some((37, 9)));
    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].snapshot.width(), 37);
    assert_eq!(row_text(&commits[0].snapshot, 0), "x");
    Ok(())
}

#[test]
fn the_writer_is_told_the_tail_column_of_the_queue_ahead_of_it() -> TestResult {
    let mut renderer = capturing(40, 10);
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        text_snapshot("abc")
            .with_height(1)
            .with_trailing_newline(false)
    })?;

    let mut seen = None;
    renderer.write_to_scrollback(|context: &ScrollbackRenderContext| {
        seen = Some(context.tail_column);
        text_snapshot("d").with_height(1)
    })?;

    assert_eq!(seen, Some(3));
    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].row_widths(), vec![3]);
    assert_eq!(commits[1].row_widths(), vec![1]);
    Ok(())
}

#[test]
fn draining_advances_the_emitted_tail_column() -> TestResult {
    let mut renderer = capturing(40, 10);
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        text_snapshot("abcd")
            .with_height(1)
            .with_trailing_newline(false)
    })?;

    assert_eq!(renderer.scrollback_tail_column(), 0);
    renderer.take_scrollback_commits();
    assert_eq!(renderer.scrollback_tail_column(), 4);
    Ok(())
}

#[test]
fn draining_an_empty_queue_leaves_the_tail_alone() {
    let mut renderer = capturing(40, 10);
    assert!(renderer.take_scrollback_commits().is_empty());
    assert_eq!(renderer.scrollback_tail_column(), 0);
}

#[test]
fn application_writes_and_captured_stdout_share_one_queue_in_order() -> TestResult {
    let mut renderer = capturing(40, 10);
    renderer
        .write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("first").with_height(1))?;
    renderer.capture_stdout_to_scrollback("second\n")?;
    renderer
        .write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("third").with_height(1))?;

    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 3);
    assert_eq!(commits[0].row_widths(), vec![5]);
    assert_eq!(commits[1].row_widths(), vec![6]);
    assert_eq!(commits[2].row_widths(), vec![5]);
    assert_eq!(row_text(&commits[0].snapshot, 0), "first");
    assert_eq!(row_text(&commits[1].snapshot, 0), "second");
    assert_eq!(row_text(&commits[2].snapshot, 0), "third");
    // Only the application writes open their own row.
    assert!(commits[0].start_on_new_line);
    assert!(!commits[1].start_on_new_line);
    Ok(())
}

#[test]
fn captured_stdout_is_chunked_to_the_terminal_width() -> TestResult {
    let mut renderer = capturing(4, 10);
    renderer.capture_stdout_to_scrollback("abcdefghi\n")?;
    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 3);
    assert_eq!(row_text(&commits[0].snapshot, 0), "abcd");
    assert_eq!(row_text(&commits[1].snapshot, 0), "efgh");
    assert_eq!(row_text(&commits[2].snapshot, 0), "i");
    assert_eq!(commits[0].row_widths(), vec![4]);
    assert_eq!(commits[1].row_widths(), vec![4]);
    assert_eq!(commits[2].row_widths(), vec![1]);
    Ok(())
}

#[test]
fn resetting_discards_the_queue_and_the_tail() -> TestResult {
    let mut renderer = capturing(40, 10);
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        text_snapshot("abc")
            .with_height(1)
            .with_trailing_newline(false)
    })?;
    renderer.take_scrollback_commits();
    renderer.capture_stdout_to_scrollback("more\n")?;
    assert_eq!(renderer.scrollback_tail_column(), 3);
    assert_eq!(renderer.scrollback_queue().len(), 1);

    renderer.reset_scrollback();
    assert_eq!(renderer.scrollback_queue().len(), 0);
    assert_eq!(renderer.scrollback_tail_column(), 0);
    assert_eq!(renderer.pending_scrollback_tail_column(), 0);
    Ok(())
}

#[test]
fn the_pending_tail_accounts_for_every_queued_commit() -> TestResult {
    let mut renderer = capturing(40, 10);
    for _ in 0..3 {
        renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
            text_snapshot("ab")
                .with_height(1)
                .with_start_on_new_line(false)
                .with_trailing_newline(false)
        })?;
    }

    assert_eq!(renderer.scrollback_tail_column(), 0);
    assert_eq!(renderer.pending_scrollback_tail_column(), 6);
    Ok(())
}

#[test]
fn a_renderer_that_is_not_capturing_refuses_a_scrollback_surface() {
    let mut renderer = CliRenderer::new(40, 10);
    let surface_error = renderer
        .create_scrollback_surface(ScrollbackSurfaceOptions::default())
        .err();
    let write_error = renderer
        .write_to_scrollback(|_: &ScrollbackRenderContext| text_snapshot("hello"))
        .err();
    assert_eq!(surface_error, write_error);
    assert_eq!(surface_error, Some(ScrollbackError::NotCapturingStdout));
}

fn text_line(id: &str, content: &str, top: i32, height: u32) -> Box<TextRenderable> {
    Box::new(TextRenderable::new(
        id,
        content,
        RenderableOptions {
            top,
            width: Some(content.len() as u32),
            height: Some(height),
            ..RenderableOptions::default()
        },
    ))
}

fn rendered_surface(
    renderer: &CliRenderer,
    options: ScrollbackSurfaceOptions,
    rows: &[&str],
) -> Result<ScrollbackSurface, ScrollbackSurfaceError> {
    let mut surface = renderer.create_scrollback_surface(options)?;
    for (top, row) in rows.iter().enumerate() {
        surface.root_mut().add(text_line("row", row, top as i32, 1));
    }
    surface.render(renderer)?;
    Ok(surface)
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect::<String>()
        .trim_end()
        .to_string()
}

#[test]
fn a_rendered_surface_takes_the_terminal_width_and_its_height_from_the_children() -> TestResult {
    let renderer = capturing(40, 10);
    let mut surface = renderer.create_scrollback_surface(ScrollbackSurfaceOptions::new())?;
    assert_eq!((surface.width(), surface.height()), (0, 0));
    surface.root_mut().add(text_line("line", "hello", 0, 1));
    surface.render(&renderer)?;
    assert_eq!(surface.width(), 40);
    assert_eq!(surface.height(), 1);
    assert!(!surface.is_destroyed());

    surface.root_mut().add(text_line("block", "abc", 2, 3));
    surface.render(&renderer)?;
    assert_eq!(surface.height(), 5);
    assert_eq!(surface.buffer().map(OptimizedBuffer::height), Some(5));
    Ok(())
}

#[test]
fn committing_before_the_first_render_is_refused_and_queues_nothing() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = renderer.create_scrollback_surface(ScrollbackSurfaceOptions::new())?;
    surface.root_mut().add(text_line("line", "hello", 0, 1));
    assert_eq!(
        surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new()),
        Err(ScrollbackSurfaceError::NotRendered)
    );
    assert_eq!(renderer.scrollback_queue().len(), 0);
    Ok(())
}

#[test]
fn a_row_range_outside_the_height_is_refused_and_an_empty_range_queues_nothing() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = rendered_surface(
        &renderer,
        ScrollbackSurfaceOptions::new(),
        &["alpha", "bravo", "charlie"],
    )?;
    assert_eq!(surface.height(), 3);
    assert_eq!(
        surface.commit_rows(&mut renderer, 1, 4, ScrollbackSurfaceCommitOptions::new()),
        Err(ScrollbackSurfaceError::RowRange {
            start: 1,
            end: 4,
            height: 3
        })
    );
    assert_eq!(
        surface.commit_rows(&mut renderer, 2, 1, ScrollbackSurfaceCommitOptions::new()),
        Err(ScrollbackSurfaceError::RowRange {
            start: 2,
            end: 1,
            height: 3
        })
    );
    assert_eq!(
        surface.commit_rows(&mut renderer, 2, 2, ScrollbackSurfaceCommitOptions::new()),
        Ok(())
    );
    assert_eq!(renderer.scrollback_queue().len(), 0);
    Ok(())
}

#[test]
fn committing_rows_one_to_three_queues_one_commit_with_those_rows() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = rendered_surface(
        &renderer,
        ScrollbackSurfaceOptions::new(),
        &["alpha", "bravo", "charlie"],
    )?;
    surface.commit_rows(&mut renderer, 1, 3, ScrollbackSurfaceCommitOptions::new())?;
    assert_eq!(renderer.scrollback_queue().len(), 1);
    let commits = renderer.take_scrollback_commits();
    let snapshot = &commits[0].snapshot;
    assert_eq!((snapshot.width(), snapshot.height()), (40, 2));
    assert_eq!(row_text(snapshot, 0), "bravo");
    assert_eq!(row_text(snapshot, 1), "charlie");
    assert_eq!(commits[0].row_widths(), vec![5, 7]);
    Ok(())
}

#[test]
fn only_the_first_commit_uses_the_surface_start_on_new_line() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = rendered_surface(
        &renderer,
        ScrollbackSurfaceOptions::new().with_start_on_new_line(true),
        &["alpha", "bravo"],
    )?;
    surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new())?;
    surface.commit_rows(
        &mut renderer,
        1,
        2,
        ScrollbackSurfaceCommitOptions::new()
            .with_trailing_newline(false)
            .with_row_columns(3),
    )?;
    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 2);
    assert!(commits[0].start_on_new_line);
    assert!(commits[0].trailing_newline);
    assert_eq!(commits[0].row_columns, 40);
    assert!(!commits[1].start_on_new_line);
    assert!(!commits[1].trailing_newline);
    assert_eq!(commits[1].row_columns, 3);
    assert_eq!(row_text(&commits[1].snapshot, 0), "bravo");
    Ok(())
}

#[test]
fn a_width_change_without_a_new_render_refuses_the_commit() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = rendered_surface(&renderer, ScrollbackSurfaceOptions::new(), &["alpha"])?;
    renderer.resize(30, 10);
    assert_eq!(
        surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new()),
        Err(ScrollbackSurfaceError::GeometryChanged)
    );
    assert!(renderer.scrollback_queue().is_empty());

    surface.render(&renderer)?;
    assert_eq!(surface.width(), 30);
    surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new())?;
    assert_eq!(renderer.scrollback_queue().len(), 1);
    Ok(())
}

fn counted_line(count: &std::rc::Rc<std::cell::Cell<u32>>) -> Box<dyn Renderable> {
    let mut child = text_line("row", "alpha", 0, 1);
    let counter = std::rc::Rc::clone(count);
    child.on(
        RenderableEvent::Destroyed,
        Box::new(move || counter.set(counter.get() + 1)),
    );
    child
}

#[test]
fn a_destroyed_surface_refuses_later_calls_and_destroys_its_tree_once() -> TestResult {
    let mut renderer = capturing(40, 10);
    let destroyed = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let mut surface = renderer.create_scrollback_surface(ScrollbackSurfaceOptions::new())?;
    surface.root_mut().add(counted_line(&destroyed));
    surface.render(&renderer)?;

    surface.destroy();
    assert!(surface.is_destroyed());
    assert_eq!(destroyed.get(), 1);
    assert!(surface.buffer().is_none());
    assert_eq!(
        surface.render(&renderer),
        Err(ScrollbackSurfaceError::Destroyed)
    );
    assert_eq!(
        surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new()),
        Err(ScrollbackSurfaceError::Destroyed)
    );

    surface.destroy();
    assert!(surface.is_destroyed());
    assert_eq!(destroyed.get(), 1);
    drop(surface);
    assert_eq!(destroyed.get(), 1);
    assert!(renderer.scrollback_queue().is_empty());

    let dropped = std::rc::Rc::new(std::cell::Cell::new(0_u32));
    let mut surface = renderer.create_scrollback_surface(ScrollbackSurfaceOptions::new())?;
    surface.root_mut().add(counted_line(&dropped));
    drop(surface);
    assert_eq!(dropped.get(), 1);
    Ok(())
}

#[test]
fn committing_after_the_renderer_is_destroyed_returns_the_renderer_error() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = rendered_surface(&renderer, ScrollbackSurfaceOptions::new(), &["alpha"])?;
    renderer.destroy();
    assert_eq!(
        surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new()),
        Err(ScrollbackSurfaceError::Scrollback(
            ScrollbackError::Destroyed
        ))
    );
    assert!(!surface.is_destroyed());
    assert_eq!(renderer.scrollback_queue().len(), 0);
    Ok(())
}

#[test]
fn a_settled_surface_can_commit_and_a_destroyed_one_cannot_settle() -> TestResult {
    let mut renderer = capturing(40, 10);
    let mut surface = renderer.create_scrollback_surface(ScrollbackSurfaceOptions::new())?;
    surface.root_mut().add(text_line("line", "hello", 0, 1));
    surface.settle(&renderer, std::time::Duration::from_millis(100))?;
    assert_eq!((surface.width(), surface.height()), (40, 1));
    surface.commit_rows(&mut renderer, 0, 1, ScrollbackSurfaceCommitOptions::new())?;
    let commits = renderer.take_scrollback_commits();
    assert_eq!(commits.len(), 1);
    assert_eq!(row_text(&commits[0].snapshot, 0), "hello");

    surface.destroy();
    assert_eq!(
        surface.settle(&renderer, std::time::Duration::from_millis(100)),
        Err(ScrollbackSurfaceError::Destroyed)
    );
    Ok(())
}

#[test]
fn only_the_first_claim_gets_the_tail_column_when_not_starting_on_a_new_line() -> TestResult {
    let mut renderer = capturing(40, 10);
    renderer.write_to_scrollback(|_: &ScrollbackRenderContext| {
        text_snapshot("abcde")
            .with_height(1)
            .with_start_on_new_line(false)
            .with_trailing_newline(false)
    })?;
    assert_eq!(renderer.pending_scrollback_tail_column(), 5);

    let mut continuing = renderer
        .create_scrollback_surface(ScrollbackSurfaceOptions::new().with_start_on_new_line(false))?;
    assert_eq!(continuing.first_line_offset(&renderer), 5);
    assert_eq!(continuing.first_line_offset(&renderer), 0);

    let mut fresh = renderer
        .create_scrollback_surface(ScrollbackSurfaceOptions::new().with_start_on_new_line(true))?;
    assert_eq!(fresh.first_line_offset(&renderer), 0);
    assert_eq!(fresh.first_line_offset(&renderer), 0);
    Ok(())
}
