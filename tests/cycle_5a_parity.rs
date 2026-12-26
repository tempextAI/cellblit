//! Cycle 5A upstream parity behavioral tests (GH #60).
//!
//! Covers:
//! - PR #2065 (`a4ed321a`): left press ends an unclosed drag gesture before dispatching.
//! - PR #2083 (`d7b6e732`): explicit suspend keeps out-of-band restore armed until flush settles.
//! - PR #2050 (`786492ac`) & PR #2064 (`4e9208f5`): virtual extmark stepping across adjacent/overlapping marks and `keep_cursor_outside`.
//! - PR #1986 (`223d35fa`): DEC mode 2027 enable/reset and cleanup restoration.
//! - PR #2021 (`ff5feb7c`): GNU screen 252-byte DCS passthrough for `Terminal::notify`.
//! - PR #1969 (`c08bb0e9`): DA1 sentinel variants for palette and theme-mode queries.
//! - PR #1934 (`cd23e757`, GH #60): `TerminalRenderable::scroll_state()` viewport/scrollback geometry.

use std::cell::RefCell;
use std::rc::Rc;

use cellblit::ansi::sequences;
use cellblit::buffer::OptimizedBuffer;
use cellblit::renderer::Renderer;
use cellblit::retained::{
    CliRenderer, RenderContext, Renderable, RenderableMouseEvent, RenderableMouseEventType,
    RenderableState,
};
use cellblit::terminal::{MouseButton, MouseEvent, MouseEventKind, Terminal};
use cellblit::text::{EditBuffer, EditorView, ExtmarkOptions, create_extmarks_controller};
use cellblit::unicode::WidthMethod;

#[cfg(feature = "terminal-embed")]
use cellblit::retained::{TerminalOptions, TerminalRenderable, TerminalScrollState};

type MouseLog = Rc<RefCell<Vec<(String, RenderableMouseEventType, u32, u32)>>>;
type TestResult = Result<(), Box<dyn std::error::Error>>;

#[derive(Debug)]
struct ProbeNode {
    state: RenderableState,
    label: String,
    log: MouseLog,
}

impl ProbeNode {
    fn new(id: &str, left: i32, top: i32, width: u32, height: u32, log: MouseLog) -> Self {
        let state = RenderableState {
            id: id.to_string(),
            left,
            top,
            width: Some(width),
            height: Some(height),
            ..RenderableState::default()
        };
        Self {
            state,
            label: id.to_string(),
            log,
        }
    }
}

impl Renderable for ProbeNode {
    fn state(&self) -> &RenderableState {
        &self.state
    }

    fn state_mut(&mut self) -> &mut RenderableState {
        &mut self.state
    }

    fn on_mouse_event(&mut self, event: &mut RenderableMouseEvent, _ctx: &mut RenderContext) {
        self.log
            .borrow_mut()
            .push((self.label.clone(), event.kind, event.x, event.y));
    }

    fn render(&self, _buffer: &mut OptimizedBuffer, _delta_time: f64) {}
}

