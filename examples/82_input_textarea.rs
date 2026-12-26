//! Demo 82: Input and Textarea — the retained editable renderables
//!
//! [`InputRenderable`] is a single-line field and [`TextareaRenderable`] is a
//! multi-line one. Both own an `EditorView` from the text layer, so the rope,
//! the cursor, the undo history and the wrap layout are the crate's existing
//! ones; these types make them renderable and nothing more.
//!
//! The demo prints frames rather than animating, so what it shows can be read
//! and compared:
//!
//! 1. a placeholder giving way to a typed value
//! 2. the caret, which appears only while the field is focused
//! 3. a selection, and a value longer than its field scrolling under the caret
//! 4. a text area wrapping a paragraph, and its viewport following the caret
//! 5. telling the two apart at runtime without downcasting
//!
//! The caret is drawn as a styled cell rather than as a character, so it does
//! not show up in a plain text dump. Each frame here is followed by a ruler
//! marking the column whose background carries the cursor color.
//!
//! Run with: cargo run --example `82_input_textarea`

use std::io;

use cellblit as opentui;
use opentui::cell::CellContent;
use opentui::retained::{
    InputOptions, InputRenderable, Renderable, RenderableOptions, TextareaOptions,
    TextareaRenderable, is_input_renderable, is_textarea_renderable,
};
use opentui::text::WrapMode;
use opentui::{OptimizedBuffer, Rgba};

const HELP_TEXT: &str = "82_input_textarea - retained editable renderables demo

USAGE:
    82_input_textarea [OPTIONS]

OPTIONS:
    -h, --help    Print this help message and exit

The demo is deterministic and non-interactive: it renders frames headlessly
and prints them.
";

/// A color used for nothing else, so the caret cell can be found in a dump.
const CURSOR: Rgba = Rgba {
    r: 1.0,
    g: 0.0,
    b: 1.0,
    a: 1.0,
};

const FIELD_WIDTH: u32 = 28;

fn main() -> io::Result<()> {
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "-h" || arg == "--help")
    {
        print!("{HELP_TEXT}");
        return Ok(());
    }

    placeholder_then_value();
    focus_shows_the_caret();
    selection_and_horizontal_scrolling();
    a_textarea_wraps_and_follows_the_caret();
    telling_the_two_apart();
    Ok(())
}

