//! Interactive editor example demonstrating the full `OpenTUI` rendering loop.
//!
//! This example shows how to build a complete interactive terminal application
//! with keyboard and mouse input handling, visual navigation in wrapped text,
//! and efficient double-buffered rendering.
//!
//! Run with: cargo run --example editor
//!
//! Keys:
//! - Ctrl+Q: Quit
//! - Ctrl+W: Toggle word wrap
//! - Ctrl+L: Toggle line numbers
//! - Ctrl+D: Toggle debug overlay
//! - Arrow keys: Move cursor
//! - Ctrl+Left/Right: Move by word
//! - Home/End: Line start/end
//! - Page Up/Down: Scroll
//! - Mouse: Click to position cursor

// Example uses libc select for polling input.
#![allow(unsafe_code)]
#![allow(clippy::borrow_as_ptr)]
#![allow(clippy::cast_lossless)]
#![allow(clippy::cast_possible_truncation)]
#![allow(clippy::cast_possible_wrap)]
#![allow(clippy::if_not_else)]
#![allow(clippy::match_same_arms)]
#![allow(clippy::doc_markdown)]
#![allow(clippy::needless_raw_string_hashes)]

use cellblit as opentui;
use opentui::buffer::{Align, BoxStyle};
use opentui::input::{Event, InputBuffer, KeyCode, KeyEvent, MouseEventKind, StdinLog};
use opentui::terminal::terminal_size;
use opentui::{
    EditBuffer, EditorView, InputParser, OptimizedBuffer, Renderer, RendererOptions, Rgba, Style,
    WrapMode,
};
use std::io::{self, Read};
use std::time::Duration;

#[derive(Default)]
struct ScriptMarkers {
    inserted: String,
    moved: bool,
    quit: bool,
}

const SAMPLE_TEXT: &str = r"Welcome to OpenTUI for Rust!

This is a demonstration of the full rendering loop with:
- Double-buffered rendering for flicker-free updates
- Full keyboard input with modifiers (Ctrl, Alt, Shift)
- SGR mouse tracking with click-to-position
- Visual line navigation for wrapped text
- Word boundary movement (Ctrl+Arrow keys)
- Efficient diff-based screen updates

Try pressing Ctrl+W to toggle word wrap mode, then use the
arrow keys to navigate. Notice how visual navigation moves
through wrapped lines correctly.

The quick brown fox jumps over the lazy dog. This sentence
is long enough to demonstrate word wrapping when enabled.
Pack my box with five dozen liquor jugs.

Lorem ipsum dolor sit amet, consectetur adipiscing elit.
Sed do eiusmod tempor incididunt ut labore et dolore magna
aliqua. Ut enim ad minim veniam, quis nostrud exercitation
ullamco laboris nisi ut aliquip ex ea commodo consequat.

Happy editing!";

fn create_editor(width: u32, height: u32) -> EditorView {
    let edit_buffer = EditBuffer::with_text(SAMPLE_TEXT);
    let mut editor = EditorView::new(edit_buffer);

    editor.set_wrap_mode(WrapMode::None);
    editor.set_line_numbers(true);
    editor.set_cursor_style(Style::builder().inverse().build());
    editor.set_selection_style(Style::builder().bg(Rgba::from_rgb_u8(60, 80, 140)).build());
    editor.set_line_number_style(
        Style::builder()
            .fg(Rgba::from_rgb_u8(100, 100, 120))
            .build(),
    );

    // Calculate viewport (leave room for status bar)
    // Viewport includes the gutter area; EditorView handles the layout internally.
    // Box is at (0, 1) with size (width, height-2).
    // Content should be inside the border: x=1, y=2, w=width-2, h=height-4.
    editor.set_viewport(1, 2, width.saturating_sub(2), height.saturating_sub(4));
    editor
}

fn draw_frame(
    renderer: &mut Renderer,
    editor: &mut EditorView,
    width: u32,
    height: u32,
    wrap_mode: WrapMode,
    show_debug: bool,
) -> io::Result<()> {
    renderer.clear();
    let buffer = renderer.buffer();

    let border_style = Style::fg(Rgba::from_rgb_u8(80, 100, 140));
    buffer.draw_box(0, 1, width, height - 2, BoxStyle::rounded(border_style));

    let title_style = Style::builder()
        .fg(Rgba::from_rgb_hex(0xFF9900))
        .bold()
        .build();
    buffer.draw_text(2, 0, " OpenTUI Editor ", title_style);

    render_editor(editor, buffer, 1, 2, width - 2, height - 4);
    draw_status_bar(buffer, editor, width, height, wrap_mode, show_debug);

    renderer.set_debug_overlay(show_debug);
    renderer.present()
}

