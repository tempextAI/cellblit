#[cfg(unix)]
use super::super::resume_handler_installed;
use super::super::{
    BufferDiff, DirtyRegion, Renderer, RendererOptions, SplitFooterReplayResetOptions, scroll,
};
use super::interaction::TermModel;
use super::shared::test_renderer;
use crate::ansi::AnsiWriter;
use crate::buffer::OptimizedBuffer;
use crate::cell::{Cell, CellContent, GraphemeId};
use crate::color::Rgba;
use crate::grapheme_pool::GraphemePool;
use crate::link::LinkPool;
use crate::style::Style;
use std::io;

/// Resolve one buffer cell to the text a terminal would show for it.
pub(super) fn cell_text(buf: &OptimizedBuffer, pool: &GraphemePool, x: u32, y: u32) -> String {
    match buf.get(x, y).map(|cell| cell.content) {
        Some(CellContent::Char(c)) => c.to_string(),
        Some(CellContent::Grapheme(id)) => crate::grapheme_pool::resolve_managed(pool, id)
            .map_or_else(|| " ".repeat(id.width()), std::borrow::Cow::into_owned),
        Some(CellContent::Continuation) => String::new(),
        _ => " ".to_string(),
    }
}

fn frame_row_text(buf: &OptimizedBuffer, pool: &GraphemePool, y: u32) -> String {
    let mut out = String::new();
    for x in 0..buf.width() {
        out.push_str(&cell_text(buf, pool, x, y));
    }
    out
}

/// Run the real diff emission for old -> new and return the emitted bytes.
fn emit_diff_bytes(old: &OptimizedBuffer, new: &OptimizedBuffer, pool: &GraphemePool) -> Vec<u8> {
    let diff = BufferDiff::compute(old, new).expect("buffers are the same size in this test");
    let links = LinkPool::new();
    let mut out = Vec::new();
    let mut writer = AnsiWriter::new(&mut out);
    writer.write_str("\x1b[H");
    Renderer::emit_diff_cells(&mut writer, &diff.dirty_regions, new, pool, &links);
    writer.reset();
    writer.flush().expect("flush to Vec cannot fail");
    out
}

/// Replay a diff emission over the old frame and assert the terminal
/// model now shows exactly the new frame.
fn assert_diff_emission_reproduces_frame(
    old: &OptimizedBuffer,
    new: &OptimizedBuffer,
    pool: &GraphemePool,
) -> Vec<u8> {
    let (w, h) = old.size();
    let mut term = TermModel::new(w, h);
    term.load_frame(old, pool);
    let bytes = emit_diff_bytes(old, new, pool);
    term.feed(&bytes);
    for y in 0..h {
        assert_eq!(
            term.row_text(y),
            frame_row_text(new, pool, y),
            "emitted bytes corrupt row {y}"
        );
    }
    bytes
}

#[test]
fn test_diff_emit_mixed_cjk_ascii_row_repositions_over_wide_cells() {
    // Upstream #1296: a partial update in a row mixing CJK and ASCII must
    // emit cursor positioning that accounts for double-width cells; the
    // sibling content on the same row must survive byte-exact.
    let mut pool = GraphemePool::new();
    let mut old = OptimizedBuffer::new(30, 2);
    let mut new = OptimizedBuffer::new(30, 2);

    old.draw_text_with_pool(&mut pool, 0, 0, "日本 abc 漢字 end", Style::NONE);
    old.draw_text_with_pool(&mut pool, 0, 1, "sidebar text", Style::NONE);
    // Same row, partial change: one ASCII cell after the first wide run
    // and one trailing ASCII cell after the second wide run change.
    new.draw_text_with_pool(&mut pool, 0, 0, "日本 aXc 漢字 eZd", Style::NONE);
    new.draw_text_with_pool(&mut pool, 0, 1, "sidebar text", Style::NONE);

    assert_diff_emission_reproduces_frame(&old, &new, &pool);
}

#[test]
fn test_diff_emit_cjk_replacing_ascii_repaints_row_correctly() {
    // Row transitions ASCII -> CJK and back; emitted moves must track the
    // width change without shifting the untouched tail.
    let mut pool = GraphemePool::new();
    let mut old = OptimizedBuffer::new(24, 1);
    let mut new = OptimizedBuffer::new(24, 1);

    old.draw_text_with_pool(&mut pool, 0, 0, "abcd 中文 tail", Style::NONE);
    new.draw_text_with_pool(&mut pool, 0, 0, "ab中文 cd tail", Style::NONE);

    assert_diff_emission_reproduces_frame(&old, &new, &pool);
}