fn new_input(value: &str, placeholder: &str) -> InputRenderable {
    InputRenderable::new(
        "field",
        RenderableOptions {
            width: Some(FIELD_WIDTH),
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
        InputOptions {
            value: value.into(),
            placeholder: placeholder.into(),
            cursor_color: Some(CURSOR),
            selection_color: Some(Rgba::from_rgb_u8(64, 64, 96)),
            ..Default::default()
        },
    )
}

/// An empty field shows its placeholder; the first character replaces it.
fn placeholder_then_value() {
    println!("== a placeholder gives way to a typed value ==");

    let mut field = new_input("", "type your name");
    println!("\n-- empty, unfocused --");
    print_input(&field);

    field.focus();
    for ch in ["A", "d", "a"] {
        field.insert(ch);
    }
    println!("\n-- after typing \"Ada\", focused --");
    print_input(&field);
    println!("plain_text() is {:?}", field.plain_text());
}

/// Focus changes exactly one thing: whether the caret is drawn.
fn focus_shows_the_caret() {
    println!("\n== focus is told, not decided ==");

    let mut field = new_input("hello", "");
    field.set_cursor_offset(2);

    println!("\n-- blurred: no caret --");
    print_input(&field);

    field.focus();
    println!("\n-- focused: the caret is on the cursor's column --");
    print_input(&field);

    field.blur();
    println!("\n-- blurred again --");
    print_input(&field);
}

/// A selection is drawn by the editor, and a value longer than the field
/// scrolls horizontally to keep the caret in view.
fn selection_and_horizontal_scrolling() {
    println!("\n== selection, and a value longer than its field ==");

    let mut field = new_input("hello world", "");
    field.focus();
    field.set_selection(0, 5);
    println!("\n-- \"hello\" selected --");
    print_input(&field);
    println!("selected_text() is {:?}", field.selected_text());

    let long = "the quick brown fox jumps over the lazy dog";
    let mut field = new_input(long, "");
    field.focus();
    field.clear_selection();

    field.set_cursor_offset(0);
    println!(
        "\n-- caret at the start of a {}-character value --",
        long.len()
    );
    print_input(&field);

    field.goto_line_end();
    println!("\n-- after goto_line_end(): the view scrolled under the caret --");
    print_input(&field);
    println!(
        "goto_line_end() again returns {} because the caret was already there",
        field.goto_line_end()
    );
}

/// Wrapping, and a viewport that follows the caret down the content.
fn a_textarea_wraps_and_follows_the_caret() {
    println!("\n== a text area wraps, and its viewport follows the caret ==");

    let width = 24;
    let height = 4;
    let mut area = TextareaRenderable::new(
        "notes",
        RenderableOptions {
            width: Some(width),
            height: Some(height),
            fg: Some(Rgba::WHITE),
            ..Default::default()
        },
        TextareaOptions {
            common: InputOptions {
                value: "A renderer draws cells. \
                        An editor owns a rope, a cursor and an undo history. \
                        These two types are the join between them."
                    .into(),
                cursor_color: Some(CURSOR),
                ..Default::default()
            },
            wrap_mode: WrapMode::Word,
            ..Default::default()
        },
    );
    area.focus();

    area.set_cursor_offset(0);
    println!("\n-- caret at the start, showing the first {height} wrapped rows --");
    print_area(&area, width, height);

    let end = area.plain_text().chars().count();
    area.set_cursor_offset(end);
    println!("\n-- caret at the end: the viewport scrolled to it --");
    print_area(&area, width, height);
    let (_, scroll_y) = area.scroll();
    println!("scroll() is now (0, {scroll_y})");

    println!("\n-- the same text with WrapMode::Char instead of Word --");
    area.set_wrap_mode(WrapMode::Char);
    area.set_cursor_offset(0);
    print_area(&area, width, height);
}

/// The port's keymap has to know which editor it is holding, because Enter
/// means different things in the two. A trait method answers it without a
/// downcast.
fn telling_the_two_apart() {
    println!("\n== telling the two apart at runtime ==");

    let editors: Vec<Box<dyn Renderable>> = vec![
        Box::new(new_input("", "")),
        Box::new(TextareaRenderable::new(
            "area",
            RenderableOptions {
                width: Some(10),
                height: Some(2),
                ..Default::default()
            },
            TextareaOptions::default(),
        )),
        Box::new(opentui::retained::TextRenderable::new(
            "label",
            "not an editor",
            RenderableOptions::default(),
        )),
    ];

    for editor in &editors {
        println!(
            "{:<6} editor_kind={:?}  is_input={}  is_textarea={}",
            editor.id(),
            editor.editor_kind(),
            is_input_renderable(editor.as_ref()),
            is_textarea_renderable(editor.as_ref()),
        );
    }
}

fn print_input(field: &InputRenderable) {
    let mut frame = OptimizedBuffer::new(FIELD_WIDTH, 1);
    field.render_recursive(&mut frame, 0.0);
    print_frame(&frame, FIELD_WIDTH, 1);
}

fn print_area(area: &TextareaRenderable, width: u32, height: u32) {
    let mut frame = OptimizedBuffer::new(width, height);
    area.render_recursive(&mut frame, 0.0);
    print_frame(&frame, width, height);
}

fn print_frame(frame: &OptimizedBuffer, width: u32, height: u32) {
    for y in 0..height {
        println!("|{}|", row_text(frame, y));
        if let Some(column) = caret_column(frame, y) {
            let mut ruler = String::new();
            for _ in 0..column {
                ruler.push(' ');
            }
            ruler.push('^');
            println!(" {ruler}");
        }
    }
    let _ = width;
}

/// The column whose background carries the cursor color, if the caret is on
/// this row. The caret is a style, not a character, so this is the only way to
/// see it in a text dump.
fn caret_column(buffer: &OptimizedBuffer, y: u32) -> Option<u32> {
    (0..buffer.width()).find(|&x| buffer.get(x, y).is_some_and(|cell| cell.bg == CURSOR))
}

fn row_text(buffer: &OptimizedBuffer, y: u32) -> String {
    (0..buffer.width())
        .map(|x| match buffer.get(x, y).map(|cell| cell.content) {
            Some(CellContent::Char(c)) => c,
            _ => ' ',
        })
        .collect()
}