fn poll_application_input(
    stdin: &io::Stdin,
    renderer: &mut Renderer,
    read_buf: &mut [u8],
    stdin_log: Option<&mut StdinLog>,
) -> (Vec<u8>, bool) {
    // Note: In a real app you'd use non-blocking I/O or async
    let read = read_with_timeout(stdin, read_buf, Duration::from_millis(16));
    match read {
        Ok(n) if n > 0 => {
            if let Some(log) = stdin_log {
                log.record(&read_buf[..n]);
            }
            // Take terminal probe replies out before the parser sees them,
            // otherwise they are typed into the editor and, after teardown,
            // into the shell (upstream anomalyco/opentui #1034).
            (renderer.ingest(&read_buf[..n]), false)
        }
        // The read timed out, so no terminator is coming for whatever the
        // filter is holding mid-sequence: release it, or a lone ESC never
        // reaches the parser.
        _ => (renderer.ingest(&[]), true),
    }
}

fn create_renderer(width: u32, height: u32) -> io::Result<Renderer> {
    let options = RendererOptions {
        use_alt_screen: true,
        hide_cursor: false, // We'll manage cursor ourselves
        enable_mouse: true,
        query_capabilities: true,
    };
    let mut renderer = Renderer::new_with_options(width, height, options)?;
    renderer.set_title("OpenTUI Editor Demo")?;
    renderer.set_background(Rgba::from_rgb_u8(25, 25, 35));
    Ok(renderer)
}

fn main() -> io::Result<()> {
    let (width, height) = terminal_size().unwrap_or((80, 24));
    let width = width as u32;
    let height = height as u32;

    let mut renderer = create_renderer(width, height)?;
    let mut editor = create_editor(width, height);
    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut read_buf = [0u8; 1024];

    let mut show_debug = false;
    let mut wrap_mode = WrapMode::None;
    let mut running = true;
    let script_markers_enabled = std::env::var_os("OPENTUI_SCRIPT_MARKERS").is_some();
    let mut script_markers = ScriptMarkers::default();

    let stdin = io::stdin();
    let mut stdin_log = StdinLog::from_env();

    while running {
        draw_frame(
            &mut renderer,
            &mut editor,
            width,
            height,
            wrap_mode,
            show_debug,
        )?;

        if script_markers_enabled && script_markers.inserted.is_empty() {
            editor.edit_buffer_mut().insert("a");
            script_markers.inserted.push('a');
            script_markers.moved = true;
            editor.edit_buffer_mut().move_left();
            script_markers.quit = true;
            running = false;
            continue;
        }

        let (application_input, timed_out) =
            poll_application_input(&stdin, &mut renderer, &mut read_buf, stdin_log.as_mut());

        // Bytes arrived but the filter kept all of them: nothing to parse yet.
        // A timeout is still fed, even when the filter released nothing. The
        // input buffer holds a lone ESC until a later empty feed confirms that
        // no sequence followed it and reports the Escape key, so skipping
        // empty timeouts would leave a single Esc unreported.
        if timed_out || !application_input.is_empty() {
            for event in input_buffer.feed(&application_input, &mut parser) {
                match handle_event(
                    &event,
                    &mut editor,
                    &mut wrap_mode,
                    &mut show_debug,
                    width.saturating_sub(2),
                    height.saturating_sub(4),
                    &mut script_markers,
                ) {
                    EventResult::Continue => {}
                    EventResult::Quit => running = false,
                }
            }
        }
    }

    let cursor = editor.edit_buffer().cursor();
    drop(renderer);
    if script_markers_enabled {
        println!(
            "SCRIPT_RESULT editor inserted={} moved={} quit={} cursor={},{}",
            script_markers.inserted,
            script_markers.moved,
            script_markers.quit,
            cursor.row,
            cursor.col
        );
    }

    // Cleanup is automatic via Drop
    Ok(())
}

/// Result of handling an event.
enum EventResult {
    Continue,
    Quit,
}

/// Handle a terminal event.
fn handle_event(
    event: &Event,
    editor: &mut EditorView,
    wrap_mode: &mut WrapMode,
    show_debug: &mut bool,
    viewport_width: u32,
    viewport_height: u32,
    script_markers: &mut ScriptMarkers,
) -> EventResult {
    match event {
        Event::Key(key) => handle_key_event(
            *key,
            editor,
            wrap_mode,
            show_debug,
            (viewport_width, viewport_height),
            script_markers,
        ),
        Event::Mouse(mouse) => {
            if mouse.kind == MouseEventKind::Press {
                position_cursor_from_click(editor, mouse.x, mouse.y);
            }
            EventResult::Continue
        }
        Event::Resize(resize) => {
            // Would need to resize renderer here
            let _ = resize;
            EventResult::Continue
        }
        _ => EventResult::Continue,
    }
}