#[test]
fn test_diff_emit_thai_scroll_preserves_combining_clusters() -> io::Result<()> {
    // Upstream #479: scrolling Thai text (combining marks) garbled the
    // clusters. Diff two frames offset by one row and verify the emitted
    // output reproduces every cluster intact.
    let lines = [
        "ภาษาไทย คืออะไร",
        "อธิบายมาอย่างละเอียด",
        "ทดสอบการเลื่อนจอ",
        "บรรทัดสุดท้าย",
    ];
    let mut pool = GraphemePool::new();
    let mut old = OptimizedBuffer::new(40, 3);
    let mut new = OptimizedBuffer::new(40, 3);

    for (y, line) in lines[..3].iter().enumerate() {
        old.draw_text_with_pool(&mut pool, 0, y as u32, line, Style::NONE);
    }
    // Scrolled up by one row.
    for (y, line) in lines[1..].iter().enumerate() {
        new.draw_text_with_pool(&mut pool, 0, y as u32, line, Style::NONE);
    }

    let bytes = assert_diff_emission_reproduces_frame(&old, &new, &pool);

    // The emitted byte stream must contain whole clusters: base
    // characters stay contiguous with their combining marks.
    let out =
        String::from_utf8(bytes).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let clusters = ["อี", "ลื่", "ท้"];
    for cluster in clusters {
        assert!(
            out.contains(cluster),
            "combining cluster {cluster:?} split or missing in emitted bytes"
        );
    }
    assert_eq!(
        clusters.map(|cluster| out.contains(cluster)),
        [true, true, true]
    );
    Ok(())
}

/// Scroll detection end to end: the terminal model starts on the old
/// frame, receives the scroll bytes and then the residual cell diff
/// (computed against the shifted front buffer), and must show exactly the
/// new frame — including the blanked rows the diff had to repaint.
fn assert_scroll_emission_reproduces_frame(old: &[&str], new: &[&str]) -> (Vec<u8>, usize, usize) {
    let width = 12;
    let make = |lines: &[&str]| {
        let mut b = OptimizedBuffer::new(width, lines.len() as u32);
        for (y, l) in lines.iter().enumerate() {
            b.draw_text(0, y as u32, l, Style::NONE);
        }
        b
    };
    let mut pool = GraphemePool::new();
    let mut front = make(old);
    let back = make(new);
    let hunk = scroll::detect(&front, &back).expect("a scroll should be detected");
    let plan = scroll::ScrollPlan::for_hunk(hunk);
    assert!(scroll::worth_it(&front, &back, plan));

    let mut term = TermModel::new(width, old.len() as u32);
    term.load_frame(&front, &pool);

    // What the renderer does: scroll bytes, shift the front, diff the rest.
    let mut bytes = Vec::new();
    plan.write(&mut bytes).expect("Vec write");
    front.scroll_region_with_pool(
        &mut pool,
        plan.top,
        plan.bottom,
        plan.lines,
        plan.up,
        Rgba::BLACK,
    );
    let mut diff = BufferDiff::compute(&front, &back).expect("same size");
    diff.dirty_regions
        .push(DirtyRegion::new(0, plan.vacated_top, width, plan.lines));
    let links = LinkPool::new();
    let mut out = Vec::new();
    let mut writer = AnsiWriter::new(&mut out);
    writer.write_raw(&bytes);
    writer.write_str("\x1b[H");
    Renderer::emit_diff_cells(&mut writer, &diff.dirty_regions, &back, &pool, &links);
    writer.reset();
    writer.flush().expect("flush to Vec cannot fail");

    term.feed(&out);
    for (y, line) in new.iter().enumerate() {
        let mut expected = line.to_string();
        expected.push_str(&" ".repeat(width as usize - line.chars().count()));
        assert_eq!(
            term.row_text(y as u32),
            expected,
            "row {y} after scroll + diff"
        );
    }
    (out, diff.change_count, old.len() * width as usize)
}

#[test]
fn scroll_emission_appends_one_line_with_one_scroll_up() {
    let (bytes, residual, full) = assert_scroll_emission_reproduces_frame(
        &[
            "alpha 0",
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
        ],
        &[
            "bravo 1",
            "charlie 2",
            "delta 3",
            "echo 4",
            "foxtrot 5",
            "golf 6",
        ],
    );
    assert_eq!(
        bytes,
        b"\x1b[1;6r\x1b[1S\x1b[r\x1b[H\x1b[5B\x1b[38;2;255;255;255m\x1b[49m\
              golf 6      \rgolf 6      \x1b[0m"
    );
    // Only the new bottom row is left for the cell diff.
    assert!(residual <= 12, "residual {residual} cells of {full}");
}

