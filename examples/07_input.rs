//! Example 07: Keyboard and Mouse Input
//!
//! Demonstrates:
//! - Parsing keyboard input with `InputParser`
//! - Handling mouse press/release/scroll events
//! - Rendering a small status panel with the last event

use cellblit as opentui;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode, StdinLog};
use opentui::terminal::{enable_raw_mode, terminal_size};
use opentui::{OptimizedBuffer, Renderer, Rgba, Style};
use std::env;
use std::io::{self, Read};

fn text_len_u32(text: &str) -> u32 {
    u32::try_from(text.len()).unwrap_or(u32::MAX)
}

fn center_x(width: u32, text: &str) -> u32 {
    width.saturating_sub(text_len_u32(text)) / 2
}

fn draw_text(
    buffer: &mut OptimizedBuffer,
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    text: &str,
    style: Style,
) {
    if y < height && x < width {
        buffer.draw_text(x, y, text, style);
    }
}

fn main() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let mut renderer = Renderer::new(u32::from(term_w), u32::from(term_h))?;
    let _raw_guard = enable_raw_mode()?;

    let (width, height) = renderer.size();
    let mut parser = InputParser::new();
    let mut stdin = io::stdin();
    let mut stdin_log = StdinLog::from_env();
    let mut buf = [0u8; 64];
    let mut input_buffer = InputBuffer::new();

    let mut last_event = String::from("<none>");
    let mut status = String::from("Press q to exit. Click or scroll to see events.");
    let script_markers = env::var_os("OPENTUI_SCRIPT_MARKERS").is_some();
    let mut scripted_events = Vec::new();
    if script_markers {
        println!("SCRIPT_READY input");
    }

    loop {
        {
            let buffer = renderer.buffer();
            buffer.clear(Rgba::from_rgb_hex(0x0F111A));

            let title = "Input Demo";
            let title_x = center_x(width, title);
            draw_text(
                buffer,
                width,
                height,
                title_x,
                1,
                title,
                Style::fg(Rgba::from_rgb_hex(0x74B9FF)).with_bold(),
            );

            draw_text(buffer, width, height, 2, 3, &status, Style::fg(Rgba::WHITE));

            draw_text(
                buffer,
                width,
                height,
                2,
                5,
                "Last event:",
                Style::fg(Rgba::from_rgb_hex(0xFFEAA7)).with_bold(),
            );
            draw_text(
                buffer,
                width,
                height,
                2,
                6,
                &last_event,
                Style::fg(Rgba::WHITE),
            );
        }

        renderer.present()?;

        let n = stdin.read(&mut buf)?;
        if n == 0 {
            continue;
        }
        if let Some(log) = &mut stdin_log {
            log.record(&buf[..n]);
        }

        // Take terminal probe replies out before the parser sees them,
        // otherwise they are typed into the demo and, after teardown, into the
        // shell (upstream anomalyco/opentui #1034). This read blocks, so bytes
        // the filter holds mid-sequence are released on the following read.
        let application_input = renderer.ingest(&buf[..n]);

        for event in input_buffer.feed(&application_input, &mut parser) {
            match event {
                Event::Key(key) => {
                    last_event = format!("Key: {:?} (mods: {:?})", key.code, key.modifiers);
                    if script_markers {
                        scripted_events.push(format!("key={:?}", key.code));
                    }
                    if key.code == KeyCode::Char('q') || key.is_ctrl_c() {
                        if script_markers {
                            drop(renderer);
                            println!(
                                "SCRIPT_RESULT input last_event={} events={}",
                                last_event,
                                scripted_events.join(",")
                            );
                        }
                        return Ok(());
                    }
                }
                Event::Mouse(mouse) => {
                    last_event = format!("Mouse: {:?} at ({}, {})", mouse.kind, mouse.x, mouse.y);
                    if script_markers {
                        scripted_events.push(format!("mouse={:?}", mouse.kind));
                    }
                }
                Event::Resize(resize) => {
                    last_event = format!("Resize: {}x{}", resize.width, resize.height);
                    status = String::from("Resize detected. Press q to exit.");
                    if script_markers {
                        scripted_events.push(format!("resize={}x{}", resize.width, resize.height));
                    }
                }
                Event::Paste(paste) => {
                    last_event = format!("Paste: {} bytes", paste.content().len());
                    if script_markers {
                        scripted_events.push(format!("paste={}", paste.content().len()));
                    }
                }
                Event::FocusGained => {
                    last_event = String::from("Focus: gained");
                    if script_markers {
                        scripted_events.push("focus=gained".to_string());
                    }
                }
                Event::FocusLost => {
                    last_event = String::from("Focus: lost");
                    if script_markers {
                        scripted_events.push("focus=lost".to_string());
                    }
                }
                Event::ColorScheme(scheme) => {
                    last_event = format!("Scheme: {scheme:?}");
                    if script_markers {
                        scripted_events.push(format!("scheme={scheme:?}"));
                    }
                }
            }
        }
    }
}