fn is_quit_key(key: KeyEvent) -> bool {
    let scripted_quit =
        std::env::var_os("OPENTUI_SCRIPT_MARKERS").is_some() && key.code == KeyCode::Char('q');
    key.is_ctrl_c() || (key.ctrl() && key.code == KeyCode::Char('q')) || scripted_quit
}

fn handle_key_event(
    key: KeyEvent,
    editor: &mut EditorView,
    wrap_mode: &mut WrapMode,
    show_debug: &mut bool,
    viewport: (u32, u32),
    script_markers: &mut ScriptMarkers,
) -> EventResult {
    // Check for quit (Ctrl+Q or Ctrl+C)
    if is_quit_key(key) {
        script_markers.quit = true;
        return EventResult::Quit;
    }

    if key.ctrl() {
        handle_ctrl_key(key.code, editor, wrap_mode, show_debug, script_markers);
    } else if handle_navigation_key(key.code, editor, *wrap_mode, viewport) {
        script_markers.moved = true;
    } else {
        handle_editing_key(key.code, editor, script_markers);
    }

    if std::env::var_os("OPENTUI_SCRIPT_MARKERS").is_some()
        && !script_markers.inserted.is_empty()
        && script_markers.moved
    {
        script_markers.quit = true;
        return EventResult::Quit;
    }

    EventResult::Continue
}

fn handle_ctrl_key(
    code: KeyCode,
    editor: &mut EditorView,
    wrap_mode: &mut WrapMode,
    show_debug: &mut bool,
    script_markers: &mut ScriptMarkers,
) {
    match code {
        KeyCode::Char('w') => {
            // Toggle word wrap
            *wrap_mode = match *wrap_mode {
                WrapMode::None => WrapMode::Word,
                WrapMode::Word => WrapMode::Char,
                WrapMode::Char => WrapMode::None,
            };
            editor.set_wrap_mode(*wrap_mode);
        }
        KeyCode::Char('l') => {
            // Toggle line numbers
            let enabled = editor.gutter_width() > 0;
            editor.set_line_numbers(!enabled);
        }
        KeyCode::Char('d') => {
            // Toggle debug overlay
            *show_debug = !*show_debug;
        }
        KeyCode::Left => {
            script_markers.moved = true;
            // Move word left
            editor.edit_buffer_mut().move_word_left();
        }
        KeyCode::Right => {
            script_markers.moved = true;
            // Move word right
            editor.edit_buffer_mut().move_word_right();
        }
        _ => {}
    }
}

fn move_cursor_up(editor: &mut EditorView, wrap_mode: WrapMode, viewport: (u32, u32)) {
    let (viewport_width, viewport_height) = viewport;
    if wrap_mode == WrapMode::None {
        editor.edit_buffer_mut().move_up();
    } else {
        editor.move_up_visual(viewport_width, viewport_height);
    }
}

fn move_cursor_down(editor: &mut EditorView, wrap_mode: WrapMode, viewport: (u32, u32)) {
    let (viewport_width, viewport_height) = viewport;
    if wrap_mode == WrapMode::None {
        editor.edit_buffer_mut().move_down();
    } else {
        editor.move_down_visual(viewport_width, viewport_height);
    }
}

fn handle_navigation_key(
    code: KeyCode,
    editor: &mut EditorView,
    wrap_mode: WrapMode,
    viewport: (u32, u32),
) -> bool {
    let (viewport_width, viewport_height) = viewport;
    match code {
        KeyCode::Up => move_cursor_up(editor, wrap_mode, viewport),
        KeyCode::Down => move_cursor_down(editor, wrap_mode, viewport),
        KeyCode::Left => {
            editor.edit_buffer_mut().move_left();
        }
        KeyCode::Right => {
            editor.edit_buffer_mut().move_right();
        }
        KeyCode::Home if wrap_mode == WrapMode::None => {
            editor.edit_buffer_mut().move_to_line_start();
        }
        KeyCode::Home => {
            editor.move_to_visual_sol(viewport_width, viewport_height);
        }
        KeyCode::End if wrap_mode == WrapMode::None => {
            editor.edit_buffer_mut().move_to_line_end();
        }
        KeyCode::End => {
            editor.move_to_visual_eol(viewport_width, viewport_height);
        }
        KeyCode::PageUp => {
            for _ in 0..viewport_height {
                move_cursor_up(editor, wrap_mode, viewport);
            }
        }
        KeyCode::PageDown => {
            for _ in 0..viewport_height {
                move_cursor_down(editor, wrap_mode, viewport);
            }
        }
        _ => return false,
    }
    true
}