#[test]
fn scroll_optimization_follows_the_alternate_screen_option() -> io::Result<()> {
    let primary = test_renderer(4, 2);
    assert!(
        !primary.scroll_optimization(),
        "off without the alternate screen"
    );

    let alt_options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: false,
        enable_mouse: false,
        query_capabilities: false,
    };
    let mut alt = Renderer::new_with_writer(4, 2, alt_options, Box::new(io::sink()))?;
    assert_eq!(
        [primary.scroll_optimization(), alt.scroll_optimization()],
        [false, true],
        "scroll optimization must default to matching use_alt_screen"
    );

    alt.set_scroll_optimization(false);
    assert!(!alt.scroll_optimization());

    let mut toggled = test_renderer(4, 2);
    toggled.set_scroll_optimization(true);
    assert!(toggled.scroll_optimization());
    assert_ne!(toggled.scroll_optimization(), alt.scroll_optimization());
    toggled.set_scroll_optimization(false);
    assert_eq!(
        [toggled.scroll_optimization(), alt.scroll_optimization()],
        [false, false]
    );
    Ok(())
}

#[test]
fn test_diff_emit_wide_write_at_last_column_resyncs_cursor() {
    // After a write that reaches the final column, the terminal holds the
    // cursor in pending-wrap state while the writer's tracked column runs
    // past it. A later relative move computed from the stale column lands
    // one cell off (upstream #1296 failure class). The 120-row buffer
    // makes the relative form cheaper than the absolute one, forcing the
    // hazardous path.
    let mut pool = GraphemePool::new();
    let mut old = OptimizedBuffer::new(12, 120);
    let mut new = OptimizedBuffer::new(12, 120);

    old.draw_text_with_pool(&mut pool, 0, 99, "0123456789ab", Style::NONE);
    old.draw_text_with_pool(&mut pool, 0, 100, "qrstuvwxyz..", Style::NONE);
    // Change the last two columns of row 99 to one wide glyph, and one
    // mid-row cell on the following row.
    new.draw_text_with_pool(&mut pool, 0, 99, "0123456789中", Style::NONE);
    new.draw_text_with_pool(&mut pool, 0, 100, "qrstuvwxyZ..", Style::NONE);

    assert_diff_emission_reproduces_frame(&old, &new, &pool);
}

#[test]
fn test_diff_emit_stale_grapheme_id_falls_back_to_spaces() {
    // Upstream PR #1006: a stale pool reference must degrade to blanks,
    // never panic or shift the row.
    let mut pool = GraphemePool::new();
    let old = OptimizedBuffer::new(10, 1);
    let mut new = OptimizedBuffer::new(10, 1);

    let id = pool.intern("👨‍👩‍👧");
    // Free the slot; the cell now holds a stale reference.
    assert!(!pool.decref(id));

    new.set(
        2,
        0,
        Cell {
            content: CellContent::Grapheme(GraphemeId::new(id.pool_id(), 2)),
            fg: Rgba::WHITE,
            bg: Rgba::BLACK,
            attributes: crate::style::TextAttributes::empty(),
            ext: crate::style::ExtendedStyle::NONE,
            ..Cell::default()
        },
    );
    new.set(3, 0, Cell::continuation(Rgba::BLACK));
    new.set(5, 0, Cell::new('x', crate::style::Style::NONE));

    let (w, h) = old.size();
    let mut term = TermModel::new(w, h);
    term.load_frame(&old, &pool);
    let bytes = emit_diff_bytes(&old, &new, &pool);
    term.feed(&bytes);

    // Stale grapheme renders as spaces of its cached width; the later
    // cell still lands at its own column.
    assert_eq!(term.row_text(0), "     x    ");
}

// ============================================
// Capability response wiring
// ============================================

/// Upstream #1034: probe replies delivered to the application were typed
/// into it and, after teardown, into the shell. Real keystrokes around the
/// reply must survive; the reply must not.
#[test]
fn filter_input_keeps_probe_replies_away_from_the_parser() -> Result<(), crate::input::ParseError> {
    use crate::input::{Event, InputParser, KeyCode};

    const MAX_PARSE_ITERS: usize = 32;

    let mut renderer = test_renderer(10, 5);
    // "a", a DA1 reply, Up arrow, "b" — one read, as a terminal delivers it.
    let application_input = renderer.filter_input(b"a\x1b[?62;4c\x1b[Ab");
    assert_eq!(application_input, b"a\x1b[Ab");

    let mut parser = InputParser::new();
    let mut keys = Vec::new();
    let mut offset = 0;
    for _ in 0..=MAX_PARSE_ITERS {
        if offset >= application_input.len() {
            break;
        }
        let (event, consumed) = parser.parse(&application_input[offset..])?;
        if let Event::Key(key) = event {
            keys.push(key.code);
        }
        offset += consumed;
    }
    assert_eq!(offset, application_input.len());
    assert_eq!(
        keys,
        vec![KeyCode::Char('a'), KeyCode::Up, KeyCode::Char('b')]
    );
    Ok(())
}

