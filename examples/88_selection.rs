//! Demo 88: Mouse selection in the retained tree
//!
//! `CliRenderer` owns the selection, as upstream's renderer does: a press and
//! drag selects cells, a double click a word, a triple click a line, and a
//! ctrl click extends the current selection. The selection spans the two text
//! blocks and works inside the textarea; the status line shows the selected
//! text and how it grew.
//!
//! Run with: cargo run --example `88_selection`
//! Scripted check: cargo run --example `88_selection` -- --headless

use cellblit as opentui;
use opentui::input::{Event, InputBuffer, InputParser, KeyCode};
use opentui::retained::{
    CliRenderer, InputOptions, Renderable, RenderableOptions, TextOptions, TextRenderable,
    TextareaOptions, TextareaRenderable,
};
use opentui::terminal::{MouseButton, MouseEvent, MouseEventKind, enable_raw_mode, terminal_size};
use opentui::{Rgba, StyledText};
use std::io::{self, Read};

const PARAGRAPH: &str =
    "The quick brown fox jumps over the lazy dog.\nPack my box with five dozen liquor jugs.";
const SECOND: &str = "Sphinx of black quartz, judge my vow.";
const TEXTAREA: &str = "Editable text: select inside the textarea\nsecond line of the textarea";

fn plain_text(id: &str, content: &str, top: i32, fg: Rgba, selectable: bool) -> TextRenderable {
    TextRenderable::with_options(
        id,
        TextOptions {
            content: StyledText::from(content.to_owned()),
            fg: Some(fg),
            selectable,
            renderable: RenderableOptions {
                left: 2,
                top,
                ..RenderableOptions::default()
            },
            ..TextOptions::default()
        },
    )
}

fn status_text(renderer: &CliRenderer, height: u32) -> TextRenderable {
    let line = match (renderer.selection(), renderer.selected_text()) {
        (Some(selection), Some(text)) => format!(
            "selection ({:?}): {:?}",
            selection.behavior(),
            text.replace('\n', "⏎")
        ),
        _ => "no selection - drag, double click or triple click".to_owned(),
    };
    plain_text(
        "status",
        &line,
        i32::try_from(height.saturating_sub(2)).unwrap_or(0),
        Rgba::from_rgb_u8(0x7f, 0xd9, 0xff),
        false,
    )
}

fn build_scene(renderer: &mut CliRenderer, width: u32, height: u32) {
    let white = Rgba::WHITE;
    renderer.root().add(Box::new(plain_text(
        "title",
        "88_selection: drag, double click, triple click, ctrl click extends; q quits",
        0,
        Rgba::from_rgb_u8(0xa0, 0xa0, 0xa0),
        false,
    )));
    renderer
        .root()
        .add(Box::new(plain_text("paragraph", PARAGRAPH, 2, white, true)));
    renderer
        .root()
        .add(Box::new(plain_text("second", SECOND, 5, white, true)));
    renderer.root().add(Box::new(TextareaRenderable::new(
        "textarea",
        RenderableOptions {
            left: 2,
            top: 7,
            width: Some(width.saturating_sub(4).clamp(1, 60)),
            height: Some(3),
            ..RenderableOptions::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: TEXTAREA.to_owned(),
                ..InputOptions::default()
            },
            ..TextareaOptions::default()
        },
    )));
    let status = status_text(renderer, height);
    renderer.root().add(Box::new(status));
}

fn refresh_status(renderer: &mut CliRenderer, height: u32) {
    let status = status_text(renderer, height);
    renderer.root().remove("status");
    renderer.root().add(Box::new(status));
}

fn press(renderer: &mut CliRenderer, x: u32, y: u32) {
    renderer.dispatch_mouse(&MouseEvent::press(x, y, MouseButton::Left));
}

fn release(renderer: &mut CliRenderer, x: u32, y: u32) {
    renderer.dispatch_mouse(&MouseEvent::release(x, y, MouseButton::Left));
}

fn click(renderer: &mut CliRenderer, x: u32, y: u32) {
    press(renderer, x, y);
    release(renderer, x, y);
}

fn report(renderer: &CliRenderer, step: &str) {
    let behavior = renderer.selection().map_or_else(
        || "none".to_owned(),
        |selection| format!("{:?}", selection.behavior()),
    );
    println!("{step}: {behavior} {:?}", renderer.selected_text());
}

fn run_headless() {
    let (width, height) = (80, 14);
    let mut renderer = CliRenderer::new(width, height);
    build_scene(&mut renderer, width, height);
    renderer.render_frame_headless();

    press(&mut renderer, 6, 2);
    renderer.dispatch_mouse(&MouseEvent::new(
        9,
        3,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    release(&mut renderer, 9, 3);
    renderer.render_frame_headless();
    report(&renderer, "drag across two lines");

    press(&mut renderer, 12, 3);
    renderer.dispatch_mouse(&MouseEvent::new(
        14,
        5,
        MouseButton::Left,
        MouseEventKind::Move,
    ));
    release(&mut renderer, 14, 5);
    renderer.render_frame_headless();
    report(&renderer, "drag across two blocks");

    click(&mut renderer, 20, 5);
    click(&mut renderer, 20, 5);
    renderer.render_frame_headless();
    report(&renderer, "double click");

    renderer.dispatch_mouse(
        &MouseEvent::press(37, 5, MouseButton::Left).with_modifiers(false, true, false),
    );
    renderer.dispatch_mouse(
        &MouseEvent::release(37, 5, MouseButton::Left).with_modifiers(false, true, false),
    );
    renderer.render_frame_headless();
    report(&renderer, "ctrl click extends");

    click(&mut renderer, 6, 8);
    click(&mut renderer, 6, 8);
    click(&mut renderer, 6, 8);
    renderer.render_frame_headless();
    report(&renderer, "triple click in the textarea");

    click(&mut renderer, 70, 11);
    renderer.render_frame_headless();
    report(&renderer, "click outside");
}

fn run_interactive() -> io::Result<()> {
    let (term_w, term_h) = terminal_size().unwrap_or((80, 24));
    let (width, height) = (u32::from(term_w), u32::from(term_h));
    let _raw = enable_raw_mode()?;
    let mut renderer = CliRenderer::with_terminal(width, height)?;
    build_scene(&mut renderer, width, height);
    renderer.render_frame()?;

    let mut parser = InputParser::new();
    let mut input_buffer = InputBuffer::new();
    let mut buf = [0_u8; 256];
    loop {
        let count = io::stdin().read(&mut buf)?;
        let input = if count == 0 {
            renderer.take_pending_input()
        } else {
            renderer.filter_input(&buf[..count])
        };
        if input.is_empty() {
            continue;
        }
        for event in input_buffer.feed(&input, &mut parser) {
            match event {
                Event::Key(key) if key.code == KeyCode::Char('q') || key.is_ctrl_c() => {
                    return Ok(());
                }
                Event::Mouse(mouse) => {
                    renderer.dispatch_mouse(&mouse);
                }
                _ => {}
            }
        }
        refresh_status(&mut renderer, height);
        renderer.render_frame()?;
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("88_selection [--headless]");
        return Ok(());
    }
    if args.iter().any(|arg| arg == "--headless") {
        run_headless();
        return Ok(());
    }
    run_interactive()
}