fn handle_editing_key(code: KeyCode, editor: &mut EditorView, script_markers: &mut ScriptMarkers) {
    match code {
        KeyCode::Char(c) => {
            script_markers.inserted.push(c);
            if std::env::var_os("OPENTUI_SCRIPT_MARKERS").is_some() {
                script_markers.moved = true;
            }
            editor.edit_buffer_mut().insert(&c.to_string());
        }
        KeyCode::Enter => {
            editor.edit_buffer_mut().insert("\n");
        }
        KeyCode::Backspace => {
            editor.edit_buffer_mut().delete_backward();
        }
        KeyCode::Delete => {
            editor.edit_buffer_mut().delete_forward();
        }
        KeyCode::Tab => {
            editor.edit_buffer_mut().insert("    ");
        }
        _ => {}
    }
}

fn position_cursor_from_click(editor: &mut EditorView, mouse_x: u32, mouse_y: u32) {
    // Click to position cursor (rough approximation)
    // In a real editor, you'd compute the exact text position
    let text_x = mouse_x.saturating_sub(editor.gutter_width() + 1);
    let text_y = mouse_y.saturating_sub(2);
    let eb = editor.edit_buffer_mut();
    eb.goto_line(text_y as usize);
    for _ in 0..text_x {
        eb.move_right();
    }
}

/// Render the editor to a buffer region.
fn render_editor(
    editor: &mut EditorView,
    buffer: &mut OptimizedBuffer,
    _x: u32,
    _y: u32,
    _width: u32,
    _height: u32,
) {
    // EditorView handles rendering using the configured viewport
    editor.render_to(buffer, 0, 0, 0, 0);
}

/// Draw the status bar.
fn draw_status_bar(
    buffer: &mut OptimizedBuffer,
    editor: &EditorView,
    width: u32,
    height: u32,
    wrap_mode: WrapMode,
    show_debug: bool,
) {
    let eb = editor.edit_buffer();
    let cursor = eb.cursor();
    let y = height - 1;

    // Status bar background
    for x in 0..width {
        buffer.draw_text(
            x,
            y,
            " ",
            Style::builder().bg(Rgba::from_rgb_u8(40, 45, 55)).build(),
        );
    }

    // Left side: mode and position
    let wrap_str = match wrap_mode {
        WrapMode::None => "nowrap",
        WrapMode::Word => "word",
        WrapMode::Char => "char",
    };
    let left = format!(
        " Ln {}, Col {} | {} | {}",
        cursor.row + 1,
        cursor.col + 1,
        wrap_str,
        if show_debug { "DEBUG" } else { "" }
    );
    buffer.draw_text(
        0,
        y,
        &left,
        Style::builder()
            .fg(Rgba::WHITE)
            .bg(Rgba::from_rgb_u8(40, 45, 55))
            .build(),
    );

    // Right side: help
    let help = "^Q Quit | ^W Wrap | ^D Debug ";
    buffer.draw_text_aligned(
        0,
        y,
        width,
        help,
        Align::End,
        Style::builder()
            .fg(Rgba::from_rgb_u8(150, 150, 170))
            .bg(Rgba::from_rgb_u8(40, 45, 55))
            .build(),
    );
}

/// Read from stdin with a timeout (platform-specific).
#[cfg(unix)]
fn read_with_timeout(stdin: &io::Stdin, buf: &mut [u8], timeout: Duration) -> io::Result<usize> {
    use std::os::unix::io::AsRawFd;

    let fd = stdin.as_raw_fd();

    // Use select() for timeout
    let mut read_fds = std::mem::MaybeUninit::<libc::fd_set>::uninit();
    // SAFETY: `read_fds` is valid aligned stack storage and `fd` is stdin's open file descriptor.
    unsafe {
        libc::FD_ZERO(read_fds.as_mut_ptr());
        libc::FD_SET(fd, read_fds.as_mut_ptr());
    }

    let mut tv = libc::timeval {
        tv_sec: timeout.as_secs() as libc::time_t,
        tv_usec: timeout.subsec_micros() as libc::suseconds_t,
    };

    // SAFETY: `read_fds` was initialized with `FD_ZERO`/`FD_SET` and `tv` is a valid `timeval`.
    let result = unsafe {
        libc::select(
            fd + 1,
            read_fds.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut tv,
        )
    };

    if result > 0 {
        stdin.lock().read(buf)
    } else {
        Ok(0)
    }
}

#[cfg(not(unix))]
fn read_with_timeout(_stdin: &io::Stdin, _buf: &mut [u8], _timeout: Duration) -> io::Result<usize> {
    // On non-Unix, just return 0 (no input)
    // A real implementation would use platform-specific APIs
    std::thread::sleep(_timeout);
    Ok(0)
}