#[test]
fn take_pending_input_releases_a_lone_escape() {
    let mut renderer = test_renderer(10, 5);
    // A lone ESC could still become a probe reply, so it is held back.
    let held = renderer.filter_input(b"\x1b");
    assert!(held.is_empty(), "expected empty, got {held:?}");
    // On a read timeout no terminator is coming; the key must be released.
    assert_eq!(renderer.take_pending_input(), b"\x1b");
}

/// Upstream PR #877: capability replies arrive after the first frame, so
/// the frame that follows one must be a full repaint — and only that one.
#[test]
fn capability_change_forces_exactly_one_full_repaint() -> io::Result<()> {
    let mut renderer = test_renderer(10, 5);
    let total_cells = 10 * 5;

    // The initial buffers differ from a cleared frame, so the opening
    // frames repaint on their own; settle into the diff path first.
    for _ in 0..3 {
        renderer.present()?;
    }
    assert_eq!(
        renderer.stats().last_frame_cells,
        0,
        "an unchanged frame repaints nothing once settled"
    );

    // DA1 parameter 4 reports sixel support, changing capabilities.
    // Run as outside tmux even if the test shell is in tmux, where DA1 is ignored.
    renderer.capabilities_mut().tmux = false;
    assert!(!renderer.capabilities().sixel);
    let filtered = renderer.filter_input(b"\x1b[?62;4c");
    assert_eq!(filtered, b"", "expected empty, got {filtered:?}");
    assert!(renderer.capabilities().sixel);

    renderer.present()?;
    let repaint_cells = renderer.stats().last_frame_cells;
    assert_eq!(
        repaint_cells, total_cells,
        "the frame after a capability change repaints everything"
    );
    renderer.present()?;
    let after_repaint_cells = renderer.stats().last_frame_cells;
    assert_eq!(
        after_repaint_cells, 0,
        "one capability change costs one repaint, not a repaint per frame"
    );
    assert_ne!(repaint_cells, after_repaint_cells);
    Ok(())
}

/// `Renderer::new` registers the resume handler, so the repaint flag has an
/// owner before any frame is drawn. Which `SIGCONT` handler ends up
/// installed no longer depends on call order — `terminal::suspend` refuses
/// to let the weaker one replace the stronger — but arming still requires
/// raw mode, and saying so beats pretending it worked.
// Unix-only: the restore handlers need termios and signals; elsewhere
// arming reports `Unsupported` instead of `InvalidInput`.
#[cfg(unix)]
#[test]
fn suspend_handler_arming_follows_the_resume_handler() -> io::Result<()> {
    let mut renderer = test_renderer(10, 5);
    assert!(
        resume_handler_installed(),
        "Renderer::new must install the resume handler first"
    );

    let Err(error) = renderer.install_suspend_handler() else {
        return Err(io::Error::other(
            "arming without raw mode must fail instead of pretending",
        ));
    };
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(!renderer.is_raw_mode());
    assert!(resume_handler_installed());
    Ok(())
}

#[test]
fn split_footer_replay_reset_options_default_keeps_saved_lines() {
    let default = SplitFooterReplayResetOptions::default();
    assert!(!default.clear_saved_lines);
    assert_eq!(SplitFooterReplayResetOptions::new(), default);
    let clearing = SplitFooterReplayResetOptions::new().with_clear_saved_lines(true);
    assert!(clearing.clear_saved_lines);
    assert_eq!(clearing.with_clear_saved_lines(false), default);
}

#[test]
fn replay_reset_with_options_refuses_a_renderer_without_a_footer() -> io::Result<()> {
    let mut renderer = test_renderer(20, 5);
    for clear_saved_lines in [false, true] {
        let options =
            SplitFooterReplayResetOptions::new().with_clear_saved_lines(clear_saved_lines);
        let Err(with_error) = renderer.reset_split_footer_for_replay_with(options) else {
            return Err(io::Error::other(
                "a renderer without a footer refuses the reset",
            ));
        };
        let Err(bool_error) = renderer.reset_split_footer_for_replay(clear_saved_lines) else {
            return Err(io::Error::other(
                "a renderer without a footer refuses the reset",
            ));
        };
        assert_eq!(with_error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(bool_error.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(
            with_error.to_string(),
            "resetting the footer for replay needs split-footer mode"
        );
        assert_eq!(with_error.to_string(), bool_error.to_string());
    }
    assert!(!renderer.is_split_footer());
    Ok(())
}