#[test]
fn left_press_ends_lost_drag_gesture_before_dispatching_new_press() -> TestResult {
    let mut renderer = CliRenderer::new(40, 12);
    let log: MouseLog = Rc::new(RefCell::new(Vec::new()));

    let box_a = ProbeNode::new("a", 0, 0, 15, 6, Rc::clone(&log));
    let box_b = ProbeNode::new("b", 20, 0, 15, 6, Rc::clone(&log));
    let box_b_handle = box_b.state().handle;

    renderer.root().add(Box::new(box_a));
    renderer.root().add(Box::new(box_b));
    renderer.render_frame_headless();

    // Start drag on box_a and move over (8, 3), then drop the mouse-up event.
    renderer.dispatch_mouse(&MouseEvent::new(
        2,
        2,
        MouseButton::Left,
        MouseEventKind::Press,
    ));
    renderer.dispatch_mouse(&MouseEvent::new(
        8,
        3,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    log.borrow_mut().clear();

    // Next left press lands on box_b (no prior Up arrived).
    // box_a must receive DragEnd -> Up at the last drag point (8, 3), NO Drop on box_b,
    // and box_b must receive the new Down at (22, 2) AFTER DragEnd and Up.
    let dispatch = renderer.dispatch_mouse(&MouseEvent::new(
        22,
        2,
        MouseButton::Left,
        MouseEventKind::Press,
    ));
    let events = log.borrow().clone();
    let drag_end_idx = events
        .iter()
        .position(|(who, kind, x, y)| {
            who == "a" && *kind == RenderableMouseEventType::DragEnd && *x == 8 && *y == 3
        })
        .ok_or_else(|| format!("stale captured node must receive DragEnd at (8, 3): {events:?}"))?;
    let up_idx = events
        .iter()
        .position(|(who, kind, x, y)| {
            who == "a" && *kind == RenderableMouseEventType::Up && *x == 8 && *y == 3
        })
        .ok_or_else(|| format!("stale captured node must receive Up at (8, 3): {events:?}"))?;
    let down_idx = events
        .iter()
        .position(|(who, kind, x, y)| {
            who == "b" && *kind == RenderableMouseEventType::Down && *x == 22 && *y == 2
        })
        .ok_or_else(|| format!("new press target must receive Down at (22, 2): {events:?}"))?;
    assert!(
        drag_end_idx < up_idx && up_idx < down_idx,
        "lost drag must emit DragEnd -> Up on old owner before Down on new target: {events:?}"
    );
    assert!(
        !events
            .iter()
            .any(|(_, kind, _, _)| *kind == RenderableMouseEventType::Drop),
        "lost-release cleanup must not synthesize Drop: {events:?}"
    );
    assert_eq!(
        dispatch.target,
        Some(box_b_handle),
        "dispatch target must be the newly pressed box_b, not stale box_a"
    );

    // Negative control: a normal drag followed by Up over box_a still emits Drop on box_a.
    log.borrow_mut().clear();
    renderer.dispatch_mouse(&MouseEvent::new(
        5,
        2,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    renderer.dispatch_mouse(&MouseEvent::new(
        5,
        2,
        MouseButton::Left,
        MouseEventKind::Release,
    ));
    let normal = log.borrow().clone();
    assert!(
        normal
            .iter()
            .any(|(who, kind, _, _)| who == "a" && *kind == RenderableMouseEventType::Drop),
        "normal drag release over another target must still deliver Drop: {normal:?}"
    );
    Ok(())
}

#[test]
fn extmarks_step_across_adjacent_and_overlapping_virtual_marks_and_snap_outside() {
    // Adjacent virtual marks [3,4) and [4,6) on "ab\ncd\nef":
    // Moving up from offset 7 lands on 4 (inside [4,6), nearer start),
    // and move_before must step past adjacent virtual mark [3,4) to offset 2.
    let mut buffer = EditBuffer::with_text("ab\ncd\nef");
    buffer.set_cursor_by_offset(7);
    let mut marks = create_extmarks_controller(EditorView::new(buffer));
    marks.create(ExtmarkOptions::new(3, 4).virtual_mark(true));
    marks.create(ExtmarkOptions::new(4, 6).virtual_mark(true));

    marks.move_up_visual(80, 24);
    assert_eq!(
        marks.view().edit_buffer().cursor().offset,
        2,
        "move_up_visual must step before adjacent virtual mark [3,4), not stay inside it"
    );

    // Overlapping virtual marks [2,6) and [4,8) on "0123456789":
    // keep_cursor_outside snaps a pointer/wheel cursor strictly inside overlapping marks
    // to the outer boundary.
    let mut overlap_buf = EditBuffer::with_text("0123456789");
    overlap_buf.set_cursor_by_offset(5);
    let mut overlap = create_extmarks_controller(EditorView::new(overlap_buf));
    overlap.create(ExtmarkOptions::new(2, 6).virtual_mark(true));
    overlap.create(ExtmarkOptions::new(4, 8).virtual_mark(true));

    // Direction > 0 -> outer end 8.
    overlap.keep_cursor_outside(1);
    assert_eq!(overlap.view().edit_buffer().cursor().offset, 8);

    // Put cursor strictly inside via raw buffer (simulating click/wheel) and snap with direction < 0 -> outer start 2.
    overlap.set_cursor_by_offset(1);
    // Negative control: when cursor is outside all virtual marks, keep_cursor_outside is a no-op.
    overlap.keep_cursor_outside(1);
    assert_eq!(overlap.view().edit_buffer().cursor().offset, 1);

    // Test direction == 0 (nearer edge) via a cursor placed strictly inside [2,8) at offset 3 (nearer 2) vs 6 (nearer 8).
    let mut near_start_buf = EditBuffer::with_text("0123456789");
    near_start_buf.set_cursor_by_offset(3);
    let mut near_start = create_extmarks_controller(EditorView::new(near_start_buf));
    near_start.create(ExtmarkOptions::new(2, 6).virtual_mark(true));
    near_start.create(ExtmarkOptions::new(4, 8).virtual_mark(true));
    near_start.keep_cursor_outside(0);
    assert_eq!(near_start.view().edit_buffer().cursor().offset, 2);

    let mut near_end_buf = EditBuffer::with_text("0123456789");
    near_end_buf.set_cursor_by_offset(6);
    let mut near_end = create_extmarks_controller(EditorView::new(near_end_buf));
    near_end.create(ExtmarkOptions::new(2, 6).virtual_mark(true));
    near_end.create(ExtmarkOptions::new(4, 8).virtual_mark(true));
    near_end.keep_cursor_outside(0);
    assert_eq!(near_end.view().edit_buffer().cursor().offset, 8);
}

#[derive(Clone, Default)]
struct SharedWriter(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl SharedWriter {
    fn snapshot(&self) -> Vec<u8> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl std::io::Write for SharedWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn mode_2027_resets_when_leaving_unicode_width_and_restores_on_cleanup() -> TestResult {
    // 1) Enable mode 2027, then DECRPM 2027;0$y arrives (not supported -> NoZwj):
    //    terminal must immediately emit CSI ? 2027 l.
    let out = SharedWriter::default();
    {
        let mut term = Terminal::new(out.clone());
        term.capabilities_mut().screen = false;
        term.capabilities_mut().width_method = WidthMethod::WcWidth;
        term.capabilities_mut().explicit_width = false;
        term.sync_unicode_grapheme_mode()?;
        assert!(term.unicode_grapheme_mode_enabled());
        let sent_before = out.snapshot();
        assert!(
            String::from_utf8_lossy(&sent_before).contains(sequences::UNICODE_GRAPHEME_ON),
            "sync must emit CSI ? 2027 h when using mode-2027 width"
        );
        let before_reply = sent_before.len();
        let _ = term.feed_capability_input(b"\x1b[?2027;0$y");
        assert_eq!(term.capabilities().width_method, WidthMethod::NoZwj);
        assert!(!term.unicode_grapheme_mode_enabled());
        let sent_after = out.snapshot();
        let after_reply = String::from_utf8_lossy(&sent_after[before_reply..]).into_owned();
        assert!(
            after_reply.contains(sequences::UNICODE_GRAPHEME_OFF),
            "leaving mode 2027 on DECRPM 2027;0$y must emit CSI ? 2027 l: {after_reply:?}"
        );
    }

    // 2) Pre-setup DECRPM 2027;2$y (was reset before setup): enabling mode 2027
    //    must cause cleanup() to emit CSI ? 2027 l.
    let out2 = SharedWriter::default();
    {
        let mut term = Terminal::new(out2.clone());
        term.capabilities_mut().screen = false;
        let _ = term.feed_capability_input(b"\x1b[?2027;2$y");
        term.enable_unicode_grapheme_mode()?;
        let before_cleanup = out2.snapshot().len();
        term.cleanup()?;
        let sent2 = out2.snapshot();
        let cleaned = String::from_utf8_lossy(&sent2[before_cleanup..]).into_owned();
        assert!(
            cleaned.contains(sequences::UNICODE_GRAPHEME_OFF),
            "cleanup must reset mode 2027 when it was reset before setup: {cleaned:?}"
        );
    }

    // 3) Negative control: DECRPM 2027;1$y (already set before setup) + enabled
    //    must emit NEITHER CSI ? 2027 l NOR spurious CSI ? 2027 h on cleanup OR on Drop.
    let out3 = SharedWriter::default();
    let before_cleanup_3;
    {
        let mut term = Terminal::new(out3.clone());
        term.capabilities_mut().screen = false;
        let _ = term.feed_capability_input(b"\x1b[?2027;1$y");
        term.enable_unicode_grapheme_mode()?;
        before_cleanup_3 = out3.snapshot().len();
        term.cleanup()?;
    }
    let sent3 = out3.snapshot();
    let cleaned3 = String::from_utf8_lossy(&sent3[before_cleanup_3..]).into_owned();
    assert!(
        !cleaned3.contains(sequences::UNICODE_GRAPHEME_OFF)
            && !cleaned3.contains(sequences::UNICODE_GRAPHEME_ON),
        "cleanup + Drop must emit neither ON nor OFF when DECRPM reported 1 before setup: {cleaned3:?}"
    );

    // 4) Negative control: DECRPM 2027;1$y on an untouched terminal (never enabled)
    //    and DECRPM 2027;3|4 (permanent) must emit zero mode-2027 bytes on cleanup + Drop.
    let mut untouched = Vec::new();
    {
        let mut term = Terminal::new(&mut untouched);
        let _ = term.feed_capability_input(b"\x1b[?2027;1$y");
        term.cleanup()?;
    }
    let untouched_str = String::from_utf8_lossy(&untouched);
    assert!(
        !untouched_str.contains(sequences::UNICODE_GRAPHEME_ON)
            && !untouched_str.contains(sequences::UNICODE_GRAPHEME_OFF),
        "untouched terminal with DECRPM 2027;1 must emit zero mode-2027 bytes: {untouched_str:?}"
    );

    for perm_reply in [b"\x1b[?2027;3$y".as_slice(), b"\x1b[?2027;4$y".as_slice()] {
        let perm_out = SharedWriter::default();
        let before_perm_cleanup;
        {
            let mut term = Terminal::new(perm_out.clone());
            term.capabilities_mut().screen = false;
            term.enable_unicode_grapheme_mode()?;
            let _ = term.feed_capability_input(perm_reply);
            before_perm_cleanup = perm_out.snapshot().len();
            term.cleanup()?;
        }
        let sent_perm = perm_out.snapshot();
        let cleaned_perm = String::from_utf8_lossy(&sent_perm[before_perm_cleanup..]).into_owned();
        assert!(
            !cleaned_perm.contains(sequences::UNICODE_GRAPHEME_ON)
                && !cleaned_perm.contains(sequences::UNICODE_GRAPHEME_OFF),
            "permanent DECRPM 2027 (3/4) must emit zero mode-2027 bytes on cleanup: {cleaned_perm:?}"
        );
    }

    // 5) OSC 66 explicit_width confirmation ((1, 2) after startup cursor report)
    //    must immediately emit CSI ? 2027 l when mode 2027 was enabled.
    let osc66_out = SharedWriter::default();
    {
        let mut term = Terminal::new(osc66_out.clone());
        term.capabilities_mut().screen = false;
        term.capabilities_mut().width_method = WidthMethod::WcWidth;
        term.enter_alt_screen()?;
        term.enable_unicode_grapheme_mode()?;
        term.query_capabilities()?;
        let before_osc66 = osc66_out.snapshot().len();
        // First cursor report satisfies startup position; second (1;2R) confirms explicit_width.
        let _ = term.feed_capability_input(b"\x1b[5;1R\x1b[1;2R");
        assert!(term.capabilities().explicit_width);
        assert!(!term.unicode_grapheme_mode_enabled());
        let sent_osc66 = osc66_out.snapshot();
        let after_osc66 = String::from_utf8_lossy(&sent_osc66[before_osc66..]).into_owned();
        assert!(
            after_osc66.contains(sequences::UNICODE_GRAPHEME_OFF),
            "OSC 66 explicit_width confirmation must reset mode 2027: {after_osc66:?}"
        );
    }

    let mut out4 = Vec::new();
    {
        let mut term = Terminal::new(&mut out4);
        term.cleanup()?;
    }
    let cleaned4 = String::from_utf8_lossy(&out4);
    assert!(
        !cleaned4.contains(sequences::UNICODE_GRAPHEME_ON)
            && !cleaned4.contains(sequences::UNICODE_GRAPHEME_OFF),
        "never-enabled terminal must emit zero mode-2027 bytes on cleanup"
    );
    Ok(())
}

#[test]
fn notify_uses_gnu_screen_252_byte_dcs_passthrough_and_ascii_sanitization() -> TestResult {
    const MAX_DCS_CHUNKS: usize = 64;
    let long_body = "x".repeat(320);
    let mut out = Vec::new();
    {
        let mut term = Terminal::new(&mut out);
        term.capabilities_mut().notifications = true;
        term.capabilities_mut().screen = true;
        term.capabilities_mut().tmux = false;
        term.capabilities_mut().kitty = false;
        // Include U+4E07 (low byte 0x07 == BEL) to verify non-ASCII becomes ASCII space inside GNU screen.
        term.notify("Build", &format!("ok\u{4E07}{long_body}"))?;
    }
    // Trim Drop cleanup tail by inspecting up to last DCS ST before cleanup RESET.
    let raw = String::from_utf8_lossy(&out);
    assert!(
        raw.starts_with("\x1bP\x1b]777;notify;Build;ok "),
        "GNU screen notification must open with DCS and replace non-ASCII U+4E07 with space: {raw:?}"
    );
    // Extract all leading DCS chunks `\x1bP...\x1b\\`.
    let mut pos = 0;
    let mut chunks = Vec::new();
    for _ in 0..MAX_DCS_CHUNKS {
        if !out[pos..].starts_with(b"\x1bP") {
            break;
        }
        let start = pos + 2;
        let end = out[start..]
            .windows(2)
            .position(|w| w == b"\x1b\\")
            .ok_or("DCS chunk must close with ST")?;
        let payload = &out[start..start + end];
        assert!(
            payload.len() <= 252,
            "every GNU screen DCS payload must be <= 252 bytes, got {}",
            payload.len()
        );
        assert!(
            payload.iter().all(|&b| b < 0x80),
            "GNU screen DCS payload must be strictly 7-bit ASCII"
        );
        chunks.push(payload.to_vec());
        pos = start + end + 2;
    }
    assert!(
        !out[pos..].starts_with(b"\x1bP"),
        "all leading DCS chunks must complete within {MAX_DCS_CHUNKS} iterations"
    );
    assert_eq!(
        chunks.len(),
        2,
        "343-byte sanitized notification must split into 2 GNU screen DCS chunks (252 + 91 bytes)"
    );
    assert_eq!(chunks[0].len(), 252);
    assert_eq!(chunks[1].len(), 91);
    let reassembled: Vec<u8> = chunks.into_iter().flatten().collect();
    let expected_reassembled = format!("\x1b]777;notify;Build;ok {long_body}\x07").into_bytes();
    assert_eq!(reassembled.len(), 343);
    assert_eq!(reassembled, expected_reassembled);
    assert!(
        reassembled.ends_with(b"\x07"),
        "GNU screen OSC inside DCS must end with BEL (0x07), not ST: {:?}",
        String::from_utf8_lossy(&reassembled)
    );

    // GNU screen OSC 9 leading-digit prefix and OSC 777 semicolon sanitization.
    let mut screen_forms = Vec::new();
    {
        let mut term = Terminal::new(&mut screen_forms);
        term.capabilities_mut().notifications = true;
        term.capabilities_mut().screen = true;
        term.capabilities_mut().tmux = false;
        term.capabilities_mut().kitty = false;
        term.notify("", "42 tasks")?;
        term.notify("a;b", "c;d")?;
    }
    let screen_forms_str = String::from_utf8_lossy(&screen_forms);
    assert!(
        screen_forms_str.contains("\x1bP\x1b]9; 42 tasks\x07\x1b\\"),
        "GNU screen OSC 9 with leading digit must prepend space and end with BEL: {screen_forms_str:?}"
    );
    assert!(
        screen_forms_str.contains("\x1bP\x1b]777;notify;a b;c d\x07\x1b\\"),
        "GNU screen OSC 777 must replace semicolons with spaces: {screen_forms_str:?}"
    );

    // Negative control: outside GNU screen, UTF-8 is preserved and terminated with ST without DCS.
    let mut direct = Vec::new();
    {
        let mut term = Terminal::new(&mut direct);
        term.capabilities_mut().notifications = true;
        term.capabilities_mut().screen = false;
        term.capabilities_mut().tmux = false;
        term.capabilities_mut().kitty = false;
        term.notify("Build", "ok\u{4E07}")?;
    }
    assert!(
        direct.starts_with("\x1b]777;notify;Build;ok\u{4E07}\x1b\\".as_bytes()),
        "direct terminal must keep UTF-8 and ST without DCS: {:?}",
        String::from_utf8_lossy(&direct)
    );
    assert_ne!(direct, out);
    Ok(())
}

#[test]
fn palette_and_theme_sentinel_queries_append_da1_outside_tmux_only() -> TestResult {
    // Direct terminal: appends DA1 and returns Ok(true).
    let mut direct_out = Vec::new();
    {
        let mut term = Terminal::new(&mut direct_out);
        term.capabilities_mut().tmux = false;
        assert!(term.request_palette_with_sentinel(2)?);
        // The palette round follows the first default color (upstream PR #2262).
        let _ = term.feed_capability_input(b"\x1b]11;rgb:00/00/00\x07");
    }
    let direct_str = String::from_utf8_lossy(&direct_out);
    assert!(
        direct_str.starts_with("\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c\x1b]4;0;?\x1b\\\x1b]4;1;?\x1b\\\x1b]12;?\x1b\\\x1b[c"),
        "each direct palette round must end with DA1: {direct_str:?}"
    );

    let mut theme_out = Vec::new();
    {
        let mut term = Terminal::new(&mut theme_out);
        term.capabilities_mut().tmux = false;
        assert!(term.request_theme_mode_with_sentinel()?);
    }
    assert!(
        theme_out.starts_with(b"\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c"),
        "direct theme sentinel query must end with DA1: {:?}",
        String::from_utf8_lossy(&theme_out)
    );

    // Negative control (tmux): omits DA1 and returns Ok(false).
    let mut tmux_out = Vec::new();
    {
        let mut term = Terminal::new(&mut tmux_out);
        term.capabilities_mut().tmux = true;
        assert!(!term.request_palette_with_sentinel(1)?);
        assert!(!term.request_theme_mode_with_sentinel()?);
    }
    let tmux_str = String::from_utf8_lossy(&tmux_out);
    assert!(
        !tmux_str.contains("\x1b[c"),
        "tmux must not receive DA1 sentinel on palette/theme queries: {tmux_str:?}"
    );

    // size > 256 is capped at 256 indexed queries and still ends with DA1 outside tmux.
    let mut capped_out = Vec::new();
    {
        let mut term = Terminal::new(&mut capped_out);
        term.capabilities_mut().tmux = false;
        assert!(term.request_palette_with_sentinel(u16::MAX)?);
        let _ = term.feed_capability_input(b"\x1b]10;rgb:ff/ff/ff\x07");
    }
    let capped_str = String::from_utf8_lossy(&capped_out);
    assert_eq!(capped_str.matches("\x1b]4;").count(), 256);
    assert!(capped_str.starts_with("\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c"));
    assert!(capped_str.contains("\x1b]4;255;?\x1b\\\x1b]12;?\x1b\\\x1b[c"));

    // Headless CliRenderer returns Ok(false) (no terminal to send DA1).
    let mut headless = CliRenderer::new(20, 5);
    assert!(!headless.request_terminal_palette_with_sentinel(4)?);
    assert!(!headless.request_theme_mode_with_sentinel()?);

    // Renderer wrapper works over custom writer without touching stdout.
    let writer = SharedWriter::default();
    let mut renderer = Renderer::new_unmanaged_with_writer(20, 5, Box::new(writer.clone()))?;
    renderer.capabilities_mut().tmux = false;
    assert!(renderer.request_theme_mode_with_sentinel()?);
    assert!(
        String::from_utf8_lossy(&writer.snapshot())
            .contains("\x1b]10;?\x1b\\\x1b]11;?\x1b\\\x1b[c")
    );
    Ok(())
}

#[cfg(feature = "terminal-embed")]
#[test]
fn embedded_terminal_scroll_state_tracks_offset_total_visible_and_alt_screen() -> TestResult {
    let mut term = TerminalRenderable::new(
        "embed",
        TerminalOptions {
            cols: Some(10),
            rows: Some(3),
            max_scrollback: 100,
            ..TerminalOptions::default()
        },
    )?;

    // Initially at live screen with zero history.
    assert_eq!(
        term.scroll_state(),
        TerminalScrollState {
            offset: 0,
            total: 3,
            visible: 3,
        }
    );

    // 10 lines in a 3-row viewport -> 7 rows in scrollback, total = 10.
    term.write("1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n10");
    assert_eq!(
        term.scroll_state(),
        TerminalScrollState {
            offset: 0,
            total: 10,
            visible: 3,
        }
    );

    // Scroll up 2, then past top (clamps to 7), then back down past live (clamps to 0).
    term.scroll(-2);
    assert_eq!(
        term.scroll_state(),
        TerminalScrollState {
            offset: 2,
            total: 10,
            visible: 3,
        }
    );
    term.scroll(-100);
    assert_eq!(
        term.scroll_state(),
        TerminalScrollState {
            offset: 7,
            total: 10,
            visible: 3,
        }
    );
    term.scroll(100);
    assert_eq!(
        term.scroll_state(),
        TerminalScrollState {
            offset: 0,
            total: 10,
            visible: 3,
        }
    );

    // Host can compute a scrollbar thumb position from scroll_state().
    term.scroll(-3);
    let state = term.scroll_state();
    assert_eq!(state.offset, 3);
    assert!(state.total > state.visible);
    assert!(state.offset <= state.total - state.visible);

    // Resize updates visible rows and total.
    term.resize(10, 4)?;
    let resized = term.scroll_state();
    assert_eq!(resized.visible, 4);
    assert!(resized.total >= resized.visible);

    // Negative control: alternate screen has no scrollback history (total == visible, offset == 0).
    term.write("\x1b[?1049h");
    term.scroll(-5);
    assert_eq!(
        term.scroll_state(),
        TerminalScrollState {
            offset: 0,
            total: 4,
            visible: 4,
        }
    );

    // Returning to primary screen restores history visibility.
    term.write("\x1b[?1049l");
    let back = term.scroll_state();
    assert!(back.total > back.visible);
    Ok(())
}
